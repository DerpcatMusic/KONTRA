//! A Kontakt 8 `native_ui` shape ([`model::Kind::Shape`]): a rounded
//! rectangle or a ring's arc, rendered with MORF 2 primitives.

use kontra_ui_model as model;
use morf::dsl::{CanvasKey, canvas_keyed};
use morf::geometry::Point;
use morf::geometry::vector::{Draw, Paint, Path};
use morf::prelude::*;

/// Draws `shape` at `w × h` view points, optionally rotated clockwise by
/// `rotation` degrees around its center and translated by `shift` view points.
pub(super) fn draw(
    shape: model::Shape,
    page_width: f64,
    (w, h): (f64, f64),
    color: Option<model::Rgba>,
    rotation: f64,
    shift: (f64, f64),
) -> Option<El> {
    let col = super::color(color?);
    let k = w / page_width.max(f64::EPSILON);
    let rot = if rotation.is_finite() { rotation } else { 0.0 };
    match shape {
        model::Shape::Rect { radius } if rot.abs() <= 1e-4 && shift == (0.0, 0.0) => {
            let r = ((radius * k).min(w / 2.0).min(h / 2.0).max(0.0)) as f32;
            Some(morf_kit::plate(col, []).w(w).h(h).radius(r))
        }
        _ => {
            let path = outline(shape, page_width, (w, h), rot, shift)?;
            let rgba = col.to_linear_rgba().to_array();
            let key = CanvasKey::new(0x5348_4150_4501_u64)
                .of(&rgba.map(f32::to_bits))
                .of(&[page_width, w, h, rot, shift.0, shift.1].map(f64::to_bits))
                .of(&shape_discriminant(shape))
                .finish();
            let paint = Paint::Solid(rgba);
            Some(
                canvas_keyed(key, move |_| vec![Draw::fill(path.clone(), paint.clone())])
                    .w(w)
                    .h(h),
            )
        }
    }
}

fn shape_discriminant(shape: model::Shape) -> (u8, u64, u64, u64) {
    match shape {
        model::Shape::Rect { radius } => (0, radius.to_bits(), 0, 0),
        model::Shape::Ring {
            thickness,
            start,
            sweep,
        } => (1, thickness.to_bits(), start.to_bits(), sweep.to_bits()),
    }
}

/// Computes the vector outline [`Path`] for `shape` in view points (with
/// optional clockwise `rotation` degrees around `(w/2, h/2)` and `shift`
/// translation). Returns `None` for degenerate zero-area shapes.
pub(crate) fn outline(
    shape: model::Shape,
    page_width: f64,
    (w, h): (f64, f64),
    rotation: f64,
    (sx, sy): (f64, f64),
) -> Option<Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let k = w / page_width.max(f64::EPSILON);
    let rot = if rotation.is_finite() { rotation } else { 0.0 };
    match shape {
        model::Shape::Rect { radius } => {
            let r = ((radius * k).min(w / 2.0).min(h / 2.0).max(0.0)) as f32;
            let (wf, hf) = (w as f32, h as f32);
            let (cx, cy) = (wf * 0.5, hf * 0.5);
            let (dx0, dy0) = (sx as f32, sy as f32);
            let (sin, cos) = rot.to_radians().sin_cos();
            let (sin, cos) = (sin as f32, cos as f32);
            let at = |x: f32, y: f32| -> Point {
                let (rx, ry) = (x - cx, y - cy);
                Point::new(
                    cx + rx * cos - ry * sin + dx0,
                    cy + rx * sin + ry * cos + dy0,
                )
            };
            let mut p = Path::new();
            if r <= 1e-4 {
                p.move_to(at(0.0, 0.0))
                    .line_to(at(wf, 0.0))
                    .line_to(at(wf, hf))
                    .line_to(at(0.0, hf))
                    .close();
            } else {
                // Cubic Bezier circle-quarter constant: 4/3 * tan(pi/8).
                const KAPPA: f32 = 0.552_284_8;
                let c = r * KAPPA;
                p.move_to(at(r, 0.0))
                    .line_to(at(wf - r, 0.0))
                    .cubic_to(at(wf - r + c, 0.0), at(wf, r - c), at(wf, r))
                    .line_to(at(wf, hf - r))
                    .cubic_to(at(wf, hf - r + c), at(wf - r + c, hf), at(wf - r, hf))
                    .line_to(at(r, hf))
                    .cubic_to(at(r - c, hf), at(0.0, hf - r + c), at(0.0, hf - r))
                    .line_to(at(0.0, r))
                    .cubic_to(at(0.0, r - c), at(r - c, 0.0), at(r, 0.0))
                    .close();
            }
            Some(p)
        }
        model::Shape::Ring {
            thickness,
            start,
            sweep,
        } => {
            if !thickness.is_finite()
                || thickness <= 0.0
                || !start.is_finite()
                || !sweep.is_finite()
                || sweep.abs() <= 1e-4
            {
                return None;
            }
            let outer = (w.min(h) * 0.5) as f32;
            if outer <= 1e-4 {
                return None;
            }
            let inner = ((w.min(h) * 0.5) - thickness * k).max(0.0) as f32;
            let center = Point::new((w * 0.5 + sx) as f32, (h * 0.5 + sy) as f32);
            let sweep_deg = sweep.clamp(-360.0, 360.0);
            let a = (start + rot).to_radians() as f32;
            let sw = sweep_deg.to_radians() as f32;
            let mut p = Path::new();
            if inner <= 1e-4 {
                if sweep_deg.abs() >= 360.0 - 1e-4 {
                    p.circle(center, outer);
                } else {
                    p.wedge(center, outer, a, sw);
                }
            } else if sweep_deg.abs() >= 360.0 - 1e-4 {
                // Full 360° ring: outer forward + inner backward closed loops (zero seam).
                p.arc(center, outer, a, sw).close();
                p.arc(center, inner, a + sw, -sw).close();
            } else {
                // Partial annular sector: outer arc forward, radial line to inner, inner arc back, close.
                p.arc(center, outer, a, sw);
                p.arc(center, inner, a + sw, -sw);
                p.close();
            }
            Some(p)
        }
    }
}

/// Returns the local bounding box `(min_x, min_y, max_x, max_y)` of a `w × h`
/// rectangle rotated clockwise by `rotation` degrees around `(w/2, h/2)`.
pub(super) fn rotated_rect_bounds((w, h): (f64, f64), rotation: f64) -> (f64, f64, f64, f64) {
    let (sin, cos) = rotation.to_radians().sin_cos();
    let rw = w * cos.abs() + h * sin.abs();
    let rh = w * sin.abs() + h * cos.abs();
    let min_x = (w - rw) * 0.5;
    let min_y = (h - rh) * 0.5;
    (min_x, min_y, min_x + rw, min_y + rh)
}
