//! Re-exports KONTRA's design tokens from `kontra-design` and provides
//! [`ui`] with stock picture prewarming for Original library faces.

pub use kontra_design::tokens::{
    CONTROL, HAIR, INSET, Look, LookSet, MARK, MICRO, NOTCH, NOTO_SANS, Palette, RADIUS_NONE,
    SIDEBAR, SMALL, SPACE, TEXT, TIGHT, TOKENS, accent, fade, hex, ink, look, palette, part_color,
    resolve_fill, secondary, set_look, srgb, srgba, sync, warning, with_look,
};

/// A MORF 2 [`morf::Ui`] in KONTRA's look with stock Kontakt face art
/// prewarmed on a background thread.
#[must_use]
pub fn ui() -> morf::Ui {
    kontra_ui_pictures::stock::prewarm();
    kontra_design::ui()
}
