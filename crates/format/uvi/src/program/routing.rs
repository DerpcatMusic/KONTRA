//! The program's mixer as buses. Bus 0 is the main output; each layer and
//! each aux is a strip of buses: its voices or sends enter the first, its
//! inserts run in order, and its fader and pan sit on the last, which feeds
//! the auxes a layer sends to (before or after the fader).

use std::collections::{BTreeSet, HashSet};

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::digital_eq::{digital_eq, gain_scale};
use super::models;
mod inserts;
mod moved;

use super::{Library, Translator, db, flag, index_of, matrix, num, source_node};

/// Attribute names on a UVI insert mapped to their [`ir::KnobModel`] knob index.
pub(super) type KnobMap = Vec<(String, u8)>;
pub(super) type RoutedKnobs = (usize, Vec<(usize, usize)>);

/// Where an insert's effect plays, for scripts that bypass it.
#[derive(Clone, Copy)]
pub(super) enum Fx {
    Voice(roxmltree::NodeId, usize),
    Bus(usize, usize),
    Instrument(usize),
}

const PER_VOICE: [&str; 2] = ["Gain", "ThreeBandShelves"];
const BUS_DIRECT_TAGS: [&str; 5] = [
    "Gain",
    "GainMatrix",
    "TrackDelay",
    "CombFilter",
    "FeedbackMachine",
];

/// Whether `node` is an effect this module carries.
pub(super) fn carried(node: Node) -> bool {
    let Some(owner) = node
        .parent()
        .filter(|p| p.has_tag_name("Inserts"))
        .and_then(|p| p.parent())
    else {
        return false;
    };
    if owner.has_tag_name("Keygroup") {
        return PER_VOICE.iter().any(|t| node.has_tag_name(*t));
    }
    let tag = node.tag_name().name();
    let kind = models::by_tag(tag).is_some()
        || BUS_DIRECT_TAGS.contains(&tag)
        || super::filters::on_bus(node);
    let laid = owner.has_tag_name("Layer") || owner.has_tag_name("AuxEffect");
    !node.ancestors().any(|a| a.has_tag_name("Keygroup"))
        && ((laid && (kind || tag == "EffectRack")) || (owner.has_tag_name("Program") && kind))
}

/// A keygroup's TriggerRule as a start rule: 1 = Cycle, 2 = Random Cycle.
pub(super) fn cycle(kg: Node) -> Option<(ir::Join, ir::StartRule)> {
    let random = match kg.attribute("TriggerRule")? {
        "1" => false,
        "2" => true,
        _ => return None,
    };
    Some((ir::Join::And, ir::StartRule::Cycle { random }))
}

/// Latent for `node` on an unreachable program aux or from a bypassed modulator; else Audible.
pub(super) fn impact(program: Node, node: Node) -> ir::Impact {
    if source_node(program, node).is_some_and(|n| flag(n, "Bypass")) {
        return ir::Impact::Latent;
    }
    let open = |aux: Node| {
        program.descendants().any(|s| {
            s.has_tag_name("BusRouter")
                && !flag(s, "Bypass")
                && s.attribute("Destination")
                    .and_then(|d| d.rsplit('/').next())
                    == aux.attribute("Name")
                && num(s, "Gain", 1.0).is_ok_and(|g| g > 0.0)
        })
    };
    match node
        .ancestors()
        .filter(|a| a.has_tag_name("AuxEffect"))
        .last()
    {
        Some(aux) if aux.parent().and_then(|p| p.parent()) == Some(program) && !open(aux) => {
            ir::Impact::Latent
        }
        _ => ir::Impact::Audible,
    }
}

fn children<'a, 'input>(
    owner: Node<'a, 'input>,
    container: &'static str,
    tag: &'static str,
) -> impl Iterator<Item = Node<'a, 'input>> {
    owner
        .children()
        .filter(move |n| n.has_tag_name(container))
        .flat_map(|n| n.children())
        .filter(move |n| n.is_element() && (tag.is_empty() || n.has_tag_name(tag)))
}

