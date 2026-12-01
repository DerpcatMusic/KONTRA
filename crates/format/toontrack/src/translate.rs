//! Kit + takes → [`ir::Instrument`] (plan step 4).
//!
//! - One bus per mic channel (a stereo pair is one bus), with the preset's
//!   channel level, pan and polarity; channels routed to an SD bus (`route
//!   16 + n`) send to a bus for it.
//! - One group per (pad, mic) the pad sounds in, on that mic's bus. Its
//!   zones are the pad's velocity layers × round-robin slots; every mic group
//!   of a pad has the same zones and the same `Cycle` rule, so they step in
//!   lockstep and draw the same take (round robin is per pad, across all its
//!   notes).
//! - Bleed (a pad in another position's close mic) takes the channel's
//!   `leakvol`; a `nobleed` channel gets none. `leakvolume` sets a pad's
//!   level per mic.
//! - Chokes from the padconf's groups ([`crate::chokes`]), `maxpoly` as group
//!   polyphony, hi-hat (and other) controller distributions as
//!   `StartRule::Controller` groups on the trigger pad's notes.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::PathBuf;

use kontra_format::Notes;
use kontra_ir as ir;

use crate::bank::{Bank, Head, Take};
use crate::chokes;
use crate::config::{Channel, PadLaws, Usage};
use crate::kit::{Kit, KitPad};
use crate::laws;
use crate::stats::{StatLayer, Stats};

/// The MIDI controller a Toontrack hi-hat controller input plays on.
/// Reading: presets write `CC1` for SD's first controller input, which the
/// e-drum standard and EZdrummer put on CC 4 (hi-hat pedal).
// verify vs RE facts: controller input → MIDI CC.
pub const HAT_CC: u8 = 4;

/// Extra level span `velvol 1` gives across velocity, dB (velocity also picks
/// the layer, so this only smooths within and between layers).
// verify vs RE facts: velvol depth.
pub const VELVOL_DB: f32 = 10.0;

/// Voices the instrument may sound at once.
pub const VOICES: u16 = 512;

/// The library's takes: its `soundstats` and its banks' indexes.
#[derive(Clone, Debug, Default)]
pub struct Sound {
    pub stats: Stats,
    pub banks: Vec<(PathBuf, Bank)>,
}

/// A hit's takes on one bank mic.
struct MicTakes<'a> {
    bank: usize,
    mic: &'a str,
    takes: &'a [Take],
}

impl Sound {
    /// A hit's takes per mic. A mic a later bank repeats is skipped: in
    /// SL-Avatar all 79 repeated takes are byte-identical to the first.
    fn takes_of(&self, hit: &str) -> Vec<MicTakes<'_>> {
        let mut out: Vec<MicTakes<'_>> = Vec::new();
        for (b, (_, bank)) in self.banks.iter().enumerate() {
            for h in bank.hits.iter().filter(|h| h.name == hit) {
                for m in &h.mics {
                    if let Some(mic) = bank.mics.get(usize::from(m.mic))
                        && !out.iter().any(|o| o.mic == mic)
                    {
                        out.push(MicTakes {
                            bank: b,
                            mic,
                            takes: &m.takes,
                        });
                    }
                }
            }
        }
        out
    }
}

/// Reads a take's head: (bank index, take).
pub type HeadReader<'h> = dyn FnMut(usize, &Take) -> io::Result<Head> + 'h;

struct Builder<'a, 'h> {
    kit: &'a Kit,
    sound: &'a Sound,
    head: &'h mut HeadReader<'h>,
    notes: &'h mut Notes,
    inst: ir::Instrument,
    mics: Vec<String>,
    samples: BTreeMap<(usize, u64), usize>,
    bus_of: BTreeMap<String, usize>,
    muted: BTreeSet<String>,
    chokes: chokes::Chokes,
    next_zone: u32,
}

