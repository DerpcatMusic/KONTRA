//! Format-neutral [`MixerModel`] derivation from a loaded [`Plan`].
//!
//! Never inspects or branches on a source format: strips, kinds (`Main`, `Bus`,
//! `Aux`, `Rack`), inserts, sends, and meter bindings come solely from the
//! loaded IR buses and instrument racks. Every bus is editable; buses past
//! [`kontra_protocol::BUSES`] only have no meter.

use std::collections::HashSet;

use crate::state::{MixerEdit, SavedRack};
use kontra_engine::{Plan, ir};
use kontra_protocol::BUSES;
use kontra_protocol::mixer::{
    ChannelMode, InsertSlot, MixerModel, MixerRack, MixerSend, MixerStrip, SendTarget, SlotChoice,
    SlotEdit, StripKind,
};

/// Insert slots a strip's own rack grows to when the player adds effects
/// (Kontakt's eight bus inserts); a rack a translator made longer keeps its
/// length but takes no more.
pub const MAX_INSERTS: usize = 8;

const FLOOR_DB: f32 = -60.0;
const CEIL_DB: f32 = 12.0;

/// Control-side mixer state for one rack part, versioned so idle editor ticks
/// do not clone the model.
#[derive(Clone, Debug, Default)]
pub struct Mixer {
    model: MixerModel,
    /// Bumps whenever the model is rebuilt or edited.
    pub revision: u64,
    /// The player's edits since the instrument loaded, saved with the part
    /// ([`MixerEdit`]): put into every plan built for it ([`put`]) and laid
    /// over every model derived again ([`show`]).
    edits: Vec<MixerEdit>,
}

/// The engine rack a mixer rack edits. IR bus `b` is `RackAt::Bus(b - 1)`
/// and IR bus 0 is `RackAt::MainBus`.
#[must_use]
pub fn rack_at(rack: MixerRack) -> Option<ir::RackAt> {
    match rack {
        MixerRack::Inserts => Some(ir::RackAt::Inserts),
        MixerRack::Sends => Some(ir::RackAt::Sends),
        MixerRack::Main => Some(ir::RackAt::Main),
        MixerRack::Group(g) => Some(ir::RackAt::Group(g)),
        MixerRack::Bus(0) => Some(ir::RackAt::MainBus),
        MixerRack::Bus(b) => u8::try_from(b - 1).ok().map(ir::RackAt::Bus),
    }
}

/// [`rack_at`] back: the mixer rack an engine rack shows as.
#[must_use]
pub fn mixer_rack(at: ir::RackAt) -> Option<MixerRack> {
    match at {
        ir::RackAt::Inserts => Some(MixerRack::Inserts),
        ir::RackAt::Sends => Some(MixerRack::Sends),
        ir::RackAt::Main => Some(MixerRack::Main),
        ir::RackAt::Bus(b) => Some(MixerRack::Bus(u16::from(b) + 1)),
        ir::RackAt::MainBus => Some(MixerRack::Bus(0)),
        ir::RackAt::Group(g) => Some(MixerRack::Group(g)),
    }
}

/// `rack` as a file names it.
#[must_use]
pub fn saved_rack(rack: MixerRack) -> Option<SavedRack> {
    rack_at(rack).map(crate::state::saved)
}

/// Whether the player can add effects past the end of `at`: racks the
/// engine rebuilds whole between blocks (a bus's, or the instrument inserts).
#[must_use]
pub fn grows(at: ir::RackAt) -> bool {
    matches!(
        at,
        ir::RackAt::Bus(_) | ir::RackAt::MainBus | ir::RackAt::Inserts
    )
}

/// `plan`'s slots of rack `at`, when it has that rack and it [`grows`].
fn rack_mut(plan: &mut Plan, at: ir::RackAt) -> Option<&mut Vec<Option<ir::Effect>>> {
    match at {
        ir::RackAt::Inserts => Some(&mut plan.inserts),
        ir::RackAt::MainBus => plan.buses.first_mut().map(|b| &mut b.inserts),
        ir::RackAt::Bus(b) => plan
            .buses
            .get_mut(usize::from(b) + 1)
            .map(|b| &mut b.inserts),
        ir::RackAt::Group(_) | ir::RackAt::Main | ir::RackAt::Sends => None,
    }
}

