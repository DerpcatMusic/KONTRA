//! Pure-Rust, zero-dependency, content-classified hybrid HiDPI upscaler.
//!
//! Routes raster upscales (`scale > 1.0`) across three paths based on asset
//! content so bitmap typography, flat UI chrome, and continuous-tone artwork
//! each stay sharp without ringing, banding, or premultiplied-alpha fringes:
//!
//! 1. **Glyph / alpha-contour (`AssetClass::GlyphMask`):** edge-directed 2×
//!    contour reconstruction for 45° and 2:1 strokes plus coverage-preserving
//!    subpixel edge steepening, followed by Lanczos-2 downstep when needed.
//! 2. **Small flat UI sprites (`AssetClass::SmallUiSprite`):** pure-Rust
//!    OmniScale-2x / xBRZ-2x-lite edge-directed interpolation on premultiplied
//!    RGBA8 for crisp icons, switches, LEDs, logos, and bezels (`<= 256 px`).
//! 3. **Wallpapers & continuous-tone art (`AssetClass::ContinuousTone`):**
//!    premultiplied Catmull-Rom followed by smooth-gradient-gated AMD
//!    FidelityFX CAS (5-tap cross kernel clamped to neighborhood bounds and
//!    `0 <= rgb <= a`).

use crate::media::Image;

/// Maximum logical dimension (width or height) eligible for small-sprite
/// edge-directed upscaling and the 3× (`12`-quarter) HiDPI cap.
pub(crate) const SMALL_SPRITE_MAX_DIM: u32 = 256;

/// Maximum logical dimension eligible for monochrome alpha-mask glyph
/// contour upscaling (covers wide single-line bitmap labels and flat icons).
const GLYPH_MASK_MAX_DIM: u32 = 512;

/// Default AMD FidelityFX CAS sharpening strength (`0.0..=1.0`).
const CAS_SHARPNESS: f32 = 0.60;

/// Lower and upper normalized 5-tap dynamic-range bounds for the smooth-gradient
/// gate (~9 LSB to ~31 LSB out of 255). Ramps below `CAS_GRAD_LO` receive zero
/// sharpening so dark metallic gradients remain banding- and halo-free.
const CAS_GRAD_LO: f32 = 0.035;
const CAS_GRAD_HI: f32 = 0.120;

/// Content classification driving the hybrid upscaler dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssetClass {
    /// Monochrome / uniform-RGB alpha-mask bitmap text, glyph cells, or flat
    /// single-color alpha icons.
    GlyphMask,
    /// Small flat UI sprite, switch, LED, logo, or bezel (`max(w, h) <= 256`).
    SmallUiSprite,
    /// Wallpaper, large knob (`> 256 px`), or continuous-tone photographic art.
    ContinuousTone,
}

/// Classifies `img` into one of the three upscaling paths.
#[must_use]
pub(crate) fn classify_asset(img: &Image) -> AssetClass {
    let max_dim = img.width.max(img.height);
    if max_dim == 0 {
        return AssetClass::ContinuousTone;
    }
    if max_dim <= GLYPH_MASK_MAX_DIM && is_glyph_mask(img) {
        return AssetClass::GlyphMask;
    }
    if max_dim <= SMALL_SPRITE_MAX_DIM && is_small_ui_sprite(img) {
        return AssetClass::SmallUiSprite;
    }
    AssetClass::ContinuousTone
}

/// Upscales `img` to `w × h` using the content-classified hybrid pipeline.
///
/// For `w == img.width && h == img.height`, returns a copy unchanged.
#[must_use]
pub(crate) fn upscale(img: &Image, w: u32, h: u32) -> Option<Image> {
    if img.width == 0 || img.height == 0 || w == 0 || h == 0 {
        return None;
    }
    if w == img.width && h == img.height {
        return Image::rgba(img.width, img.height, img.rgba.to_vec());
    }
    match classify_asset(img) {
        AssetClass::GlyphMask => upscale_glyph(img, w, h),
        AssetClass::SmallUiSprite => upscale_small_sprite(img, w, h),
        AssetClass::ContinuousTone => upscale_continuous_tone(img, w, h, CAS_SHARPNESS),
    }
}

/// Upscales a bitmap glyph or monochrome alpha-contour image to `w × h` via
/// edge-directed 2× alpha-contour reconstruction (plus Lanczos-2 downstep for
/// non-2× scales).
#[must_use]
pub fn upscale_glyph(img: &Image, w: u32, h: u32) -> Option<Image> {
    let (sw, sh) = (img.width as usize, img.height as usize);
    let (tw, th) = (w as usize, h as usize);
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return None;
    }
    if sw == tw && sh == th {
        return Image::rgba(img.width, img.height, img.rgba.to_vec());
    }

    // Fast path for uniform-RGB alpha-mask glyphs: reconstruct alpha directly
    // and combine with the exact reference RGB so zero color drift is possible.
    if let Some(rgb) = uniform_mask_rgb(img) {
        let mut alpha: Vec<f32> = img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| f32::from(p[3]) * (1.0 / 255.0))
            .collect();
        if alpha.len() != sw * sh {
            return None;
        }
        let (mut cw, mut ch) = (sw, sh);
        alpha = upscale_alpha_contour_2x(&alpha, cw, ch);
        cw *= 2;
        ch *= 2;
        // One extra 2× pass for scales above 2× (e.g. 2.5× / 3×) on small glyphs.
        if (tw > cw || th > ch) && cw.max(ch) <= 512 {
            alpha = upscale_alpha_contour_2x(&alpha, cw, ch);
            cw *= 2;
            ch *= 2;
        }
        let final_alpha = if cw == tw && ch == th {
            alpha
        } else {
            resample_alpha_lanczos2(&alpha, cw, ch, tw, th)
        };
        let mut out = Vec::with_capacity(tw * th * 4);
        for a in final_alpha {
            let a_u8 = (a.clamp(0.0, 1.0) * 255.0).round().clamp(0.0, 255.0) as u8;
            if a_u8 == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], a_u8]);
            }
        }
        return Image::rgba(w, h, out);
    }

    // Multi-color bitmap glyph (e.g. shaded or outlined Kontakt picture font):
    // run edge-directed premultiplied 2× reconstruction so strokes and diagonals
    // stay crisp without Catmull-Rom grey mush or 2×2 blocks.
    upscale_small_sprite(img, w, h)
}

