//! Format-neutral [`MixerModel`] derivation from a loaded [`Plan`].
//!
//! Never inspects or branches on a source format: strips, kinds (`Main`, `Bus`,
//! `Aux`, `Rack`), inserts, sends, and meter bindings come solely from the
//! loaded IR buses and instrument racks. Buses past [`kontra_protocol::BUSES`]
//! are reported read-only with the reason rather than hidden silently.

use std::collections::HashSet;

use kontra_engine::{Plan, ir};
use kontra_protocol::BUSES;
use kontra_protocol::mixer::{
    InsertSlot, MixerModel, MixerRack, MixerSend, MixerStrip, SendTarget, SlotChoice, SlotEdit,
    StripKind,
};

const FLOOR_DB: f32 = -60.0;
const CEIL_DB: f32 = 12.0;

/// Control-side mixer state for one rack part, versioned so idle editor ticks
/// do not clone the model.
#[derive(Clone, Debug, Default)]
pub struct Mixer {
    model: MixerModel,
    /// Bumps whenever the model is rebuilt or edited.
    pub revision: u64,
    /// The user's slot edits since load, laid again over a re-derived model
    /// (the plan keeps the instrument's own slots).
    slot_edits: Vec<(MixerRack, u8, SlotNote)>,
}

/// One user edit of an insert slot as the model shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum SlotNote {
    Edit(SlotEdit),
    /// Replaced by the named effect type, or emptied (`None`).
    Kind(Option<String>),
}

impl SlotNote {
    /// Whether `other` overwrites this edit (same kind of change).
    fn same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Edit(SlotEdit::Send { send: a, .. }),
                Self::Edit(SlotEdit::Send { send: b, .. }),
            ) => a == b,
            (Self::Edit(SlotEdit::Bypass(_)), Self::Edit(SlotEdit::Bypass(_)))
            | (Self::Kind(_), Self::Kind(_)) => true,
            _ => false,
        }
    }
}

/// The engine rack a mixer rack edits. IR bus `b` is `RackAt::Bus(b - 1)`;
/// IR bus 0 (Main) has no rack address.
#[must_use]
pub fn rack_at(rack: MixerRack) -> Option<ir::RackAt> {
    match rack {
        MixerRack::Inserts => Some(ir::RackAt::Inserts),
        MixerRack::Sends => Some(ir::RackAt::Sends),
        MixerRack::Main => Some(ir::RackAt::Main),
        MixerRack::Bus(b) => b
            .checked_sub(1)
            .and_then(|b| u8::try_from(b).ok())
            .map(ir::RackAt::Bus),
    }
}

impl Mixer {
    /// Derives a fresh mixer model from `plan`.
    #[must_use]
    pub fn from_plan(plan: &Plan) -> Self {
        Self {
            model: derive(plan),
            revision: 1,
            slot_edits: Vec::new(),
        }
    }

    /// Re-derives the mixer model after a plan swap (e.g. live rack rebuild),
    /// preserving per-bus user mute/solo flags where the bus index still exists.
    pub fn refresh(&mut self, plan: &Plan) {
        let prev = &self.model.strips;
        let mut next = derive(plan);
        for (rack, slot, note) in &self.slot_edits {
            apply_slot(&mut next, *rack, *slot, note);
        }
        for strip in &mut next.strips {
            if let Some(bus) = strip.bus
                && let Some(old) = prev.iter().find(|s| s.bus == Some(bus))
            {
                strip.mute = old.mute;
                strip.solo = old.solo;
            }
        }
        if next != self.model {
            self.model = next;
            self.revision = self.revision.saturating_add(1);
        }
    }

    #[must_use]
    pub fn model(&self) -> &MixerModel {
        &self.model
    }

    /// Updates a bus strip's user mute flag and returns `(bus, effective_mute)`
    /// updates to forward to the audio thread. Solo is resolved here on the
    /// host: `effective_mute = muted || (any_solo && !solo)`.
    pub fn set_mute(&mut self, bus: u16, muted: bool) -> Vec<(usize, bool)> {
        self.update_mute_solo(bus, |s| {
            let changed = s.mute != muted;
            s.mute = muted;
            changed
        })
    }

