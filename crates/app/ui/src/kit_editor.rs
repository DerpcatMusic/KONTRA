//! Reusable MORF token-compliant widgets and interactive canvases for the
//! unified Library Editor Mode: hierarchy tree rows, bipolar modulation bars,
//! interactive Key×Velocity mapping canvas with edge-drag handles, interactive
//! Wave/Loop/Crossfade canvas, per-slot CPU profiler bar, and line-numbered
//! script code views with inline diagnostics.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_protocol::edit::{EditOp, EditorZone};
use morf::prelude::*;

use crate::kit::{edges, interactive, latch, rect_path};
use crate::theme::{
    CONTROL, HAIR, INSET, MARK, NOTCH, SMALL, SPACE, TEXT, TIGHT, accent, hairline, lift, secondary,
};

static NEXT_TX: AtomicU64 = AtomicU64::new(1);

struct ActiveDrag {
    canvas_id: String,
    handle: u8,
    tx_id: u64,
}

thread_local! {
    static DRAG: RefCell<Option<ActiveDrag>> = const { RefCell::new(None) };
}

fn drag_handle(ui: &Ui, id: &str, size: Size, handles: &[(u8, Point)]) -> Option<(u8, u64, Point)> {
    let r = ui.get(id);
    let at = ui.local(id);
    if r.pressed
        && let Some(p) = at
    {
        let hit = handles
            .iter()
            .map(|&(tag, hp)| (tag, (hp.x - p.x).hypot(hp.y - p.y)))
            .filter(|&(_, d)| d <= TEXT)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((handle, _)) = hit {
            let tx_id = NEXT_TX.fetch_add(1, Ordering::Relaxed);
            DRAG.with(|cell| {
                *cell.borrow_mut() = Some(ActiveDrag {
                    canvas_id: id.to_owned(),
                    handle,
                    tx_id,
                });
            });
        }
    }
    let active = DRAG.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|d| d.canvas_id == id)
            .map(|d| (d.handle, d.tx_id))
    });
    if r.released || !r.held {
        DRAG.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.as_ref().is_some_and(|d| d.canvas_id == id) {
                *slot = None;
            }
        });
    }
    let (handle, tx_id) = active?;
    let p = at?;
    let clamped = Point::new(p.x.clamp(0., size.width), p.y.clamp(0., size.height));
    Some((handle, tx_id, clamped))
}

fn surface_size(ui: &Ui, id: &str) -> Option<Size> {
    ui.scene()
        .and_then(|s| s.surface(id))
        .map(|s| s.frame.size)
        .filter(|s| s.width > 1. && s.height > 1.)
}

fn zone_rect_norm(z: &EditorZone) -> (f64, f64, f64, f64) {
    let x0 = f64::from(z.key_lo) / 128.;
    let x1 = f64::from(z.key_hi.saturating_add(1).min(128)) / 128.;
    let y0 = 1. - f64::from(z.vel_hi) / 127.;
    let y1 = 1. - f64::from(z.vel_lo.saturating_sub(1)) / 127.;
    (x0, x1, y0, y1)
}

fn zone_edge_handles(z: &EditorZone, s: Size) -> [(u8, Point); 4] {
    let (x0, x1, y0, y1) = zone_rect_norm(z);
    let (px0, px1, py0, py1) = (x0 * s.width, x1 * s.width, y0 * s.height, y1 * s.height);
    let (mx, my) = ((px0 + px1) * 0.5, (py0 + py1) * 0.5);
    [
        (0, Point::new(px0, my)), // left key edge
        (1, Point::new(px1, my)), // right key edge
        (2, Point::new(mx, py0)), // top velocity edge (vel_hi)
        (3, Point::new(mx, py1)), // bottom velocity edge (vel_lo)
    ]
}