/// Path 2: edge-directed 2× upscaler (OmniScale-2x / xBRZ-2x-lite) on
/// premultiplied RGBA, followed by Lanczos-2 downstep when target != 2×.
#[must_use]
pub(crate) fn upscale_small_sprite(img: &Image, w: u32, h: u32) -> Option<Image> {
    let (sw, sh) = (img.width as usize, img.height as usize);
    let (tw, th) = (w as usize, h as usize);
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return None;
    }
    let src = to_premul(img)?;
    let (mut cw, mut ch) = (sw, sh);
    let mut cur = upscale_omniscale_2x(&src, cw, ch);
    cw *= 2;
    ch *= 2;

    if cw == tw && ch == th {
        return from_premul(w, h, &cur);
    }

    // For >2× on compact sprites (<= 128 px source -> <= 512 px at 4×), run a
    // second edge-directed 2× pass then Lanczos-2 downscale to exact target.
    if (tw > cw || th > ch) && sw.max(sh) <= 128 {
        cur = upscale_omniscale_2x(&cur, cw, ch);
        cw *= 2;
        ch *= 2;
    }

    let final_buf = if cw == tw && ch == th {
        cur
    } else if tw <= cw && th <= ch {
        filtered_premul(&cur, cw, ch, tw, th, (crate::lanczos2, 2.0))?
    } else {
        // Larger small-sprites (129..=256 px) scaled above 2× (e.g. 3×):
        // finish from 2× via premultiplied Catmull-Rom + light gated CAS.
        let cr = filtered_premul(&cur, cw, ch, tw, th, (crate::catmull_rom, 2.0))?;
        apply_gated_cas(&cr, tw, th, CAS_SHARPNESS * 0.75)
    };
    from_premul(w, h, &final_buf)
}

/// Path 3: premultiplied Catmull-Rom upscale followed by smooth-gradient-gated
/// AMD FidelityFX CAS (5-tap cross kernel with premultiplied `0 <= rgb <= a`
/// clamp and zero overshoot on smooth ramps).
#[must_use]
pub(crate) fn upscale_continuous_tone(
    img: &Image,
    w: u32,
    h: u32,
    sharpness: f32,
) -> Option<Image> {
    let (sw, sh) = (img.width as usize, img.height as usize);
    let (tw, th) = (w as usize, h as usize);
    if sw == 0 || sh == 0 || tw == 0 || th == 0 {
        return None;
    }
    let src = to_premul(img)?;
    let cr = filtered_premul(&src, sw, sh, tw, th, (crate::catmull_rom, 2.0))?;
    let sharpened = if sharpness > 0.0 {
        apply_gated_cas(&cr, tw, th, sharpness.clamp(0.0, 1.0))
    } else {
        cr
    };
    from_premul(w, h, &sharpened)
}

// ---------------------------------------------------------------------------
// Content classification helpers
// ---------------------------------------------------------------------------

/// Returns the uniform RGB color if `img` is a single-color alpha mask
/// (at least one transparent/semi-transparent pixel, at least one visible pixel,
/// and all visible pixels within ±4 per channel of the reference RGB).
fn uniform_mask_rgb(img: &Image) -> Option<[u8; 3]> {
    let pixels = img.rgba.as_chunks::<4>().0;
    let mut has_transparent = false;
    let mut ref_rgb: Option<[u8; 3]> = None;
    let mut fallback_rgb: Option<[u8; 3]> = None;

    for &[r, g, b, a] in pixels {
        if a < 250 {
            has_transparent = true;
        }
        if a >= 64 && ref_rgb.is_none() {
            ref_rgb = Some([r, g, b]);
        } else if a > 10 && fallback_rgb.is_none() {
            fallback_rgb = Some([r, g, b]);
        }
    }
    if !has_transparent {
        return None;
    }
    let rgb = ref_rgb.or(fallback_rgb)?;
    for &[r, g, b, a] in pixels {
        if a > 10 && (r.abs_diff(rgb[0]) > 4 || g.abs_diff(rgb[1]) > 4 || b.abs_diff(rgb[2]) > 4) {
            return None;
        }
    }
    Some(rgb)
}

fn is_glyph_mask(img: &Image) -> bool {
    uniform_mask_rgb(img).is_some()
}

