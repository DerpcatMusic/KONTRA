//! KONTRA's design system on MORF 2: instance-scoped tokens (colours, Original
//! & KONTRA looks, type, spacing, radii), component variants, and musical
//! composites built exclusively from MORF 2 kit widgets.

pub mod controls;
pub mod icons;
pub mod layout;
pub mod menus;
pub mod musical;
pub mod tokens;
pub mod ui;

pub use controls::{
    BoolVal, KNOB_STYLE, KnobSize, ScalarVal, WEDGE_FLOOR_DB, WEDGE_TOP_DB, button, entry, field,
    icon_button, knob, knob_sized, latch, nudge, pan_wedges, slider, tab, wedge, wedge_at,
    wedge_db, wedge_text,
};
pub use icons::{Icon, glyph};
pub use layout::{
    Response, a11y_button, a11y_role, activated, card_fallback, card_scrim, dim, dim_body, framed,
    hhair, hstrip, htight, ink_cap, mono_cap, on_plane, on_raised, place_at, pointer_local, rule,
    scrim_backdrop, seam, section, sheet, strip, tally, tinted, txt, vgroup, vhair, vtight,
};
pub use menus::{
    dropdown, dropdown_floating, list_row, menu, named_menu, popup, sectioned_menu, select,
    toggle_menu, toggle_popup,
};
pub use morf_kit::{Emphasis, Role, Skin, Tone, Type, card, container};
pub use morf_kit_controls::{Variant, button as kit_button};
pub use morf_kit_entry::{color_picker_popup, color_swatch};
pub use musical::{
    Keys, ZoneBox, keyboard, mapping_grid, mapping_grid_ranged, note_name, sound_graph,
};
pub use tokens::{
    CONTROL, HAIR, INSET, Look, LookSet, MARK, MICRO, NOTCH, NOTO_SANS, Palette, RADIUS_NONE,
    SIDEBAR, SMALL, SPACE, TEXT, TIGHT, TOKENS, WEIGHT_SEMIBOLD, accent, banner_wash_gradient,
    default_font, edges, fade, hex, ink, kit, look, mono_font, palette, part_color, patch_tint,
    resolve_fill, secondary, srgb, srgba, stage_color, sync, ui, use_fonts, warning, with_look,
};