/// Interactive Key×Velocity mapping canvas with draggable left/right key edges
/// and top/bottom velocity edges on the selected zone (`tx_id` coalesced).
/// Returns `(element, clicked_zone_index, Option<(tx_id, EditOp)>)`.
#[allow(
    clippy::type_complexity,
    reason = "a tuple key or result used in one place"
)]
pub fn mapping_canvas(
    ui: &mut Ui,
    id: &str,
    zones: &[&EditorZone],
    selected_zone: Option<usize>,
    color: Color,
) -> (El, Option<usize>, Option<(u64, EditOp)>) {
    let mut picked = None;
    let mut edit = None;
    let selected = selected_zone.and_then(|idx| zones.iter().find(|z| z.index == idx).copied());

    if let Some(size) = surface_size(ui, id) {
        if let Some(z) = selected {
            let handles = zone_edge_handles(z, size);
            if let Some((handle, tx_id, p)) = drag_handle(ui, id, size, &handles) {
                let key = ((p.x / size.width) * 128.).floor().clamp(0., 127.) as u8;
                let vel = (127. - (p.y / size.height) * 127.).round().clamp(1., 127.) as u8;
                let op = match handle {
                    0 => {
                        let lo = key.min(z.key_hi);
                        (lo != z.key_lo).then_some(EditOp::SetZoneKeyRange {
                            group: z.group,
                            zone: z.index,
                            lo,
                            hi: z.key_hi,
                            root: z.root,
                        })
                    }
                    1 => {
                        let hi = key.max(z.key_lo);
                        (hi != z.key_hi).then_some(EditOp::SetZoneKeyRange {
                            group: z.group,
                            zone: z.index,
                            lo: z.key_lo,
                            hi,
                            root: z.root,
                        })
                    }
                    2 => {
                        let hi = vel.max(z.vel_lo);
                        (hi != z.vel_hi).then_some(EditOp::SetZoneVelRange {
                            group: z.group,
                            zone: z.index,
                            lo: z.vel_lo,
                            hi,
                        })
                    }
                    _ => {
                        let lo = vel.min(z.vel_hi);
                        (lo != z.vel_lo).then_some(EditOp::SetZoneVelRange {
                            group: z.group,
                            zone: z.index,
                            lo,
                            hi: z.vel_hi,
                        })
                    }
                };
                if let Some(op) = op {
                    edit = Some((tx_id, op));
                }
            }
        }
        if edit.is_none()
            && ui.get(id).clicked
            && let Some(p) = ui.local(id)
        {
            let key = ((p.x / size.width) * 128.).floor().clamp(0., 127.) as u8;
            let vel = (127. - (p.y / size.height) * 127.).round().clamp(1., 127.) as u8;
            picked = zones
                .iter()
                .find(|z| {
                    (z.key_lo..=z.key_hi).contains(&key) && (z.vel_lo..=z.vel_hi).contains(&vel)
                })
                .map(|z| z.index);
        }
    }

    let rects: Vec<(usize, (f64, f64, f64, f64), u8, bool)> = zones
        .iter()
        .map(|z| {
            (
                z.index,
                zone_rect_norm(z),
                z.root,
                selected_zone == Some(z.index),
            )
        })
        .collect();
    let el = canvas(move |s| {
        let mut draw = Vec::with_capacity(rects.len() * 3 + 16);
        if s.width <= 1. || s.height <= 1. {
            return draw;
        }
        for k in (12..128).step_by(12) {
            let x = (f64::from(k) / 128.) * s.width;
            draw.push(Draw::fill(rect_path(x, 0., x + 1., s.height), hairline()));
        }
        let mid_y = s.height * 0.5;
        draw.push(Draw::fill(
            rect_path(0., mid_y, s.width, mid_y + 1.),
            hairline(),
        ));
        for &(_, (x0, x1, y0, y1), root, is_sel) in rects
            .iter()
            .filter(|r| !r.3)
            .chain(rects.iter().filter(|r| r.3))
        {
            let (px0, px1) = (x0 * s.width, (x1 * s.width).max(x0 * s.width + 2.));
            let (py0, py1) = (y0 * s.height, (y1 * s.height).max(y0 * s.height + 2.));
            let r = rect_path(px0, py0, px1, py1);
            draw.push(Draw::fill(
                r.clone(),
                Fill::from(color.with_alpha(if is_sel { 0.45 } else { 0.25 })),
            ));
            draw.push(Draw::stroke(
                r,
                if is_sel {
                    Fill::from(Role::Ink)
                } else {
                    Fill::from(color)
                },
                if is_sel { 1.5 } else { 1. },
            ));
            let rx = ((f64::from(root) + 0.5) / 128.) * s.width;
            draw.push(Draw::fill(
                rect_path(rx, py0, rx + 2., py1),
                Fill::from(color),
            ));
            if is_sel {
                let (mx, my, hr) = ((px0 + px1) * 0.5, (py0 + py1) * 0.5, 3.5);
                for (hx, hy) in [(px0, my), (px1, my), (mx, py0), (mx, py1)] {
                    let h = rect_path(hx - hr, hy - hr, hx + hr, hy + hr);
                    draw.push(Draw::fill(h.clone(), Fill::from(color)));
                    draw.push(Draw::stroke(h, Fill::from(Role::Ink), 1.));
                }
            }
        }
        draw
    })
    .w(Len::Pct(100.))
    .h(CONTROL * 4.5)
    .fill(Role::Raised)
    .stroke(hairline())
    .stroke_width(HAIR)
    .cursor(Cursor::Grab)
    .tracks_pointer()
    .named("Zone mapping canvas")
    .tip("Click a zone to select · drag selected zone edges to resize key or velocity bounds")
    .id(id.to_owned());

    (el, picked, edit)
}