impl<L: Library> Translator<'_, '_, L> {
    /// Every bus, the program's inserts, and each layer's and aux's strips.
    pub(super) fn buses(&mut self) -> Result<(), String> {
        let program = self.program;
        self.out.buses.push(ir::Bus::new("Main"));
        let layers: Vec<Node> = program
            .descendants()
            .filter(|n| n.has_tag_name("Layer"))
            .collect();
        for &layer in &layers {
            let entry = self.push(layer);
            self.entry.insert(layer.id(), entry);
            let end = if flag(layer, "BypassInsertFX") {
                entry
            } else {
                self.lay(layer, entry)?
            };
            self.strip(layer, end)?;
        }
        let mut entries = Vec::new();
        for aux in children(program, "Auxs", "AuxEffect") {
            let entry = self.push(aux);
            entries.push((aux, entry));
            if flag(aux, "Bypass") {
                continue;
            }
            if !flag(aux, "PreInsert") {
                self.notes.add(
                    ir::Impact::Audible,
                    "aux after the program's inserts",
                    aux.attribute("DisplayName").unwrap_or_default(),
                );
            }
            let end = self.lay(aux, entry)?;
            self.strip(aux, end)?;
        }
        for &layer in &layers {
            self.sends_of(layer, &entries)?;
        }
        self.out.inserts = Vec::new();
        for (n, node) in children(program, "Inserts", "").enumerate() {
            let place = u8::try_from(n).ok().map(|s| (ir::RackAt::Inserts, s));
            let slot = self.slot(node, place)?;
            if slot.is_some() {
                self.fx_of.insert(node.id(), Fx::Instrument(n));
            }
            self.out.inserts.push(slot);
        }
        Ok(())
    }

    /// A keygroup's inserts its voices run, by slot; the rest are empty.
    pub(super) fn voice_slots(&mut self, kg: Node) -> Result<Vec<Option<ir::Effect>>, String> {
        let group = u32::try_from(self.out.groups.len()).ok();
        let mut slots = Vec::new();
        for (n, node) in children(kg, "Inserts", "").enumerate() {
            let per_voice = PER_VOICE.iter().any(|t| node.has_tag_name(*t));
            let place = group
                .zip(u8::try_from(n).ok())
                .map(|(g, s)| (ir::RackAt::Group(g), s));
            let slot = if per_voice {
                self.slot(node, place)?
            } else {
                None
            };
            if slot.is_some() {
                self.fx_of.insert(node.id(), Fx::Voice(kg.id(), n));
            }
            slots.push(slot);
        }
        if slots.iter().all(Option::is_none) {
            slots.clear();
        }
        Ok(slots)
    }

    fn push(&mut self, owner: Node) -> usize {
        let name = owner
            .attribute("DisplayName")
            .or_else(|| owner.attribute("Name"))
            .unwrap_or_default();
        self.out.buses.push(bus(name));
        self.out.buses.len() - 1
    }

    fn set_bus_db(&mut self, at: usize, volume_db: f32) {
        if let Some(b) = self.out.buses.get_mut(at) {
            b.volume_db = volume_db;
        }
    }

    /// `owner`'s gain and pan on its last bus `end`, which scripts move.
    fn strip(&mut self, owner: Node, end: usize) -> Result<(), String> {
        let (gain, pan) = (num(owner, "Gain", 1.0)?, num(owner, "Pan", 0.0)?);
        self.bus_of.insert(owner.id(), end);
        if let Some(b) = self.out.buses.get_mut(end) {
            b.volume_db = db(gain);
            b.to_main = true;
            if !owner.has_tag_name("Layer") {
                b.pan = pan.clamp(-1.0, 1.0) as f32;
            }
        }
        Ok(())
    }

    /// `owner`'s inserts from bus `at` on; returns the bus they end on.
    fn lay(&mut self, owner: Node, mut at: usize) -> Result<usize, String> {
        for node in children(owner, "Inserts", "") {
            if node.has_tag_name("DigitalEq") && !flag(node, "Bypass") {
                self.routed_eq(node, at)?;
                continue;
            }
            if node.has_tag_name("EffectRack") || node.has_tag_name("FeedbackMachine") {
                at = self.lay_rack(node, at)?;
                continue;
            }
            let insert = self
                .out
                .buses
                .get(at)
                .map(|b| u8::try_from(b.inserts.len()).map_err(|e| e.to_string()))
                .transpose()?;
            let place = insert.and_then(|s| Some((bus_rack(at)?, s)));
            let slot = self.slot(node, place)?;
            if let (Some(b), Some(insert)) = (self.out.buses.get_mut(at), insert) {
                let present = slot.is_some();
                b.inserts.push(slot);
                if present {
                    self.fx_of
                        .insert(node.id(), Fx::Bus(at, usize::from(insert)));
                    self.moves(node, at, insert)?;
                }
            }
        }
        Ok(at)
    }

