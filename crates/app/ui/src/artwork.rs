//! A library's artwork as the rack header's banner, after v2's
//! `src/artwork.rs` `banner` (itself after Kontakt 8's): cropped to cover
//! the two header rows, blurred so a logo stops competing with the title,
//! brought to one dim level with its contrast and colour held down so the
//! names read over any of it, and fading from opaque at the left to
//! nothing at the right.

use kontra_ui_pictures::Image;

use crate::theme::{CONTROL, TEXT, TIGHT};

/// The banner's size in points (two header rows), drawn from pixels at
/// twice that for crispness, as v2 did.
pub const BANNER: (f64, f64) = (TEXT as f64 * 36., 2. * (CONTROL as f64 + 2. * TIGHT as f64));

/// `image` as a header banner (see the module docs); `None` for an empty one.
#[must_use]
pub fn banner(image: &Image) -> Option<Image> {
    // The level every banner sits at, how much of its contrast and colour
    // stays, and the brightest it gets (of 255): v2's.
    const LEVEL: f32 = 64.;
    const CONTRAST: f32 = 0.55;
    const COLOR: f32 = 0.55;
    const PEAK: f32 = 96.;
    let [w, h] = [BANNER.0, BANNER.1].map(|v| (v * 2.).round() as u32);
    let crop = blur(&cover(image, w, h)?, (h / 24).max(2) as usize, 3)?;
    let luma = |[r, g, b]: [f32; 3]| 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let pixels = crop.rgba.as_chunks::<4>().0;
    let rgb = |&[r, g, b, _]: &[u8; 4]| [r, g, b].map(f32::from);
    let mean = pixels.iter().map(|c| luma(rgb(c))).sum::<f32>() / pixels.len().max(1) as f32;
    let gain = LEVEL / mean.max(1.);
    let rgba: Vec<u8> = (pixels.iter().enumerate())
        .flat_map(|(i, c)| {
            let c = rgb(c);
            let l = luma(c);
            // Contrast around the level, then a soft knee under the peak;
            // colour only ever loses strength, dark artwork lifted or not.
            let lit = LEVEL + (l * gain - LEVEL) * CONTRAST;
            let lit = PEAK * (1. - (-lit.max(0.) / PEAK).exp()) * 1.3;
            let [r, g, b] = c.map(|v| (lit + (v - l) * COLOR * gain.min(1.)).clamp(0., 255.) as u8);
            let t = (i as u32 % w) as f32 / (w - 1).max(1) as f32;
            let s = ((t - 0.1) / 0.9).clamp(0., 1.);
            let fade = 1. - s * s * (3. - 2. * s);
            [r, g, b, (255. * fade) as u8]
        })
        .collect();
    Image::rgba(w, h, rgba)
}

/// Computes the source crop rectangle `(x0, y0, cw, ch)` covering `w` x `h`.
/// Wide banners (`sw >= sh * 2`, such as 633x100 Kontakt wallpapers whose logo
/// and title sit on the left) anchor horizontally at `x0 = 0`; square and
/// portrait covers center-crop horizontally.
#[must_use]
pub fn cover_crop_rect(sw: u32, sh: u32, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    if sw == 0 || sh == 0 || w == 0 || h == 0 {
        return None;
    }
    let scale = (f64::from(w) / f64::from(sw)).max(f64::from(h) / f64::from(sh));
    let cw = ((f64::from(w) / scale).round() as u32).clamp(1, sw);
    let ch = ((f64::from(h) / scale).round() as u32).clamp(1, sh);
    let x0 = if sw >= sh.saturating_mul(2) {
        0
    } else {
        (sw - cw) / 2
    };
    let y0 = (sh - ch) / 2;
    Some((x0, y0, cw, ch))
}

/// Crops `image` to cover `w` x `h` (left-anchoring wide `>= 2:1` banners) and resamples to `(w, h)`.
#[must_use]
pub fn cover_thumb(image: &Image, w: u32, h: u32) -> Option<Image> {
    cover(image, w, h)
}

/// The region of `image` that covers `w` x `h`, resampled to it.
fn cover(image: &Image, w: u32, h: u32) -> Option<Image> {
    let (x0, y0, cw, ch) = cover_crop_rect(image.width, image.height, w, h)?;
    let (x0, y0, cw, ch) = (x0 as usize, y0 as usize, cw as usize, ch as usize);
    let stride = image.width as usize * 4;
    let mut rgba = Vec::with_capacity(cw * ch * 4);
    for y in y0..y0 + ch {
        rgba.extend_from_slice(
            image
                .rgba
                .get(y * stride + x0 * 4..y * stride + (x0 + cw) * 4)?,
        );
    }
    let crop = Image::rgba(cw as u32, ch as u32, rgba)?;
    crate::pictures::resample(&crop, w, h)
}

