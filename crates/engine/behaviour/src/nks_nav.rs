//! NKS2 Navigation runtime (`set_nks_nav_par`, `set_nks_nav_name`,
//! `reset_nks_nav`).
//!
//! Pre-allocated and real-time safe: all mutations operate on fixed-capacity
//! inline buffers with zero audio-thread heap allocations.

use crate::script_state::InlineText;

/// Maximum NKS2 navigation pages per instrument.
pub const MAX_NKS_PAGES: usize = 32;
/// Maximum parameter slots per NKS2 page (8 standard hardware encoders + 8 extended).
pub const MAX_NKS_SLOTS: usize = 16;

/// One NKS2 parameter slot inside a navigation page.
#[derive(Clone, Copy, Debug, Default)]
pub struct NksNavSlot {
    /// Bound script UI control ID (`get_ui_id($ctrl)`), if assigned.
    pub control_id: Option<i32>,
    /// Raw parameter value written by `set_nks_nav_par`.
    pub par_value: i32,
    /// Display name set by `set_nks_nav_name`.
    pub name: InlineText<64>,
    /// Optional section label grouping adjacent encoders.
    pub section: InlineText<32>,
    /// Whether this slot has been touched by `set_nks_nav_par` or `set_nks_nav_name`.
    pub assigned: bool,
}

impl NksNavSlot {
    fn clear(&mut self) {
        self.control_id = None;
        self.par_value = 0;
        self.name.clear();
        self.section.clear();
        self.assigned = false;
    }

    #[must_use]
    pub fn name_str(&self) -> &str {
        self.name.as_str()
    }

    #[must_use]
    pub fn section_str(&self) -> &str {
        self.section.as_str()
    }
}

/// One NKS2 hardware/browser navigation page (bank of parameter encoders).
#[derive(Clone, Debug)]
pub struct NksNavPage {
    pub name: InlineText<64>,
    pub section: InlineText<32>,
    pub bank_id: i32,
    pub slots: [NksNavSlot; MAX_NKS_SLOTS],
    pub active: bool,
}

impl Default for NksNavPage {
    fn default() -> Self {
        Self {
            name: InlineText::default(),
            section: InlineText::default(),
            bank_id: 0,
            slots: [NksNavSlot::default(); MAX_NKS_SLOTS],
            active: false,
        }
    }
}

impl NksNavPage {
    fn clear(&mut self) {
        self.name.clear();
        self.section.clear();
        self.bank_id = 0;
        for slot in &mut self.slots {
            slot.clear();
        }
        self.active = false;
    }

    #[must_use]
    pub fn name_str(&self) -> &str {
        self.name.as_str()
    }

    #[must_use]
    pub fn section_str(&self) -> &str {
        self.section.as_str()
    }

    /// Number of assigned parameter slots on this page.
    #[must_use]
    pub fn assigned_slot_count(&self) -> usize {
        self.slots.iter().filter(|s| s.assigned).count()
    }
}

/// Pre-allocated, RT-safe NKS2 navigation state owned by the engine.
#[derive(Clone, Debug)]
pub struct NksNavState {
    pages: Vec<NksNavPage>,
    active_page: u8,
    active_bank: i32,
    generation: u32,
}

impl Default for NksNavState {
    fn default() -> Self {
        Self::new()
    }
}

impl NksNavState {
    /// Pre-allocates all [`MAX_NKS_PAGES`] pages up front. Not real-time.
    #[must_use]
    pub fn new() -> Self {
        let mut pages = Vec::with_capacity(MAX_NKS_PAGES);
        pages.resize_with(MAX_NKS_PAGES, NksNavPage::default);
        Self {
            pages,
            active_page: 0,
            active_bank: 0,
            generation: 0,
        }
    }