    /// Updates a bus strip's user solo flag and returns `(bus, effective_mute)`
    /// updates for every bus whose resolved mute state changed.
    pub fn set_solo(&mut self, bus: u16, solo: bool) -> Vec<(usize, bool)> {
        self.update_mute_solo(bus, |s| {
            let changed = s.solo != solo;
            s.solo = solo;
            changed
        })
    }

    fn update_mute_solo(
        &mut self,
        bus: u16,
        edit: impl FnOnce(&mut MixerStrip) -> bool,
    ) -> Vec<(usize, bool)> {
        let before = self.resolved_mutes();
        let Some(strip) = self
            .model
            .strips
            .iter_mut()
            .find(|s| s.bus == Some(bus) && s.read_only_reason.is_none())
        else {
            return Vec::new();
        };
        if !edit(strip) {
            return Vec::new();
        }
        self.revision = self.revision.saturating_add(1);
        let after = self.resolved_mutes();
        before
            .into_iter()
            .zip(after)
            .filter_map(|((_, prev), (idx, next))| (prev != next).then_some((idx, next)))
            .collect()
    }

    /// `(bus, effective_mute)` for every bus strip. Under solo, a bus stays
    /// open when it is soloed or when a soloed bus reaches it through sends
    /// (its aux return): soloing a dry bus keeps its reverb.
    fn resolved_mutes(&self) -> Vec<(usize, bool)> {
        let strips = &self.model.strips;
        let any_solo = strips.iter().any(|s| s.bus.is_some() && s.solo);
        let mut heard: HashSet<u16> = HashSet::new();
        // Sends reach only later buses and strips are in bus order, so one
        // pass carries "heard" down every send chain.
        for s in strips {
            let Some(b) = s.bus else { continue };
            if s.solo || heard.contains(&b) {
                heard.extend(s.sends.iter().filter_map(|send| match send.target {
                    SendTarget::BusSend { dest_bus, .. } => Some(dest_bus),
                    SendTarget::InstrumentSend { .. } => None,
                }));
                heard.insert(b);
            }
        }
        strips
            .iter()
            .filter_map(|s| {
                let b = s.bus?;
                Some((usize::from(b), s.mute || (any_solo && !heard.contains(&b))))
            })
            .collect()
    }

    /// Records a user edit of slot `slot` of `rack` and shows it.
    pub fn note_slot(&mut self, rack: MixerRack, slot: u8, note: SlotNote) {
        self.slot_edits
            .retain(|(r, s, n)| !(*r == rack && *s == slot && n.same_place(&note)));
        apply_slot(&mut self.model, rack, slot, &note);
        self.slot_edits.push((rack, slot, note));
        self.revision = self.revision.saturating_add(1);
    }

    /// Mirrors a live `Scope::Bus(b)` parameter write into the published model
    /// so the UI reflects edits without waiting for a plan rebuild.
    pub fn note_param(&mut self, scope: ir::Scope, addr: ir::ParamAddr, value: f32) {
        let ir::Scope::Bus(bus) = scope else {
            return;
        };
        let Some(strip) = self.model.strips.iter_mut().find(|s| s.bus == Some(bus)) else {
            return;
        };
        let mut changed = false;
        match addr {
            ir::ParamAddr::Volume => {
                let db = linear_to_db(value.max(0.0));
                if (strip.volume_db - db).abs() > 1e-4 {
                    strip.volume_db = db;
                    changed = true;
                }
            }
            ir::ParamAddr::Pan => {
                let pan = value.clamp(-1.0, 1.0);
                if (strip.pan - pan).abs() > 1e-4 {
                    strip.pan = pan;
                    changed = true;
                }
            }
            ir::ParamAddr::BusSend { send } => {
                if let Some(s) = strip.sends.iter_mut().find(
                    |s| matches!(s.target, SendTarget::BusSend { send: idx, .. } if idx == send),
                ) {
                    let db = linear_to_db(value.max(0.0));
                    if (s.level_db - db).abs() > 1e-4 {
                        s.level_db = db;
                        changed = true;
                    }
                }
            }
            _ => {}
        }
        if changed {
            self.revision = self.revision.saturating_add(1);
        }
    }
}