    fn lay_rack(&mut self, node: Node, input: usize) -> Result<usize, String> {
        let is_fb = node.has_tag_name("FeedbackMachine");
        let wet = if is_fb {
            self.feedback_machine(node)?
        } else {
            1.0
        };
        let mut ends = Vec::new();
        for chain in children(node, "Chains", "AuxEffect") {
            let entry = self.push(chain);
            self.feed(input, entry, 1.0, false);
            let end = self.lay(chain, entry)?;
            self.bus_of.insert(chain.id(), end);
            let gain = if flag(chain, "Bypass") {
                0.0
            } else {
                num(chain, "Gain", 1.0)?
            };
            self.set_bus_db(end, db(gain));
            let pan = num(chain, "Pan", 0.0)?.clamp(-1.0, 1.0) as f32;
            if pan != 0.0
                && let Some(b) = self.out.buses.get_mut(end)
            {
                b.inserts.push(Some(effect(
                    ir::EffectKind::Stereo { width: 0.5, pan },
                    1.0,
                    0.0,
                )));
            }
            ends.push(end);
        }
        let wet_bus = if is_fb && self.script_words.contains("Mix") {
            let chains = self.rack_share(node, wet);
            let direct = self.rack_share(node, 1.0 - wet);
            let wet_bus = self.push(node);
            ends.into_iter()
                .for_each(|end| self.feed(end, chains, 1.0, true));
            self.feed(input, direct, 1.0, false);
            self.feed(chains, wet_bus, 1.0, true);
            self.feed(direct, wet_bus, 1.0, true);
            self.rack_mix_of.insert(node.id(), (chains, direct));
            wet_bus
        } else {
            let wet_bus = self.push(node);
            ends.into_iter()
                .for_each(|end| self.feed(end, wet_bus, wet, true));
            if wet < 1.0 {
                self.feed(input, wet_bus, 1.0 - wet, false);
            }
            wet_bus
        };
        let dry_bus = self.push(node);
        self.feed(input, dry_bus, 1.0, false);
        let out = self.push(node);
        self.feed(wet_bus, out, 1.0, true);
        self.feed(dry_bus, out, 1.0, true);
        let bypassed = flag(node, "Bypass");
        self.set_bus_db(wet_bus, if bypassed { SILENT } else { 0.0 });
        self.set_bus_db(dry_bus, if bypassed { 0.0 } else { SILENT });
        self.bus_of.insert(node.id(), wet_bus);
        self.dry_of.insert(node.id(), dry_bus);
        Ok(out)
    }

    /// A DigitalEq on bus `at` (one slot per four bands), with GainScale routes.
    fn routed_eq(&mut self, node: Node, at: usize) -> Result<(), String> {
        let bands = digital_eq(node, &mut self.notes)?;
        let program = self.program;
        let Some(b) = self.out.buses.get_mut(at) else {
            return Ok(());
        };
        let insert = u8::try_from(b.inserts.len()).map_err(|e| e.to_string())?;
        u8::try_from(b.inserts.len() + bands.effects.len() - 1).map_err(|e| e.to_string())?;
        b.inserts.extend(bands.effects.iter().cloned().map(Some));
        for c in gain_scale(program, node, &bands, insert, b) {
            self.carried.insert(c.id());
        }
        let rack = bus_rack(at);
        let slots: Vec<_> = (0..bands.effects.len())
            .filter_map(|chunk| {
                let slot = usize::from(insert) + chunk;
                let place = rack.zip(u8::try_from(slot).ok());
                Some((slot, self.knobs(node, chunk, place)?))
            })
            .collect();
        if !slots.is_empty() {
            self.routed_knobs.insert(node.id(), (at, slots));
        }
        Ok(())
    }

    fn rack_share(&mut self, node: Node, gain: f64) -> usize {
        let share = self.push(node);
        if let Some(b) = self.out.buses.get_mut(share) {
            b.inserts
                .push(Some(effect(ir::EffectKind::Gain(gain as f32), 1.0, 0.0)));
        }
        share
    }

    fn feed(&mut self, from: usize, to: usize, level: f64, post_fader: bool) {
        if let Some(b) = self.out.buses.get_mut(from) {
            b.sends.push(ir::BusSend {
                bus: to,
                level: level as f32,
                post_fader,
            });
        }
    }

    /// A layer's active sends to active auxes, from its fader bus.
    fn sends_of(&mut self, layer: Node, auxes: &[(Node, usize)]) -> Result<(), String> {
        let Some(&from) = self.bus_of.get(&layer.id()) else {
            return Ok(());
        };
        for send in children(layer, "BusRouters", "BusRouter").filter(|n| !flag(*n, "Bypass")) {
            let target = send
                .attribute("Destination")
                .and_then(|d| d.rsplit('/').next())
                .unwrap_or_default();
            if let Some(&(_, to)) = auxes
                .iter()
                .find(|(n, _)| n.attribute("Name") == Some(target) && !flag(*n, "Bypass"))
            {
                let (level, factors) = self.send_level(send, from)?;
                self.feed(from, to, level, !flag(send, "PreFader"));
                self.move_send(from, factors);
            }
        }
        Ok(())
    }

