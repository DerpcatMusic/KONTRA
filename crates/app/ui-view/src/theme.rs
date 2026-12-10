//! Re-exports KONTRA's design tokens from `kontra-design` and provides
//! [`ui`] with stock picture prewarming for Original library faces.

pub use kontra_design::tokens::{
    CONTROL, HAIR, INSET, Look, LookSet, MARK, NOTCH, NOTO_SANS, Palette, SIDEBAR, SMALL, SPACE,
    TEXT, TIGHT, TOKENS, accent, danger, fade, fade_color, ground, hairline, hex, ink, lift, look,
    ok, palette, parse_hex, part_color, raised, secondary, set_look, srgb, srgba, surface, sync,
    warning, well,
};

/// A MORF 2 [`morf::Ui`] in KONTRA's look with stock Kontakt face art
/// prewarmed on a background thread.
#[must_use]
pub fn ui() -> morf::Ui {
    kontra_ui_pictures::stock::prewarm();
    kontra_design::ui()
}