/// Translates `kit`, its takes in `sound`.
pub fn translate<'h>(
    kit: &Kit,
    sound: &Sound,
    head: &'h mut HeadReader<'h>,
    notes: &'h mut Notes,
) -> ir::Instrument {
    let pads: BTreeSet<String> = kit.pads.iter().map(|p| p.name.clone()).collect();
    let mut b = Builder {
        kit,
        sound,
        head,
        notes,
        inst: ir::Instrument {
            voices: VOICES,
            ..ir::Instrument::DEFAULT
        },
        mics: Vec::new(),
        samples: BTreeMap::new(),
        bus_of: BTreeMap::new(),
        muted: BTreeSet::new(),
        chokes: chokes::build(&kit.groups, &pads),
        next_zone: 0,
    };
    b.report_kit();
    b.mics = b.mic_names();
    b.buses();
    b.inst.voice_groups.clone_from(&b.chokes.voice_groups);
    for pad in &kit.pads {
        if pad.hit.is_some() && !pad.laws.nosound {
            b.pad(pad, pad, &pad.notes, None);
        }
    }
    b.distributions();
    if let Some(v) = kit.mastervol {
        b.inst.output.volume_db = laws::db(v);
    }
    b.inst
}

impl<'a> Builder<'a, '_> {
    fn report_kit(&mut self) {
        for m in &self.kit.missing {
            self.notes.add(
                ir::Impact::Broken,
                "kit entry names nothing in the library",
                m,
            );
        }
        for (context, key, line) in &self.kit.unknown.0 {
            self.notes.add(
                ir::Impact::Latent,
                "unknown config key",
                format!("{context}: {key} (line {line})"),
            );
        }
        if self.chokes.extra_pairs > 0 {
            self.notes.add(
                ir::Impact::Audible,
                "choke graph approximated",
                format!(
                    "{} pad pairs choke that the library leaves ringing",
                    self.chokes.extra_pairs
                ),
            );
        }
    }

    /// The bank mics in stats order (a stereo pair once, by its left name).
    fn mic_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        for (_, bank) in &self.sound.banks {
            for m in &bank.mics {
                if !names.contains(m) {
                    names.push(m.clone());
                }
            }
        }
        let order = |n: &String| self.sound.stats.mics.iter().position(|m| m == n);
        names.sort_by_key(|n| order(n).unwrap_or(usize::MAX));
        names
    }

    /// The preset's channel for mic `name` (or the library's `micconf`).
    fn channel(&self, name: &str) -> Option<Channel> {
        if let Some(ch) = self.kit.mixer.channels.iter().find(|c| c.name == name) {
            return Some(ch.clone());
        }
        let mic = self.kit.mics.iter().find(|m| m.name == name)?;
        Some(Channel {
            name: name.to_owned(),
            pan: mic.pan,
            volume: mic.volume,
            phasereverse: false,
            mute: false,
            solo: false,
            nobleed: mic.nobleed,
            leakvol: 1.0,
            route: None,
            effects: Vec::new(),
            other: Vec::new(),
        })
    }

    fn buses(&mut self) {
        let solo = self.kit.mixer.channels.iter().any(|c| c.solo);
        let mut routes: Vec<(usize, i32)> = Vec::new();
        for name in self.mics.clone() {
            let left = self.channel(&name);
            let right = self.channel(&format!("{name}R"));
            let mut bus = ir::Bus::new(name.clone());
            if let Some(l) = &left {
                let (volume, pan) = match &right {
                    // A stereo pair: the mean level, and the balance its pans leave.
                    Some(r) => ((l.volume + r.volume) / 2.0, (l.pan + r.pan) - 1.0),
                    None => (l.volume, l.pan * 2.0 - 1.0),
                };
                bus.volume_db = laws::db(volume);
                bus.pan = pan.clamp(-1.0, 1.0) as f32;
                if l.phasereverse {
                    bus.inserts.push(Some(ir::Effect {
                        kind: ir::EffectKind::Invert {
                            phase: true,
                            swap: false,
                        },
                        bypass: false,
                        output: 1.0,
                        dry: 0.0,
                    }));
                }
                if l.mute || (solo && !l.solo) {
                    self.muted.insert(name.clone());
                }
                if let Some(r) = l.route {
                    routes.push((self.inst.buses.len(), r));
                }
                self.report_channel(l);
            }
            self.bus_of.insert(name, self.inst.buses.len());
            self.inst.buses.push(bus);
        }
        self.sd_busses(&routes);
    }

    /// Channels routed to SD busses (`route 16 + n`) feed a bus for each.
    fn sd_busses(&mut self, routes: &[(usize, i32)]) {
        let mut made: BTreeMap<u32, usize> = BTreeMap::new();
        for &(from, route) in routes {
            let Some(n) = route.checked_sub(16).and_then(|n| u32::try_from(n).ok()) else {
                if route > 0 {
                    self.notes.add(
                        ir::Impact::Latent,
                        "mic channel to a separate output",
                        format!("output {route} plays on the main output (G3)"),
                    );
                }
                continue;
            };
            let to = match made.get(&n) {
                Some(&to) => to,
                None => {
                    let ch = self
                        .kit
                        .mixer
                        .busses
                        .iter()
                        .find(|(i, _)| *i == n)
                        .map(|(_, c)| c.clone());
                    let mut bus = ir::Bus::new(format!("Bus {}", n + 1));
                    if let Some(c) = &ch {
                        bus.volume_db = laws::db(c.volume);
                        bus.pan = laws::pan(c.pan);
                        bus.to_main = c.route.is_none_or(|r| r >= 0);
                        if c.mute {
                            bus.volume_db = -144.0;
                        }
                        self.report_channel(c);
                    }
                    let to = self.inst.buses.len();
                    self.inst.buses.push(bus);
                    made.insert(n, to);
                    to
                }
            };
            if let Some(src) = self.inst.buses.get_mut(from) {
                src.to_main = false;
                src.sends.push(ir::BusSend {
                    bus: to,
                    level: 1.0,
                    post_fader: true,
                });
            }
        }
    }

    fn report_channel(&mut self, ch: &Channel) {
        for e in &ch.effects {
            self.notes.add(
                ir::Impact::Audible,
                "mixer effect not carried",
                format!("{}: effect {}", ch.name, e.id),
            );
        }
        for o in &ch.other {
            if o.key() != "xtrafade" {
                self.notes.add(
                    ir::Impact::Audible,
                    &format!("mixer {} not carried", o.key()),
                    &ch.name,
                );
            }
        }
    }

    /// The groups of `pad` on `keys`, sounding `sound`'s takes; `extra` is a
    /// further start rule (a controller range).
    fn pad(&mut self, pad: &KitPad, sound: &KitPad, keys: &[u8], extra: Option<ir::StartRule>) {
        if keys.is_empty() {
            self.notes
                .add(ir::Impact::Latent, "pad no note reaches", &pad.name);
            return;
        }
        let (kit, src) = (self.kit, self.sound);
        let Some((hit, layers)) = layers_of(src, kit, self.notes, sound) else {
            self.notes.add(
                ir::Impact::Broken,
                "pad without takes",
                format!("{} ({})", sound.name, sound.hit.as_deref().unwrap_or("")),
            );
            return;
        };
        let laws = &sound.laws;
        let position = kit.positions.get(sound.position);
        // Layers softest first; a layer's loudness is its takes' mean intensity.
        let mut ordered: Vec<(f32, &StatLayer)> = layers
            .iter()
            .map(|l| {
                let sum: f32 = l.takes.iter().map(|t| t.intensity).sum();
                (sum / l.takes.len() as f32, *l)
            })
            .collect();
        ordered.sort_by(|a, b| a.0.total_cmp(&b.0));
        let limit = position
            .and_then(|p| p.laylim)
            .or_else(|| laws.laylim.as_ref().and_then(|l| l.first().copied()));
        let kept: Vec<(f32, &StatLayer)> = laws::pick_layers(ordered.len(), limit)
            .into_iter()
            .filter_map(|i| ordered.get(i).copied())
            .collect();
        let knee = laws.velocityknee.unwrap_or_default();
        let knee = laws::knee(knee.low, knee.high, laws.softlev);
        let ranges = laws::velocity_ranges(kept.len(), knee, laws.curve.as_deref());
        let slots = kept
            .iter()
            .map(|k| k.1.takes.len())
            .max()
            .unwrap_or(1)
            .min(255);
        let mics = src.takes_of(&hit);
        let name = if pad.name == sound.name {
            pad.name.clone()
        } else {
            format!("{}→{}", pad.name, sound.name)
        };
        let usage = self.usage(pad, sound);
        let voice_group = self.chokes.of_pad.get(&sound.name).copied();
        self.report_laws(sound);
        for mt in &mics {
            let Some(&bus) = self.bus_of.get(mt.mic) else {
                continue;
            };
            if !usage.contains(mt.mic) {
                continue;
            }
            let Some(level) = self.mic_level(sound, mt.mic) else {
                continue;
            };
            let mut group = self.group(&name, mt.mic, laws, bus, level, voice_group, extra.clone());
            for ((_, layer), velocities) in kept.iter().zip(&ranges) {
                let Some(velocities) = velocities else {
                    continue;
                };
                for slot in 0..slots {
                    let Some(stat) = layer.takes.get(slot % layer.takes.len()) else {
                        continue;
                    };
                    let Some(take) = mt
                        .takes
                        .iter()
                        .find(|t| t.layer == layer.layer && t.rr == stat.rr)
                    else {
                        continue;
                    };
                    let Some(sample) = self.sample(mt, take, &hit) else {
                        continue;
                    };
                    let frames = self.inst.samples.get(sample).map_or(0, |s| s.frames);
                    for run in laws::key_runs(keys) {
                        group.zones.push(ir::Zone {
                            id: self.next_zone,
                            sample,
                            keys: run.clone(),
                            velocities: velocities.clone(),
                            velocity_fade: (0, 0),
                            key_fade: (0, 0),
                            crossfades: Vec::new(),
                            root: *run.start(),
                            tune: 0.0,
                            volume_db: 0.0,
                            pan: 0.0,
                            start: 0,
                            end: frames,
                            start_mod: 0,
                            loops: Vec::new(),
                            reverse: false,
                            mix: Vec::new(),
                            slot: u16::try_from(slot).unwrap_or(u16::MAX),
                            envelopes: Vec::new(),
                        });
                        self.next_zone += 1;
                    }
                }
            }
            if !group.zones.is_empty() {
                self.inst.groups.push(group);
            }
        }
    }

    /// The bank mics `pad` sounds in: the preset's usage for its position,
    /// else its `usemic` and its position's close mics. A stereo pair counts
    /// when either side is named.
    fn usage(&self, pad: &KitPad, sound: &KitPad) -> BTreeSet<String> {
        let position = self.kit.positions.get(sound.position);
        let usage = position.and_then(|p| p.usage.clone()).unwrap_or_else(|| {
            let mut mics: Vec<String> = sound.laws.usemic.clone().unwrap_or_default();
            mics.extend(position.map(|p| p.close.clone()).unwrap_or_default());
            mics.extend(pad.laws.usemic.clone().unwrap_or_default());
            Usage {
                all_but: false,
                mics,
            }
        });
        self.mics
            .iter()
            .filter(|m| usage.uses_any(&[m.as_str(), &format!("{m}R")]))
            .cloned()
            .collect()
    }

    /// The pad's level in `mic`, linear; `None` when it does not sound there.
    fn mic_level(&self, pad: &KitPad, mic: &str) -> Option<f64> {
        let position = self.kit.positions.get(pad.position)?;
        let own = position.close.iter().any(|c| c == mic);
        let bleed = !own && self.kit.close_mics.iter().any(|c| c == mic);
        let mut level = pad.laws.pvolume.unwrap_or(1.0);
        if let Some((_, l)) = pad.laws.leakvolume.iter().find(|(m, _)| m == mic) {
            level *= l;
        }
        if bleed {
            // verify vs RE facts: bleed definition and leakvol scale.
            let ch = self.channel(mic)?;
            if ch.nobleed {
                return None;
            }
            level *= ch.leakvol;
        }
        Some(level)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one call site, all per-group inputs"
    )]
    fn group(
        &self,
        pad: &str,
        mic: &str,
        laws: &PadLaws,
        bus: usize,
        level: f64,
        voice_group: Option<usize>,
        extra: Option<ir::StartRule>,
    ) -> ir::Group {
        // verify vs RE facts: note-off fade (fadestart) and steal fade.
        let fades_at_off = laws.fadestart.is_some() && !laws.blocknoteoff;
        let mut envelope = ir::Envelope::GATE;
        if fades_at_off {
            envelope.release = laws.fadetime.unwrap_or(0.1) as f32;
        }
        let mut start = Vec::new();
        if let Some(rule) = extra {
            start.push((ir::Join::And, rule));
        }
        start.push((
            ir::Join::And,
            ir::StartRule::Cycle {
                random: laws.alternate != Some(true),
            },
        ));
        let mut mods = Vec::new();
        if let Some(v) = laws.velvol.filter(|v| *v > 0.0) {
            mods.push(ir::Mod {
                name: "velvol".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, v as f32)
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(VELVOL_DB))),
            });
        }
        ir::Group {
            name: format!("{pad} {mic}"),
            volume_db: laws::db(level),
            tune: laws
                .pitch
                .filter(|p| *p > 0.0)
                .map_or(0.0, |p| 12.0 * p.log2()),
            keytrack: 0.0,
            envelope,
            mods,
            one_shot: !fades_at_off,
            start,
            polyphony: laws.maxpoly.filter(|p| *p > 0),
            bus,
            muted: self.muted.contains(mic),
            voice_group,
            ..ir::Group::DEFAULT
        }
    }

    fn sample(&mut self, mt: &MicTakes<'_>, take: &Take, hit: &str) -> Option<usize> {
        if let Some(&i) = self.samples.get(&(mt.bank, take.offset)) {
            return Some(i);
        }
        let (path, _) = self.sound.banks.get(mt.bank)?;
        let head = match (self.head)(mt.bank, take) {
            Ok(h) => h,
            Err(e) => {
                self.notes.add(
                    ir::Impact::Broken,
                    "take unreadable",
                    format!("{} @{}: {e}", path.display(), take.offset),
                );
                return None;
            }
        };
        let i = self.inst.samples.len();
        self.inst.samples.push(ir::Sample {
            name: format!("{hit}_{}{} {}", char::from(take.layer), take.rr, mt.mic),
            file: path.clone(),
            offset: take.offset,
            len: Some(head.riff),
            channels: head.channels,
            frames: head.frames,
            rate: head.rate,
            keystream: None,
            raw: None,
        });
        self.samples.insert((mt.bank, take.offset), i);
        Some(i)
    }

    fn report_laws(&mut self, pad: &KitPad) {
        for n in &pad.laws.uncarried {
            self.notes.ignored(&format!("pad.{}", n.key()), &pad.name);
        }
        if pad.laws.semimax.is_some() {
            self.notes.ignored("pad.semimax", &pad.name);
        }
    }

    /// Controller distributions: `group DISTRIBUTION <d>` with `<d>Trig`
    /// (the pads that trigger it) and `<d>Ctrl` (a `MAP` of thresholds on a
    /// controller pad). Member `i` plays while the controller is in
    /// `[map_i, map_{i-1})` (`map_{-1}` = 128, the last member down to 0).
    // verify vs RE facts: distribution naming and threshold edges.
    fn distributions(&mut self) {
        let kit = self.kit;
        let groups = &kit.groups;
        let pads: BTreeSet<String> = kit.pads.iter().map(|p| p.name.clone()).collect();
        for d in groups
            .iter()
            .filter(|g| g.kind.as_deref() == Some("DISTRIBUTION"))
        {
            let trig = groups.iter().find(|g| g.name == format!("{}Trig", d.name));
            let ctrl = groups.iter().find(|g| g.name == format!("{}Ctrl", d.name));
            let (Some(trig), Some(ctrl)) = (trig, ctrl) else {
                continue;
            };
            let map = ctrl.members.iter().find_map(|m| {
                groups
                    .iter()
                    .find(|g| g.name == *m && g.kind.as_deref() == Some("MAP"))
            });
            let Some(map) = map else {
                continue;
            };
            let ctrl_pads: Vec<String> = map
                .members
                .iter()
                .flat_map(|m| chokes::resolve(m, groups, &pads))
                .collect();
            let driven = kit
                .pads
                .iter()
                .filter(|p| ctrl_pads.contains(&p.name))
                .any(|p| {
                    p.internal
                        .iter()
                        .any(|n| kit.controlled.iter().any(|(k, _)| k == n))
                });
            if !driven {
                self.notes.add(
                    ir::Impact::Latent,
                    "controller distribution without a controller",
                    &d.name,
                );
                continue;
            }
            if d.members.len() != map.maps.len() + 1 {
                self.notes.add(
                    ir::Impact::Audible,
                    "controller distribution shape",
                    format!(
                        "{}: {} members, {} thresholds",
                        d.name,
                        d.members.len(),
                        map.maps.len()
                    ),
                );
                continue;
            }
            let trig_pads: Vec<&KitPad> = trig
                .members
                .iter()
                .flat_map(|m| chokes::resolve(m, groups, &pads))
                .filter_map(|n| kit.pads.iter().find(|p| p.name == n))
                .collect();
            for (i, member) in d.members.iter().enumerate() {
                let hi = match i.checked_sub(1).and_then(|j| map.maps.get(j)) {
                    Some(t) => (*t as i32 - 1).clamp(0, 127),
                    None => 127,
                };
                let lo = map.maps.get(i).map_or(0, |t| (*t as i32).clamp(0, 127));
                if lo > hi {
                    continue;
                }
                let Some(target) = chokes::resolve(member, groups, &pads)
                    .first()
                    .and_then(|n| kit.pads.iter().find(|p| p.name == *n))
                else {
                    continue;
                };
                let range = u8::try_from(lo).unwrap_or(0)..=u8::try_from(hi).unwrap_or(127);
                for t in &trig_pads {
                    self.pad(
                        t,
                        target,
                        &t.notes,
                        Some(ir::StartRule::Controller {
                            cc: HAT_CC,
                            range: range.clone(),
                        }),
                    );
                }
            }
        }
    }
}

/// The stats layers of `pad`'s hit, following `substitute` when its
/// drum has none.
fn layers_of<'s>(
    sound: &'s Sound,
    kit: &'s Kit,
    notes: &mut Notes,
    pad: &'s KitPad,
) -> Option<(String, Vec<&'s StatLayer>)> {
    let mut seen = vec![pad.name.clone()];
    let mut at = pad;
    for _ in 0..8 {
        if let Some(hit) = &at.hit {
            let layers: Vec<&StatLayer> = sound
                .stats
                .layers_of(hit)
                .filter(|l| !l.takes.is_empty())
                .collect();
            if !layers.is_empty() {
                if at.name != pad.name {
                    notes.add(
                        ir::Impact::Audible,
                        "pad played by its substitute",
                        format!("{} → {}", pad.name, at.name),
                    );
                }
                return Some((hit.clone(), layers));
            }
        }
        let next = at.laws.substitute.as_ref().and_then(|s| {
            kit.pads
                .iter()
                .find(|p| p.name == *s && p.position == pad.position && !seen.contains(s))
        })?;
        seen.push(next.name.clone());
        at = next;
    }
    None
}