/// Whether slot `slot` of `at` is past the end of `plan`'s rack and the
/// player may add an effect there ([`grows`], under [`MAX_INSERTS`]).
#[must_use]
pub fn appends(plan: &Plan, at: ir::RackAt, slot: u8) -> bool {
    let len = match at {
        ir::RackAt::Inserts => Some(plan.inserts.len()),
        ir::RackAt::MainBus => plan.buses.first().map(|b| b.inserts.len()),
        ir::RackAt::Bus(b) => plan.buses.get(usize::from(b) + 1).map(|b| b.inserts.len()),
        _ => None,
    };
    grows(at) && usize::from(slot) < MAX_INSERTS && len.is_some_and(|n| usize::from(slot) >= n)
}

/// Puts `edits` into `plan` (a fresh load, a restart, a script's plan
/// edit) and returns those it took: a bus or slot the plan lacks drops its
/// edits. Mute and solo are host state, sent after the engine starts.
pub fn put(plan: &mut Plan, edits: &[MixerEdit]) -> Vec<MixerEdit> {
    edits.iter().filter(|e| put_one(plan, e)).cloned().collect()
}

fn put_one(plan: &mut Plan, edit: &MixerEdit) -> bool {
    use MixerEdit as E;
    match edit.clone() {
        E::Volume { bus: b, gain } => plan
            .buses
            .get_mut(usize::from(b))
            .map(|b| b.gain = gain.max(0.0))
            .is_some(),
        E::Pan { bus: b, pan } => plan
            .buses
            .get_mut(usize::from(b))
            .map(|b| b.pan = pan.clamp(-1.0, 1.0))
            .is_some(),
        E::BusSend {
            bus: b,
            send,
            level,
        } => plan
            .buses
            .get_mut(usize::from(b))
            .and_then(|b| b.sends.get_mut(usize::from(send)))
            .map(|s| s.level = level.max(0.0))
            .is_some(),
        E::Mute { bus: b, .. } | E::Solo { bus: b, .. } => {
            plan.buses.get_mut(usize::from(b)).is_some()
        }
        E::Output { bus: b, output } => match plan.buses.get_mut(usize::from(b)) {
            Some(b)
                if output < Plan::STEMS
                    && !matches!(b.output, ir::Bus::DIRECT_MAIN | ir::Bus::BYPASS_INSERTS) =>
            {
                b.output = output;
                true
            }
            _ => false,
        },
        E::Mode { bus: b, mono } => plan
            .buses
            .get_mut(usize::from(b))
            .map(|b| b.mono = mono)
            .is_some(),
        E::Bypass { rack, slot, on } => match plan.slot_mut(crate::state::live(rack), slot) {
            Some(Some(e)) => {
                e.bypass = on;
                true
            }
            _ => false,
        },
        E::SlotSend {
            rack,
            slot,
            send,
            level,
        } => match plan.slot_mut(crate::state::live(rack), slot) {
            Some(Some(ir::Effect {
                kind: ir::EffectKind::Sends(levels),
                ..
            })) => levels
                .get_mut(usize::from(send))
                .map(|l| *l = level.max(0.0))
                .is_some(),
            _ => false,
        },
        E::SlotParam {
            rack,
            slot,
            param,
            norm,
        } => match plan.slot_mut(crate::state::live(rack), slot) {
            Some(Some(effect)) => {
                kontra_engine::edit::apply_effect_param_norm(effect, param, norm).is_some()
            }
            _ => false,
        },
        E::Empty { rack, slot } => plan
            .slot_mut(crate::state::live(rack), slot)
            .map(|s| *s = None)
            .is_some(),
        E::Kind { rack, slot, kind } => {
            let at = crate::state::live(rack);
            // An effect the player added past the rack's end grows it.
            if grows(at)
                && usize::from(slot) < MAX_INSERTS
                && let Some(r) = rack_mut(plan, at)
                && r.len() <= usize::from(slot)
            {
                r.resize(usize::from(slot) + 1, None);
            }
            match (crate::kinds::unit(&kind, at), plan.slot_mut(at, slot)) {
                (Some(unit), Some(s)) => {
                    *s = Some(unit);
                    true
                }
                _ => false,
            }
        }
    }
}