    /// Handles `set_nks_nav_par(page, slot, value)` with zero heap allocations.
    ///
    /// - `page >= 0, slot >= 0`: binds `value` (UI control ID / parameter ID) to `(page, slot)`.
    /// - `page >= 0, slot == -1`: sets the page's bank identifier.
    /// - `page >= 0, slot == -2`: selects `page` as the active NKS2 page.
    /// - `page < 0`: updates global navigation parameters (`slot == 0` -> `active_bank`,
    ///   `slot == 1` -> `active_page`).
    pub fn set_par(&mut self, page: i32, slot: i32, value: i32) {
        if page < 0 {
            match slot {
                0 => self.active_bank = value,
                1 => {
                    let clamped = value.clamp(0, (MAX_NKS_PAGES as i32) - 1) as u8;
                    self.active_page = clamped;
                }
                _ => {}
            }
            self.generation = self.generation.wrapping_add(1);
            return;
        }
        let Ok(page_idx) = usize::try_from(page) else {
            return;
        };
        let Some(pg) = self.pages.get_mut(page_idx) else {
            return;
        };
        pg.active = true;
        if slot == -1 {
            pg.bank_id = value;
        } else if slot == -2 {
            self.active_page = page_idx as u8;
        } else if let Ok(slot_idx) = usize::try_from(slot)
            && let Some(entry) = pg.slots.get_mut(slot_idx)
        {
            entry.control_id = (value >= 0).then_some(value);
            entry.par_value = value;
            entry.assigned = true;
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// Handles `set_nks_nav_name(page, slot, name)` with zero heap allocations.
    ///
    /// - `page >= 0, slot == -1`: sets the page display name.
    /// - `page >= 0, slot == -2`: sets the page section name.
    /// - `page >= 0, slot >= 0`: sets the display name of parameter slot `slot` on `page`.
    pub fn set_name(&mut self, page: i32, slot: i32, name: &str) {
        let Ok(page_idx) = usize::try_from(page) else {
            return;
        };
        let Some(pg) = self.pages.get_mut(page_idx) else {
            return;
        };
        pg.active = true;
        if slot == -1 {
            pg.name.set(name);
        } else if slot == -2 {
            pg.section.set(name);
        } else if let Ok(slot_idx) = usize::try_from(slot)
            && let Some(entry) = pg.slots.get_mut(slot_idx)
        {
            entry.name.set(name);
            entry.assigned = true;
        }
        self.generation = self.generation.wrapping_add(1);
    }

    /// Handles `reset_nks_nav()` in-place with zero heap allocations.
    pub fn reset(&mut self) {
        for page in &mut self.pages {
            page.clear();
        }
        self.active_page = 0;
        self.active_bank = 0;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Selects page `idx` if within range. Returns `true` when changed.
    pub fn select_page(&mut self, idx: usize) -> bool {
        if idx < self.pages.len() {
            let next = idx as u8;
            if self.active_page != next {
                self.active_page = next;
                self.generation = self.generation.wrapping_add(1);
                return true;
            }
        }
        false
    }

    /// Steps to the next active NKS2 page (wrapping across active pages).
    pub fn next_page(&mut self) -> usize {
        let cur = usize::from(self.active_page);
        let len = self.pages.len();
        for offset in 1..=len {
            let cand = (cur + offset) % len;
            if self.pages.get(cand).is_some_and(|p| p.active) {
                self.active_page = cand as u8;
                self.generation = self.generation.wrapping_add(1);
                return cand;
            }
        }
        cur
    }

    /// Steps to the previous active NKS2 page (wrapping across active pages).
    pub fn prev_page(&mut self) -> usize {
        let cur = usize::from(self.active_page);
        let len = self.pages.len();
        for offset in 1..=len {
            let cand = (cur + len - offset) % len;
            if self.pages.get(cand).is_some_and(|p| p.active) {
                self.active_page = cand as u8;
                self.generation = self.generation.wrapping_add(1);
                return cand;
            }
        }
        cur
    }

    #[must_use]
    pub fn active_page_index(&self) -> usize {
        usize::from(self.active_page)
    }

    #[must_use]
    pub fn active_bank(&self) -> i32 {
        self.active_bank
    }

    #[must_use]
    pub fn generation(&self) -> u32 {
        self.generation
    }

    #[must_use]
    pub fn page(&self, idx: usize) -> Option<&NksNavPage> {
        self.pages.get(idx)
    }

    #[must_use]
    pub fn active_page(&self) -> Option<&NksNavPage> {
        self.pages.get(usize::from(self.active_page))
    }

    #[must_use]
    pub fn pages(&self) -> &[NksNavPage] {
        &self.pages
    }

    #[must_use]
    pub fn active_page_count(&self) -> usize {
        self.pages.iter().filter(|p| p.active).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_par_name_navigate_and_reset() {
        let mut nav = NksNavState::new();
        assert_eq!(nav.active_page_count(), 0);

        nav.set_name(0, -1, "Main");
        nav.set_name(0, -2, "Synth");
        nav.set_par(0, 0, 1001);
        nav.set_name(0, 0, "Cutoff");
        nav.set_par(0, 1, 1002);
        nav.set_name(0, 1, "Resonance");

        nav.set_name(1, -1, "FX");
        nav.set_par(1, 0, 1003);
        nav.set_name(1, 0, "Reverb");

        assert_eq!(nav.active_page_count(), 2);
        let p0 = nav.page(0).unwrap();
        assert_eq!(p0.name_str(), "Main");
        assert_eq!(p0.section_str(), "Synth");
        assert_eq!(p0.slots[0].control_id, Some(1001));
        assert_eq!(p0.slots[0].name_str(), "Cutoff");
        assert_eq!(p0.assigned_slot_count(), 2);

        assert_eq!(nav.next_page(), 1);
        assert_eq!(nav.active_page().unwrap().name_str(), "FX");
        assert_eq!(nav.prev_page(), 0);
        assert_eq!(nav.active_page().unwrap().name_str(), "Main");

        let gen_before = nav.generation();
        nav.reset();
        assert!(nav.generation() > gen_before);
        assert_eq!(nav.active_page_count(), 0);
        assert_eq!(nav.page(0).unwrap().name_str(), "");
        assert_eq!(nav.page(0).unwrap().slots[0].control_id, None);
    }
}
