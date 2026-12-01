//! What a script changes in the engine while it plays: modulation intensities,
//! envelope stages and controller values. Values arrive in normalized
//! `0..=1_000_000` units and are mapped through the script plan's parameter laws.

use kontra_ir as ir;
use kontra_plan::par_laws::{
    CUBE, SIGNED_CUBE, SQUARE, STAGE_10S, STAGE_15S, STAGE_25S, attack_shape, attack_x,
    routed_envelope, routed_index, setting, stage_point, stage_setting,
};
use kontra_plan::route_depth::{has_depth, set_signed, signed};
use kontra_voice::{Ahdsr, Quality, Unit};

use crate::plan::{Group, Holder, addressed, is_dbd};
use crate::{Engine, EnginePar, Kind, Level};

const fn exp_affine(base: f32, shift: f32, scale: f32) -> ir::Law {
    ir::Law::ExpAffine {
        base,
        offset: 0.0,
        factor: 1.0,
        shift,
        scale,
    }
}

/// Glide portamento (`0..2500` ms) and envelope follower attack/release (`5..2500` / `40..2500` ms).
const GLIDE_MS: ir::Law = exp_affine(1_251.0, -1.0, 2.0);
const ENVF_ATTACK_MS: ir::Law = exp_affine(2_502.0 / 7.0, -2.0 / 7.0, 7.0);
const ENVF_RELEASE_MS: ir::Law = exp_affine(2_502.0 / 42.0, -2.0 / 42.0, 42.0);

/// Single-source-of-truth index tables for wavetable enum parameters.
const TABLE_QUALITIES: [Quality; 4] =
    [Quality::Lofi, Quality::Medium, Quality::High, Quality::Best];
const MOD_OSC_UNITS: [Unit; 3] = [Unit::Semitones, Unit::Ratio, Unit::Hz];

pub(crate) use kontra_plan::par_values::{BUS_OFFSET, LevelPar, RackScheme, effect_par, level_par};

#[inline]
pub(super) fn ms_to_frames(ms: f64, rate: u32) -> u32 {
    (ms * f64::from(rate) / 1000.0).round() as u32
}

#[inline]
fn frames_to_ms(frames: u32, rate: u32) -> f64 {
    f64::from(frames) * 1000.0 / f64::from(rate)
}

/// Single source of truth for symmetric AHDSR amp-envelope stage get/set laws.
macro_rules! amp_stage_pars {
    ($( $par:ident => $field:ident : $law:ident ),* $(,)?) => {
        fn get_amp_stage(e: &Ahdsr, par: EnginePar, rate: u32) -> Option<f64> {
            match par {
                $( EnginePar::$par => Some(stage_setting(&$law, frames_to_ms(e.$field, rate))), )*
                EnginePar::Sustain => Some(setting(&CUBE, f64::from(e.sustain))),
                EnginePar::AttackCurve => Some(attack_x(e.attack_shape)),
                _ => None,
            }
        }

        fn set_amp_stage(e: &mut Ahdsr, par: EnginePar, x: f64, rate: u32) -> bool {
            match par {
                $( EnginePar::$par => { e.$field = ms_to_frames($law.eval_f64(x), rate); true } )*
                EnginePar::Sustain => { e.sustain = CUBE.eval_f64(x) as f32; true }
                EnginePar::AttackCurve => { e.attack_shape = attack_shape(x); true }
                _ => false,
            }
        }
    };
}

amp_stage_pars! {
    Attack => attack: STAGE_15S,
    Hold => hold: STAGE_15S,
    Decay => decay: STAGE_25S,
    Release => release: STAGE_25S,
}

/// Single source of truth for symmetric group/wavetable/LFO/glide get/set parameters.
macro_rules! sym_group_pars {
    ($( $pat:pat => get($g:ident, $slot:ident) $get:expr ; set($gm:ident, $sm:ident, $val:ident, $x:ident) $set:expr ),* $(,)?) => {
        fn get_sym_group_par(group: &Group, par: EnginePar, slot: i32) -> Option<i32> {
            match par {
                $( $pat => { let ($g, $slot) = (group, slot); $get } )*
                _ => None,
            }
        }

        fn set_sym_group_par(group: &mut Group, par: EnginePar, slot: i32, value: i32, x: f64) -> Option<bool> {
            match par {
                $( $pat => Some({ let ($gm, $sm, $val, $x) = (group, slot, value, x); $set }), )*
                _ => None,
            }
        }
    };
}