/// `image` blurred by `passes` of a box `radius` pixels each way, across
/// then down: three passes are near enough a Gaussian. Edges repeat.
fn blur(image: &Image, radius: usize, passes: usize) -> Option<Image> {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut px: Vec<[f32; 4]> = (image.rgba.as_chunks::<4>().0.iter())
        .map(|c| c.map(f32::from))
        .collect();
    let scale = 1. / (2 * radius + 1) as f32;
    let r = radius as isize;
    for _ in 0..passes {
        for across in [true, false] {
            let (n, lines) = if across { (w, h) } else { (h, w) };
            let at = |line: usize, i: usize| if across { line * w + i } else { i * w + line };
            let mut out = vec![[0f32; 4]; n];
            for line in 0..lines {
                let get = |i: isize| {
                    let i = i.clamp(0, n as isize - 1) as usize;
                    px.get(at(line, i)).copied().unwrap_or_default()
                };
                let mut sum = [0f32; 4];
                for i in -r..=r {
                    let c = get(i);
                    sum.iter_mut().zip(c).for_each(|(s, v)| *s += v);
                }
                for (i, o) in out.iter_mut().enumerate() {
                    *o = sum.map(|v| v * scale);
                    let (add, drop) = (get(i as isize + r + 1), get(i as isize - r));
                    (sum.iter_mut().zip(add).zip(drop)).for_each(|((s, a), d)| *s += a - d);
                }
                for (i, o) in out.iter().enumerate() {
                    if let Some(p) = px.get_mut(at(line, i)) {
                        *p = *o;
                    }
                }
            }
        }
    }
    let rgba: Vec<u8> = (px.iter())
        .flat_map(|c| c.map(|v| v.round().clamp(0., 255.) as u8))
        .collect();
    Image::rgba(w as u32, h as u32, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v2's `banners_fade_right_and_stay_dim`: white artwork dims under a
    /// title, and the right end is clear.
    #[test]
    fn a_banner_fades_right_and_stays_dim() {
        let white = Image::rgba(64, 32, vec![255u8; 64 * 32 * 4]);
        let b = white.as_ref().and_then(banner);
        assert!(b.is_some(), "no banner");
        let Some(b) = b else { return };
        let px = b.rgba.as_chunks::<4>().0;
        let [r, _, _, a] = px.first().copied().unwrap_or_default();
        assert!(r < 140 && a == 255, "white artwork dims: {r} {a}");
        let [_, _, _, a] = px.get(b.width as usize - 1).copied().unwrap_or_default();
        assert_eq!(a, 0, "the right end shows the header through");
    }

    #[test]
    fn wide_banner_left_anchors_crop_while_square_cover_centers() {
        let (x_wide, y_wide, cw_wide, ch_wide) =
            cover_crop_rect(633, 100, 200, 100).expect("633x100 crop");
        assert_eq!(
            (x_wide, y_wide, cw_wide, ch_wide),
            (0, 0, 200, 100),
            "wide >= 2:1 banner must left-anchor at x0 = 0"
        );

        let (x_sq, y_sq, cw_sq, ch_sq) = cover_crop_rect(400, 400, 200, 100).expect("400x400 crop");
        assert_eq!((x_sq, y_sq, cw_sq, ch_sq), (0, 100, 400, 200));

        let (x_std, _, cw_std, _) = cover_crop_rect(300, 200, 100, 100).expect("300x200 crop");
        assert_eq!((x_std, cw_std), (50, 200), "< 2:1 cover must center-crop");

        // Left-side red logo on a 600x100 banner must survive cover_thumb(200, 100).
        let mut rgba = vec![0u8; 600 * 100 * 4];
        for y in 0..100usize {
            for x in 0..600usize {
                let p = (y * 600 + x) * 4;
                let c = if x < 180 {
                    [240, 20, 20, 255]
                } else {
                    [10, 20, 220, 255]
                };
                rgba[p..p + 4].copy_from_slice(&c);
            }
        }
        let wide = Image::rgba(600, 100, rgba).expect("wide image");
        let thumb = cover_thumb(&wide, 200, 100).expect("cover_thumb");
        assert!(
            thumb.rgba[0] > 200 && thumb.rgba[2] < 40,
            "left-anchored crop must preserve left-side logo pixels: {:?}",
            &thumb.rgba[..4]
        );
    }
}