/// Interactive waveform / loop / crossfade canvas with draggable loop-start,
/// loop-end, and crossfade markers emitting `EditOp::SetZoneLoop` (`tx_id` coalesced).
pub fn wave_loop_canvas(
    ui: &mut Ui,
    id: &str,
    zone: &EditorZone,
    color: Color,
) -> (El, Option<(u64, EditOp)>) {
    let total = zone.end.max(zone.loop_end).max(zone.start + 1).max(1000);
    let total_f = f64::from(total);
    let ls = zone.loop_start.min(total);
    let le = zone.loop_end.min(total);
    let has_loop = le > ls;
    let xf = zone.loop_crossfade.min(le.saturating_sub(ls));
    let xf_pos = le.saturating_sub(xf);

    let mut edit = None;
    if let Some(size) = surface_size(ui, id) {
        let top_y = TIGHT * 2.;
        let bot_y = (size.height - TIGHT * 2.).max(top_y);
        let handles = [
            (0, Point::new(f64::from(ls) / total_f * size.width, top_y)),
            (1, Point::new(f64::from(le) / total_f * size.width, top_y)),
            (
                2,
                Point::new(f64::from(xf_pos) / total_f * size.width, bot_y),
            ),
        ];
        if let Some((handle, tx_id, p)) = drag_handle(ui, id, size, &handles) {
            let sample = ((p.x / size.width) * total_f).round().clamp(0., total_f) as u32;
            let (new_ls, new_le, new_xf) = match handle {
                0 => {
                    let s = sample.min(le.saturating_sub(1));
                    (s, le.max(s + 1).min(total), xf.min(le.saturating_sub(s)))
                }
                1 => {
                    let e = sample.max(ls.saturating_add(1)).min(total);
                    (ls, e, xf.min(e.saturating_sub(ls)))
                }
                _ => {
                    let x = le.saturating_sub(sample).min(le.saturating_sub(ls));
                    (ls, le, x)
                }
            };
            if (new_ls, new_le, new_xf) != (zone.loop_start, zone.loop_end, zone.loop_crossfade) {
                edit = Some((
                    tx_id,
                    EditOp::SetZoneLoop {
                        group: zone.group,
                        zone: zone.index,
                        start: new_ls,
                        end: new_le,
                        crossfade: new_xf,
                        zero_crossing_snap: false,
                    },
                ));
            }
        }
    }

    let peaks = zone.peaks.clone();
    let (ls_t, le_t, xf_t) = (
        f64::from(ls) / total_f,
        f64::from(le) / total_f,
        f64::from(xf_pos) / total_f,
    );
    let el = canvas(move |s| {
        let mut draw = Vec::with_capacity(peaks.len().max(48) + 16);
        if s.width <= 1. || s.height <= 1. {
            return draw;
        }
        let mid = s.height * 0.5;
        draw.push(Draw::fill(
            rect_path(0., mid, s.width, mid + 1.),
            hairline(),
        ));
        if peaks.is_empty() {
            let bars = 48usize;
            let bw = (s.width / bars as f64).max(2.);
            for i in 0..bars {
                let u = i as f64 / bars as f64;
                let amp = (0.18 + 0.62 * (u * std::f64::consts::PI).sin() * (1. - 0.35 * u))
                    .clamp(0.08, 0.85);
                let h = amp * mid * 0.85;
                let x = u * s.width;
                draw.push(Draw::fill(
                    rect_path(x, mid - h, (x + bw * 0.7).min(s.width), mid + h),
                    Fill::from(color.with_alpha(0.32)),
                ));
            }
        } else {
            let bw = (s.width / peaks.len() as f64).max(1.);
            for (i, &pk) in peaks.iter().enumerate() {
                let h = f64::from(pk.abs().clamp(0.02, 1.)) * mid * 0.9;
                let x = i as f64 / peaks.len() as f64 * s.width;
                draw.push(Draw::fill(
                    rect_path(x, mid - h, (x + bw).min(s.width), mid + h),
                    Fill::from(color.with_alpha(0.5)),
                ));
            }
        }
        let (lx0, lx1, xfx) = (ls_t * s.width, le_t * s.width, xf_t * s.width);
        if has_loop {
            draw.push(Draw::fill(
                rect_path(lx0, 0., lx1.max(lx0 + 2.), s.height),
                Fill::from(color.with_alpha(0.18)),
            ));
            if xfx < lx1 {
                draw.push(Draw::fill(
                    rect_path(xfx, 0., lx1, s.height),
                    Role::Ink.alpha(0.12),
                ));
            }
        }
        let hr = 4.;
        for (mx, top) in [(lx0, true), (lx1, true), (xfx, false)] {
            let line_fill = if top {
                Fill::from(color)
            } else {
                Role::Ink.alpha(0.75)
            };
            draw.push(Draw::fill(
                rect_path(mx - 0.5, 0., mx + 0.5, s.height),
                line_fill.clone(),
            ));
            let hy = if top { hr + 2. } else { s.height - hr - 2. };
            let h = rect_path(mx - hr, hy - hr, mx + hr, hy + hr);
            draw.push(Draw::fill(h.clone(), line_fill));
            draw.push(Draw::stroke(h, Fill::from(Role::Ink), 1.));
        }
        draw
    })
    .w(Len::Pct(100.))
    .h(CONTROL * 3.5)
    .fill(Role::Raised)
    .stroke(hairline())
    .stroke_width(HAIR)
    .cursor(Cursor::Grab)
    .tracks_pointer()
    .named("Wave and loop editor canvas")
    .tip("Drag top markers for loop start/end · bottom marker for loop crossfade")
    .id(id.to_owned());

    (el, edit)
}