    /// A send's saved level and the live multiplicative factors scaling its `Gain`.
    fn send_level(&mut self, send: Node, from: usize) -> Result<(f64, Vec<ir::Factor>), String> {
        let program = self.program;
        let mut level = num(send, "Gain", 1.0)?;
        let mut factors = Vec::new();
        let mut lfos = self
            .out
            .buses
            .get_mut(from)
            .map(|b| std::mem::take(&mut b.lfos))
            .unwrap_or_default();
        for c in matrix::children(send).filter(|c| c.attribute("Destination") == Some("Gain")) {
            let Some(f) = matrix::factor(program, c, Some(&mut lfos)) else {
                continue;
            };
            if f.input.source == ir::Source::Constant {
                if !source_node(program, c).is_some_and(|n| n.has_tag_name("ConstantModulation")) {
                    continue;
                }
                level *= f64::from(f.at(f.input.apply(1.0)));
            } else {
                factors.push(f);
            }
            self.carried.insert(c.id());
        }
        lfos.iter_mut().for_each(|l| l.clock = ir::Clock::Free);
        if let Some(b) = self.out.buses.get_mut(from) {
            b.lfos = lfos;
        }
        Ok((level, factors))
    }

    /// Moves the last send of bus `from` by `factors`, as a blend of them.
    fn move_send(&mut self, from: usize, factors: Vec<ir::Factor>) {
        let Some(b) = self.out.buses.get_mut(from).filter(|_| !factors.is_empty()) else {
            return;
        };
        let Ok(send) = u8::try_from(b.sends.len().saturating_sub(1)) else {
            return;
        };
        let blend = ir::Blend {
            base: 0.0,
            terms: vec![ir::Term {
                input: ir::Transfer {
                    source: ir::Source::Constant,
                    ..Default::default()
                },
                amount: 1.0,
                factors,
            }],
        };
        let source = ir::Source::Blend(index_of(&mut b.blends, blend));
        b.mods.push(ir::ModRoute::new(
            source,
            ir::ParamAddr::BusSend { send },
            1.0,
        ));
    }

    fn slot(
        &mut self,
        node: Node,
        place: Option<(ir::RackAt, u8)>,
    ) -> Result<Option<ir::Effect>, String> {
        let bypass = flag(node, "Bypass");
        let built = self.built(node)?.map(|e| ir::Effect { bypass, ..e });
        if built.is_some()
            && let Some(set) = self.knobs(node, 0, place)
        {
            self.knobs_of.insert(node.id(), set);
        }
        Ok(built)
    }

    /// Registers a slot's [`ir::KnobModel`] and returns its shared attribute map for Lua.
    fn knobs(
        &mut self,
        node: Node,
        eq_chunk: usize,
        place: Option<(ir::RackAt, u8)>,
    ) -> Option<usize> {
        if self.script_words.is_empty() {
            return None;
        }
        let (rack, slot) = place?;
        let (model, all_attrs) = models::decode_model(node, eq_chunk)?;
        let out: KnobMap = all_attrs
            .into_iter()
            .filter(|(name, _)| self.script_words.contains(name) && name != "Bypass")
            .collect();
        if out.is_empty() {
            return None;
        }
        self.out.slot_models.push((rack, slot, model));
        Some(
            self.knob_sets
                .iter()
                .position(|s| s == &out)
                .unwrap_or_else(|| {
                    self.knob_sets.push(out);
                    self.knob_sets.len() - 1
                }),
        )
    }