sym_group_pars! {
    EnginePar::Wavetable(v) =>
        get(g, _s) { let mut r = g.wavetable?; Some((f64::from(*crate::voice_gain::table_value(&mut r, v)?) * 1e6).round() as i32) };
        set(g, _s, _v, x) g.wavetable.as_mut().and_then(|r| crate::voice_gain::table_value(r, v)).map(|r| *r = x as f32).is_some(),
    EnginePar::InharmonicOn =>
        get(g, _s) Some(i32::from(g.wavetable?.inharmonic.on));
        set(g, _s, v, _x) g.wavetable.as_mut().map(|t| t.inharmonic.on = v != 0).is_some(),
    EnginePar::TableModWave =>
        get(g, _s) Some(i32::from(g.wavetable?.modosc.wave));
        set(g, _s, v, _x) g.wavetable.as_mut().zip(u8::try_from(v).ok().filter(|&w| w <= 8)).map(|(t, w)| t.modosc.wave = w).is_some(),
    EnginePar::TableQuality =>
        get(g, _s) { let q = g.wavetable?.quality; TABLE_QUALITIES.iter().position(|&v| v == q).map(|i| i as i32) };
        set(g, _s, v, _x) g.wavetable.as_mut().zip(usize::try_from(v).ok().and_then(|i| TABLE_QUALITIES.get(i).copied())).map(|(t, q)| t.quality = q).is_some(),
    EnginePar::ModOscUnit =>
        get(g, _s) { let u = g.wavetable?.modosc.unit; MOD_OSC_UNITS.iter().position(|&v| v == u).map(|i| i as i32) };
        set(g, _s, v, _x) g.wavetable.as_mut().zip(usize::try_from(v).ok().and_then(|i| MOD_OSC_UNITS.get(i).copied())).map(|(t, u)| t.modosc.unit = u).is_some(),
    EnginePar::LfoRetrigger =>
        get(g, s) Some(i32::from(g.lfo(s)?.clock == ir::Clock::Voice));
        set(g, s, v, _x) g.lfo_mut(s).is_some_and(|l| { l.clock = if v >= 1 { ir::Clock::Voice } else { ir::Clock::Free }; true }),
    EnginePar::LfoFade =>
        get(g, s) Some((stage_setting(&STAGE_10S, f64::from(g.lfo(s)?.fade_ms)) * 1e6).round() as i32);
        set(g, s, _v, x) g.lfo_mut(s).is_some_and(|l| { l.fade_ms = STAGE_10S.eval_f64(x) as f32; true }),
    EnginePar::LfoNormalize =>
        get(g, s) Some(match g.lfo(s)?.wave { ir::Wave::Multi { normalize, .. } => i32::from(normalize), _ => 0 });
        set(g, s, v, _x) g.lfo_mut(s).is_some_and(|l| { if let ir::Wave::Multi { normalize, .. } = &mut l.wave { *normalize = v != 0; } true }),
    EnginePar::GlideCoef =>
        get(g, _s) Some((stage_setting(&GLIDE_MS, f64::from(g.glide?.seconds * 1000.0)) * 1e6).round() as i32);
        set(g, _s, _v, x) g.glide.as_mut().is_some_and(|gl| { gl.seconds = (GLIDE_MS.eval_f64(x) / 1000.0) as f32; true }),
    EnginePar::ModBypass =>
        get(g, s) Some(i32::from(g.mods.iter().find(|m| i32::from(m.slot) == s)?.bypass));
        set(g, s, v, _x) {
            let mut any = false;
            for m in g.mods.iter_mut().filter(|m| i32::from(m.slot) == s) { m.bypass = v != 0; any = true; }
            any
        },
    EnginePar::KeyTracking =>
        get(g, _s) Some(i32::from(g.keytrack != 0.0));
        set(g, _s, v, _x) { g.keytrack = if v != 0 { 1.0 } else { 0.0 }; true },
}

impl Engine {
    /// What the running script's parameter id `id` changes.
    pub(crate) fn engine_par(&self, id: i32) -> Option<EnginePar> {
        self.script()?.module_pars.get(id)
    }

    /// A send level addressed to the send chain (generic 0) on the instrument
    /// moves its insert chain's Send Levels slot.
    pub(crate) fn send_generic(&self, par: i32, group: i32, generic: i32) -> i32 {
        let send = matches!(self.engine_par(par), Some(EnginePar::SendLevel(_)));
        if send && group < 0 && generic == 0 {
            1
        } else {
            generic
        }
    }

    /// Group `group`, if the instrument has it.
    pub(crate) fn group_mut(&mut self, group: i32) -> Option<&mut Group> {
        self.groups.get_mut(usize::try_from(group).ok()?)
    }

    /// Looks up `value` in an indexable `Option<T>` table on the running script plan.
    fn script_table<T: Copy>(
        &self,
        value: i32,
        table: impl FnOnce(&crate::ScriptPlan) -> &[Option<T>],
    ) -> Option<T> {
        table(self.script()?)
            .get(usize::try_from(value).ok()?)
            .copied()
            .flatten()
    }

    /// Whether `par` at this address names nothing here: a group, bus,
    /// slot, LFO, route or modulator the instrument lacks.
    pub(crate) fn absent(&mut self, par: i32, group: i32, slot: i32, generic: i32) -> bool {
        use Holder as H;
        let owner = self.script().and_then(|s| s.module_pars.owner(par));
        if let Some(owner) = owner
            && self
                .effect_type(group, slot, generic)
                .is_some_and(|ty| ty != owner)
        {
            return true;
        }
        let found = self.engine_par(par).zip(self.script());
        match found.map(|(p, s)| (p, s.holder(p))) {
            Some(_) if usize::try_from(group).is_ok_and(|g| g >= self.groups.len()) => true,
            Some((_, H::Slot)) => !matches!(self.slot_mut(group, slot, generic), Some(Some(_))),
            Some((_, H::SlotKind)) => self.slot_mut(group, slot, generic).is_none(),
            Some((_, h @ (H::Lfo | H::Route | H::Mod))) => self
                .group_mut(group)
                .is_none_or(|g| g.lacks(h, slot, generic)),
            Some((_, H::Level)) => {
                group < 0 && generic >= BUS_OFFSET && self.bus_mut(group, generic).is_none()
            }
            Some((p, H::Group)) => group < 0 && !matches!(p, EnginePar::Knob(_)),
            None => false,
        }
    }

