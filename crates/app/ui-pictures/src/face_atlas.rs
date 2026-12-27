//! A picture font cut from an installed outline face: its 256 Windows-1252
//! glyphs hinted at whole pixels per em, each in a cell its device advance
//! wide (the face's `hdmx`), a red marker pixel starting each on the top row,
//! as `glyphs` reads an installed atlas.

use crate::Image;
use resvg::tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, Transform};
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, HintingInstance, HintingOptions, OutlinePen};
use skrifa::raw::TableProvider;
use skrifa::{FontRef, MetadataProvider};

/// `face` at `ppem` pixels per em, its baseline `base` rows below the cell
/// top and `below` rows under it.
pub(super) fn atlas(face: &[u8], ppem: u8, base: u32, below: u32) -> Option<Image> {
    let font = FontRef::new(face).ok()?;
    let hdmx = font.hdmx().ok()?;
    let widths = hdmx.record_for_size(ppem)?.widths();
    let outlines = font.outline_glyphs();
    let size = Size::new(f32::from(ppem));
    let hinting = HintingInstance::new(
        &outlines,
        size,
        LocationRef::default(),
        HintingOptions::default(),
    )
    .ok()?;
    let map = font.charmap();
    let glyphs: Vec<(Option<Path>, u32)> = (0..=255u8)
        .map(|b| {
            let c = cp1252(b);
            let g = map.map(c).unwrap_or_default();
            let advance = widths.get(g.to_u32() as usize).copied().unwrap_or(0);
            let w = u32::from(advance).max(1);
            let mut pen = Pen(PathBuilder::new());
            let path = outlines
                .get(g)
                .filter(|glyph| {
                    glyph
                        .draw(DrawSettings::hinted(&hinting, false), &mut pen)
                        .is_ok()
                })
                .and_then(|_| pen.0.finish());
            (path, w)
        })
        .collect();
    rasterize_strip(&glyphs, base, below)
}

/// Rasterizes each glyph path into its own isolated `w × height` cell before
/// blitting into the strip so negative left sidebearings (e.g. `'j'`) or right
/// overhangs never bleed stray pixels into neighbouring cells (e.g. `'i'`).
fn rasterize_strip(glyphs: &[(Option<Path>, u32)], base: u32, below: u32) -> Option<Image> {
    let width: u32 = glyphs.iter().map(|&(_, w)| w).sum();
    let height = 1 + base + below;
    if width == 0 || height <= 1 {
        return None;
    }
    let mut rgba = vec![
        0u8;
        (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?
    ];
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    let mut x = 0u32;
    let dst_stride = width as usize * 4;
    for (path, w) in glyphs {
        // Mark the start of each glyph cell on the top marker row.
        let marker = x as usize * 4;
        if let Some(px) = rgba.get_mut(marker..marker + 4) {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        if let Some(path) = path
            && let Some(mut cell) = Pixmap::new(*w, height)
        {
            // Font y points up; the cell's baseline sits `base` rows down,
            // under the marker row.
            let at = Transform::from_row(1., 0., 0., -1., 0., (1 + base) as f32);
            cell.fill_path(path, &paint, FillRule::Winding, at, None);
            let src = cell.data();
            let row_bytes = *w as usize * 4;
            for row in 1..height as usize {
                let src_off = row * row_bytes;
                let dst_off = row * dst_stride + x as usize * 4;
                if let (Some(dst), Some(src_row)) = (
                    rgba.get_mut(dst_off..dst_off + row_bytes),
                    src.get(src_off..src_off + row_bytes),
                ) {
                    dst.copy_from_slice(src_row);
                }
            }
        }
        x += *w;
    }
    // Premultiplied white keeps its coverage in every channel; unpremultiply.
    for p in rgba.as_chunks_mut::<4>().0.iter_mut().skip(width as usize) {
        if p[3] > 0 {
            *p = [255, 255, 255, p[3]];
        }
    }
    Image::rgba(width, height, rgba)
}

/// The character a Windows-1252 byte stands for.
fn cp1252(b: u8) -> char {
    match b {
        0x80..=0x9f => (super::EXTENDED.get(usize::from(b - 0x80)))
            .copied()
            .unwrap_or('?'),
        _ => char::from(b),
    }
}

struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx, cy, x, y);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.cubic_to(ax, ay, bx, by, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

#[cfg(test)]
mod tests {
    use resvg::tiny_skia::{PathBuilder, Rect};

    /// Noto ships `hdmx`-less, so a face without one makes no atlas and the
    /// label keeps its own typeface.
    #[test]
    fn a_face_without_device_widths_makes_no_atlas() {
        let noto = include_bytes!("../../../../assets/NotoSans.ttf");
        assert!(super::atlas(noto, 11, 8, 4).is_none());
        assert!(super::atlas(b"not a face", 11, 8, 4).is_none());
    }

    /// Regression test for `'j'` -> `'i'` glyph bleed: a glyph with a negative
    /// left sidebearing (like `'j'`'s descender tail) must never ink pixels
    /// into the preceding `'i'` cell in the atlas strip.
    #[test]
    fn negative_left_sidebearing_never_bleeds_into_previous_glyph_cell() {
        // Cell 0 ('i'): 4 px wide, vertical stem only above the baseline (y in 1..6).
        let mut i_pb = PathBuilder::new();
        i_pb.push_rect(Rect::from_ltrb(1.0, 1.0, 2.0, 6.0).unwrap());
        let i_path = i_pb.finish();

        // Cell 1 ('j'): 4 px wide, descender hook extends left to x = -2.0 below baseline (y in -3..-1).
        let mut j_pb = PathBuilder::new();
        j_pb.push_rect(Rect::from_ltrb(-2.0, -3.0, 2.0, -1.0).unwrap());
        let j_path = j_pb.finish();

        let img = super::rasterize_strip(&[(i_path, 4), (j_path, 4)], 9, 4).unwrap();
        assert_eq!(img.width, 8);
        assert_eq!(img.height, 14);

        // Verify marker pixels on row 0 mark both glyph cells at x = 0 and x = 4.
        let px = |x: u32, y: u32| -> [u8; 4] {
            let off = ((y * img.width + x) * 4) as usize;
            img.rgba[off..off + 4].try_into().unwrap()
        };
        assert_eq!(px(0, 0), [255, 0, 0, 255]);
        assert_eq!(px(4, 0), [255, 0, 0, 255]);

        // Below the baseline (rows 10..14), 'i' cell (x in 0..4) must be 100% empty
        // despite 'j''s negative left sidebearing at x = -2..0.
        for y in 10..14 {
            for x in 0..4 {
                assert_eq!(
                    px(x, y)[3],
                    0,
                    "stray bleed pixel inside 'i' cell at ({x}, {y}): {:?}",
                    px(x, y)
                );
            }
        }
        // Meanwhile 'j' cell's own descender inside [4..6) on rows 11..13 must be inked.
        assert!(px(4, 11)[3] > 0 && px(5, 11)[3] > 0);
    }
}
