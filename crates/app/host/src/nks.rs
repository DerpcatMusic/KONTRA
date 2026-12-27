//! Host-side Kontakt 8 NKS2 bridge connecting [`kontra_engine::Engine`]
//! navigation state with [`kontra_face::Live`] control metadata so DAW and
//! Komplete Kontrol hardware controllers can inspect, step, and drive NKS2 pages.

use kontra_engine::Engine;
use kontra_face::{Live, NksNavPageView, NksNavSlotView, NksNavSnapshot};

/// Stateless host bridge for Kontakt 8 NKS2 navigation & hardware encoder mapping.
pub struct NksHostBridge;

impl NksHostBridge {
    /// Captures the full resolved NKS2 page & parameter-mapping snapshot by
    /// joining the engine's live `NksNavState` with the UI's `NksControlMeta`.
    #[must_use]
    pub fn snapshot(engine: &Engine, live: &Live) -> NksNavSnapshot {
        live.nks_nav_snapshot(engine.nks_nav())
    }

    /// Returns the currently selected NKS2 page view, if any pages are configured.
    #[must_use]
    pub fn active_page(engine: &Engine, live: &Live) -> Option<NksNavPageView> {
        Self::snapshot(engine, live).current_page().cloned()
    }

    /// Steps to the next active NKS2 page on `engine` and returns the new active page index.
    pub fn next_page(engine: &mut Engine) -> usize {
        engine.nks_nav_mut().next_page()
    }

    /// Steps to the previous active NKS2 page on `engine` and returns the new active page index.
    pub fn prev_page(engine: &mut Engine) -> usize {
        engine.nks_nav_mut().prev_page()
    }

    /// Selects a specific NKS2 page index on `engine`.
    pub fn select_page(engine: &mut Engine, page_index: usize) -> bool {
        engine.nks_nav_mut().select_page(page_index)
    }

    /// Looks up a resolved encoder slot on the currently active page.
    #[must_use]
    pub fn active_slot(engine: &Engine, live: &Live, slot_index: usize) -> Option<NksNavSlotView> {
        let page = Self::active_page(engine, live)?;
        page.slots.into_iter().find(|s| s.slot_index == slot_index)
    }

    /// Writes a hardware encoder value to the KSP UI control bound to
    /// `(active_page, slot_index)` on script `script_slot`, triggering `on ui_control`.
    ///
    /// Returns `true` when the slot was bound to a valid control ID and updated.
    pub fn write_active_slot_value(
        engine: &mut Engine,
        live: &Live,
        script_slot: u8,
        slot_index: usize,
        value: i64,
    ) -> bool {
        let Some(slot) = Self::active_slot(engine, live, slot_index) else {
            return false;
        };
        let Some(control_id) = slot.control_id else {
            return false;
        };
        engine.set_control(script_slot, control_id, value);
        true
    }
}
