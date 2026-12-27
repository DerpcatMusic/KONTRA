//! Converts simple `.svg` assets into MORF 2 native GPU [`Draw`] commands so
//! vector UI art (e.g. Conflux knobs, needles, rings, and logos) stays
//! razor-sharp at every zoom level, DPI, and rotation angle without raster
//! blurring. Complex SVGs using features MORF 2's vector pipeline does not
//! natively mirror (filters, masks, clip paths, patterns, embedded bitmaps,
//! text, non-normal blend modes, or skewed/anisotropic strokes/gradients)
//! return `None` so the caller falls back seamlessly to exact-physical-pixel
//! `resvg` rasterization.

use std::sync::Arc;

use morf::geometry::{
    Cap, ColorStop, ColorStops, Draw, FillRule, Gradient, Join, Paint, Path, Point, SpreadMode,
    StrokeStyle,
};
use resvg::usvg;

/// Resolution-independent vector drawing parsed from an `.svg` file.
#[derive(Clone, Debug)]
pub struct VectorSvg {
    /// Intrinsic SVG size in viewBox points.
    pub width: f32,
    pub height: f32,
    /// Stable content hash of the raw `.svg` bytes for `CanvasKey` retention.
    pub content_hash: u64,
    /// True if any draw command uses strokes or gradients (non-uniform display
    /// scaling falls back to `resvg` so strokes and gradient iso-lines/radii
    /// never distort asymmetrically).
    pub needs_uniform_scale: bool,
    /// Vector draw commands in SVG root coordinates (`0..width`, `0..height`).
    pub draws: Arc<[Draw]>,
}

/// Attempts to parse `bytes` into a pure MORF 2 [`VectorSvg`].
/// Returns `None` if parsing fails, the SVG is empty, or it uses features that
/// require `resvg` rasterization.
pub(crate) fn parse_svg(bytes: &[u8], content_hash: u64) -> Option<VectorSvg> {
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let (width, height) = (size.width(), size.height());
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return None;
    }
    // Reject SVGs whose transformed fill/stroke bounds overflow the viewBox
    // because MORF keyed canvases do not clip to (0..width, 0..height) like resvg.
    let bbox = tree.root().abs_stroke_bounding_box()?;
    const VIEWBOX_EPS: f32 = 1e-2;
    if !bbox.left().is_finite()
        || !bbox.top().is_finite()
        || !bbox.right().is_finite()
        || !bbox.bottom().is_finite()
        || bbox.left() < -VIEWBOX_EPS
        || bbox.top() < -VIEWBOX_EPS
        || bbox.right() > width + VIEWBOX_EPS
        || bbox.bottom() > height + VIEWBOX_EPS
    {
        return None;
    }
    let mut draws = Vec::new();
    let mut needs_uniform_scale = false;
    walk_group(tree.root(), 1.0, &mut draws, &mut needs_uniform_scale)?;
    if draws.is_empty() {
        return None;
    }
    Some(VectorSvg {
        width,
        height,
        content_hash,
        needs_uniform_scale,
        draws: Arc::from(draws),
    })
}

fn walk_group(
    group: &usvg::Group,
    parent_opacity: f32,
    draws: &mut Vec<Draw>,
    needs_uniform_scale: &mut bool,
) -> Option<()> {
    if group.blend_mode() != usvg::BlendMode::Normal
        || group.mask().is_some()
        || !group.filters().is_empty()
        || group.clip_path().is_some()
    {
        return None;
    }
    let opacity = (parent_opacity * group.opacity().get()).clamp(0.0, 1.0);
    // Multiplying cumulative group opacity into each child is exact for
    // single-child groups, but can darken overlapping siblings inside an
    // isolated translucent ancestor group.
    if opacity < 1.0 - 1e-4 && group.children().len() > 1 {
        return None;
    }
    if opacity <= 0.0 {
        return Some(());
    }
    for node in group.children() {
        match node {
            usvg::Node::Group(child) => walk_group(child, opacity, draws, needs_uniform_scale)?,
            usvg::Node::Path(path) => emit_path(path, opacity, draws, needs_uniform_scale)?,
            usvg::Node::Image(_) | usvg::Node::Text(_) => return None,
        }
    }
    Some(())
}

