//! Script knobs on how a convolution slot's response is prepared
//! ([`ir::KnobTarget::Impulse`]): the slot plays its response prepared
//! again. In `on init` a change waits for the racks' rebuild, so a slot
//! decodes once however many settings its init writes; later the host
//! prepares it off the audio thread, as a `load_ir_sample` after init.
//!
//! Each write builds on the slot's last request ([`Engine::want`]), not on
//! what plays: a load and a knob, or two knobs, in one callback reach the
//! host before either is installed, and the later must keep the earlier.

use std::sync::Arc;

use kontra_ir as ir;

use crate::Engine;
use crate::script::Kind;

/// The response a slot was last asked for: slot, generic, its index in the
/// plan's responses and how it is prepared.
pub(crate) type Wanted = (i32, i32, u16, ir::Impulse);

impl Engine {
    /// `set_engine_par` of impulse knob `knob` at `y`. False when the slot
    /// plays no response the plan can prepare again.
    pub(crate) fn set_impulse_knob(
        &mut self,
        knob: ir::ImpulseKnob,
        y: f32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let Some((Some(found), mut law)) = self.playing(slot, generic) else {
            return false;
        };
        if !knob.apply(&mut law, y, self.plan.slot_shapes.fresh_normalize) {
            return true;
        }
        if self.building || self.running.is(Kind::Init) {
            self.want(slot, generic, found, law);
            return true;
        }
        self.ask(slot, generic, found, law).is_some()
    }

    /// After init: asks the host for the response and records it as the
    /// slot's last request only when the host took it, so a refused request
    /// can be asked again. The async id, `None` when refused.
    pub(crate) fn ask(
        &mut self,
        slot: i32,
        generic: i32,
        found: u16,
        law: ir::Impulse,
    ) -> Option<i32> {
        let id = self.request_response(slot, generic, found, law)?;
        self.want(slot, generic, found, law);
        Some(id)
    }

    /// Whether the slot has a request the host has not installed yet.
    pub(crate) fn pending(&self, slot: i32, generic: i32) -> bool {
        self.wanted.iter().any(|p| (p.0, p.1) == (slot, generic))
    }

    /// Records the response the slot is asked for, replacing its last. After
    /// init this runs on the audio thread, into room the rebuild reserved;
    /// with none left the request still goes out, unrecorded.
    pub(crate) fn want(&mut self, slot: i32, generic: i32, found: u16, law: ir::Impulse) {
        self.wanted.retain(|p| (p.0, p.1) != (slot, generic));
        if self.building
            || self.running.is(Kind::Init)
            || self.wanted.len() < self.wanted.capacity()
        {
            self.wanted.push((slot, generic, found, law));
        }
    }

    /// The setting impulse knob `knob` holds at the slot.
    pub(crate) fn impulse_knob(
        &self,
        knob: ir::ImpulseKnob,
        slot: i32,
        generic: i32,
    ) -> Option<f32> {
        let (_, law) = self.playing(slot, generic)?;
        Some(knob.read(&law))
    }

    /// The convolution at `slot` of the `generic` rack: its response's index
    /// in the plan's responses (`None` when they do not hold it) and how it
    /// is prepared, as last asked for, else as it plays.
    pub(crate) fn playing(&self, slot: i32, generic: i32) -> Option<(Option<u16>, ir::Impulse)> {
        let pending = self.wanted.iter().find(|p| (p.0, p.1) == (slot, generic));
        if let Some(&(_, _, found, law)) = pending {
            return Some((Some(found), law));
        }
        let &ir::Effect {
            kind: ir::EffectKind::Convolution { impulse },
            ..
        } = self.effect_ref(-1, slot, generic)?
        else {
            return None;
        };
        if impulse == ir::Impulse::NONE {
            return Some((None, self.plan.slot_shapes.fresh_impulse()));
        }
        let plan = Arc::clone(&self.plan);
        let at = usize::from(impulse);
        let (name, law) = match at.checked_sub(plan.impulses.len()) {
            None => plan.impulse_laws.get(at).map(|(n, law)| (n.as_str(), *law)),
            Some(j) => self.loaded.get(j).map(|(n, law, _)| (n.as_str(), *law)),
        }?;
        let found = (plan.responses.iter()).position(|(n, _)| n.eq_ignore_ascii_case(name));
        Some((found.and_then(|f| u16::try_from(f).ok()), law))
    }

    /// Decodes each response asked for into its slot (the rack now plays
    /// what was wanted). Not real-time.
    pub(crate) fn prepare_wanted(&mut self) {
        let plan = Arc::clone(&self.plan);
        for (slot, generic, found, law) in std::mem::take(&mut self.wanted) {
            let owned_sample;
            let (name, sample): (String, &ir::Sample) =
                if let Some(raw) = crate::fx_types::read_disk_ir_name(found) {
                    match crate::racks::locate_ir_sample(&plan.responses, &raw, self.script()) {
                        Ok(fi) => match plan.responses.get(fi) {
                            Some((n, s)) => (n.clone(), s),
                            None => continue,
                        },
                        Err(Some(path)) => match path
                            .to_str()
                            .and_then(|p| Some((p.to_lowercase(), crate::zone_edits::describe(p)?)))
                        {
                            Some((k, s)) => {
                                owned_sample = s;
                                (k, &owned_sample)
                            }
                            None => continue,
                        },
                        Err(None) => continue,
                    }
                } else {
                    match plan.responses.get(usize::from(found)) {
                        Some((n, s)) => (n.clone(), s),
                        None => continue,
                    }
                };
            let known = (self.loaded.iter()).position(|(n, l, _)| *n == name && *l == law);
            let j = match known {
                Some(j) => j,
                None => match crate::response(sample, &law, self.rate) {
                    Ok(r) => {
                        self.loaded.push((name, law, r));
                        self.loaded.len() - 1
                    }
                    Err(_) => continue,
                },
            };
            let Ok(impulse) = u16::try_from(plan.impulses.len() + j) else {
                continue;
            };
            if let Some(e) = self.effect_mut(-1, slot, generic) {
                e.kind = ir::EffectKind::Convolution { impulse };
            }
        }
        // Room for loads and requests after init, which must not allocate.
        self.loaded.reserve(crate::fx_types::REQUESTS);
        self.wanted.reserve(crate::fx_types::REQUESTS);
    }
}
