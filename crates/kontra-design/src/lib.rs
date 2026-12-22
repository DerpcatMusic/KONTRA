//! KONTRA's design system on MORF 2: tokens (colours, Original & KONTRA looks,
//! type, spacing, radii, motion), component variants, and musical composites
//! built exclusively from MORF 2 kit widgets.

pub mod controls;
pub mod icons;
pub mod layout;
pub mod menus;
pub mod musical;
pub mod tokens;

pub use controls::{
    WEDGE_FLOOR_DB, WEDGE_TOP_DB, accent_button, bar_meter, bipolar_bar, button, color_picker,
    cpu_bar, entry, entry_select, fader_meter, field, fx_knob, icon_button, knob, latch, nudge,
    pan_wedges, peak_norm, slider, tab, wedge, wedge_at, wedge_db, wedge_text,
};
pub use icons::{Icon, glyph};
pub use layout::{
    Response, a11y_button, a11y_role, activated, badge, banner_wash, card_fallback, card_scrim,
    code_view, empty_state, focus_ring, place_at, pointer_local, rule, section, sheet, strip,
    vrule,
};
pub use menus::{
    MenuRow, dropdown, dropdown_floating, list_row, menu, popup, popup_end, sectioned_menu, select,
    toggle_menu, tree_row,
};
pub use morf_kit::{AccentScope, Emphasis, Plane, Role, Skin, card, container};
pub use morf_kit_controls::{
    ControlFace, ControlSize, choice, choice_value, control_grid, knob_row, param_strip, stepper,
    value,
};
pub use morf_kit_entry::{Commit, text_field};
pub use musical::{
    Keys, WaveMarkers, ZoneBox, envelope_curve, keyboard, mapping_grid, mapping_grid_ranged,
    note_name, sound_graph, wave_loop, xy_pad,
};
pub use tokens::{
    CONTROL, EASE_EMPHASIZED, EASE_STANDARD, EDITOR_BUS_PICKER_W, EDITOR_FX_PICKER_W,
    EDITOR_KNOB_CELL_MIN_W, EDITOR_MOD_SOURCE_W, EDITOR_MOD_TARGET_W, EDITOR_NOTE_LABEL_W,
    EDITOR_PCT_READOUT_W, EDITOR_ROOT_LABEL_W, EDITOR_WAVE_PICKER_W, HAIR, HEADING, INSET, Look,
    LookSet, MARK, MICRO, MIXER_FX_KNOB_CELL_W, MIXER_FX_KNOB_SIZE, MIXER_FX_PANEL_W,
    MOTION_DEFAULT, MOTION_FAST, MOTION_SLOW, NOTCH, NOTO_SANS, Palette, RADIUS_CONTROL,
    RADIUS_NONE, RADIUS_NOTCH, RADIUS_PILL, RADIUS_SMALL, SIDEBAR, SMALL, SPACE, TEXT, TIGHT,
    TITLE, TOKENS, WEIGHT_BOLD, WEIGHT_MEDIUM, WEIGHT_REGULAR, WEIGHT_SEMIBOLD, accent,
    channel_color, danger, default_font, derived_tokens, edges, fade, fade_color,
    fx_category_border, fx_category_color, ground, hairline, hex, ink, key_black_held,
    key_tint_color, kit, kit_for_nudge, kit_with_ink, lift, linear_alpha, look, ok, on_color,
    palette, parse_hex, part_color, raised, resolve_fill, secondary, set_look, slider_lit_color,
    slider_thumb_color, srgb, srgba, stage_color, surface, sync, tween, ui, warning, well,
};
