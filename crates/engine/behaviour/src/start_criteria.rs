//! Live per-group start criteria (4 slots per group) and evaluation against
//! [`Behaviour`] controller/key/round-robin state.

use kontra_ir as ir;
use kontra_plan as plan;

use crate::source_mode::held_hash;
use crate::{Behaviour, RrDraw, Step};

const EP: &[u8] = b"$ENGINE_";

pub const KEY_SC_MODE: u32 = held_hash(EP, b"PAR_START_CRITERIA_MODE");
pub const KEY_SC_NEXT_CRIT: u32 = held_hash(EP, b"PAR_START_CRITERIA_NEXT_CRIT");
pub const KEY_SC_KEY_MIN: u32 = held_hash(EP, b"PAR_START_CRITERIA_KEY_MIN");
pub const KEY_SC_KEY_MAX: u32 = held_hash(EP, b"PAR_START_CRITERIA_KEY_MAX");
pub const KEY_SC_CONTROLLER: u32 = held_hash(EP, b"PAR_START_CRITERIA_CONTROLLER");
pub const KEY_SC_CC_MIN: u32 = held_hash(EP, b"PAR_START_CRITERIA_CC_MIN");
pub const KEY_SC_CC_MAX: u32 = held_hash(EP, b"PAR_START_CRITERIA_CC_MAX");
pub const KEY_SC_CYCLE_CLASS: u32 = held_hash(EP, b"PAR_START_CRITERIA_CYCLE_CLASS");
pub const KEY_SC_ZONE_IDX: u32 = held_hash(EP, b"PAR_START_CRITERIA_ZONE_IDX");
pub const KEY_SC_SLICE_IDX: u32 = held_hash(EP, b"PAR_START_CRITERIA_SLICE_IDX");
pub const KEY_SC_SEQ_ONLY: u32 = held_hash(EP, b"PAR_START_CRITERIA_SEQ_ONLY");

/// Returns the held-parameter FNV key for a start-criterion parameter.
#[must_use]
pub const fn start_criteria_key(sc: ir::StartCriteriaPar) -> u32 {
    match sc {
        ir::StartCriteriaPar::Mode => KEY_SC_MODE,
        ir::StartCriteriaPar::NextCrit => KEY_SC_NEXT_CRIT,
        ir::StartCriteriaPar::KeyMin => KEY_SC_KEY_MIN,
        ir::StartCriteriaPar::KeyMax => KEY_SC_KEY_MAX,
        ir::StartCriteriaPar::Controller => KEY_SC_CONTROLLER,
        ir::StartCriteriaPar::CcMin => KEY_SC_CC_MIN,
        ir::StartCriteriaPar::CcMax => KEY_SC_CC_MAX,
        ir::StartCriteriaPar::CycleClass => KEY_SC_CYCLE_CLASS,
        ir::StartCriteriaPar::ZoneIdx => KEY_SC_ZONE_IDX,
        ir::StartCriteriaPar::SliceIdx => KEY_SC_SLICE_IDX,
        ir::StartCriteriaPar::SeqOnly => KEY_SC_SEQ_ONLY,
    }
}

/// Live group start criterion (4 slots per group).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartCriterion {
    pub mode: i32,
    pub next_crit: i32,
    pub key_min: i32,
    pub key_max: i32,
    pub controller: i32,
    pub cc_min: i32,
    pub cc_max: i32,
    pub cycle_class: i32,
    pub zone_idx: i32,
    pub slice_idx: i32,
    pub seq_only: i32,
}

impl Default for StartCriterion {
    fn default() -> Self {
        Self {
            mode: 0,
            next_crit: 0,
            key_min: 24,
            key_max: 24,
            controller: 1,
            cc_min: 0,
            cc_max: 64,
            cycle_class: 0,
            zone_idx: -1,
            slice_idx: -1,
            seq_only: 0,
        }
    }
}

impl StartCriterion {
    #[must_use]
    pub fn from_held(held: &[(i8, u32, i32)], slot: i8) -> Self {
        let mut c = Self::default();
        let get = |k: u32, default: i32| {
            held.iter()
                .find(|h| h.0 == slot && h.1 == k)
                .map_or(default, |h| h.2)
        };
        c.mode = get(KEY_SC_MODE, c.mode);
        c.next_crit = get(KEY_SC_NEXT_CRIT, c.next_crit);
        c.key_min = get(KEY_SC_KEY_MIN, c.key_min);
        c.key_max = get(KEY_SC_KEY_MAX, c.key_max);
        c.controller = get(KEY_SC_CONTROLLER, c.controller);
        c.cc_min = get(KEY_SC_CC_MIN, c.cc_min);
        c.cc_max = get(KEY_SC_CC_MAX, c.cc_max);
        c.cycle_class = get(KEY_SC_CYCLE_CLASS, c.cycle_class);
        c.zone_idx = get(KEY_SC_ZONE_IDX, c.zone_idx);
        c.slice_idx = get(KEY_SC_SLICE_IDX, c.slice_idx);
        c.seq_only = get(KEY_SC_SEQ_ONLY, c.seq_only);
        c
    }

