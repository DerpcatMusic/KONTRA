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
    WEDGE_FLOOR_DB, WEDGE_TOP_DB, accent_button, bar_meter, button, color_picker, cpu_bar, entry,
    entry_select, fader_meter_strip, field, fx_knob, icon_button, knob, latch, nudge, pan_bar,
    pan_wedges, send_bar, slider, switch_toggle, tab, vertical_label_centered, wedge, wedge_at,
    wedge_db, wedge_text,
};
pub use icons::{Icon, glyph};
pub use layout::{
    Response, a11y_button, a11y_role, accent_cap, activated, badge, banner_wash, card_fallback,
    card_scrim, code_view, color_box, dim, dim_body, empty_state, focus_ring, hhair, hstrip,
    htight, htight_wrap, ink_cap, lit_ink, micro, mono_cap, mono_dim, mono_warn_cap, on_plane,
    on_raised, place_at, pointer_local, rule, scrim_backdrop, section, sheet, strip, tinted,
    tone_box, txt, vgroup, vhair, vrule, vtight, warn_cap,
};
pub use menus::{
    dropdown, dropdown_floating, list_row, menu, menu_at, named_menu, popup, sectioned_menu,
    select, toggle_menu, toggle_popup, tree_row,
};
pub use morf_kit::{AccentScope, Emphasis, Plane, Role, Skin, Tone, Type, card, container};
pub use morf_kit_controls::{
    ControlFace, ControlSize, choice, choice_value, close_btn, control_grid, knob_row, param_strip,
    refresh_btn, s2_glyph, s2_icon_btn, s2_toggle_btn, settings_btn, stepper, value,
};
pub use morf_kit_data::S2Icon;
pub use morf_kit_entry::{Commit, color_picker_popup, color_swatch, color_swatch_row, text_field};
pub use musical::{
    Keys, WaveMarkers, ZoneBox, envelope_curve, keyboard, mapping_grid, mapping_grid_ranged,
    note_name, sound_graph, wave_loop,
};
pub use tokens::{
    CONTROL, EDITOR_BUS_PICKER_W, EDITOR_FX_PICKER_W, EDITOR_KNOB_CELL_MIN_W, EDITOR_MOD_SOURCE_W,
    EDITOR_MOD_TARGET_W, EDITOR_NOTE_LABEL_W, EDITOR_PCT_READOUT_W, EDITOR_ROOT_LABEL_W,
    EDITOR_WAVE_PICKER_W, HAIR, HEADING, INSET, Look, LookSet, MARK, MICRO, MIXER_CHILD_STEP,
    MIXER_CHILD_W, MIXER_CHROME_BASE, MIXER_CONSOLE_W, MIXER_CONTENT_DEFAULT_H, MIXER_DB_SCALE_W,
    MIXER_DB_TICK_H, MIXER_EMPTY_FX_PAD_X, MIXER_EMPTY_FX_PAD_Y, MIXER_FX_CHEV_W, MIXER_FX_GAP,
    MIXER_FX_KNOB_CELL_W, MIXER_FX_KNOB_SIZE, MIXER_FX_MAX_ROWS, MIXER_FX_PANEL_W,
    MIXER_FX_POPUP_MAX_KNOBS_H, MIXER_FX_SLOT_H, MIXER_HEADER_H, MIXER_LED_BOX_W, MIXER_LED_SIZE,
    MIXER_LIVE_DB_PAD_X, MIXER_LIVE_DB_PAD_Y, MIXER_MASTER_W, MIXER_METER_MIN_H,
    MIXER_METER_W_CHILD, MIXER_METER_W_STRIP, MIXER_MODE_BTN_W, MIXER_OVERFLOW_BTN_W,
    MIXER_OVERFLOW_POPUP_W, MIXER_PAN_H, MIXER_PARENT_W, MIXER_ROUTE_H, MIXER_SEND_LABEL_W,
    MIXER_SM_H, MIXER_TOOLBAR_RULE_H, MIXER_VLABEL_W, MIXER_WIDE_EXTRA, MIXER_WORK_MIN, NOTCH,
    NOTO_SANS, Palette, RADIUS_NONE, SIDEBAR, SMALL, SPACE, TEXT, TIGHT, TOKENS, WEIGHT_SEMIBOLD,
    accent, brand_font, channel_color, danger, default_font, derived_tokens, edges, fade,
    fade_color, fallback_font, fx_category_border, fx_category_color, ground, hairline, head_font,
    hex, ink, key_black_held, key_tint_color, kit, kit_for_nudge, kit_hair, kit_scrim, kit_tight,
    kit_with_ink, lift, linear_alpha, look, mixer_floor, mono_font, ok, on_color, palette,
    part_color, patch_aux_bg, patch_child_bg, patch_ctrl_bg, patch_edge, patch_parent_bg,
    patch_slot_active_bg, patch_slot_bg, raised, resolve_fill, secondary, set_look, srgb, srgba,
    stage_color, surface, sync, tween, ui, use_fonts, warning, well,
};