/// Shows `edit` in `model`.
fn show(model: &mut MixerModel, edit: &MixerEdit) {
    use MixerEdit as E;
    fn strip(model: &mut MixerModel, b: u16) -> Option<&mut MixerStrip> {
        model.strips.iter_mut().find(|s| s.bus == Some(b))
    }
    let slot_at = |rack: SavedRack| mixer_rack(crate::state::live(rack));
    match edit.clone() {
        E::Volume { bus, gain } => {
            if let Some(s) = strip(model, bus) {
                s.volume_db = linear_to_db(gain.max(0.0));
            }
        }
        E::Pan { bus, pan } => {
            if let Some(s) = strip(model, bus) {
                s.pan = pan.clamp(-1.0, 1.0);
            }
        }
        E::BusSend { bus, send, level } => {
            let Some(s) = strip(model, bus) else { return };
            for t in s
                .sends
                .iter_mut()
                .filter(|t| matches!(t.target, SendTarget::BusSend { send: i, .. } if i == send))
            {
                t.level_db = linear_to_db(level.max(0.0));
            }
        }
        E::Output { bus, output } => {
            if let Some(s) = strip(model, bus) {
                s.output = output;
            }
        }
        E::Mode { bus, mono } => {
            if let Some(s) = strip(model, bus) {
                s.mode = if mono {
                    ChannelMode::Mono
                } else {
                    ChannelMode::Stereo
                };
            }
        }
        E::Mute { bus, on } => {
            if let Some(s) = strip(model, bus) {
                s.mute = on;
            }
        }
        E::Solo { bus, on } => {
            if let Some(s) = strip(model, bus) {
                s.solo = on;
            }
        }
        E::Bypass { rack, slot, on } => {
            if let Some(rack) = slot_at(rack) {
                apply_slot(model, rack, slot, &SlotNote::Edit(SlotEdit::Bypass(on)));
            }
        }
        E::SlotSend {
            rack,
            slot,
            send,
            level,
        } => {
            if let Some(rack) = slot_at(rack) {
                apply_slot(
                    model,
                    rack,
                    slot,
                    &SlotNote::Edit(SlotEdit::Send { send, level }),
                );
            }
        }
        E::SlotParam {
            rack,
            slot,
            param,
            norm,
        } => {
            if let Some(rack) = slot_at(rack) {
                apply_slot(
                    model,
                    rack,
                    slot,
                    &SlotNote::Edit(SlotEdit::Param { param, norm }),
                );
            }
        }
        E::Empty { rack, slot } => {
            if let Some(rack) = slot_at(rack) {
                apply_slot(model, rack, slot, &SlotNote::Kind(None));
            }
        }
        E::Kind { rack, slot, kind } => {
            if let Some(rack) = slot_at(rack) {
                apply_slot(model, rack, slot, &SlotNote::Kind(Some(kind)));
            }
        }
    }
}

/// One user edit of an insert slot as the model shows it.
#[derive(Clone, Debug, PartialEq)]
enum SlotNote {
    Edit(SlotEdit),
    /// Replaced by the named effect type, or emptied (`None`).
    Kind(Option<String>),
}

impl Mixer {
    /// Derives a fresh mixer model from `plan`.
    #[must_use]
    pub fn from_plan(plan: &Plan) -> Self {
        Self {
            model: derive(plan),
            revision: 1,
            edits: Vec::new(),
        }
    }

    /// [`Self::from_plan`] for a plan `edits` were put into ([`put`]): they
    /// stay the part's, shown (mute and solo with them).
    #[must_use]
    pub fn with_edits(plan: &Plan, edits: Vec<MixerEdit>) -> Self {
        let mut mixer = Self::from_plan(plan);
        for e in &edits {
            show(&mut mixer.model, e);
        }
        mixer.edits = edits;
        mixer
    }