/// Per-slot script CPU profiler bar (`0..=500 µs/block` budget).
pub fn cpu_bar(cpu_us: f32) -> El {
    let frac = (f64::from(cpu_us) / 500.).clamp(0., 1.);
    let hot = cpu_us >= 250.;
    let bar = canvas(move |s| {
        let mut draw = vec![Draw::fill(rect_path(0., 0., s.width, s.height), lift(2))];
        let fill = if hot {
            Fill::from(Role::Warning)
        } else {
            Fill::from(accent())
        };
        let w = (s.width * frac).max(if frac > 0. { 2. } else { 0. });
        if w > 0. {
            draw.push(Draw::fill(rect_path(0., 0., w, s.height), fill));
        }
        draw
    })
    .w(CONTROL * 3.)
    .h(TIGHT * 2.)
    .clip()
    .stroke(hairline())
    .stroke_width(HAIR)
    .shrink(0);
    row![
        bar,
        caption(format!("{cpu_us:.1} µs"))
            .fill(if hot {
                Fill::from(Role::Warning)
            } else {
                secondary()
            })
            .lines(1)
            .shrink(0),
    ]
    .gap(TIGHT)
    .align(Align::Center)
    .tip(format!(
        "Script slot CPU: {cpu_us:.1} µs/block (500 µs budget)"
    ))
}

/// Indented hierarchy row for `Part -> Group -> Zone` navigation.
#[allow(clippy::too_many_arguments)]
pub fn tree_row(
    ui: &mut Ui,
    id: &str,
    depth: usize,
    title: &str,
    badge: &str,
    accent: Color,
    selected: bool,
    muted: Option<bool>,
    solo: Option<bool>,
) -> (El, bool, Option<bool>, Option<bool>) {
    let row_id: Id = id.into();
    let clicked = ui.get(row_id.clone()).activated();
    let mut mute_out = None;
    let mut solo_out = None;

    let indent = INSET * (depth as f64);
    let pip = block(MARK, TEXT).radius(HAIR).fill(accent);
    let label = body(title.to_owned())
        .lines(1)
        .min_w(0)
        .grow(1.)
        .tip(title.to_owned());

    let mut items = vec![pip, label];
    if !badge.is_empty() {
        items.push(
            caption(badge.to_owned())
                .fill(secondary())
                .lines(1)
                .shrink(0),
        );
    }
    if let Some(m) = muted {
        let r = latch(ui, format!("{id}-m"), "M", "Mute group", m);
        if r.changed {
            mute_out = Some(!m);
        }
        items.push(r.el);
    }
    if let Some(s) = solo {
        let r = latch(ui, format!("{id}-s"), "S", "Solo group", s);
        if r.changed {
            solo_out = Some(!s);
        }
        items.push(r.el);
    }

    let bg = if selected {
        Role::Raised
    } else {
        Role::Surface
    };
    let el = row(items)
        .gap(TIGHT)
        .align(Align::Center)
        .pad(edges(TIGHT, SPACE, TIGHT, SPACE + indent))
        .radius(NOTCH)
        .fill(bg)
        .w(Len::Pct(100.))
        .min_h(CONTROL)
        .focusable()
        .a11y(A11y::Button)
        .named(title.to_owned())
        .id(row_id);
    (interactive(el), clicked, mute_out, solo_out)
}