    fn built(&mut self, node: Node) -> Result<Option<ir::Effect>, String> {
        Ok(match node.tag_name().name() {
            "Gain" => Some(effect(
                ir::EffectKind::Gain(num(node, "Volume", 1.0)? as f32),
                1.0,
                0.0,
            )),
            "DigitalEq" => {
                let bands = digital_eq(node, &mut self.notes)?;
                if bands.effects.len() > 1 {
                    self.notes
                        .add(ir::Impact::Audible, "DigitalEq band past the fourth", "");
                }
                bands.effects.into_iter().next()
            }
            "TrackDelay" => {
                if num(node, "DelayTime", 0.0)? != 0.0 {
                    self.notes.add(ir::Impact::Audible, "TrackDelay time", "");
                }
                None
            }
            "GainMatrix" => Some(matrix(node, &mut self.notes)?),
            "Convolver" | "SampledReverb" => {
                let raw = node.has_tag_name("SampledReverb") && !flag(node, "NormalizePower");
                let wet = num(node, "Wet", 1.0)? as f32 * if raw { RAW_WET } else { 1.0 };
                let dry = num(node, "Dry", 0.0)? as f32;
                Some(match self.impulse(node)? {
                    Some(impulse) => effect(ir::EffectKind::Convolution { impulse }, wet, dry),
                    None => effect(ir::EffectKind::OtherWet, 1.0, dry),
                })
            }
            tag => {
                if let Some(e) = inserts::bus_effect(node, &mut self.notes)? {
                    Some(e)
                } else if tag == "XpanderFilter" {
                    None
                } else if let Some(e) = models::UviModule::load(node, &mut self.notes)? {
                    Some(e)
                } else if tag == "FeedbackMachine" {
                    let dry = 1.0 - num(node, "Mix", 1.0)?.clamp(0.0, 1.0) as f32;
                    Some(effect(ir::EffectKind::OtherWet, 1.0, dry))
                } else {
                    None
                }
            }
        })
    }

    /// A Convolver's or SampledReverb's response, `None` (reported) when missing.
    fn impulse(&mut self, node: Node) -> Result<Option<u16>, String> {
        let path = node.attribute("SamplePath").unwrap_or_default();
        let sample = match self.sample(path) {
            Ok(s) => s,
            Err(e) => {
                self.notes.add(
                    ir::Impact::Audible,
                    "missing impulse response",
                    format!("{path}: {e}"),
                );
                return Ok(None);
            }
        };
        let reverb = node.has_tag_name("SampledReverb");
        if reverb {
            for name in ["DampingLow", "DampingHigh"] {
                if num(node, name, 0.0)? != 0.0 {
                    self.notes
                        .add(ir::Impact::Audible, &format!("sampled reverb {name}"), path);
                }
            }
        }
        let (time, width, predelay_ms) = if reverb {
            (
                num(node, "Time", 1.0)?.clamp(0.0, 1.0) as f32,
                num(node, "Width", 0.0)?.clamp(-1.0, 1.0) as f32,
                num(node, "PreDelay", 0.0)?.max(0.0) as f32,
            )
        } else {
            (1.0, 0.0, 0.0)
        };
        let stereo = sample.channels >= 2;
        let sample = self.sample_index(sample);
        self.out.impulses.push(ir::Impulse {
            sample,
            reverse: false,
            normalize: flag(node, "NormalizePower").then_some(POWER),
            predelay_ms,
            cuts: None,
            envelope: None,
            mix: (width != 0.0 && stereo).then(|| widen(width)),
            size: [1.0, 1.0],
            length: time,
            window_whole: flag(node, "UseWindowAtOriginalSize"),
        });
        Ok(u16::try_from(self.out.impulses.len() - 1).ok())
    }

    /// The responses a script's `loadImpulse` may name, as [`ir::Instrument::responses`].
    pub(super) fn responses(&mut self) {
        let loads = self.out.scripts.iter().any(|s| {
            s.source.contains("loadImpulse")
                || s.data.iter().any(|(name, bytes)| {
                    name.ends_with(".lua") && bytes.windows(11).any(|w| w == b"loadImpulse")
                })
        });
        if !loads {
            return;
        }
        let played: Vec<String> = self
            .program
            .descendants()
            .filter(|n| n.has_tag_name("Convolver") || n.has_tag_name("SampledReverb"))
            .filter_map(|n| {
                self.library
                    .path_of(self.program_dir, n.attribute("SamplePath")?)
            })
            .collect();
        let responses: HashSet<usize> = self.out.impulses.iter().map(|i| i.sample).collect();
        let zones: HashSet<String> = self
            .out
            .samples
            .iter()
            .enumerate()
            .filter(|(i, _)| !responses.contains(i))
            .map(|(_, s)| s.name.to_lowercase())
            .collect();
        let mut folders = BTreeSet::new();
        for path in &played {
            let mut folder = parent(path);
            while let Some(up) = folder.and_then(parent) {
                if self
                    .library
                    .audio_under(up)
                    .iter()
                    .any(|p| zones.contains(&p.to_lowercase()))
                {
                    break;
                }
                folder = Some(up);
            }
            folders.extend(folder.map(str::to_owned));
        }
        let mut seen = HashSet::new();
        for folder in folders {
            for path in self.library.audio_under(&folder) {
                if !seen.insert(path.to_lowercase()) {
                    continue;
                }
                let Ok(sample) = self.sample(&path) else {
                    continue;
                };
                let file = path.rsplit('/').next().unwrap_or(&path);
                let stem = file
                    .rsplit_once('.')
                    .map_or(file, |(s, _)| s)
                    .to_lowercase();
                let index = self.sample_index(sample);
                self.out.responses.push((stem, index));
            }
        }
    }
}