/// Distinguishes crisp flat UI sprites/icons/switches/bezels from continuous-tone
/// metallic knobs or photographic textures by comparing smooth-gradient density
/// against flat + hard-edge / crisp-alpha-edge density.
fn is_small_ui_sprite(img: &Image) -> bool {
    let (w, h) = (img.width as usize, img.height as usize);
    let pixels = img.rgba.as_chunks::<4>().0;
    if pixels.len() != w * h {
        return false;
    }
    if w * h <= 4 {
        return true;
    }

    let mut total_pairs = 0u64;
    let mut flat_pairs = 0u64;
    let mut smooth_grad_pairs = 0u64;
    let mut hard_edge_pairs = 0u64;
    let mut crisp_alpha_edges = 0u64;

    let mut observe = |a: [u8; 4], b: [u8; 4]| {
        total_pairs += 1;
        let diff = premul_max_diff(a, b);
        if diff <= 3 {
            flat_pairs += 1;
        } else if diff <= 28 {
            smooth_grad_pairs += 1;
        } else if diff >= 36 {
            hard_edge_pairs += 1;
        }
        let a_clear = a[3] <= 16;
        let b_clear = b[3] <= 16;
        let a_solid = a[3] >= 200;
        let b_solid = b[3] >= 200;
        if (a_clear && b_solid) || (b_clear && a_solid) {
            crisp_alpha_edges += 1;
        }
    };

    for y in 0..h {
        let row_off = y * w;
        if let Some(row) = pixels.get(row_off..row_off + w) {
            for pair in row.windows(2) {
                if let [p, q] = *pair {
                    observe(p, q);
                }
            }
            if y + 1 < h
                && let Some(next_row) = pixels.get(row_off + w..row_off + 2 * w)
            {
                for (&p, &q) in row.iter().zip(next_row.iter()) {
                    observe(p, q);
                }
            }
        }
    }

    if total_pairs == 0 {
        return true;
    }
    let non_flat = total_pairs.saturating_sub(flat_pairs);
    if non_flat == 0 {
        return true;
    }
    let smooth_ratio = smooth_grad_pairs as f64 / total_pairs as f64;
    let edge_share = hard_edge_pairs as f64 / non_flat as f64;
    smooth_ratio <= 0.35 && (edge_share >= 0.30 || crisp_alpha_edges.saturating_mul(20) >= non_flat)
}

#[inline]
fn premul_max_diff(p: [u8; 4], q: [u8; 4]) -> u8 {
    let pm = |c: [u8; 4]| -> [u8; 4] {
        let a = u16::from(c[3]);
        [
            ((u16::from(c[0]) * a + 127) / 255) as u8,
            ((u16::from(c[1]) * a + 127) / 255) as u8,
            ((u16::from(c[2]) * a + 127) / 255) as u8,
            c[3],
        ]
    };
    let a = pm(p);
    let b = pm(q);
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
        .max(a[3].abs_diff(b[3]))
}

// ---------------------------------------------------------------------------
// Path 1: Edge-directed 2× alpha-contour / diagonal-reconstructing upscaler
// ---------------------------------------------------------------------------

fn upscale_alpha_contour_2x(src: &[f32], w: usize, h: usize) -> Vec<f32> {
    let ow = w * 2;
    let oh = h * 2;
    let mut out = vec![0.0_f32; ow * oh];

    let sample = |x: isize, y: isize| -> f32 {
        if x < 0 || y < 0 || x >= w as isize || y >= h as isize {
            return 0.0;
        }
        src.get(y as usize * w + x as usize).copied().unwrap_or(0.0)
    };

    for y in 0..h {
        let yi = y as isize;
        let dy0 = (y * 2) * ow;
        let dy1 = (y * 2 + 1) * ow;
        for x in 0..w {
            let xi = x as isize;
            let a = sample(xi - 1, yi - 1);
            let b = sample(xi, yi - 1);
            let c = sample(xi + 1, yi - 1);
            let d = sample(xi - 1, yi);
            let e = sample(xi, yi);
            let f = sample(xi + 1, yi);
            let g = sample(xi - 1, yi + 1);
            let hv = sample(xi, yi + 1);
            let iv = sample(xi + 1, yi + 1);

            let e00 = glyph_corner(a, b, c, d, e, f, g, hv, iv);
            let e10 = glyph_corner(c, b, a, f, e, d, iv, hv, g);
            let e01 = glyph_corner(g, hv, iv, d, e, f, a, b, c);
            let e11 = glyph_corner(iv, hv, g, f, e, d, c, b, a);

            let dx = x * 2;
            if let Some(slot) = out.get_mut(dy0 + dx) {
                *slot = e00;
            }
            if let Some(slot) = out.get_mut(dy0 + dx + 1) {
                *slot = e10;
            }
            if let Some(slot) = out.get_mut(dy1 + dx) {
                *slot = e01;
            }
            if let Some(slot) = out.get_mut(dy1 + dx + 1) {
                *slot = e11;
            }
        }
    }
    out
}

/// Evaluates the top-left subpixel (`E00`) of pixel `e` in its 3×3 alpha
/// neighborhood:
/// ```text
/// a  b  c
/// d  e  f
/// g  h  i
/// ```
#[allow(clippy::too_many_arguments)]
#[inline]
fn glyph_corner(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32, g: f32, h: f32, _i: f32) -> f32 {
    let e_min = e.min(b).min(d).min(f).min(h);
    let e_max = e.max(b).max(d).max(f).max(h);
    let span = e_max - e_min;
    if span < 1e-4 {
        return e;
    }

    // Smooth low-contrast alpha ramp (e.g. soft shadow / feathering): use clean
    // bilinear interpolation so gradients stay silky without stepping.
    if span < 0.12 {
        return (0.5625 * e + 0.1875 * b + 0.1875 * d + 0.0625 * a).clamp(0.0, 1.0);
    }

    let bd_avg = 0.5 * (b + d);
    let bd_diff = (b - d).abs();
    let e_vs_bd = (e - bd_avg).abs();

    // Diagonal bridge across corner E00 when B ≈ D, E differs from B/D, and
    // E is neither an isolated 1px dot (e.g. 'i' tittle / '.') nor an enclosed
    // 1px counter hole (e.g. inside 'o' or 'e').
    let diag_compat = smoothstep(0.32, 0.04, bd_diff);
    let all_ortho_same = smoothstep(0.30, 0.05, (f - bd_avg).abs().max((h - bd_avg).abs()));
    let diag_connected = smoothstep(0.30, 0.05, (c - e).abs().min((g - e).abs()));
    let not_isolated = 1.0 - all_ortho_same * (1.0 - diag_connected);
    let contrast = smoothstep(0.10, 0.35, e_vs_bd);
    let mut w_diag = diag_compat * not_isolated * contrast;

    // 2×2 checkerboard tie-break: when A ≈ E and B ≈ D (thin 1px diagonal),
    // keep the foreground stroke core solid (e > bd_avg) while beveling the
    // adjacent background shoulder (bd_avg > e) into a smooth 45° contour.
    let ae_same = smoothstep(0.30, 0.05, (a - e).abs());
    if ae_same > 0.25 && e > bd_avg {
        w_diag *= 1.0 - ae_same;
    }

    if w_diag > 1e-3 {
        // Detect 2:1 shallow/steep slopes (e.g. 'A', 'V', 'W', 'N') so they
        // taper gracefully instead of over-thickening at the bend.
        let horiz_run =
            smoothstep(0.30, 0.05, (c - b).abs()) * smoothstep(0.30, 0.05, (f - e).abs());
        let vert_run =
            smoothstep(0.30, 0.05, (g - d).abs()) * smoothstep(0.30, 0.05, (h - e).abs());
        let is_2_to_1 = (horiz_run - vert_run).abs();
        let bevel_frac = 0.50 - 0.14 * is_2_to_1;
        let target = e + (bd_avg - e) * (bevel_frac * w_diag);
        return target.clamp(0.0, 1.0);
    }

    // Axis-aligned anti-aliased edge: coverage-preserving subpixel slope
    // reconstruction sharpens already-AA stems without thickening or blurring
    // crisp binary stems.
    let mut val = e;
    if (d - e) * (e - f) > 1e-4 {
        let lo = d.min(e);
        let hi = d.max(e);
        val = (val + 0.35 * (d - f)).clamp(lo, hi);
    }
    if (b - e) * (e - h) > 1e-4 {
        let lo = b.min(val);
        let hi = b.max(val);
        val = (val + 0.35 * (b - h)).clamp(lo, hi);
    }
    val.clamp(0.0, 1.0)
}