    /// The player's edits since load, as a file saves them.
    #[must_use]
    pub fn edits(&self) -> &[MixerEdit] {
        &self.edits
    }

    /// Keeps `edit` as the player's latest of its kind there.
    fn record(&mut self, edit: MixerEdit) {
        self.edits.retain(|e| !e.same_place(&edit));
        self.edits.push(edit);
    }

    /// `(bus, true)` for every bus the mixer's mute and solo silence: what
    /// a fresh engine is sent after it starts.
    #[must_use]
    pub fn muted(&self) -> Vec<(usize, bool)> {
        self.resolved_mutes()
            .into_iter()
            .filter(|&(_, m)| m)
            .collect()
    }

    /// Re-derives the mixer model after a plan swap (e.g. live rack rebuild),
    /// preserving per-bus user mute/solo flags where the bus index still exists.
    pub fn refresh(&mut self, plan: &Plan) {
        let prev = &self.model.strips;
        let mut next = derive(plan);
        for e in &self.edits {
            show(&mut next, e);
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
        self.record(MixerEdit::Mute { bus, on: muted });
        self.update_mute_solo(bus, |s| {
            let changed = s.mute != muted;
            s.mute = muted;
            changed
        })
    }

    /// Updates a bus strip's user solo flag and returns `(bus, effective_mute)`
    /// updates for every bus whose resolved mute state changed.
    pub fn set_solo(&mut self, bus: u16, solo: bool) -> Vec<(usize, bool)> {
        self.record(MixerEdit::Solo { bus, on: solo });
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

    /// Records the player's in-place edit of slot `slot` of `rack` and
    /// shows it.
    pub fn edit_slot(&mut self, rack: MixerRack, slot: u8, edit: SlotEdit) {
        if let Some(saved) = saved_rack(rack) {
            self.record(match edit {
                SlotEdit::Bypass(on) => MixerEdit::Bypass {
                    rack: saved,
                    slot,
                    on,
                },
                SlotEdit::Send { send, level } => MixerEdit::SlotSend {
                    rack: saved,
                    slot,
                    send,
                    level,
                },
                SlotEdit::Param { param, norm } => MixerEdit::SlotParam {
                    rack: saved,
                    slot,
                    param,
                    norm: if norm.is_finite() {
                        norm.clamp(0.0, 1.0)
                    } else {
                        0.0
                    },
                },
            });
        }
        apply_slot(&mut self.model, rack, slot, &SlotNote::Edit(edit));
        self.revision = self.revision.saturating_add(1);
    }

    /// Records that the player replaced slot `slot` of `rack` with the
    /// neutral kind named `kind` ([`crate::kinds`]), or emptied it (`None`),
    /// and shows it. Edits of the effect it held go with it.
    /// Bus `bus` plays on stem `output` from now on.
    pub fn route(&mut self, bus: u16, output: u8) {
        if output >= Plan::STEMS {
            return;
        }
        if self.model.strips.iter().any(|s| {
            s.bus == Some(bus) && matches!(s.output, ir::Bus::DIRECT_MAIN | ir::Bus::BYPASS_INSERTS)
        }) {
            return;
        }
        self.record(MixerEdit::Output { bus, output });
        if let Some(s) = self.model.strips.iter_mut().find(|s| s.bus == Some(bus)) {
            s.output = output;
        }
        self.revision = self.revision.saturating_add(1);
    }

    /// Routes several buses to stems in a single revision bump.
    pub fn route_many(&mut self, pairs: &[(u16, u8)]) {
        let mut changed = false;
        for &(bus, output) in pairs {
            if output >= Plan::STEMS {
                continue;
            }
            if self.model.strips.iter().any(|s| {
                s.bus == Some(bus)
                    && matches!(s.output, ir::Bus::DIRECT_MAIN | ir::Bus::BYPASS_INSERTS)
            }) {
                continue;
            }
            self.record(MixerEdit::Output { bus, output });
            if let Some(s) = self.model.strips.iter_mut().find(|s| s.bus == Some(bus)) {
                s.output = output;
            }
            changed = true;
        }
        if changed {
            self.revision = self.revision.saturating_add(1);
        }
    }

    /// Switches bus `bus` between mono-collapse (`mono = true`) and stereo.
    pub fn set_mode(&mut self, bus: u16, mono: bool) {
        self.record(MixerEdit::Mode { bus, mono });
        if let Some(s) = self.model.strips.iter_mut().find(|s| s.bus == Some(bus)) {
            s.mode = if mono {
                ChannelMode::Mono
            } else {
                ChannelMode::Stereo
            };
        }
        self.revision = self.revision.saturating_add(1);
    }

    pub fn swap_slot(&mut self, rack: MixerRack, slot: u8, kind: Option<String>) {
        if let Some(saved) = saved_rack(rack) {
            self.edits.retain(|e| e.slot() != Some((saved, slot)));
            self.edits.push(match &kind {
                Some(kind) => MixerEdit::Kind {
                    rack: saved,
                    slot,
                    kind: kind.clone(),
                },
                None => MixerEdit::Empty { rack: saved, slot },
            });
        }
        apply_slot(&mut self.model, rack, slot, &SlotNote::Kind(kind));
        self.revision = self.revision.saturating_add(1);
    }

    /// Updates the reflected parameters shown for one insert slot after a live knob edit.
    pub fn refresh_slot_params(
        &mut self,
        rack: MixerRack,
        slot: u8,
        params: Vec<kontra_protocol::mixer::FxParam>,
    ) {
        for strip in &mut self.model.strips {
            let own = strip.rack;
            for insert in &mut strip.inserts {
                if insert.slot == slot && insert.rack.or(own) == Some(rack) {
                    insert.params = params.clone();
                }
            }
        }
        self.revision = self.revision.saturating_add(1);
    }

    /// Mirrors a live `Scope::Bus(b)` parameter write into the published model
    /// so the UI reflects edits without waiting for a plan rebuild. Whether
    /// it was a mixer edit the part saves.
    pub fn note_param(&mut self, scope: ir::Scope, addr: ir::ParamAddr, value: f32) -> bool {
        let ir::Scope::Bus(bus) = scope else {
            return false;
        };
        match addr {
            ir::ParamAddr::Volume => self.record(MixerEdit::Volume { bus, gain: value }),
            ir::ParamAddr::Pan => self.record(MixerEdit::Pan { bus, pan: value }),
            ir::ParamAddr::BusSend { send } => self.record(MixerEdit::BusSend {
                bus,
                send,
                level: value,
            }),
            _ => return false,
        }
        let Some(strip) = self.model.strips.iter_mut().find(|s| s.bus == Some(bus)) else {
            return true;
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
        true
    }
}

/// Shows one user slot edit in `model`.
fn apply_slot(model: &mut MixerModel, rack: MixerRack, slot: u8, note: &SlotNote) {
    for strip in &mut model.strips {
        let own = strip.rack;
        let here = |i: &InsertSlot| i.slot == slot && i.rack.or(own) == Some(rack);
        if own != Some(rack) && !strip.inserts.iter().any(here) {
            continue;
        }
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
        let Some(insert) = strip.inserts.iter_mut().find(|i| here(i)) else {
            continue;
        };
        match note {
            SlotNote::Edit(SlotEdit::Bypass(on)) => insert.bypassed = *on,
            SlotNote::Edit(SlotEdit::Param { param, norm }) => {
                if let Some(p) = insert.params.iter_mut().find(|p| p.id == *param) {
                    p.norm = norm.clamp(0.0, 1.0);
                }
            }
            SlotNote::Kind(kind) => {
                let params = kind
                    .as_deref()
                    .and_then(|k| {
                        crate::kinds::unit(k, rack_at(rack).unwrap_or(ir::RackAt::MainBus))
                    })
                    .map(|e| crate::channel_mixer::reflect_slot_params(&e))
                    .unwrap_or_default();
                *insert = InsertSlot {
                    slot,
                    name: kind.clone().unwrap_or_default(),
                    empty: kind.is_none(),
                    bypassed: false,
                    rack: insert.rack,
                    from: std::mem::take(&mut insert.from),
                    params,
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

/// What any insert slot can become: the neutral kinds ([`crate::kinds`]),
/// the same for every patch; `ty` indexes that list.
fn kinds() -> Vec<SlotChoice> {
    (crate::kinds::all().iter().enumerate())
        .map_while(|(i, k)| {
            Some(SlotChoice {
                ty: u16::try_from(i).ok()?,
                name: k.name.to_owned(),
                empty: false,
            })
        })
        .collect()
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
        // Every bus the engine holds takes edits; only the shared meter
        // snapshot is capped at `BUSES` (a fixed, allocation-free array).
        let meter_bus = if b < BUSES {
            u8::try_from(b).ok()
        } else {
            None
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

        let mut inserts = slots(rack_slots);
        if let Some(rack) = rack {
            room(rack, rack_slots, &mut inserts);
        }
        // The group chains feeding this bus process its audio too.
        for (g, group) in plan.groups.iter().enumerate() {
            let Ok(g) = u32::try_from(g) else { break };
            if group.bus != b || !has_any(&group.inserts) {
                continue;
            }
            inserts.extend(slots(&group.inserts).into_iter().map(|s| InsertSlot {
                rack: Some(MixerRack::Group(g)),
                from: group.name.clone(),
                ..s
            }));
        }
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
            mute: bus.muted,
            solo: bus.solo,
            output: bus.output,
            to_main: bus.to_main,
            mode: if bus.mono {
                ChannelMode::Mono
            } else {
                ChannelMode::Stereo
            },
            inserts,
            sends,
            read_only_reason: None,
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

    // A patch's own graph names its outputs; only lowered buses re-route.
    let stems = match plan.graph {
        Some(_) => 0,
        None => Plan::STEMS.min(u8::try_from(crate::rack::OUTPUTS).unwrap_or(u8::MAX)),
    };
    MixerModel {
        strips,
        kinds: kinds(),
        stems,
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
    let mut inserts = slots(effects);
    room(rack, effects, &mut inserts);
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
        to_main: false,
        mode: ChannelMode::Stereo,
        inserts,
        sends,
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

/// One empty slot past the end of `rack` for the player to add an effect
/// in, when it grows ([`grows`]) and is under [`MAX_INSERTS`]: no
/// translator needs to pad its racks. It hangs on the rack's length alone,
/// so a model derived again after any edit shows the same slots.
fn room(rack: MixerRack, effects: &[Option<ir::Effect>], inserts: &mut Vec<InsertSlot>) {
    let grows = rack_at(rack).is_some_and(grows);
    if !grows || effects.len() >= MAX_INSERTS {
        return;
    }
    if let Ok(slot) = u8::try_from(effects.len()) {
        inserts.push(InsertSlot {
            slot,
            empty: true,
            ..InsertSlot::default()
        });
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
                    bypassed: e.bypass,
                    params: crate::channel_mixer::reflect_slot_params(e),
                    ..InsertSlot::default()
                },
                None => InsertSlot {
                    slot,
                    empty: true,
                    ..InsertSlot::default()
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
        ir::EffectKind::Gate(_) => "Gate",
        ir::EffectKind::AutoWah(_) => "Auto-Wah",
        ir::EffectKind::Tremolo(_) => "Tremolo",
        ir::EffectKind::MultibandComp(_) => "Multiband Comp",
        ir::EffectKind::ReverbDelight(_) => "Combo Reverb",
        ir::EffectKind::SurroundPanner(_) => "Surround Panner",
        ir::EffectKind::Superfast100(_) => "High-Gain Amp",
        ir::EffectKind::Chainsaw(_) => "Chainsaw",
        ir::EffectKind::EpPreamps(_) => "EP Preamp",
        ir::EffectKind::Fuzz(_) => "Fuzz",
        ir::EffectKind::BigFuzz(_) => "Big Fuzz",
        ir::EffectKind::Other => "Effect",
        ir::EffectKind::OtherWet => "Wet Effect",
    }
}