/// Bus index `at` (`>= 1`; 0 is Main) as an [`ir::RackAt::Bus`].
fn bus_rack(at: usize) -> Option<ir::RackAt> {
    at.checked_sub(1)
        .and_then(|b| u8::try_from(b).ok())
        .map(ir::RackAt::Bus)
}

/// The folder of a member path; `None` at the bank's root.
fn parent(path: &str) -> Option<&str> {
    path.rsplit_once('/')
        .map(|(f, _)| f)
        .filter(|f| !f.is_empty())
}

const RAW_WET: f32 = models::RAW_WET;

const POWER: ir::Normalize = ir::Normalize {
    energy: 1.0,
    max_gain: 1e5,
    floor: 0.0,
    channels: ir::EnergyChannels::Mean,
    after_resample: true,
};

/// A sampled reverb's `Width` (-1..1) on a stereo response.
fn widen(w: f32) -> [[f32; 2]; 2] {
    let (c, d) = (-w, 2.0 + w);
    let n = c.hypot(d).recip();
    let (c, d) = (c * n, d * n);
    [[d, c], [c * d, d + c * c]]
}

const SILENT: f32 = -200.0;

fn matrix(node: Node, notes: &mut Notes) -> Result<ir::Effect, String> {
    let cell = |i: u8, j: u8| num(node, &format!("Gain_{i}_{j}"), f64::from(u8::from(i == j)));
    for i in 3..=12 {
        if cell(i, 1)? != 0.0 || cell(i, 2)? != 0.0 {
            notes.add(
                ir::Impact::Audible,
                "GainMatrix channel past the second",
                "",
            );
            break;
        }
    }
    let [ll, lr, rl, rr] = [(1, 1), (2, 1), (1, 2), (2, 2)].map(|(i, j)| cell(i, j));
    Ok(effect(
        ir::EffectKind::Matrix([[ll? as f32, lr? as f32], [rl? as f32, rr? as f32]]),
        1.0,
        0.0,
    ))
}

fn bus(name: &str) -> ir::Bus {
    ir::Bus {
        to_main: false,
        ..ir::Bus::new(name)
    }
}

fn effect(kind: ir::EffectKind, output: f32, dry: f32) -> ir::Effect {
    ir::Effect {
        kind,
        bypass: false,
        output,
        dry,
    }
}

pub(super) const PART_CONTROLLERS: ir::OutputControllers = ir::OutputControllers {
    volume: 7,
    pan: 10,
    top_db: 6.0,
    power: 1,
    expression: Some(11),
};

pub(super) const PART_BALANCE: ir::Balance = ir::Balance::Cosine;
pub(super) const PART_MONO: ir::Balance = ir::Balance::HalfSine;

/// The voices a program sounds: `Polyphony` times the most zones a keygroup makes.
pub(super) fn voices(program: Node) -> Result<u16, String> {
    let widest = f64::from(zones_per_note(program));
    Ok((num(program, "Polyphony", 64.0)? * widest).clamp(1.0, 1024.0) as u16)
}