/// Separable Lanczos-2 resampler for single-channel normalized alpha `[0, 1]`.
fn resample_alpha_lanczos2(src: &[f32], sw: usize, sh: usize, w: usize, h: usize) -> Vec<f32> {
    let taps_x = crate::weights(sw, w, (crate::lanczos2, 2.0));
    let mut across = Vec::with_capacity(w * sh);
    for row in src.chunks_exact(sw.max(1)) {
        for (lo, ws) in &taps_x {
            let mut sum = 0.0_f32;
            for (v, &weight) in row.iter().skip(*lo).zip(ws) {
                sum += *v * weight;
            }
            across.push(sum.clamp(0.0, 1.0));
        }
    }
    let taps_y = crate::weights(sh, h, (crate::lanczos2, 2.0));
    let mut out = Vec::with_capacity(w * h);
    for (lo, ws) in taps_y {
        let rows: Vec<&[f32]> = across
            .chunks_exact(w.max(1))
            .skip(lo)
            .take(ws.len())
            .collect();
        for x in 0..w {
            let mut sum = 0.0_f32;
            for (row, &weight) in rows.iter().zip(&ws) {
                if let Some(&v) = row.get(x) {
                    sum += v * weight;
                }
            }
            out.push(sum.clamp(0.0, 1.0));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Path 2: OmniScale-2x / xBRZ-2x-lite edge-directed premultiplied RGBA
// ---------------------------------------------------------------------------

fn upscale_omniscale_2x(src: &[[f32; 4]], w: usize, h: usize) -> Vec<[f32; 4]> {
    let ow = w * 2;
    let oh = h * 2;
    let mut out = vec![[0.0_f32; 4]; ow * oh];

    let sample = |x: isize, y: isize| -> [f32; 4] {
        let cx = x.clamp(0, w.saturating_sub(1) as isize) as usize;
        let cy = y.clamp(0, h.saturating_sub(1) as isize) as usize;
        src.get(cy * w + cx).copied().unwrap_or([0.0; 4])
    };

    for y in 0..h {
        let yi = y as isize;
        let dy0 = (y * 2) * ow;
        let dy1 = (y * 2 + 1) * ow;
        for x in 0..w {
            let xi = x as isize;
            let a = sample(xi - 1, yi - 1);
            let b = sample(xi, yi - 1);
            let c = sample(xi + 1, yi - 1);
            let d = sample(xi - 1, yi);
            let e = sample(xi, yi);
            let f = sample(xi + 1, yi);
            let g = sample(xi - 1, yi + 1);
            let hv = sample(xi, yi + 1);
            let iv = sample(xi + 1, yi + 1);

            let e00 = omniscale_corner(a, b, c, d, e, f, g, hv, iv);
            let e10 = omniscale_corner(c, b, a, f, e, d, iv, hv, g);
            let e01 = omniscale_corner(g, hv, iv, d, e, f, a, b, c);
            let e11 = omniscale_corner(iv, hv, g, f, e, d, c, b, a);

            let dx = x * 2;
            if let Some(slot) = out.get_mut(dy0 + dx) {
                *slot = e00;
            }
            if let Some(slot) = out.get_mut(dy0 + dx + 1) {
                *slot = e10;
            }
            if let Some(slot) = out.get_mut(dy1 + dx) {
                *slot = e01;
            }
            if let Some(slot) = out.get_mut(dy1 + dx + 1) {
                *slot = e11;
            }
        }
    }
    out
}

/// Evaluates top-left subpixel `E00` using OmniScale-2x / xBRZ-2x-lite
/// edge-directed interpolation on premultiplied RGBA `[0.0, 255.0]`.
#[allow(clippy::too_many_arguments)]
#[inline]
fn omniscale_corner(
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
    e: [f32; 4],
    f: [f32; 4],
    g: [f32; 4],
    h: [f32; 4],
    i: [f32; 4],
) -> [f32; 4] {
    let dist_bd = color_dist(b, d);
    let dist_eb = color_dist(e, b);
    let dist_ed = color_dist(e, d);

    let bd_mid = lerp4(b, d, 0.5);
    let sim_bd = smoothstep(38.0, 10.0, dist_bd);
    let diff_e = smoothstep(14.0, 40.0, dist_eb.min(dist_ed));
    let all_ortho_same = smoothstep(36.0, 10.0, color_dist(f, bd_mid).max(color_dist(h, bd_mid)));
    let diag_connected = smoothstep(36.0, 10.0, color_dist(c, e).min(color_dist(g, e)));
    let not_isolated = 1.0 - all_ortho_same * (1.0 - diag_connected);
    let mut w_diag = sim_bd * diff_e * not_isolated;

    // Resolve 2×2 checkerboard / thin 1px diagonal competition (B–D vs A–E).
    let sim_ae = smoothstep(38.0, 10.0, color_dist(a, e));
    if sim_ae > 0.25 && w_diag > 1e-3 {
        let score_bd = sim_bd
            * (smoothstep(38.0, 10.0, color_dist(b, c))
                + smoothstep(38.0, 10.0, color_dist(d, g))
                + smoothstep(38.0, 10.0, color_dist(e, f))
                + smoothstep(38.0, 10.0, color_dist(e, h)));
        let score_ae = sim_ae
            * (smoothstep(38.0, 10.0, color_dist(e, i))
                + smoothstep(38.0, 10.0, color_dist(b, f))
                + smoothstep(38.0, 10.0, color_dist(d, h)));
        if score_ae >= score_bd {
            // Preserve the stronger A–E diagonal core on this pixel.
            w_diag *= 1.0 - sim_ae;
        }
    }

    if w_diag > 1e-3 {
        let horiz_run =
            smoothstep(38.0, 10.0, color_dist(c, b)) * smoothstep(38.0, 10.0, color_dist(f, e));
        let vert_run =
            smoothstep(38.0, 10.0, color_dist(g, d)) * smoothstep(38.0, 10.0, color_dist(h, e));
        let is_2_to_1 = (horiz_run - vert_run).abs();
        let bevel_frac = (0.50 - 0.15 * is_2_to_1) * w_diag;
        let bd_mid = lerp4(b, d, 0.5);
        return clamp_premul(lerp4(e, bd_mid, bevel_frac));
    }

    // No sharp diagonal corner: interpolate smoothly across low-contrast
    // interior shading while keeping crisp axis-aligned borders locked to E.
    let wb = 0.1875 * smoothstep(34.0, 8.0, dist_eb);
    let wd = 0.1875 * smoothstep(34.0, 8.0, dist_ed);
    let wa = 0.0625 * smoothstep(34.0, 8.0, color_dist(e, a)) * (wb * wd > 0.0) as u8 as f32;
    let we = 1.0 - wb - wd - wa;
    clamp_premul([
        we * e[0] + wb * b[0] + wd * d[0] + wa * a[0],
        we * e[1] + wb * b[1] + wd * d[1] + wa * a[1],
        we * e[2] + wb * b[2] + wd * d[2] + wa * a[2],
        we * e[3] + wb * b[3] + wd * d[3] + wa * a[3],
    ])
}

/// Perceptual YCbCr + alpha distance between two premultiplied `[0, 255]` pixels.
#[inline]
fn color_dist(p: [f32; 4], q: [f32; 4]) -> f32 {
    let dr = p[0] - q[0];
    let dg = p[1] - q[1];
    let db = p[2] - q[2];
    let da = p[3] - q[3];
    let dy = 0.299 * dr + 0.587 * dg + 0.114 * db;
    let du = -0.169 * dr - 0.331 * dg + 0.500 * db;
    let dv = 0.500 * dr - 0.419 * dg - 0.081 * db;
    (dy * dy + 0.5 * du * du + 0.5 * dv * dv + 1.5 * da * da).sqrt()
}

#[inline]
fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

// ---------------------------------------------------------------------------
// Path 3: Smooth-Gradient-Gated AMD FidelityFX CAS (5-tap cross kernel)
// ---------------------------------------------------------------------------

/// Applies smooth-gradient-gated AMD FidelityFX CAS on a premultiplied
/// `[0.0, 255.0]` RGBA buffer.
///
/// Key invariants:
/// - Smooth gradients with local 5-tap dynamic range `<= CAS_GRAD_LO` receive
///   exact `w = 0.0` (bit-for-bit untouched, zero banding or overshoot).
/// - Output channels are strictly clamped to the 5-tap neighborhood `[min, max]`
///   so crisp edges gain acutance with zero ringing halos.
/// - Unified weight across `[pr, pg, pb, a]` + final `0 <= rgb <= a` clamp
///   guarantees zero dark fringes on transparent edges.
pub(crate) fn apply_gated_cas(
    src: &[[f32; 4]],
    w: usize,
    h: usize,
    sharpness: f32,
) -> Vec<[f32; 4]> {
    if w < 3 || h < 3 || src.len() != w * h || sharpness <= 0.0 {
        return src.to_vec();
    }
    let peak = -1.0 / (8.0 - 3.0 * sharpness.clamp(0.0, 1.0));
    let inv255 = 1.0_f32 / 255.0;
    let mut out = Vec::with_capacity(w * h);

    let luma = |p: [f32; 4]| (0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]) * inv255;

    for y in 0..h {
        let y_prev = y.saturating_sub(1);
        let y_next = (y + 1).min(h - 1);
        let row_c = y * w;
        let row_n = y_prev * w;
        let row_s = y_next * w;

        for x in 0..w {
            let x_prev = x.saturating_sub(1);
            let x_next = (x + 1).min(w - 1);

            let c = src.get(row_c + x).copied().unwrap_or([0.0; 4]);
            let n = src.get(row_n + x).copied().unwrap_or(c);
            let s = src.get(row_s + x).copied().unwrap_or(c);
            let wt = src.get(row_c + x_prev).copied().unwrap_or(c);
            let e = src.get(row_c + x_next).copied().unwrap_or(c);

            let lc = luma(c);
            let ln = luma(n);
            let ls = luma(s);
            let lw = luma(wt);
            let le = luma(e);

            let mn_l = lc.min(ln).min(ls).min(lw).min(le);
            let mx_l = lc.max(ln).max(ls).max(lw).max(le);

            let ac = c[3] * inv255;
            let an = n[3] * inv255;
            let a_s = s[3] * inv255;
            let aw = wt[3] * inv255;
            let ae = e[3] * inv255;

            let mn_a = ac.min(an).min(a_s).min(aw).min(ae);
            let mx_a = ac.max(an).max(a_s).max(aw).max(ae);

            let range_l = mx_l - mn_l;
            let range_a = mx_a - mn_a;
            let range = range_l.max(range_a);

            // Smooth-gradient gate: untouched on low-contrast ramps/sheen.
            let gate = smoothstep(CAS_GRAD_LO, CAS_GRAD_HI, range);
            if gate <= 0.0 {
                out.push(clamp_premul(c));
                continue;
            }

            // AMD CAS headroom attenuation + transition-slope responsiveness
            // (activates inside blurred edge transitions while keeping extrema
            // conservative and strictly clamped to the 5-tap neighborhood).
            let (dom_c, dom_mn, dom_mx, dom_range) = if range_a > range_l {
                (ac, mn_a, mx_a, range_a)
            } else {
                (lc, mn_l, mx_l, range_l)
            };
            let headroom = (dom_mn.min(1.0 - dom_mx) / dom_mx.max(1e-5))
                .clamp(0.0, 1.0)
                .sqrt();
            let pos = (2.0 * (dom_c - dom_mn) / dom_range.max(1e-5) - 1.0)
                .abs()
                .clamp(0.0, 1.0);
            let transition = 0.65 * (1.0 - pos);
            let amp = headroom.max(transition);

            let weight = peak * amp * gate;
            let inv_norm = 1.0 / (1.0 + 4.0 * weight);
            let cas_ch = |cv: f32, nv: f32, sv: f32, wv: f32, ev: f32| -> f32 {
                let mn = cv.min(nv).min(sv).min(wv).min(ev);
                let mx = cv.max(nv).max(sv).max(wv).max(ev);
                let sharp = (cv + weight * (nv + sv + wv + ev)) * inv_norm;
                sharp.clamp(mn, mx)
            };
            let res = [
                cas_ch(c[0], n[0], s[0], wt[0], e[0]),
                cas_ch(c[1], n[1], s[1], wt[1], e[1]),
                cas_ch(c[2], n[2], s[2], wt[2], e[2]),
                cas_ch(c[3], n[3], s[3], wt[3], e[3]),
            ];
            out.push(clamp_premul(res));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Premultiplied conversion & separable resampling helpers
// ---------------------------------------------------------------------------

#[inline]
fn clamp_premul(p: [f32; 4]) -> [f32; 4] {
    let a = p[3].clamp(0.0, 255.0);
    [
        p[0].clamp(0.0, a),
        p[1].clamp(0.0, a),
        p[2].clamp(0.0, a),
        a,
    ]
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) fn to_premul(img: &Image) -> Option<Vec<[f32; 4]>> {
    let want = (img.width as usize).checked_mul(img.height as usize)?;
    let src: Vec<[f32; 4]> = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| {
            let k = f32::from(a) * (1.0 / 255.0);
            [
                f32::from(r) * k,
                f32::from(g) * k,
                f32::from(b) * k,
                f32::from(a),
            ]
        })
        .collect();
    (src.len() == want).then_some(src)
}

pub(crate) fn from_premul(w: u32, h: u32, buf: &[[f32; 4]]) -> Option<Image> {
    let want = (w as usize).checked_mul(h as usize)?;
    if buf.len() != want {
        return None;
    }
    let mut out = Vec::with_capacity(want * 4);
    for &[r, g, b, a] in buf {
        let a = a.clamp(0.0, 255.0);
        if a < 0.5 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            let k = 255.0 / a;
            let r_u8 = (r.clamp(0.0, a) * k).round().clamp(0.0, 255.0) as u8;
            let g_u8 = (g.clamp(0.0, a) * k).round().clamp(0.0, 255.0) as u8;
            let b_u8 = (b.clamp(0.0, a) * k).round().clamp(0.0, 255.0) as u8;
            let a_u8 = a.round().clamp(0.0, 255.0) as u8;
            out.extend_from_slice(&[r_u8, g_u8, b_u8, a_u8]);
        }
    }
    Image::rgba(w, h, out)
}

fn filtered_premul(
    src: &[[f32; 4]],
    sw: usize,
    sh: usize,
    w: usize,
    h: usize,
    kernel: (fn(f64) -> f64, f64),
) -> Option<Vec<[f32; 4]>> {
    if src.len() != sw.checked_mul(sh)? {
        return None;
    }
    let mut across = Vec::with_capacity(w.checked_mul(sh)?);
    let taps_x = crate::weights(sw, w, kernel);
    for row in src.chunks_exact(sw.max(1)) {
        for (lo, ws) in &taps_x {
            let [r, g, b, a] = crate::mix(row.iter().skip(*lo), ws);
            let a = a.clamp(0.0, 255.0);
            across.push([r.clamp(0.0, a), g.clamp(0.0, a), b.clamp(0.0, a), a]);
        }
    }
    let mut out = Vec::with_capacity(w.checked_mul(h)?);
    for (lo, ws) in crate::weights(sh, h, kernel) {
        let rows: Vec<&[[f32; 4]]> = across
            .chunks_exact(w.max(1))
            .skip(lo)
            .take(ws.len())
            .collect();
        for x in 0..w {
            let [r, g, b, a] = crate::mix(rows.iter().filter_map(|r| r.get(x)), &ws);
            let a = a.clamp(0.0, 255.0);
            out.push([r.clamp(0.0, a), g.clamp(0.0, a), b.clamp(0.0, a), a]);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mean absolute edge gradient (acutance proxy) across horizontal/vertical neighbors.
    fn edge_acutance(img: &Image) -> f64 {
        let (w, h) = (img.width as usize, img.height as usize);
        let px = img.rgba.as_chunks::<4>().0;
        let luma = |p: [u8; 4]| {
            let a = f64::from(p[3]) / 255.0;
            (0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2])) * a
        };
        let mut max_grad = 0.0_f64;
        let mut sum_sq = 0.0_f64;
        let mut count = 0usize;
        for y in 0..h {
            for x in 0..w {
                let c = luma(px[y * w + x]);
                if x + 1 < w {
                    let g = (luma(px[y * w + x + 1]) - c).abs();
                    max_grad = max_grad.max(g);
                    sum_sq += g * g;
                    count += 1;
                }
                if y + 1 < h {
                    let g = (luma(px[(y + 1) * w + x]) - c).abs();
                    max_grad = max_grad.max(g);
                    sum_sq += g * g;
                    count += 1;
                }
            }
        }
        (sum_sq / count.max(1) as f64).sqrt() + 0.25 * max_grad
    }

    #[test]
    fn smooth_gradient_has_zero_overshoot_or_banding_under_cas() {
        // Test both a dark Areia-style ramp (12..52) and a bright ramp (180..240).
        for (lo, hi) in [(12u8, 52u8), (180u8, 240u8)] {
            let (w, h) = (320u32, 32u32);
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for _y in 0..h {
                for x in 0..w {
                    let v = (f64::from(lo) + (f64::from(hi - lo) * f64::from(x) / f64::from(w - 1)))
                        .round() as u8;
                    rgba.extend_from_slice(&[v, v, v, 255]);
                }
            }
            let img = Image::rgba(w, h, rgba).expect("valid gradient");
            assert_eq!(classify_asset(&img), AssetClass::ContinuousTone);

            let upscaled = upscale(&img, w * 2, h * 2).expect("upscaled gradient");
            let cr_ref =
                crate::filtered(&img, w * 2, h * 2, (crate::catmull_rom, 2.0)).expect("cr ref");

            let row_off = (h as usize) * (w as usize * 2) * 4;
            let row_up = &upscaled.rgba[row_off..row_off + (w as usize * 2) * 4];
            let row_cr = &cr_ref.rgba[row_off..row_off + (w as usize * 2) * 4];

            let mut prev = row_up[0];
            for x in 0..(w as usize * 2) {
                let v = row_up[x * 4];
                let v_cr = row_cr[x * 4];
                assert!(
                    v >= lo && v <= hi,
                    "gradient [{lo}..{hi}] overshot at x={x}: got {v}"
                );
                assert!(
                    v >= prev,
                    "gradient [{lo}..{hi}] became non-monotonic (banding/ringing) at x={x}: prev={prev} -> {v}"
                );
                assert!(
                    v.abs_diff(v_cr) <= 1,
                    "smooth gradient must remain untouched by gated CAS at x={x}: cas={v} vs cr={v_cr}"
                );
                prev = v;
            }
        }
    }

    #[test]
    fn step_edge_and_diagonal_sprite_have_higher_acutance_than_catmull_rom() {
        // 1. Small flat UI sprite with a crisp 45° diagonal wedge (Path 2).
        let (sw, sh) = (32u32, 32u32);
        let mut sprite_px = Vec::with_capacity((sw * sh * 4) as usize);
        for y in 0..sh {
            for x in 0..sw {
                if x + y < sw {
                    sprite_px.extend_from_slice(&[240, 140, 30, 255]);
                } else {
                    sprite_px.extend_from_slice(&[24, 24, 28, 255]);
                }
            }
        }
        let sprite = Image::rgba(sw, sh, sprite_px).expect("valid sprite");
        assert_eq!(classify_asset(&sprite), AssetClass::SmallUiSprite);

        let sprite_up = upscale(&sprite, sw * 2, sh * 2).expect("upscaled sprite");
        let sprite_cr =
            crate::filtered(&sprite, sw * 2, sh * 2, (crate::catmull_rom, 2.0)).expect("cr");
        let ac_sprite = edge_acutance(&sprite_up);
        let ac_sprite_cr = edge_acutance(&sprite_cr);
        assert!(
            ac_sprite > ac_sprite_cr * 1.05,
            "Path 2 diagonal UI sprite must have higher acutance than Catmull-Rom: \
             hybrid={ac_sprite:.3} vs cr={ac_sprite_cr:.3}"
        );

        // 2. Large wallpaper (> 256 px) with crisp baked text/bar step edges (Path 3).
        let (lw, lh) = (300u32, 40u32);
        let mut wall_px = Vec::with_capacity((lw * lh * 4) as usize);
        for _y in 0..lh {
            for x in 0..lw {
                let c = if (x / 6) % 2 == 0 { 220 } else { 30 };
                wall_px.extend_from_slice(&[c, c, c, 255]);
            }
        }
        let wall = Image::rgba(lw, lh, wall_px).expect("valid wallpaper");
        assert_eq!(classify_asset(&wall), AssetClass::ContinuousTone);

        let wall_up = upscale(&wall, lw * 2, lh * 2).expect("upscaled wall");
        let wall_cr =
            crate::filtered(&wall, lw * 2, lh * 2, (crate::catmull_rom, 2.0)).expect("cr");
        let ac_wall = edge_acutance(&wall_up);
        let ac_wall_cr = edge_acutance(&wall_cr);
        assert!(
            ac_wall > ac_wall_cr * 1.02,
            "Path 3 CAS wallpaper step edges must have higher acutance than Catmull-Rom: \
             cas={ac_wall:.3} vs cr={ac_wall_cr:.3}"
        );
    }

    #[test]
    fn premultiplied_alpha_invariant_holds_across_all_three_upscale_paths() {
        // Path 1 (GlyphMask): pure white glyph on transparent.
        let mut p1 = vec![0u8; 16 * 16 * 4];
        for i in 2..14 {
            let off = (i * 16 + i) * 4;
            p1[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        let img1 = Image::rgba(16, 16, p1).expect("p1");
        assert_eq!(classify_asset(&img1), AssetClass::GlyphMask);

        // Path 2 (SmallUiSprite): two-tone flat icon on transparent.
        let mut p2 = vec![0u8; 24 * 24 * 4];
        for y in 4..20 {
            for x in 4..20 {
                let off = (y * 24 + x) * 4;
                let color = if x < 12 {
                    [255, 255, 255, 255]
                } else {
                    [255, 180, 60, 255]
                };
                p2[off..off + 4].copy_from_slice(&color);
            }
        }
        let img2 = Image::rgba(24, 24, p2).expect("p2");
        assert_eq!(classify_asset(&img2), AssetClass::SmallUiSprite);

        // Path 3 (ContinuousTone): >512 px wide pure-white bar on transparent.
        let mut p3 = vec![0u8; 540 * 16 * 4];
        for y in 4..12 {
            for x in 10..530 {
                let off = (y * 540 + x) * 4;
                p3[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let img3 = Image::rgba(540, 16, p3).expect("p3");
        assert_eq!(classify_asset(&img3), AssetClass::ContinuousTone);

        for (name, img, check_pure_white) in [
            ("Path 1 GlyphMask", &img1, true),
            ("Path 2 SmallUiSprite", &img2, false),
            ("Path 3 ContinuousTone", &img3, true),
        ] {
            for factor in [1.5_f64, 2.0, 3.0] {
                let tw = (f64::from(img.width) * factor).round() as u32;
                let th = (f64::from(img.height) * factor).round() as u32;
                let out = upscale(img, tw, th).expect("upscale succeeds");
                for &[r, g, b, a] in out.rgba.as_chunks::<4>().0 {
                    if a == 0 {
                        assert_eq!(
                            [r, g, b, a],
                            [0, 0, 0, 0],
                            "{name} @ {factor}x leaked RGB on transparent pixel"
                        );
                    } else {
                        // In premultiplied coordinates, pr <= a holds unconditionally;
                        // in straight RGBA8, verify zero dark fringes on pure-white edges.
                        let pr = (f32::from(r) * f32::from(a) / 255.0).round() as u16;
                        let pg = (f32::from(g) * f32::from(a) / 255.0).round() as u16;
                        let pb = (f32::from(b) * f32::from(a) / 255.0).round() as u16;
                        assert!(
                            pr <= u16::from(a) && pg <= u16::from(a) && pb <= u16::from(a),
                            "{name} @ {factor}x violated premul bound: [{r},{g},{b},{a}]"
                        );
                        if check_pure_white {
                            assert_eq!(
                                [r, g, b],
                                [255, 255, 255],
                                "{name} @ {factor}x produced dark/color halo on white edge: [{r},{g},{b},{a}]"
                            );
                        } else {
                            // Two-tone icon (min channel >= 60 on all opaque pixels) must
                            // never drop below 55 into a dark transparent-black fringe.
                            assert!(
                                r >= 250 && g >= 175 && b >= 55,
                                "{name} @ {factor}x produced dark fringe on colored edge: [{r},{g},{b},{a}]"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn bitmap_glyph_diagonal_reconstructs_smooth_contour_without_blockiness() {
        // 5x5 crisp 1px diagonal stroke (like '/' or 'X' leg) on transparent.
        let mut rgba = vec![0u8; 5 * 5 * 4];
        for i in 0..5usize {
            let off = (i * 5 + i) * 4;
            rgba[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        let glyph = Image::rgba(5, 5, rgba).expect("valid glyph");
        assert_eq!(classify_asset(&glyph), AssetClass::GlyphMask);

        let up2 = upscale_glyph(&glyph, 10, 10).expect("2x glyph");
        let a = |x: usize, y: usize| up2.rgba[(y * 10 + x) * 4 + 3];

        // 1. Continuous 100% solid diagonal centerline across all 10 pixels.
        for i in 0..10 {
            assert_eq!(
                a(i, i),
                255,
                "diagonal centerline broken at ({i},{i}): alpha={}",
                a(i, i)
            );
        }
        // 2. Smooth anti-aliased bevels along both shoulders (no 2x2 binary blocks!).
        let mut smooth_shoulders = 0usize;
        for i in 0..9 {
            let upper = a(i + 1, i);
            let lower = a(i, i + 1);
            assert!(
                (80..=180).contains(&upper) && (80..=180).contains(&lower),
                "expected smooth anti-aliased diagonal shoulder at step {i}, got upper={upper}, lower={lower}"
            );
            smooth_shoulders += 2;
        }
        assert_eq!(smooth_shoulders, 18);
        // 3. Far-off-diagonal pixels remain cleanly transparent (zero Catmull-Rom halo).
        assert_eq!(a(0, 9), 0);
        assert_eq!(a(9, 0), 0);
        assert_eq!(a(0, 4), 0);
        assert_eq!(a(4, 0), 0);

        // 4. Fractional 1.5x downstep (5x5 -> 8x8) also succeeds cleanly without halos.
        let up15 = upscale_glyph(&glyph, 8, 8).expect("1.5x glyph");
        assert_eq!((up15.width, up15.height), (8, 8));
        assert!(
            up15.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[3] == 0 || p[..3] == [255, 255, 255])
        );
    }
}