fn emit_path(
    path: &usvg::Path,
    opacity: f32,
    draws: &mut Vec<Draw>,
    needs_uniform_scale: &mut bool,
) -> Option<()> {
    if !path.is_visible() {
        return Some(());
    }
    // A path with both fill and stroke inside a translucent ancestor group
    // requires isolated-group compositing; fall back to resvg.
    if opacity < 1.0 - 1e-4 && path.fill().is_some() && path.stroke().is_some() {
        return None;
    }
    let ts = path.abs_transform();
    let morf_path = convert_path(path.data(), ts);
    if morf_path.is_empty() {
        return Some(());
    }
    let emit_fill = |draws: &mut Vec<Draw>, needs_uniform_scale: &mut bool| -> Option<()> {
        let Some(fill) = path.fill() else {
            return Some(());
        };
        let alpha = (opacity * fill.opacity().get()).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return Some(());
        }
        let paint = convert_paint(fill.paint(), ts, alpha, needs_uniform_scale)?;
        let rule = match fill.rule() {
            usvg::FillRule::NonZero => FillRule::NonZero,
            usvg::FillRule::EvenOdd => FillRule::EvenOdd,
        };
        draws.push(Draw::Fill {
            path: morf_path.clone(),
            paint,
            rule,
        });
        Some(())
    };
    let emit_stroke = |draws: &mut Vec<Draw>, needs_uniform_scale: &mut bool| -> Option<()> {
        let Some(stroke) = path.stroke() else {
            return Some(());
        };
        let alpha = (opacity * stroke.opacity().get()).clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return Some(());
        }
        // Only uniform similarity transforms keep circular/constant-width strokes exact.
        let scale = similarity_scale(ts)?;
        let paint = convert_paint(stroke.paint(), ts, alpha, needs_uniform_scale)?;
        let cap = match stroke.linecap() {
            usvg::LineCap::Butt => Cap::Butt,
            usvg::LineCap::Round => Cap::Round,
            usvg::LineCap::Square => Cap::Square,
        };
        let join = match stroke.linejoin() {
            usvg::LineJoin::Miter => Join::Miter,
            usvg::LineJoin::Round => Join::Round,
            usvg::LineJoin::Bevel => Join::Bevel,
            usvg::LineJoin::MiterClip => return None,
        };
        let dash = stroke
            .dasharray()
            .map(|d| d.iter().map(|&v| v * scale).collect())
            .unwrap_or_default();
        let style = StrokeStyle {
            width: stroke.width().get() * scale,
            cap,
            join,
            miter_limit: stroke.miterlimit().get(),
            dash,
            dash_offset: stroke.dashoffset() * scale,
        };
        draws.push(Draw::Stroke {
            path: morf_path.clone(),
            paint,
            style,
        });
        *needs_uniform_scale = true;
        Some(())
    };

    match path.paint_order() {
        usvg::PaintOrder::FillAndStroke => {
            emit_fill(draws, needs_uniform_scale)?;
            emit_stroke(draws, needs_uniform_scale)?;
        }
        usvg::PaintOrder::StrokeAndFill => {
            emit_stroke(draws, needs_uniform_scale)?;
            emit_fill(draws, needs_uniform_scale)?;
        }
    }
    Some(())
}

fn convert_path(data: &usvg::tiny_skia_path::Path, ts: usvg::Transform) -> Path {
    use usvg::tiny_skia_path::PathSegment;
    let mut out = Path::new();
    for seg in data.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                out.move_to(map_pt(ts, p.x, p.y));
            }
            PathSegment::LineTo(p) => {
                out.line_to(map_pt(ts, p.x, p.y));
            }
            PathSegment::QuadTo(c, p) => {
                out.quad_to(map_pt(ts, c.x, c.y), map_pt(ts, p.x, p.y));
            }
            PathSegment::CubicTo(c1, c2, p) => {
                out.cubic_to(
                    map_pt(ts, c1.x, c1.y),
                    map_pt(ts, c2.x, c2.y),
                    map_pt(ts, p.x, p.y),
                );
            }
            PathSegment::Close => {
                out.close();
            }
        }
    }
    out
}