/// Shows one user slot edit in `model`.
fn apply_slot(model: &mut MixerModel, rack: MixerRack, slot: u8, note: &SlotNote) {
    for strip in model.strips.iter_mut().filter(|s| s.rack == Some(rack)) {
        if let SlotNote::Edit(SlotEdit::Send { send, level }) = *note {
            let tap = SendTarget::InstrumentSend {
                insert_slot: slot,
                send_slot: send,
            };
            for s in strip.sends.iter_mut().filter(|s| s.target == tap) {
                s.level_db = linear_to_db(level);
            }
            continue;
        }
        let Some(insert) = strip.inserts.iter_mut().find(|i| i.slot == slot) else {
            continue;
        };
        match note {
            SlotNote::Edit(SlotEdit::Bypass(on)) => insert.bypassed = *on,
            SlotNote::Kind(kind) => {
                *insert = InsertSlot {
                    slot,
                    name: kind.clone().unwrap_or_default(),
                    empty: kind.is_none(),
                    bypassed: false,
                };
                // A tap names a send effect and the slot that feeds it.
                strip.sends.retain(|s| {
                    !matches!(s.target, SendTarget::InstrumentSend { insert_slot, .. } if insert_slot == slot)
                });
            }
            SlotNote::Edit(SlotEdit::Send { .. }) => {}
        }
    }
    if let (MixerRack::Sends, SlotNote::Kind(None)) = (rack, note) {
        for strip in &mut model.strips {
            strip.sends.retain(|s| {
                !matches!(s.target, SendTarget::InstrumentSend { send_slot, .. } if send_slot == slot)
            });
        }
    }
}

/// What an insert slot can become: the plan's effect types, one per name.
fn kinds(plan: &Plan) -> Vec<SlotChoice> {
    let mut out: Vec<SlotChoice> = Vec::new();
    for (i, t) in plan.slot_shapes.types.iter().enumerate() {
        let Ok(ty) = u16::try_from(i) else { break };
        let (name, empty) = t
            .effect
            .as_ref()
            .map_or(("Empty", true), |e| (effect_name(&e.kind), false));
        if t.subtype || out.iter().any(|c| c.name == name) {
            continue;
        }
        out.push(SlotChoice {
            ty,
            name: name.to_owned(),
            empty,
        });
    }
    out
}

