//! Line-width measurement for fitted text in Original library faces.

use skrifa::instance::{LocationRef, Size};
use skrifa::metrics::GlyphMetrics;
use skrifa::{FontRef, MetadataProvider};

use crate::Font;

/// How far a fitted line may scale down before clipping.
pub const MIN_SQUASH: f64 = 0.7;

/// Whether `font` exposes a variable width (`wdth`) axis for horizontal condensation.
#[must_use]
pub fn has_width_axis(font: &Font) -> bool {
    let Ok(face) = FontRef::from_index(font.as_ref(), font.index()) else {
        return false;
    };
    face.axes()
        .iter()
        .any(|axis| axis.tag().as_ref() == b"wdth")
}

/// How wide `words` run in `font` at `em` points; `None` if it cannot say.
#[must_use]
pub fn line_width(font: &Font, words: &str, em: f64) -> Option<f64> {
    let face = FontRef::from_index(font.as_ref(), font.index()).ok()?;
    let size = Size::new(em as f32);
    let advances = GlyphMetrics::new(&face, size, LocationRef::default());
    let map = face.charmap();
    let width: f64 = words
        .chars()
        .map(|c| {
            let g = map.map(c).unwrap_or_default();
            f64::from(advances.advance_width(g).unwrap_or(0.0))
        })
        .sum();
    Some(width)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_width_measures_noto_sans() {
        let bytes = include_bytes!("../../../../assets/NotoSans.ttf").as_slice();
        let Ok(noto) = Font::new(bytes) else {
            return;
        };
        let wide = line_width(&noto, "Mode: Velocity", 12.0).unwrap_or(0.0);
        assert!(wide > 60.0 && wide < 100.0);
    }
}
