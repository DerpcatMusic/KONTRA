//! Auxiliary runtime state for script commands, control bindings, aux levels,
//! group parameters, and live start criteria. Zero audio-thread allocations.

use kontra_ir as ir;
use kontra_plan as plan;

use crate::k8_tools::{LeapRuntime, ToolsChain};
use crate::microtuning::MicrotuningTable;
use crate::nks_nav::NksNavState;
use crate::start_criteria::StartCriterion;

pub const AUX_CHANNELS: usize = 4;
const MAX_CONTROL_BINDINGS: usize = 2048;
const MAX_WATCH_ENTRIES: usize = 256;
const MAX_SELECTED_ZONES: usize = 64;
const MAX_NON_TERM: usize = 32;

/// Fixed-capacity inline ASCII/UTF-8 text buffer (zero heap allocations).
#[derive(Clone, Copy, Debug)]
pub struct InlineText<const N: usize> {
    buf: [u8; N],
    len: u16,
}

impl<const N: usize> Default for InlineText<N> {
    fn default() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }
}

impl<const N: usize> InlineText<N> {
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            buf: [0; N],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        let n = usize::from(self.len).min(N);
        self.buf
            .get(..n)
            .and_then(|b| std::str::from_utf8(b).ok())
            .unwrap_or("")
    }

    pub fn set(&mut self, s: &str) {
        let mut n = s.len().min(N);
        while n > 0 && !s.is_char_boundary(n) {
            n -= 1;
        }
        if let (Some(dst), Some(src)) = (self.buf.get_mut(..n), s.as_bytes().get(..n)) {
            dst.copy_from_slice(src);
            self.len = n as u16;
        }
    }
}

/// Consolidated per-engine script/parameter runtime state (pre-allocated at construction).
pub struct ScriptExtras {
    pub group_start_criteria: Box<[([StartCriterion; 4], bool)]>,
    pub group_speed_unit: Box<[u8]>,
    pub group_speed_unit_dirty: Box<[bool]>,
    pub group_dynamics: Box<[Option<f32>]>,
    pub aux_levels: [f32; AUX_CHANNELS],
    pub aux_level_set: [bool; AUX_CHANNELS],
    pub no_machine_events: Vec<i32>,
    pub exposed_controls: bool,
    pub inst_icon_hidden: bool,
    pub map_editor_event_color: i32,
    pub library_tab_requested: bool,
    pub non_terminating_cos: Vec<u32>,
    pub selected_zones: Vec<i32>,
    pub watch_log: Vec<(u8, i32, i64)>,
    pub async_str_value: InlineText<256>,
    pub control_keys: Vec<(u8, i32, i32)>,
    pub control_wavetables: Vec<(u8, i32, i32)>,
    pub control_identifiers: Vec<(u8, i32, InlineText<64>)>,
    pub last_key_control_id: Option<(u8, i32)>,
    /// NKS2 navigation pages, banks, and slot bindings.
    pub nks_nav: NksNavState,
    /// Pending `load_komplete_ui(path)` request recorded from scripts.
    pub komplete_ui_request: InlineText<256>,
    pub komplete_ui_generation: u32,
    /// Pending `load_native_ui(path)` request recorded from scripts.
    pub native_ui_request: InlineText<256>,
    pub native_ui_generation: u32,
    /// Master Editor Microtuning / Scala `.scl` + `.kbm` tuning table.
    pub microtuning: MicrotuningTable,
    /// MIDI Tools chain (Chords, Phrases/Arp, Transpose/Quantize).
    pub tools_chain: ToolsChain,
    /// Leap (`.nkl`) loop-kit & performance FX runtime.
    pub leap: LeapRuntime,
}