/// Compact bipolar modulation depth readout with live activity indicator.
pub fn bipolar_bar(depth: f32, live_offset: f32) -> El {
    let pct = (depth.clamp(-1.0, 1.0) * 100.0).round() as i32;
    let live_pct = (live_offset.clamp(-1.0, 1.0) * 100.0).round() as i32;
    let active = live_offset.abs() > 0.005;
    let summary = if active {
        format!("{pct:+}% (live {live_pct:+}%)")
    } else {
        format!("{pct:+}%")
    };
    row![
        block(MARK, TEXT)
            .radius(HAIR)
            .fill(if active { Role::Ink } else { Role::Raised }),
        caption(summary).fill(secondary()).lines(1).shrink(0),
    ]
    .gap(TIGHT)
    .align(Align::Center)
    .pad(edges(NOTCH, TIGHT, NOTCH, TIGHT))
    .radius(NOTCH)
    .stroke(hairline())
    .stroke_width(HAIR)
}

/// Line-numbered scrollable script preview with inline diagnostics.
pub fn code_view(id: &str, source: &str, diagnostics: &[(u32, String)]) -> El {
    let mut rows = Vec::new();
    if source.is_empty() {
        rows.push(
            body("No script source loaded for this slot.".to_owned())
                .fill(secondary())
                .pad(SPACE),
        );
    } else {
        for (idx, line) in source.lines().enumerate() {
            let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
            let diag = diagnostics.iter().find(|(ln, _)| *ln == line_no);
            let mut line_items = vec![
                caption(format!("{line_no:>4}"))
                    .fill(secondary())
                    .w(TEXT * 3.)
                    .shrink(0),
                body(line.to_owned())
                    .text_size(SMALL)
                    .lines(1)
                    .min_w(0)
                    .grow(1.),
            ];
            if let Some((_, msg)) = diag {
                line_items.push(
                    caption(msg.clone())
                        .fill(Role::Warning)
                        .lines(1)
                        .shrink(0)
                        .tip(msg.clone()),
                );
            }
            rows.push(
                row(line_items)
                    .gap(SPACE)
                    .align(Align::Center)
                    .pad(edges(0., SPACE, 0., SPACE))
                    .w(Len::Pct(100.)),
            );
        }
    }
    col(rows)
        .gap(NOTCH)
        .pad(SPACE)
        .radius(TIGHT)
        .fill(Role::Surface)
        .stroke(hairline())
        .stroke_width(HAIR)
        .w(Len::Pct(100.))
        .min_h(CONTROL * 4.)
        .scroll()
        .id(id.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_zone() -> EditorZone {
        EditorZone {
            group: 0,
            index: 2,
            sample_name: "C3.wav".into(),
            key_lo: 48,
            key_hi: 72,
            vel_lo: 20,
            vel_hi: 100,
            root: 60,
            start: 0,
            end: 1000,
            loop_start: 200,
            loop_end: 800,
            loop_crossfade: 100,
            purged: false,
            peaks: vec![0.2, 0.8, 0.5, 0.3],
        }
    }

    fn ptr_down(x: f64, y: f64) -> Input {
        Input {
            pointer: PointerInput {
                pos: Some(Point::new(x, y)),
                buttons: Buttons::PRIMARY,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn mapping_canvas_edge_drag_emits_coalesced_key_range() {
        let mut ui = Ui::default();
        let z = sample_zone();
        let size = Size::new(512., 200.);
        // Frame 1: lay out canvas so surface bounds exist.
        let (el, _, _) = mapping_canvas(&mut ui, "map-test", &[&z], Some(2), accent());
        assert!(ui.frame(el, Some(size), Input::default(), 1. / 60.).is_ok());

        // Frame 2: press on left key edge handle (key_lo = 48 -> x = 48/128 * 512 = 192, mid y).
        let (x0, _, y0, y1) = zone_rect_norm(&z);
        let sx = x0 * 512.;
        let sy = (y0 + y1) * 0.5 * 200.;
        let (el, _, _) = mapping_canvas(&mut ui, "map-test", &[&z], Some(2), accent());
        assert!(ui.frame(el, Some(size), ptr_down(sx, sy), 1. / 60.).is_ok());

        // Frame 3: process press & start drag; submit drag move to key 36 (x = 144).
        let (el, _, _) = mapping_canvas(&mut ui, "map-test", &[&z], Some(2), accent());
        assert!(
            ui.frame(el, Some(size), ptr_down(144., sy), 1. / 60.)
                .is_ok()
        );

        // Frame 4: read edit1 & submit drag move to key 32 (x = 128).
        let (el, _, edit1) = mapping_canvas(&mut ui, "map-test", &[&z], Some(2), accent());
        assert!(
            ui.frame(el, Some(size), ptr_down(128., sy), 1. / 60.)
                .is_ok()
        );

        // Frame 5: read edit2.
        let (el, _, edit2) = mapping_canvas(&mut ui, "map-test", &[&z], Some(2), accent());
        assert!(ui.frame(el, Some(size), Input::default(), 1. / 60.).is_ok());

        let (tx1, lo1) = match edit1 {
            Some((tx, EditOp::SetZoneKeyRange { lo, .. })) => (tx, lo),
            other => panic!("expected first key-range edit, got {other:?}"),
        };
        let (tx2, lo2) = match edit2 {
            Some((tx, EditOp::SetZoneKeyRange { lo, .. })) => (tx, lo),
            other => panic!("expected second key-range edit, got {other:?}"),
        };
        assert_eq!(tx1, tx2, "continuous drag must coalesce tx_id");
        assert!(lo1 < 48 && lo2 < lo1);
    }

    #[test]
    fn wave_loop_canvas_drag_emits_coalesced_loop_edit() {
        let mut ui = Ui::default();
        let z = sample_zone();
        let size = Size::new(500., 120.);
        let (el, _) = wave_loop_canvas(&mut ui, "wave-test", &z, accent());
        assert!(ui.frame(el, Some(size), Input::default(), 1. / 60.).is_ok());

        // Press loop-start marker (200/1000 * 500 = 100, y = TIGHT * 2).
        let (el, _) = wave_loop_canvas(&mut ui, "wave-test", &z, accent());
        assert!(
            ui.frame(el, Some(size), ptr_down(100., TIGHT * 2.), 1. / 60.)
                .is_ok()
        );

        // Process press, then drag right to x = 150 (sample 300).
        let (el, _) = wave_loop_canvas(&mut ui, "wave-test", &z, accent());
        assert!(
            ui.frame(el, Some(size), ptr_down(150., TIGHT * 2.), 1. / 60.)
                .is_ok()
        );

        // Read edit1, then drag to x = 200 (sample 400).
        let (el, edit1) = wave_loop_canvas(&mut ui, "wave-test", &z, accent());
        assert!(
            ui.frame(el, Some(size), ptr_down(200., TIGHT * 2.), 1. / 60.)
                .is_ok()
        );

        // Read edit2.
        let (el, edit2) = wave_loop_canvas(&mut ui, "wave-test", &z, accent());
        assert!(ui.frame(el, Some(size), Input::default(), 1. / 60.).is_ok());

        let (tx1, s1) = match edit1 {
            Some((
                tx,
                EditOp::SetZoneLoop {
                    start, end: 800, ..
                },
            )) => (tx, start),
            other => panic!("expected first loop edit, got {other:?}"),
        };
        let (tx2, s2) = match edit2 {
            Some((
                tx,
                EditOp::SetZoneLoop {
                    start, end: 800, ..
                },
            )) => (tx, start),
            other => panic!("expected second loop edit, got {other:?}"),
        };
        assert_eq!(tx1, tx2, "continuous loop drag must coalesce tx_id");
        assert!(s1 > 200 && s2 > s1);
    }
}