    #[must_use]
    pub const fn get(self, par: ir::StartCriteriaPar) -> i32 {
        match par {
            ir::StartCriteriaPar::Mode => self.mode,
            ir::StartCriteriaPar::NextCrit => self.next_crit,
            ir::StartCriteriaPar::KeyMin => self.key_min,
            ir::StartCriteriaPar::KeyMax => self.key_max,
            ir::StartCriteriaPar::Controller => self.controller,
            ir::StartCriteriaPar::CcMin => self.cc_min,
            ir::StartCriteriaPar::CcMax => self.cc_max,
            ir::StartCriteriaPar::CycleClass => self.cycle_class,
            ir::StartCriteriaPar::ZoneIdx => self.zone_idx,
            ir::StartCriteriaPar::SliceIdx => self.slice_idx,
            ir::StartCriteriaPar::SeqOnly => self.seq_only,
        }
    }

    pub fn set(&mut self, par: ir::StartCriteriaPar, value: i32) {
        match par {
            ir::StartCriteriaPar::Mode => self.mode = value.clamp(0, 4),
            ir::StartCriteriaPar::NextCrit => self.next_crit = value.clamp(0, 2),
            ir::StartCriteriaPar::KeyMin => self.key_min = value.clamp(0, 127),
            ir::StartCriteriaPar::KeyMax => self.key_max = value.clamp(0, 127),
            ir::StartCriteriaPar::Controller => self.controller = value.clamp(0, 127),
            ir::StartCriteriaPar::CcMin => self.cc_min = value.clamp(0, 127),
            ir::StartCriteriaPar::CcMax => self.cc_max = value.clamp(0, 127),
            ir::StartCriteriaPar::CycleClass => self.cycle_class = value.max(0),
            ir::StartCriteriaPar::ZoneIdx => self.zone_idx = value.max(-1),
            ir::StartCriteriaPar::SliceIdx => self.slice_idx = value.max(-1),
            ir::StartCriteriaPar::SeqOnly => self.seq_only = i32::from(value != 0),
        }
    }
}

/// Evaluates up to 4 live `StartCriterion` slots for a group note-on using
/// unified join precedence (`AND` / `AND NOT` tighter than `OR`, matching
/// [`Behaviour::starts_with_atoms`]) and instrument-wide round-robin length `rr_length`.
#[allow(clippy::too_many_arguments)]
pub fn eval_group_criteria(
    behaviour: &mut Behaviour,
    criteria: &[StartCriterion; 4],
    group: u32,
    zone_index: usize,
    zone_slices: i32,
    rr_length: u8,
    (channel, note_key, now_us): (u8, u8, u64),
    draw: RrDraw,
    step: Step,
    held_in_range: impl Fn(u8, u8) -> bool,
) -> bool {
    let mut join = ir::Join::And;
    let mut has_any = false;
    let mut any_term_ok = false;
    let mut term_ok = true;

    for c in criteria {
        let mut has_cond = false;
        let mut ok = true;
        if c.zone_idx >= 0 {
            has_cond = true;
            ok &= c.zone_idx == zone_index as i32;
        }
        if c.slice_idx >= 0 {
            has_cond = true;
            ok &= c.slice_idx < zone_slices;
        }
        match c.mode {
            1 => {
                has_cond = true;
                let lo = c.key_min.clamp(0, 127) as u8;
                let hi = c.key_max.clamp(0, 127) as u8;
                ok &= behaviour.keyswitch.is_some_and(|k| (lo..=hi).contains(&k))
                    || held_in_range(lo, hi);
            }
            2 => {
                has_cond = true;
                let atom = [(
                    ir::Join::And,
                    plan::Atom::Cc(
                        c.controller.clamp(0, 127) as u8,
                        c.cc_min.clamp(0, 127) as u8..=c.cc_max.clamp(0, 127) as u8,
                    ),
                )];
                ok &= behaviour.starts_with_atoms(
                    group,
                    &atom,
                    (channel, note_key, now_us),
                    draw,
                    step,
                );
            }
            3 | 4 => {
                has_cond = true;
                let pos = c.cycle_class.clamp(0, 254) as u8;
                let atom = [(
                    ir::Join::And,
                    plan::Atom::RoundRobin(plan::RoundRobin {
                        counter: plan::RrCounter::Global,
                        position: pos,
                        length: rr_length.max(pos.saturating_add(1)).max(2),
                        random: c.mode == 4,
                        no_repeat: false,
                        release_redraws: false,
                    }),
                )];
                ok &= behaviour.starts_with_atoms(
                    group,
                    &atom,
                    (channel, note_key, now_us),
                    draw,
                    step,
                );
            }
            _ if c.seq_only != 0 => {
                has_cond = true;
                let atom = [(ir::Join::And, plan::Atom::SequencerOnly)];
                ok &= behaviour.starts_with_atoms(
                    group,
                    &atom,
                    (channel, note_key, now_us),
                    draw,
                    step,
                );
            }
            _ => {}
        }

        if has_cond {
            if !has_any {
                has_any = true;
                term_ok = ok;
            } else {
                match join {
                    ir::Join::Or => {
                        any_term_ok |= term_ok;
                        term_ok = ok;
                    }
                    ir::Join::AndNot => term_ok &= !ok,
                    ir::Join::And => term_ok &= ok,
                }
            }
        }
        join = match c.next_crit {
            1 => ir::Join::AndNot,
            2 => ir::Join::Or,
            _ => ir::Join::And,
        };
    }

    !has_any || any_term_ok || term_ok
}