impl ScriptExtras {
    #[must_use]
    pub fn new(groups: usize, plan_groups: &[plan::Group]) -> Self {
        let mut group_speed_unit = vec![0; groups].into_boxed_slice();
        let group_start_criteria = group_speed_unit
            .iter_mut()
            .enumerate()
            .map(|(gi, speed_unit)| {
                let held = plan_groups.get(gi).map_or(&[][..], |g| g.held.as_slice());
                let key = ir::held_key("$ENGINE_PAR_SPEED_UNIT");
                if let Some(unit) = crate::mod_pars::group_held(held, key, -1)
                    .and_then(|h| u8::try_from(h.2).ok())
                    .filter(|&u| {
                        u == crate::source_mode::SPEED_UNIT_ZONE
                            || crate::source_mode::speed_unit_beats(u).is_some()
                    })
                {
                    *speed_unit = unit;
                }
                (
                    std::array::from_fn(|slot| StartCriterion::from_held(held, slot as i8)),
                    false,
                )
            })
            .collect();
        Self {
            group_start_criteria,
            group_speed_unit,
            group_speed_unit_dirty: vec![false; groups].into_boxed_slice(),
            group_dynamics: vec![None; groups].into_boxed_slice(),
            aux_levels: [1.0; AUX_CHANNELS],
            aux_level_set: [false; AUX_CHANNELS],
            no_machine_events: Vec::with_capacity(MAX_NON_TERM),
            exposed_controls: false,
            inst_icon_hidden: false,
            map_editor_event_color: 0,
            library_tab_requested: false,
            non_terminating_cos: Vec::with_capacity(MAX_NON_TERM),
            selected_zones: Vec::with_capacity(MAX_SELECTED_ZONES),
            watch_log: Vec::with_capacity(MAX_WATCH_ENTRIES),
            async_str_value: InlineText::default(),
            control_keys: Vec::with_capacity(MAX_CONTROL_BINDINGS),
            control_wavetables: Vec::with_capacity(MAX_CONTROL_BINDINGS),
            control_identifiers: Vec::with_capacity(MAX_CONTROL_BINDINGS),
            last_key_control_id: None,
            nks_nav: NksNavState::new(),
            komplete_ui_request: InlineText::empty(),
            komplete_ui_generation: 0,
            native_ui_request: InlineText::empty(),
            native_ui_generation: 0,
            microtuning: MicrotuningTable::standard_12tet(),
            tools_chain: ToolsChain::new(),
            leap: LeapRuntime::new(),
        }
    }

    /// Records a `load_komplete_ui(path)` request from a script (zero heap allocation).
    pub fn request_komplete_ui(&mut self, path: &str) {
        self.komplete_ui_request.set(path);
        self.komplete_ui_generation = self.komplete_ui_generation.wrapping_add(1);
    }

    /// Records a `load_native_ui(path)` request from a script (zero heap allocation).
    pub fn request_native_ui(&mut self, path: &str) {
        self.native_ui_request.set(path);
        self.native_ui_generation = self.native_ui_generation.wrapping_add(1);
    }

    /// True when either MIDI Tools or Leap loop/FX mapping is active.
    #[must_use]
    pub fn tools_or_leap_active(&self) -> bool {
        self.tools_chain.is_active() || self.leap.active
    }

    pub fn set_selected_zones(&mut self, zones: &[i32]) {
        self.selected_zones.clear();
        for &z in zones.iter().take(self.selected_zones.capacity()) {
            self.selected_zones.push(z);
        }
    }

    pub fn push_watch(&mut self, slot: u8, id_or_idx: i32, value: i64) {
        if self.watch_log.len() < self.watch_log.capacity() {
            self.watch_log.push((slot, id_or_idx, value));
        }
    }

    pub fn mark_non_terminating(&mut self, co_raw: u32) {
        if !self.non_terminating_cos.contains(&co_raw)
            && self.non_terminating_cos.len() < self.non_terminating_cos.capacity()
        {
            self.non_terminating_cos.push(co_raw);
        }
    }

    #[must_use]
    pub fn is_non_terminating(&self, co_raw: u32) -> bool {
        self.non_terminating_cos.contains(&co_raw)
    }

    pub fn clear_non_terminating(&mut self, co_raw: u32) {
        if let Some(pos) = self.non_terminating_cos.iter().position(|&c| c == co_raw) {
            self.non_terminating_cos.swap_remove(pos);
        }
    }