#[inline]
fn map_pt(ts: usvg::Transform, x: f32, y: f32) -> Point {
    Point::new(ts.sx * x + ts.kx * y + ts.tx, ts.ky * x + ts.sy * y + ts.ty)
}

/// Returns the uniform scale factor if `ts` is an orthogonal similarity
/// transform (translation + rotation/reflection + uniform scale, no skew or
/// anisotropic stretch); otherwise `None`.
fn similarity_scale(ts: usvg::Transform) -> Option<f32> {
    let c0_sq = ts.sx * ts.sx + ts.ky * ts.ky;
    let c1_sq = ts.kx * ts.kx + ts.sy * ts.sy;
    let dot = ts.sx * ts.kx + ts.ky * ts.sy;
    let max_sq = c0_sq.max(c1_sq);
    if !max_sq.is_finite() || max_sq <= 1e-12 {
        return None;
    }
    if dot.abs() > 1e-3 * max_sq || (c0_sq - c1_sq).abs() > 2e-3 * max_sq {
        return None;
    }
    let s = c0_sq.sqrt();
    (s.is_finite() && s > 0.0).then_some(s)
}

fn convert_paint(
    paint: &usvg::Paint,
    abs_ts: usvg::Transform,
    alpha: f32,
    needs_uniform_scale: &mut bool,
) -> Option<Paint> {
    match paint {
        usvg::Paint::Color(c) => Some(Paint::Solid(rgba_linear(*c, alpha))),
        usvg::Paint::LinearGradient(lg) => {
            let gts = abs_ts.pre_concat(lg.transform());
            // Linear gradient iso-lines remain perpendicular to (start -> end)
            // only under similarity transforms.
            let _ = similarity_scale(gts)?;
            let start = map_pt(gts, lg.x1(), lg.y1());
            let end = map_pt(gts, lg.x2(), lg.y2());
            let stops = convert_stops(lg.stops(), alpha)?;
            let spread = convert_spread(lg.spread_method());
            *needs_uniform_scale = true;
            Some(Paint::Gradient(
                Gradient::linear(start, end, stops).with_spread(spread),
            ))
        }
        usvg::Paint::RadialGradient(rg) => {
            let gts = abs_ts.pre_concat(rg.transform());
            let scale = similarity_scale(gts)?;
            let center = map_pt(gts, rg.cx(), rg.cy());
            let focal = map_pt(gts, rg.fx(), rg.fy());
            let radius = rg.r().get() * scale;
            let focal_radius = rg.fr().get() * scale;
            if !radius.is_finite() || radius <= 0.0 {
                return None;
            }
            let stops = convert_stops(rg.stops(), alpha)?;
            let spread = convert_spread(rg.spread_method());
            let grad = if (focal.x - center.x).abs() <= 1e-4
                && (focal.y - center.y).abs() <= 1e-4
                && focal_radius <= 1e-4
            {
                Gradient::radial(center, radius, stops).with_spread(spread)
            } else {
                Gradient::focal_radial(center, radius, focal, focal_radius, stops)
                    .with_spread(spread)
            };
            *needs_uniform_scale = true;
            Some(Paint::Gradient(grad))
        }
        usvg::Paint::Pattern(_) => None,
    }
}

fn convert_stops(stops: &[usvg::Stop], alpha: f32) -> Option<ColorStops> {
    if stops.is_empty() {
        return None;
    }
    let out: ColorStops = stops
        .iter()
        .map(|s| ColorStop {
            offset: s.offset().get(),
            rgba: rgba_linear(s.color(), (s.opacity().get() * alpha).clamp(0.0, 1.0)),
        })
        .collect();
    Some(out)
}

fn convert_spread(method: usvg::SpreadMethod) -> SpreadMode {
    match method {
        usvg::SpreadMethod::Pad => SpreadMode::Clamp,
        usvg::SpreadMethod::Repeat => SpreadMode::Repeat,
        usvg::SpreadMethod::Reflect => SpreadMode::Reflect,
    }
}

