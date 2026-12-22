//! Re-exports KONTRA's design tokens from `kontra-design` and provides
//! [`ui`] with stock picture prewarming for Original library faces.

pub use kontra_design::tokens::{
    CONTROL, HAIR, INSET, Look, LookSet, MARK, MICRO, MIXER_CHILD_STEP, MIXER_CHILD_W,
    MIXER_CHROME_BASE, MIXER_CONSOLE_W, MIXER_CONTENT_DEFAULT_H, MIXER_DB_SCALE_W, MIXER_DB_TICK_H,
    MIXER_EMPTY_FX_PAD_X, MIXER_EMPTY_FX_PAD_Y, MIXER_FX_CHEV_W, MIXER_FX_GAP,
    MIXER_FX_KNOB_CELL_W, MIXER_FX_KNOB_SIZE, MIXER_FX_MAX_ROWS, MIXER_FX_PANEL_W,
    MIXER_FX_POPUP_MAX_KNOBS_H, MIXER_FX_SLOT_H, MIXER_HEADER_H, MIXER_LED_BOX_W, MIXER_LED_SIZE,
    MIXER_LIVE_DB_PAD_X, MIXER_LIVE_DB_PAD_Y, MIXER_MASTER_W, MIXER_METER_MIN_H,
    MIXER_METER_W_CHILD, MIXER_METER_W_STRIP, MIXER_MODE_BTN_W, MIXER_OVERFLOW_BTN_W,
    MIXER_OVERFLOW_POPUP_W, MIXER_PAN_H, MIXER_PARENT_W, MIXER_ROUTE_H, MIXER_SEND_LABEL_W,
    MIXER_SM_H, MIXER_TOOLBAR_RULE_H, MIXER_VLABEL_W, MIXER_WIDE_EXTRA, MIXER_WORK_MIN, NOTCH,
    NOTO_SANS, Palette, RADIUS_NONE, SIDEBAR, SMALL, SPACE, TEXT, TIGHT, TOKENS, accent,
    channel_color, danger, fade, fade_color, fx_category_border, fx_category_color, ground,
    hairline, hex, ink, lift, look, mixer_floor, ok, palette, parse_hex, part_color, patch_aux_bg,
    patch_child_bg, patch_ctrl_bg, patch_edge, patch_parent_bg, patch_slot_active_bg,
    patch_slot_bg, raised, secondary, set_look, srgb, srgba, surface, sync, warning, well,
};

/// A MORF 2 [`morf::Ui`] in KONTRA's look with stock Kontakt face art
/// prewarmed on a background thread.
#[must_use]
pub fn ui() -> morf::Ui {
    kontra_ui_pictures::stock::prewarm();
    kontra_design::ui()
}