fn zones_per_note(node: Node) -> u16 {
    let zones = |p: Node| {
        p.attribute("SamplePath")
            .map_or(1, |s| s.split('*').count().max(2) - 1)
    };
    let players = |o: Node| {
        o.children()
            .filter(Node::is_element)
            .map(zones)
            .sum::<usize>()
    };
    let widest = node
        .descendants()
        .filter(|n| n.has_tag_name("Oscillators"))
        .map(players)
        .max()
        .unwrap_or(1);
    u16::try_from(widest.clamp(1, 1024)).unwrap_or(1024)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maximizer_lifts_by_its_threshold_into_a_limiter_at_its_ceiling() {
        // Augmented Orchestra's most common setting (90 programs).
        let xml = r#"<Maximizer Threshold="-6" Attack="0" Lookahead="2" Release="10" Ceiling="-0.1" Knee="0" ReleaseBlend="0.1" SlewRate="20"/>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let e = models::load_one(doc.root_element(), &mut Notes::default()).unwrap();
        let ir::EffectKind::Limiter(l) = e.kind else {
            panic!("{e:?}")
        };
        assert_eq!((l.input_db, l.ceiling_db), (5.9, -0.1));
        // 500 dB/s: 6.02 dB in 12.04 ms.
        assert!((l.release_ms - 12.04).abs() < 0.01, "{}", l.release_ms);
        assert_eq!(
            (l.smooth_ms, l.slow, l.lookahead_ms, l.attack_ms, l.clip),
            (10.0, 0.1, 2.0, 0.0, false)
        );
        assert_eq!((e.output, e.dry), (1.0, 0.0));
    }

    #[test]
    fn three_band_shelves_are_two_half_slope_shelves_around_the_mid_gain() {
        let xml = r#"<ThreeBandShelves FreqLowMid="250" FreqMidHigh="5000" GainLow="3" GainMid="-1" GainHigh="4"/>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let e = models::load_one(doc.root_element(), &mut Notes::default()).unwrap();
        let ir::EffectKind::Eq([low, high, ..]) = e.kind else {
            panic!("{e:?}")
        };
        assert_eq!(
            (low.shape, low.hz, low.q, low.gain_db),
            (ir::Shape::LowShelf, 250.0, 0.5, 4.0)
        );
        assert_eq!(
            (high.shape, high.hz, high.gain_db),
            (ir::Shape::HighShelf, 5000.0, 5.0)
        );
        assert!((e.output - 0.891).abs() < 1e-3, "{}", e.output);
    }

    #[test]
    fn width_is_the_native_sequential_pair_mix() {
        assert_eq!(widen(0.0), [[1.0, 0.0], [0.0, 1.0]]);
        // [ref]'s loop on (L, R) = (0.3, -0.7), in its own order.
        for w in [1.0f32, 0.5, -0.4, -1.0] {
            let n = (-w).hypot(2.0 + w).recip();
            let (c, d) = (-w * n, (2.0 + w) * n);
            let l = c * -0.7 + d * 0.3;
            let r = l * c + d * -0.7;
            let [a, b] = widen(w);
            let (x, y) = (a[0] * 0.3 + a[1] * -0.7, b[0] * 0.3 + b[1] * -0.7);
            assert!(
                (x - l).abs() < 1e-6 && (y - r).abs() < 1e-6,
                "{w}: {x} {y} vs {l} {r}"
            );
        }
        // Full width: the sides lean apart, a quarter of each into the other.
        let [a, _] = widen(1.0);
        assert!((a[1] / a[0] + 1.0 / 3.0).abs() < 1e-6);
    }

    fn eval_attr(xml: &str, name: &str, value: f32) -> ir::Effect {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let node = doc.root_element();
        let (model, attrs) = models::decode_model(node, 0).unwrap();
        let idx = attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|&(_, i)| usize::from(i))
            .unwrap();
        let mut params = model.saved.to_vec();
        params[idx] = value;
        let base = effect(ir::EffectKind::Convolution { impulse: 0 }, 1.0, 0.0);
        model.build_effect(&params, &base).unwrap()
    }

    #[test]
    fn equal_power_mix_resolves_quiet_shares() {
        for xml in [r#"<SparkVerb MixMode="1"/>"#, "<DualDelay/>"] {
            let e_low = eval_attr(xml, "Mix", 0.01);
            assert!((e_low.output - 0.1).abs() < 1e-6);
            let e_high = eval_attr(xml, "Mix", 0.99);
            assert!((e_high.dry - 0.1).abs() < 1e-6);
            let e0 = eval_attr(xml, "Mix", 0.0);
            assert_eq!((e0.output, e0.dry), (0.0, 1.0));
            let e1 = eval_attr(xml, "Mix", 1.0);
            assert_eq!((e1.output, e1.dry), (1.0, 0.0));
        }
    }

    #[test]
    fn waveshaper_gain_laws_reach_the_saved_effect_at_40_db() {
        let xml = r#"<WaveShaper Mode="0" Mix="1" InputGain="40" OutputGain="40"/>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let node = doc.root_element();
        let built = models::load_one(node, &mut Notes::default()).unwrap();
        let (model, _) = models::decode_model(node, 0).unwrap();
        let from_model = model.build_effect(&model.saved, &built).unwrap();
        assert_eq!(from_model, built);
    }

    #[test]
    fn single_encoding_uvi_models_match_built_effects_and_couple_live() {
        let xml = r#"<ThreeBandShelves FreqLowMid="250" FreqMidHigh="5000" GainLow="3" GainMid="-1" GainHigh="4"/>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let node = doc.root_element();
        let loaded = models::load_one(node, &mut Notes::default()).unwrap();
        let (model, attrs) = models::decode_model(node, 0).unwrap();
        assert_eq!(model.build_effect(&model.saved, &loaded).unwrap(), loaded);
        let idx = |n: &str| usize::from(attrs.iter().find(|(k, _)| k == n).unwrap().1);
        let mut p = model.saved.to_vec();
        p[idx("GainLow")] = 6.0;
        p[idx("GainMid")] = 2.0;
        let moved = model.build_effect(&p, &loaded).unwrap();
        let ir::EffectKind::Eq([low, high, ..]) = moved.kind else {
            panic!("{moved:?}");
        };
        assert!((low.gain_db - 4.0).abs() < 1e-6);
        assert!((high.gain_db - 2.0).abs() < 1e-6);
        assert!((moved.output - kontra_law::common::DB_GAIN.eval_unclamped(2.0)).abs() < 1e-5);

        let sv_xml = r#"<SparkVerb RoomSize="20" DecayTime="2" Mix="0.5" MixMode="1" PreDelay="10" Rolloff="8000" Width="0.8"/>"#;
        let sv_doc = roxmltree::Document::parse(sv_xml).unwrap();
        let sv_built = models::load_one(sv_doc.root_element(), &mut Notes::default()).unwrap();
        let (sv_model, _) = models::decode_model(sv_doc.root_element(), 0).unwrap();
        assert_eq!(
            sv_model.build_effect(&sv_model.saved, &sv_built).unwrap(),
            sv_built
        );
        let sv_moved = eval_attr(sv_xml, "DecayTime", 3.0);
        let ir::EffectKind::Reverb(r) = sv_moved.kind else {
            panic!()
        };
        assert!((r.seconds - 6.0).abs() < 1e-5);

        let mx_xml = r#"<Maximizer Threshold="-6" Ceiling="-0.1" SlewRate="20"/>"#;
        let mx_doc = roxmltree::Document::parse(mx_xml).unwrap();
        let mx_built = models::load_one(mx_doc.root_element(), &mut Notes::default()).unwrap();
        let (mx_model, _) = models::decode_model(mx_doc.root_element(), 0).unwrap();
        assert_eq!(
            mx_model.build_effect(&mx_model.saved, &mx_built).unwrap(),
            mx_built
        );
        let mx_moved = eval_attr(mx_xml, "Threshold", -10.0);
        let ir::EffectKind::Limiter(l) = mx_moved.kind else {
            panic!()
        };
        assert!((l.input_db - 9.9).abs() < 1e-4);

        for xml in [
            r#"<XpanderFilter DistortionType="0" Algorithm="0" Mode="3" Freq="1000" Q="0.5" Drive="6"/>"#,
            r#"<DigitalEq GainScale="0.5" Enabled1="1" Type1="6" Slope1="1" Freq1="1000" Gain1="6" Bandwidth1="1"/>"#,
        ] {
            let doc = roxmltree::Document::parse(xml).unwrap();
            let node = doc.root_element();
            let (m, _) = models::decode_model(node, 0).unwrap();
            let built = m
                .build_effect(&m.saved, &effect(ir::EffectKind::Other, 1.0, 0.0))
                .unwrap();
            let expected = match node.tag_name().name() {
                "XpanderFilter" => crate::program::filters::effect(node, 0),
                "DigitalEq" => digital_eq(node, &mut Notes::default())
                    .unwrap()
                    .effects
                    .into_iter()
                    .next()
                    .unwrap(),
                other => panic!("no expected model for {other}"),
            };
            assert_eq!(built, expected, "load vs model mismatch for {xml}");
        }

        let sr_raw = eval_attr(
            r#"<SampledReverb NormalizePower="0" Wet="0.5" Dry="0.25"/>"#,
            "Wet",
            0.5,
        );
        assert!((sr_raw.output - 0.5 * RAW_WET).abs() < 1e-6);
        assert!((sr_raw.dry - 0.25).abs() < 1e-6);
        let sr_norm = eval_attr(
            r#"<SampledReverb NormalizePower="1" Wet="0.5" Dry="0.25"/>"#,
            "Wet",
            0.5,
        );
        assert!((sr_norm.output - 0.5).abs() < 1e-6);
        let conv = eval_attr(r#"<Convolver Wet="0.8" Dry="0.2"/>"#, "Wet", 0.8);
        assert!((conv.output - 0.8).abs() < 1e-6);
    }
}