    /// A group's insert slot, the instrument's insert/send/main rack, or a bus rack.
    pub(crate) fn effect_mut(
        &mut self,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<&mut ir::Effect> {
        self.slot_mut(group, slot, generic)?.as_mut()
    }

    /// The addressed slot, empty or not, resolved through [`RackScheme::DEFAULT`].
    pub(crate) fn slot_mut(
        &mut self,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<&mut Option<ir::Effect>> {
        let rack = match RackScheme::DEFAULT.rack_at(group, generic)? {
            ir::RackAt::Group(g) => {
                let g = g as usize;
                self.group_written(g);
                &mut self.groups.get_mut(g)?.inserts[..]
            }
            ir::RackAt::Inserts => &mut self.rack.slots[..],
            ir::RackAt::Sends => {
                return self
                    .sends
                    .get_mut(usize::try_from(slot).ok()?)?
                    .slots
                    .first_mut();
            }
            ir::RackAt::Main => &mut self.main.slots[..],
            ir::RackAt::MainBus => &mut self.buses.first_mut()?.rack.slots[..],
            ir::RackAt::Bus(b) => {
                &mut self
                    .buses
                    .get_mut(usize::from(b).checked_add(1)?)?
                    .rack
                    .slots[..]
            }
        };
        rack.get_mut(usize::try_from(slot).ok()?)
    }

    /// Keeps `value` for held control `name` ([`ir::held_key`]) of the addressed slot.
    fn hold(&mut self, name: u32, value: i32, group: i32, slot: i32, generic: i32) -> bool {
        let Some((at, slot)) = slot_at(group, slot, generic) else {
            return false;
        };
        let held = &mut self.behaviour.held;
        if let Some(h) = held
            .iter_mut()
            .find(|h| (h.0, h.1, h.2) == (at, slot, name))
        {
            h.3 = value;
        } else if held.len() < held.capacity() {
            held.push((at, slot, name, value));
        } else {
            return false;
        }
        true
    }

    fn set_effect(
        &mut self,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let Some(which) = effect_par(par) else {
            return false;
        };
        let raw = f64::from(value.clamp(0, 1_000_000));
        let set = self
            .effect_mut(group, slot, generic)
            .is_some_and(|e| which.set(e, raw));
        if set {
            self.refresh_all(None);
        }
        set
    }

    pub(crate) fn set_effect_bypass(&mut self, at: i32, index: i32, slot: i32, on: bool) {
        if let Some(e) = self.placed_effect(at, index, slot)
            && e.bypass != on
        {
            e.bypass = on;
            self.refresh_all(None);
        }
    }

    pub(crate) fn set_effect_gain(&mut self, at: i32, index: i32, slot: i32, gain: f32) {
        if let Some(ir::Effect {
            kind: ir::EffectKind::Gain(g),
            ..
        }) = self.placed_effect(at, index, slot)
        {
            *g = gain.max(0.0);
        }
    }

    pub(crate) fn set_effect_field(
        &mut self,
        at: i32,
        index: i32,
        slot: i32,
        code: i32,
        value: f32,
    ) {
        if let Some(param) = u16::try_from(code)
            .ok()
            .and_then(ir::EffectParam::from_code)
            && let Some(e) = self.placed_effect(at, index, slot)
            && param.set(e, value)
        {
            self.refresh_all(None);
        }
    }

    fn placed_effect(&mut self, at: i32, index: i32, slot: i32) -> Option<&mut ir::Effect> {
        let (group, generic) = placed(at, index);
        self.effect_mut(group, slot, generic)
    }

    pub(crate) fn set_placed_impulse_knob(
        &mut self,
        at: i32,
        index: i32,
        slot: i32,
        code: i32,
        y: f32,
    ) -> bool {
        let (knob, y) = match code {
            1 => (ir::ImpulseKnob::Length, y.clamp(0.0, 1.0)),
            2 => (ir::ImpulseKnob::PredelayMs, y.clamp(0.0, 1000.0)),
            _ => return false,
        };
        matches!(placed(at, index), (-1, generic) if self.set_impulse_knob(knob, y, slot, generic))
    }

    pub(crate) fn load_placed_impulse(
        &mut self,
        name: &str,
        at: i32,
        index: i32,
        slot: i32,
    ) -> Option<i32> {
        match placed(at, index) {
            (-1, generic) => self.load_ir_sample(name, slot, generic),
            _ => None,
        }
    }

    fn level_mut(&mut self, group: i32, generic: i32) -> Option<&mut Level> {
        match usize::try_from(group) {
            Ok(g) => self.groups.get_mut(g).map(|g| &mut g.level),
            Err(_) if generic == -1 => Some(&mut self.instrument),
            Err(_) => None,
        }
    }

    pub(crate) fn reverb_value(&self, par: EnginePar, raw: i32) -> Option<(ir::ReverbPar, f32)> {
        let EnginePar::Reverb(which) = par else {
            return None;
        };
        let law = self.script()?.reverb_laws.get(which);
        Some((which, law.eval(raw.clamp(0, 1_000_000) as f32 / 1e6)))
    }

    fn set_reverb(
        &mut self,
        par: EnginePar,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let Some((which, value)) = self.reverb_value(par, value) else {
            return false;
        };
        if let Some(ir::EffectKind::Reverb(r)) =
            self.effect_mut(group, slot, generic).map(|e| &mut e.kind)
        {
            r.set_control(which, value);
            true
        } else {
            false
        }
    }

    pub(crate) fn set_group_level(&mut self, action: kontra_vm::Action, group: i32, value: i32) {
        let Some(level) = self.group_mut(group).map(|g| &mut g.level) else {
            return;
        };
        match action {
            kontra_vm::Action::GroupVolume if value <= -200_000 => level.gain = 0.0,
            kontra_vm::Action::GroupVolume => {
                level.gain = ir::common::MILLIBEL_GAIN.eval_unclamped(value as f32);
            }
            kontra_vm::Action::GroupPan => level.pan = (value as f32 / 1000.0).clamp(-1.0, 1.0),
            kontra_vm::Action::GroupTune => level.tune = f64::from(value) / 100_000.0,
            _ => return,
        }
        self.refresh_all(None);
    }

    fn set_level(&mut self, par: EnginePar, value: i32, group: i32, generic: i32) -> bool {
        let Some(which) = level_par(par) else {
            return false;
        };
        let raw = f64::from(value.clamp(0, 1_000_000));
        if let Some(b) = self.bus_mut(group, generic) {
            let mut level = Level::panned(b.gain, b.pan);
            which.set(&mut level, raw);
            (b.gain, b.pan) = (level.gain, level.pan);
            return !matches!(which, LevelPar::Tune);
        }
        let Some(level) = self.level_mut(group, generic) else {
            return false;
        };
        which.set(level, raw);
        self.refresh_all(None);
        true
    }

    fn bus_mut(&mut self, group: i32, generic: i32) -> Option<&mut crate::BusState> {
        if group >= 0 || generic < BUS_OFFSET {
            return None;
        }
        self.buses
            .get_mut(usize::try_from(generic - (BUS_OFFSET - 1)).ok()?)
    }

    /// Answers `get_engine_par(par, group, slot)` for what [`Engine::set_engine_par`] sets.
    pub(crate) fn get_engine_par(
        &mut self,
        par: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> Option<i32> {
        let generic = self.send_generic(par, group, generic);
        if self.absent(par, group, slot, generic) {
            return Some(0);
        }
        let par = self.engine_par(par)?;
        match par {
            EnginePar::Opaque(name) => {
                let (at, slot) = slot_at(group, slot, generic)?;
                return self
                    .behaviour
                    .held
                    .iter()
                    .find(|h| (h.0, h.1, h.2) == (at, slot, name))
                    .map(|h| h.3);
            }
            EnginePar::GroupHeld { key, .. } => {
                let held = &self.group_mut(group)?.held;
                return Some(group_held(held, key, slot).map_or(0, |h| h.2));
            }
            EnginePar::OutputChannel => return self.output_channel(group, generic),
            EnginePar::Knob(n) => return self.knob(n, group, slot, generic),
            EnginePar::EffectSubtype => return self.subtype(group, slot, generic),
            EnginePar::SlotKind => return self.effect_type(group, slot, generic),
            EnginePar::Reverb(which) => {
                let ir::EffectKind::Reverb(reverb) = &self.effect_mut(group, slot, generic)?.kind
                else {
                    return None;
                };
                let physical = f64::from(reverb.control(which));
                let value = self
                    .script()?
                    .reverb_laws
                    .get(which)
                    .inverse_f64(physical)?;
                return value
                    .is_finite()
                    .then(|| (value * 1e6).round().clamp(0.0, 1e6) as i32);
            }
            _ => {}
        }
        if let Some(which) = effect_par(par) {
            let e = self.effect_mut(group, slot, generic)?;
            return Some(which.get(e)?.round().clamp(0.0, 1e6) as i32);
        }
        if let Some(which) = level_par(par) {
            let level = match self.bus_mut(group, generic) {
                Some(_) if matches!(which, LevelPar::Tune) => return None,
                Some(b) => Level::panned(b.gain, b.pan),
                None => *self.level_mut(group, generic)?,
            };
            return Some(which.get(&level).round().clamp(0.0, 1e6) as i32);
        }
        let g = self.groups.get(usize::try_from(group).ok()?)?;
        if let (Some((i, stage)), Some(e)) = (stage_point(par), routed_envelope(g, slot)) {
            if !e.stages {
                return Some(0);
            }
            let p = e.points.get(i)?;
            let x = match par {
                EnginePar::Sustain => setting(&CUBE, f64::from(p.level)),
                EnginePar::AttackCurve => attack_x(p.curve),
                _ => stage_setting(&stage, f64::from(p.ms)),
            };
            return Some((x * 1e6).round() as i32);
        }
        if let Some(val) = get_sym_group_par(g, par, slot) {
            return Some(val);
        }
        let route = || {
            g.mods
                .iter()
                .find(|m| addressed(m, slot, generic))
                .and_then(|m| signed(&m.route))
                .or_else(|| {
                    let r = g.routes.iter().find(|r| i32::from(r.slot) == slot)?;
                    r.depths.get(usize::try_from(generic.max(0)).ok()?).copied()
                })
        };
        let x = match par {
            EnginePar::ModOscKind => {
                let kind = g.wavetable?.modosc.kind;
                return i32::try_from(
                    self.script()?
                        .mod_kinds
                        .iter()
                        .position(|k| *k == Some(kind))?,
                )
                .ok();
            }
            EnginePar::WarpMode(n) => {
                let w = g.wavetable?.warps.get(usize::from(n)).copied()?;
                return i32::try_from(
                    self.script()?
                        .warp_modes
                        .iter()
                        .position(|m| *m == Some((w.shape, w.shaper)))?,
                )
                .ok();
            }
            EnginePar::LfoUnit => {
                let rate = g.lfo(slot)?.rate;
                let same = |u: &Option<ir::Rate>| match (u, rate) {
                    (Some(ir::Rate::Hz(_)), ir::Rate::Hz(_)) => true,
                    (Some(ir::Rate::Steps { beats: a, .. }), ir::Rate::Steps { beats: b, .. }) => {
                        (a - b).abs() < 1e-4
                    }
                    _ => false,
                };
                return self
                    .script()?
                    .lfo_units
                    .iter()
                    .position(same)
                    .and_then(|n| i32::try_from(n).ok());
            }
            EnginePar::ReleaseTrigger => return Some(i32::from(g.release_trigger)),
            EnginePar::RouteIntensity => setting(&SQUARE, f64::from(route()?.abs())),
            EnginePar::RouteDepth => setting(&SIGNED_CUBE, f64::from(route()?)),
            _ => match get_amp_stage(&g.envelope, par, self.rate) {
                Some(v) => v,
                None => return get_mod_par(g, par, slot, generic),
            },
        };
        Some((x * 1e6).round() as i32)
    }

    pub(crate) fn set_route_amount(&mut self, key: i32, micros: i32) {
        let v = micros as f32 / 1e6;
        let (mut one, mut many) = (None, false);
        for (g, m) in self.route_tags.of(key) {
            let Some(m) = self.groups.get_mut(g).and_then(|g| g.mods.get_mut(m)) else {
                continue;
            };
            let mut r = m.route;
            let set = match r.target {
                ir::ParamAddr::Pitch => {
                    r.span = v;
                    true
                }
                ir::ParamAddr::EqBandGain { .. }
                | ir::ParamAddr::EffectParam { .. }
                | ir::ParamAddr::LoopShift { .. }
                | ir::ParamAddr::LfoParam {
                    param: ir::LfoParam::Phase,
                    ..
                } => false,
                _ if has_depth(&r) => {
                    r.depth = v;
                    true
                }
                _ => false,
            };
            m.route = r;
            if set {
                many |= one.is_some_and(|o| o != g);
                one = Some(g);
            }
        }
        if let Some(g) = one {
            self.routes_moved = Some(match self.routes_moved {
                Some((first, others)) => (first, others || many || first != g),
                None => (g, many),
            });
        }
    }

    pub(crate) fn refresh_moved_routes(&mut self) {
        match self.routes_moved.take() {
            Some((_, true)) => self.refresh_all(None),
            Some((g, false)) => self.refresh_voices(None, |_, zone| zone.group as usize == g),
            None => {}
        }
    }

    /// Applies `set_engine_par(par, value, group, slot)`. Returns whether it changed engine state.
    pub(crate) fn set_engine_par(
        &mut self,
        par: i32,
        value: i32,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let generic = self.send_generic(par, group, generic);
        if self.absent(par, group, slot, generic)
            || !self
                .script()
                .is_none_or(|s| s.module_pars.takes(par, value))
        {
            return false;
        }
        let Some(par) = self.engine_par(par) else {
            return false;
        };
        match par {
            EnginePar::Opaque(name) => return self.hold(name, value, group, slot, generic),
            EnginePar::GroupHeld { key, set } => {
                let held = self.group_mut(group).and_then(|g| {
                    let at = g.held.iter().position(|h| group_held_at(h, key, slot))?;
                    g.held.get_mut(at)
                });
                if let (Some(h), Some(v)) = (held, set.apply(value)) {
                    h.2 = v;
                }
                return true;
            }
            EnginePar::OutputChannel => return self.set_output_channel(value, group, generic),
            _ => {}
        }
        if self.set_level(par, value, group, generic)
            || self.set_knob(par, value, group, slot, generic)
            || (par == EnginePar::EffectSubtype && self.set_shape(value, group, slot, generic))
            || self.set_effect(par, value, group, slot, generic)
            || self.set_reverb(par, value, group, slot, generic)
            || (par == EnginePar::ReverbNetwork
                && self.set_reverb_network(value, group, slot, generic))
        {
            return true;
        }
        let x = f64::from(value.clamp(0, 1_000_000)) / 1e6;
        let needs_unit = matches!(
            par,
            EnginePar::LfoUnit | EnginePar::LfoDelayUnit | EnginePar::GlideCoefUnit
        ) || par.env_unit_index().is_some();
        let unit = needs_unit
            .then(|| self.script_table(value, |s| &s.lfo_units))
            .flatten();
        let mode = matches!(par, EnginePar::WarpMode(_))
            .then(|| self.script_table(value, |s| &s.warp_modes))
            .flatten();
        let kind = (par == EnginePar::ModOscKind)
            .then(|| self.script_table(value, |s| &s.mod_kinds))
            .flatten();
        let tempo = self.tempo;
        let Some(g) = self.group_mut(group) else {
            return false;
        };
        let set = if let Some(handled) = set_sym_group_par(g, par, slot, value, x) {
            handled
        } else {
            match par {
                EnginePar::RouteIntensity | EnginePar::RouteDepth => {
                    let is_intensity = par == EnginePar::RouteIntensity;
                    let mag = if is_intensity {
                        SQUARE.eval_f64(x)
                    } else {
                        SIGNED_CUBE.eval_f64(x)
                    } as f32;
                    let saved = uncarried(g, slot, generic)
                        .map(|d| *d = if is_intensity { d.signum() * mag } else { mag });
                    match g.mod_mut(slot, generic) {
                        Some(m) => {
                            let mut r = m.route;
                            let depth = if is_intensity {
                                signed(&r).unwrap_or(1.0).signum() * mag
                            } else {
                                mag
                            };
                            let set = set_signed(&mut r, depth);
                            m.route = r;
                            set
                        }
                        None => saved.is_some(),
                    }
                }
                EnginePar::ModOscKind => g
                    .wavetable
                    .as_mut()
                    .zip(kind)
                    .map(|(t, k)| t.modosc.kind = k)
                    .is_some(),
                EnginePar::WarpMode(n) => g
                    .wavetable
                    .as_mut()
                    .and_then(|t| t.warps.get_mut(usize::from(n)))
                    .zip(mode)
                    .map(|(w, (shape, shaper))| (w.shape, w.shaper) = (shape, shaper))
                    .is_some(),
                EnginePar::LfoUnit => match (unit, g.lfo_mut(slot)) {
                    (Some(unit), Some(l)) => {
                        l.rate = in_unit(l.rate, unit, tempo);
                        true
                    }
                    _ => false,
                },
                EnginePar::LfoDelayUnit => {
                    let Some(l) = g.lfo_mut(slot) else {
                        return false;
                    };
                    if let Some(u) = unit {
                        if let Some(ms) = sync_ms(u, tempo) {
                            l.fade_ms = ms.min(10_002.0);
                        }
                        if let Some(sync) = g.mod_sync.slot_mut(slot) {
                            sync.lfo_delay_unit = value as u8;
                        }
                    }
                    true
                }
                EnginePar::GlideCoefUnit => g.glide.as_mut().is_some_and(|gl| {
                    if let Some(u) = unit {
                        g.mod_sync.glide_unit = value as u8;
                        if let Some(ms) = sync_ms(u, tempo) {
                            gl.seconds = ms / 1000.0;
                        }
                    }
                    true
                }),
                EnginePar::IntModType => true,
                EnginePar::IntModSubtype => set_mod_subtype(g, slot, value),
                _ => return self.set_mod_or_envelope(par, value, x, unit, group, slot, generic),
            }
        };
        if set && let Ok(g) = u32::try_from(group) {
            self.refresh_voices(None, |_, zone| zone.group == g);
        }
        set
    }

    fn output_channel(&self, group: i32, generic: i32) -> Option<i32> {
        let Ok(g) = usize::try_from(group) else {
            return self.plan.bus_output_par(generic);
        };
        match self.groups.get(g)?.bus {
            0 => Some(-1),
            bus => i32::try_from(bus).ok()?.checked_add(BUS_OFFSET - 1),
        }
    }

    fn set_output_channel(&mut self, value: i32, group: i32, generic: i32) -> bool {
        let bus = match value {
            v if v >= BUS_OFFSET => usize::try_from(v - (BUS_OFFSET - 1))
                .ok()
                .filter(|&b| b < self.buses.len()),
            -1.. => Some(0),
            _ => None,
        };
        let Ok(g) = usize::try_from(group) else {
            return self.building
                && std::sync::Arc::make_mut(&mut self.plan).route_bus(value, generic);
        };
        match (bus, self.groups.get_mut(g)) {
            (Some(bus), Some(g)) => {
                g.bus = bus;
                true
            }
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn set_mod_or_envelope(
        &mut self,
        par: EnginePar,
        value: i32,
        x: f64,
        unit: Option<ir::Rate>,
        group: i32,
        slot: i32,
        generic: i32,
    ) -> bool {
        let (rate, tempo) = (self.rate, self.tempo);
        if matches!(
            par,
            EnginePar::FollowerAttack | EnginePar::FollowerRelease | EnginePar::FollowerGainBoost
        ) {
            let Ok(g_idx) = usize::try_from(group) else {
                return false;
            };
            let Some(g) = self.groups.get_mut(g_idx) else {
                return false;
            };
            let Some(idx) = g.follower_index(slot) else {
                return false;
            };
            let Some(f) = g.followers.get_mut(idx) else {
                return false;
            };
            if !set_follower_par(f, par, x) {
                return false;
            }
            let u = *f;
            if let Some(live) = self.followers.get_mut(g_idx).and_then(|fs| fs.get_mut(idx)) {
                live.set(kontra_dsp::dynamics::EnvelopeFollowerSettings {
                    attack_ms: u.attack_ms,
                    release_ms: u.release_ms,
                    adaption_ms: u.adaption_ms,
                    gain_db: u.gain_db,
                });
            }
            return true;
        }
        let Some(g) = self.group_mut(group) else {
            return false;
        };
        if let Some(handled) = set_mod_par(g, par, value, x, unit, rate, tempo, slot, generic) {
            if handled && let Ok(gid) = u32::try_from(group) {
                if par == EnginePar::EnvAhd || par.env_unit_index().is_some() {
                    self.refresh_group_envelopes(gid);
                } else {
                    self.refresh_voices(None, |_, zone| zone.group == gid);
                }
            }
            return handled;
        }
        let mut updated = false;
        if let (Some((i, stage)), Some(stages)) =
            (stage_point(par), routed_envelope(g, slot).map(|e| e.stages))
        {
            if !stages {
                return true;
            }
            if let Some(p) = routed_index(g, slot)
                .and_then(|n| g.envelopes.get_mut(n))
                .and_then(|e| e.points.get_mut(i))
            {
                match par {
                    EnginePar::Sustain => p.level = CUBE.eval_f64(x) as f32,
                    EnginePar::AttackCurve => p.curve = attack_shape(x),
                    _ => p.ms = stage.eval_f64(x) as f32,
                }
                updated = true;
            }
        }
        if !is_amp_slot(g, slot) || !set_amp_stage(&mut g.envelope, par, x, rate) {
            return updated;
        }
        if let Ok(group_id) = u32::try_from(group) {
            self.refresh_group_envelopes(group_id);
        }
        true
    }

    fn refresh_group_envelopes(&mut self, group_id: u32) {
        for i in 0..self.voices.len() {
            let target = self.voices.get(i).and_then(|slot| {
                let zone = slot
                    .voice
                    .is_active()
                    .then(|| self.plan.zones.get(slot.zone))
                    .flatten()?;
                let n = (zone.group == group_id)
                    .then(|| slot.note.and_then(|note| self.notes.get(note)))
                    .flatten()?;
                Some(self.envelope(zone, n, crate::modulators::Age::at_start(slot.start_frame)))
            });
            if let (Some(env), Some(slot)) = (target, self.voices.get_mut(i)) {
                slot.voice.update_envelope(env);
            }
        }
    }

    pub(crate) fn set_amp_envelope(
        &mut self,
        group: i32,
        [
            attack,
            hold,
            decay,
            sustain,
            release,
            attack_shape,
            fall_shape,
            delay,
        ]: [f32; 8],
    ) -> bool {
        let rate = f64::from(self.rate);
        let Some(g) = self.group_mut(group) else {
            return false;
        };
        let frames = |s: f32| (f64::from(s.max(0.0)) * rate).round() as u32;
        g.envelope = Ahdsr {
            attack: frames(attack),
            hold: frames(hold),
            decay: frames(decay),
            sustain: sustain.clamp(0.0, 1.0),
            release: frames(release).max(1),
            attack_shape,
            decay_shape: fall_shape,
            release_shape: fall_shape,
            delay: frames(delay),
            lag: 0,
            ..g.envelope
        };
        true
    }

    pub(crate) fn set_envelope_point(
        &mut self,
        group: i32,
        index: i32,
        point: i32,
        to: ir::Breakpoint,
    ) -> bool {
        let Some(p) = self
            .group_mut(group)
            .and_then(|g| g.envelopes.get_mut(usize::try_from(index).ok()?))
            .and_then(|e| e.points.get_mut(usize::try_from(point).ok()?))
        else {
            return false;
        };
        *p = ir::Breakpoint {
            ms: to.ms.max(0.0),
            level: to.level,
            curve: to.curve,
        };
        true
    }

    pub(crate) fn set_lfo(
        &mut self,
        group: i32,
        index: i32,
        wave: Option<ir::Wave>,
        rate: Option<ir::Rate>,
        clock: Option<ir::Clock>,
    ) -> bool {
        let Some(lfo) = self
            .group_mut(group)
            .and_then(|g| g.lfos.get_mut(usize::try_from(index).ok()?))
        else {
            return false;
        };
        if let Some(wave) = wave {
            lfo.wave = wave;
        }
        if let Some(rate) =
            rate.filter(|r| matches!(r, ir::Rate::Hz(x) | ir::Rate::Beats(x) if *x > 0.0))
        {
            lfo.rate = rate;
        }
        if let Some(clock) = clock {
            lfo.clock = clock;
        }
        true
    }

    pub(crate) fn set_controller(&mut self, controller: i32, value: i32) {
        let Ok(cc) = u8::try_from(controller) else {
            return;
        };
        if self.running.is(Kind::Controller) && self.running.controller() == cc {
            self.running.set_own = true;
        }
        if cc == crate::midi::VCC_PITCH_BEND {
            let bend = value.clamp(-8192, 8191) as f32 / 8192.0;
            for ch in (0u8..).take(kontra_behaviour::CHANNELS) {
                self.behaviour.set_bend(ch, bend);
            }
            self.refresh_all(None);
            return;
        }
        let Ok(value) = u8::try_from(value.clamp(0, 127)) else {
            return;
        };
        for ch in self.cc_values.iter_mut() {
            if let Some(v) = ch.get_mut(usize::from(cc)) {
                *v = value;
            }
        }
        for (slot, script) in (0u8..).zip(&self.plan.scripts) {
            for link in script.links.iter().filter(|l| l.cc == cc) {
                if self.linked.len() < self.linked.capacity() {
                    self.linked.push_back((slot, link.id, link.value(value)));
                } else {
                    self.stats.events_refused += 1;
                }
            }
        }
        if cc == crate::midi::VCC_MONO_AT {
            for ch in (0u8..).take(kontra_behaviour::CHANNELS) {
                self.behaviour.set_pressure(ch, value);
            }
            self.refresh_all(None);
        } else if cc < 128 {
            for ch in (0u8..).take(kontra_behaviour::CHANNELS) {
                self.behaviour.set_cc(ch, cc, value);
            }
            self.refresh_all(Some(cc));
        }
    }

    pub(crate) fn refresh_all(&mut self, cc: Option<u8>) {
        self.refresh_voices(cc, |_, _| true);
    }
}

fn uncarried(g: &mut Group, slot: i32, target: i32) -> Option<&mut f32> {
    let r = g.routes.iter_mut().find(|r| i32::from(r.slot) == slot)?;
    r.depths.get_mut(usize::try_from(target.max(0)).ok()?)
}

fn in_unit(rate: ir::Rate, unit: ir::Rate, tempo: f32) -> ir::Rate {
    let sec_per_beat = 60.0 / tempo.clamp(1.0, 999.0);
    let seconds = match rate {
        ir::Rate::Hz(hz) => 1.0 / hz.max(1e-3),
        ir::Rate::Beats(beats) => beats * sec_per_beat,
        ir::Rate::Steps { beats, count } => beats * count * sec_per_beat,
    };
    match (unit, rate) {
        (ir::Rate::Hz(_), ir::Rate::Hz(_)) => rate,
        (ir::Rate::Hz(_), _) => ir::Rate::Hz(1.0 / seconds),
        (ir::Rate::Steps { beats, .. }, ir::Rate::Steps { count, .. }) => {
            ir::Rate::Steps { beats, count }
        }
        (ir::Rate::Steps { beats, .. } | ir::Rate::Beats(beats), _) => ir::Rate::Steps {
            beats,
            count: (seconds / (beats * sec_per_beat)).round().max(1.0),
        },
    }
}

fn group_held_at(h: &(i8, u32, i32), key: u32, slot: i32) -> bool {
    h.1 == key && (h.0 == -1 || i32::from(h.0) == slot)
}

fn group_held(held: &[(i8, u32, i32)], key: u32, slot: i32) -> Option<&(i8, u32, i32)> {
    held.iter().find(|h| group_held_at(h, key, slot))
}

fn slot_at(group: i32, slot: i32, generic: i32) -> Option<(ir::RackAt, u8)> {
    Some((
        crate::knobs::rack_at(group, generic)?,
        u8::try_from(slot).ok()?,
    ))
}

pub(crate) fn placed(at: i32, index: i32) -> (i32, i32) {
    match at {
        0 => (index, -1),
        1 => (-1, (BUS_OFFSET - 1).saturating_add(index)),
        _ => (-1, 1),
    }
}

fn sync_ms(unit: ir::Rate, tempo: f32) -> Option<f32> {
    let ms_per_beat = 60_000.0 / tempo.clamp(1.0, 999.0);
    match unit {
        ir::Rate::Steps { beats, count } => Some(beats * count * ms_per_beat),
        ir::Rate::Beats(beats) => Some(beats * ms_per_beat),
        ir::Rate::Hz(_) => None,
    }
}

mod mod_pars;
use mod_pars::{get_mod_par, is_amp_slot, set_follower_par, set_mod_par, set_mod_subtype};

#[cfg(test)]
mod tests {
    use kontra_ir as ir;

    use super::in_unit;

    #[test]
    fn kt13f_lfo_unit_conversion_uses_host_tempo_not_hardcoded_120_bpm() {
        assert_eq!(
            in_unit(ir::Rate::Beats(1.0), ir::Rate::Hz(1.0), 60.0),
            ir::Rate::Hz(1.0)
        );
        assert_eq!(
            in_unit(ir::Rate::Hz(1.0), ir::Rate::Beats(1.0), 60.0),
            ir::Rate::Steps {
                beats: 1.0,
                count: 1.0
            }
        );
        assert_eq!(
            in_unit(ir::Rate::Beats(1.0), ir::Rate::Hz(1.0), 240.0),
            ir::Rate::Hz(4.0)
        );
        assert_eq!(
            in_unit(ir::Rate::Hz(1.0), ir::Rate::Beats(1.0), 240.0),
            ir::Rate::Steps {
                beats: 1.0,
                count: 4.0
            }
        );
    }
}