    pub fn mark_no_machine_event(&mut self, event_id: i32) {
        if event_id <= 0 || self.no_machine_events.contains(&event_id) {
            return;
        }
        if self.no_machine_events.len() == self.no_machine_events.capacity() {
            self.no_machine_events.remove(0);
        }
        self.no_machine_events.push(event_id);
    }

    #[must_use]
    pub fn is_no_machine_event(&self, event_id: i32) -> bool {
        event_id > 0 && self.no_machine_events.contains(&event_id)
    }

    #[must_use]
    pub fn max_rr_length(&self) -> u8 {
        let mut max_pos = 1u8;
        for (slots, active) in &self.group_start_criteria {
            if !*active {
                continue;
            }
            for c in slots {
                if c.mode == 3 || c.mode == 4 {
                    max_pos = max_pos.max(c.cycle_class.clamp(0, 254) as u8);
                }
            }
        }
        max_pos.saturating_add(1).max(2)
    }

    pub fn set_control_key(&mut self, slot: u8, id: i32, key: i32) {
        let key = key.clamp(-1, 127);
        if let Some(e) = self
            .control_keys
            .iter_mut()
            .find(|e| e.0 == slot && e.1 == id)
        {
            e.2 = key;
        } else if self.control_keys.len() < self.control_keys.capacity() {
            self.control_keys.push((slot, id, key));
        }
    }

    #[must_use]
    pub fn control_key(&self, slot: u8, id: i32) -> Option<i32> {
        self.control_keys
            .iter()
            .find(|e| e.0 == slot && e.1 == id)
            .map(|e| e.2)
    }

    pub fn trigger_control_key(&mut self, key: u8) {
        if let Some(&(slot, id, _)) = self.control_keys.iter().find(|e| e.2 == i32::from(key)) {
            self.last_key_control_id = Some((slot, id));
        }
    }

    pub fn set_control_wavetable(&mut self, slot: u8, id: i32, group: i32) {
        let group = group.max(-1);
        if let Some(e) = self
            .control_wavetables
            .iter_mut()
            .find(|e| e.0 == slot && e.1 == id)
        {
            e.2 = group;
        } else if self.control_wavetables.len() < self.control_wavetables.capacity() {
            self.control_wavetables.push((slot, id, group));
        }
    }

    #[must_use]
    pub fn control_wavetable_group(&self, slot: u8, id: i32) -> Option<i32> {
        self.control_wavetables
            .iter()
            .find(|e| e.0 == slot && e.1 == id)
            .map(|e| e.2)
    }

    pub fn set_control_identifier(&mut self, slot: u8, id: i32, ident: &str) {
        let mut t = InlineText::<64>::default();
        t.set(ident);
        if let Some(e) = self
            .control_identifiers
            .iter_mut()
            .find(|e| e.0 == slot && e.1 == id)
        {
            e.2 = t;
        } else if self.control_identifiers.len() < self.control_identifiers.capacity() {
            self.control_identifiers.push((slot, id, t));
        }
    }

    #[must_use]
    pub fn find_control_by_identifier(&self, slot: u8, ident: &str) -> Option<i32> {
        self.control_identifiers
            .iter()
            .find(|e| e.0 == slot && e.2.as_str() == ident)
            .map(|e| e.1)
    }

    pub fn get_start_criterion(
        &self,
        group: usize,
        slot: i32,
        sc: ir::StartCriteriaPar,
        held: Option<&[(i8, u32, i32)]>,
    ) -> Option<i32> {
        if !(0..4).contains(&slot) {
            return Some(0);
        }
        let key = crate::start_criteria::start_criteria_key(sc);
        if let Some(h) =
            held.and_then(|hs| hs.iter().find(|h| i32::from(h.0) == slot && h.1 == key))
        {
            return Some(h.2);
        }
        self.group_start_criteria
            .get(group)
            .and_then(|(arr, _)| arr.get(slot as usize))
            .map(|c| c.get(sc))
    }