/// Derives a format-neutral [`MixerModel`] from `plan`'s IR buses and racks.
#[must_use]
pub fn derive(plan: &Plan) -> MixerModel {
    let group_routed: HashSet<usize> = plan.groups.iter().map(|g| g.bus).collect();
    let mut send_targets: HashSet<usize> = HashSet::new();
    for (b, bus) in plan.buses.iter().enumerate() {
        for send in &bus.sends {
            if send.bus > b && send.bus < plan.buses.len() {
                send_targets.insert(send.bus);
            }
        }
    }

    let has_inserts = has_any(&plan.inserts);
    let has_sends = has_any(&plan.sends);
    let has_main = has_any(&plan.main);
    let mut main_took_inserts = false;
    let mut main_took_main = false;

    let mut strips = Vec::with_capacity(plan.buses.len() + 2);
    for (b, bus) in plan.buses.iter().enumerate() {
        let kind = if b == 0 {
            StripKind::Main
        } else if send_targets.contains(&b) && !group_routed.contains(&b) {
            StripKind::Aux
        } else {
            StripKind::Bus
        };
        let name = bus_name(b, &bus.name);
        let bus_u16 = u16::try_from(b).ok();
        let (meter_bus, read_only_reason) = if b < BUSES {
            (u8::try_from(b).ok(), None)
        } else {
            (
                None,
                Some(format!("bus {} exceeds the {BUSES}-bus live cap", b + 1)),
            )
        };

        let (rack, rack_slots): (Option<MixerRack>, &[Option<ir::Effect>]) = if b == 0 {
            if !bus.inserts.is_empty() {
                (bus_u16.map(MixerRack::Bus), &bus.inserts)
            } else if has_inserts {
                main_took_inserts = true;
                (Some(MixerRack::Inserts), &plan.inserts)
            } else if has_main {
                main_took_main = true;
                (Some(MixerRack::Main), &plan.main)
            } else {
                (bus_u16.map(MixerRack::Bus), &bus.inserts)
            }
        } else {
            (bus_u16.map(MixerRack::Bus), &bus.inserts)
        };

        let inserts = slots(rack_slots);
        let inserts_locked = (!inserts.is_empty() && rack.and_then(rack_at).is_none())
            .then(|| "the main bus's own rack has no live address".to_owned());
        let mut sends = Vec::new();
        for (idx, send) in bus.sends.iter().enumerate() {
            if send.bus <= b || send.bus >= plan.buses.len() {
                continue;
            }
            let (Some(send_u8), Some(dest_u16)) =
                (u8::try_from(idx).ok(), u16::try_from(send.bus).ok())
            else {
                continue;
            };
            let dest_name = plan.buses.get(send.bus).map_or_else(
                || format!("Bus {}", send.bus),
                |d| bus_name(send.bus, &d.name),
            );
            sends.push(MixerSend {
                target: SendTarget::BusSend {
                    send: send_u8,
                    dest_bus: dest_u16,
                },
                name: dest_name,
                level_db: linear_to_db(send.level),
                post_fader: send.post_fader,
            });
        }
        collect_send_taps(rack_slots, &plan.sends, &mut sends);

        strips.push(MixerStrip {
            name,
            kind,
            bus: bus_u16,
            rack,
            meter_bus,
            volume_db: linear_to_db(bus.gain),
            pan: bus.pan.clamp(-1.0, 1.0),
            mute: false,
            solo: false,
            output: bus.output,
            inserts,
            sends,
            inserts_locked,
            read_only_reason,
        });
    }

    if has_inserts && !main_took_inserts {
        strips.push(rack_strip(
            "Insert FX",
            MixerRack::Inserts,
            &plan.inserts,
            &plan.sends,
        ));
    }
    if has_sends {
        strips.push(rack_strip("Send FX", MixerRack::Sends, &plan.sends, &[]));
    }
    if has_main && !main_took_main {
        strips.push(rack_strip("Main FX", MixerRack::Main, &plan.main, &[]));
    }

    MixerModel {
        strips,
        kinds: kinds(plan),
    }
}

fn rack_strip(
    name: &str,
    rack: MixerRack,
    effects: &[Option<ir::Effect>],
    send_rack: &[Option<ir::Effect>],
) -> MixerStrip {
    let mut sends = Vec::new();
    if !send_rack.is_empty() {
        collect_send_taps(effects, send_rack, &mut sends);
    }
    MixerStrip {
        name: name.to_owned(),
        kind: StripKind::Rack,
        bus: None,
        rack: Some(rack),
        meter_bus: None,
        volume_db: 0.0,
        pan: 0.0,
        mute: false,
        solo: false,
        output: 0,
        inserts: slots(effects),
        sends,
        inserts_locked: None,
        read_only_reason: Some("instrument effect rack (no bus fader)".to_owned()),
    }
}

fn collect_send_taps(
    rack_slots: &[Option<ir::Effect>],
    send_rack: &[Option<ir::Effect>],
    out: &mut Vec<MixerSend>,
) {
    for (slot_idx, slot) in rack_slots.iter().enumerate() {
        let Some(fx) = slot.as_ref() else {
            continue;
        };
        let ir::EffectKind::Sends(levels) = fx.kind else {
            continue;
        };
        let Ok(insert_slot) = u8::try_from(slot_idx) else {
            continue;
        };
        for (send_idx, &level) in levels.iter().enumerate() {
            let Some(Some(dest_fx)) = send_rack.get(send_idx) else {
                continue;
            };
            let Ok(send_slot) = u8::try_from(send_idx) else {
                continue;
            };
            out.push(MixerSend {
                target: SendTarget::InstrumentSend {
                    insert_slot,
                    send_slot,
                },
                name: effect_name(&dest_fx.kind).to_owned(),
                level_db: linear_to_db(level),
                post_fader: true,
            });
        }
    }
}

fn has_any(effects: &[Option<ir::Effect>]) -> bool {
    effects.iter().any(Option::is_some)
}