#[inline]
fn srgb_u8_to_lin(v: u8) -> f32 {
    let c = f32::from(v) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn rgba_linear(c: usvg::Color, alpha: f32) -> [f32; 4] {
    [
        srgb_u8_to_lin(c.red),
        srgb_u8_to_lin(c.green),
        srgb_u8_to_lin(c.blue),
        alpha.clamp(0.0, 1.0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_solid_gradient_and_stroked_svg_into_native_draws() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32" viewBox="0 0 32 32">
            <defs>
                <linearGradient id="g" x1="0" y1="0" x2="32" y2="0" gradientUnits="userSpaceOnUse">
                    <stop offset="0" stop-color="#ffffff"/>
                    <stop offset="1" stop-color="#000000" stop-opacity="0.5"/>
                </linearGradient>
            </defs>
            <rect x="2" y="2" width="28" height="28" rx="4" fill="url(#g)"/>
            <line x1="16" y1="4" x2="16" y2="14" fill="none" stroke="#ff0000" stroke-width="2" stroke-linecap="round"/>
        </svg>"##;
        let parsed = parse_svg(svg, 42).expect("simple SVG must parse to native vectors");
        assert_eq!((parsed.width, parsed.height), (32.0, 32.0));
        assert_eq!(parsed.content_hash, 42);
        assert!(parsed.needs_uniform_scale);
        assert_eq!(parsed.draws.len(), 2);
        assert!(matches!(
            &parsed.draws[0],
            Draw::Fill {
                paint: Paint::Gradient(Gradient::Linear { .. }),
                ..
            }
        ));
        assert!(matches!(
            &parsed.draws[1],
            Draw::Stroke {
                paint: Paint::Solid([r, g, b, a]),
                style: StrokeStyle { cap: Cap::Round, .. },
                ..
            } if (*r - 1.0).abs() < 1e-4 && g.abs() < 1e-4 && b.abs() < 1e-4 && (*a - 1.0).abs() < 1e-4
        ));
    }

    #[test]
    fn falls_back_on_filter_mask_clip_or_non_uniform_stroke() {
        let with_filter = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <defs><filter id="f"><feGaussianBlur stdDeviation="2"/></filter></defs>
            <rect width="16" height="16" fill="#fff" filter="url(#f)"/>
        </svg>"##;
        assert!(parse_svg(with_filter, 1).is_none());

        let with_clip = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <defs><clipPath id="c"><circle cx="8" cy="8" r="6"/></clipPath></defs>
            <rect width="16" height="16" fill="#fff" clip-path="url(#c)"/>
        </svg>"##;
        assert!(parse_svg(with_clip, 2).is_none());

        let skewed_stroke = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <g transform="scale(2, 1)"><line x1="0" y1="4" x2="8" y2="4" stroke="#fff" stroke-width="2"/></g>
        </svg>"##;
        assert!(parse_svg(skewed_stroke, 3).is_none());

        // Nested translucent group with multiple grandchildren requires isolated compositing.
        let nested_translucent = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <g opacity="0.5"><g><rect x="2" y="2" width="10" height="10" fill="#fff"/><rect x="4" y="4" width="10" height="10" fill="#000"/></g></g>
        </svg>"##;
        assert!(parse_svg(nested_translucent, 4).is_none());

        // Path with both fill and stroke inside a translucent group falls back to resvg.
        let translucent_fill_stroke = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <g opacity="0.5"><rect x="3" y="3" width="10" height="10" fill="#fff" stroke="#000" stroke-width="2"/></g>
        </svg>"##;
        assert!(parse_svg(translucent_fill_stroke, 5).is_none());

        // Geometry extending outside viewBox falls back to resvg for exact viewBox clipping.
        let viewbox_overflow = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">
            <rect x="-4" y="0" width="24" height="16" fill="#fff"/>
        </svg>"##;
        assert!(parse_svg(viewbox_overflow, 6).is_none());
    }
}