    pub fn set_start_criterion(
        &mut self,
        group: usize,
        slot: i32,
        sc: ir::StartCriteriaPar,
        value: i32,
        orig_held: &[(i8, u32, i32)],
    ) -> bool {
        if !(0..4).contains(&slot) {
            return false;
        }
        let key = crate::start_criteria::start_criteria_key(sc);
        if orig_held
            .iter()
            .any(|h| i32::from(h.0) == slot && h.1 == key)
        {
            return true;
        }
        let Some((arr, mutated)) = self.group_start_criteria.get_mut(group) else {
            return false;
        };
        if let Some(c) = arr.get_mut(slot as usize) {
            c.set(sc, value);
            *mutated = true;
            true
        } else {
            false
        }
    }
}

/// Computes the 12-semitone scale-membership mask (`bit pc` set when in scale)
/// for a global `(key, scale)` setting.
#[must_use]
pub fn global_scale_mask(key: i32, scale: i32) -> [i32; 12] {
    let intervals: &[usize] = match scale {
        0 => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        1 => &[0, 2, 4, 5, 7, 9, 11],
        2 => &[0, 2, 3, 5, 7, 8, 10],
        3 => &[0, 2, 3, 5, 7, 8, 11],
        4 => &[0, 2, 3, 5, 7, 9, 11],
        5 => &[0, 2, 4, 7, 9],
        6 => &[0, 3, 5, 7, 10],
        7 => &[0, 2, 3, 5, 7, 9, 10],
        8 => &[0, 1, 3, 5, 7, 8, 10],
        9 => &[0, 2, 4, 6, 7, 9, 11],
        10 => &[0, 2, 4, 5, 7, 9, 10],
        11 => &[0, 1, 3, 5, 6, 8, 10],
        12 => &[0, 2, 4, 6, 8, 10],
        _ => &[0, 2, 4, 5, 7, 9, 11],
    };
    let root = key.rem_euclid(12) as usize;
    let mut mask = [0i32; 12];
    for &iv in intervals {
        if let Some(m) = mask.get_mut((root + iv) % 12) {
            *m = 1;
        }
    }
    mask
}

/// Writes selected zone indices (or active fallback zone IDs) into `cells`,
/// terminated by `-1`.
pub fn fill_selected_zones(
    selected: &[i32],
    active_ids: impl Iterator<Item = i64>,
    cells: &mut [i64],
    limit: usize,
) {
    let limit = limit.min(cells.len());
    let mut written = 0usize;
    if !selected.is_empty() {
        for &zid in selected {
            let Some(slot) = cells.get_mut(written).filter(|_| written < limit) else {
                break;
            };
            *slot = i64::from(zid);
            written += 1;
        }
    } else {
        for zid in active_ids {
            if written >= limit {
                break;
            }
            if !cells.get(..written).is_some_and(|s| s.contains(&zid))
                && let Some(slot) = cells.get_mut(written)
            {
                *slot = zid;
                written += 1;
            }
        }
    }
    if written < limit
        && let Some(slot) = cells.get_mut(written)
    {
        *slot = -1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_bindings_retain_more_than_256_entries() {
        let mut extras = ScriptExtras::new(1, &[]);
        for i in 0..512i32 {
            extras.set_control_key(0, i, i % 128);
            extras.set_control_wavetable(0, i, i % 16);
            extras.set_control_identifier(0, i, &format!("ctrl_{i}"));
        }
        for i in 0..512i32 {
            assert_eq!(
                extras.control_key(0, i),
                Some(i % 128),
                "control_key binding {i} dropped"
            );
            assert_eq!(
                extras.control_wavetable_group(0, i),
                Some(i % 16),
                "control_wavetable binding {i} dropped"
            );
            assert_eq!(
                extras.find_control_by_identifier(0, &format!("ctrl_{i}")),
                Some(i),
                "control_identifier binding {i} dropped"
            );
        }
    }
}