fn slots(effects: &[Option<ir::Effect>]) -> Vec<InsertSlot> {
    effects
        .iter()
        .enumerate()
        .filter_map(|(i, fx)| {
            let slot = u8::try_from(i).ok()?;
            Some(match fx {
                Some(e) => InsertSlot {
                    slot,
                    name: effect_name(&e.kind).to_owned(),
                    empty: false,
                    bypassed: e.bypass,
                },
                None => InsertSlot {
                    slot,
                    name: String::new(),
                    empty: true,
                    bypassed: false,
                },
            })
        })
        .collect()
}

fn bus_name(index: usize, raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty() {
        trimmed.to_owned()
    } else if index == 0 {
        "Main".to_owned()
    } else {
        format!("Bus {index}")
    }
}

fn linear_to_db(gain: f32) -> f32 {
    if gain <= 1e-4 {
        FLOOR_DB
    } else {
        (20.0 * gain.log10()).clamp(FLOOR_DB, CEIL_DB)
    }
}

/// Human-readable neutral name for an IR effect kind.
#[must_use]
pub fn effect_name(kind: &ir::EffectKind) -> &'static str {
    match kind {
        ir::EffectKind::Gain(_) => "Gain",
        ir::EffectKind::Invert { .. } => "Invert",
        ir::EffectKind::Stereo { .. } => "Stereo",
        ir::EffectKind::Matrix(_) => "Matrix",
        ir::EffectKind::Eq(_) => "EQ",
        ir::EffectKind::EqPass { .. } => "Console EQ",
        ir::EffectKind::Filter(_) => "Filter",
        ir::EffectKind::Formant(_) => "Formant",
        ir::EffectKind::Cascade(_) => "Cascade Filter",
        ir::EffectKind::Clocked(_) => "Clocked Filter",
        ir::EffectKind::Shaper(_) => "Shaper",
        ir::EffectKind::Crush(_) => "Lo-Fi",
        ir::EffectKind::Overdrive(_) => "Overdrive",
        ir::EffectKind::Clipper(_) => "Clipper",
        ir::EffectKind::RingMod(_) => "Ring Mod",
        ir::EffectKind::Sends(_) => "Send Levels",
        ir::EffectKind::Convolution { .. } => "Convolution",
        ir::EffectKind::Reverb(_) => "Reverb",
        ir::EffectKind::Compressor(_) => "Compressor",
        ir::EffectKind::Strip(_) => "Channel Strip",
        ir::EffectKind::Limiter(_) => "Limiter",
        ir::EffectKind::Delay(_) => "Delay",
        ir::EffectKind::Scanner(_) => "Vibrato",
        ir::EffectKind::Shifter(_) => "Pitch Delay",
        ir::EffectKind::Phaser(_) => "Phaser",
        ir::EffectKind::Notches(_) => "Phaser",
        ir::EffectKind::Ensemble(_) => "Chorus",
        ir::EffectKind::CombBank(_) => "Flanger",
        ir::EffectKind::Comb(_) => "Comb",
        ir::EffectKind::Transient(_) => "Transient",
        ir::EffectKind::Rotary(_) => "Rotary",
        ir::EffectKind::Gater(_) => "Gater",
        ir::EffectKind::BeatMasher(_) => "Beat Masher",
        ir::EffectKind::BeatSlicer(_) => "Beat Slicer",
        ir::EffectKind::ReverseGrain(_) => "Reverse Grain",
        ir::EffectKind::TransposeStretch(_) => "Pitch Stretch",
        ir::EffectKind::DualDelay(_) => "Dual Delay",
        ir::EffectKind::StereoDetune(_) => "Detune",
        ir::EffectKind::Wah(_) => "Wah",
        ir::EffectKind::AmpStack(_) => "Amp",
        ir::EffectKind::Cabinet(_) => "Cabinet",
        ir::EffectKind::ColorSat(_) => "Saturator",
        ir::EffectKind::SpectralMorph(_) => "Spectral Morph",
        ir::EffectKind::Other => "Effect",
        ir::EffectKind::OtherWet => "Wet Effect",
    }
}
