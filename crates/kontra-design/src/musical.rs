//! Musical composites (piano keybed, key×velocity mapping grid, waveform loop
//! strip, ADSR/filter curve view) built from MORF 2 kit primitives and `morf_kit::art`.

use std::hash::{Hash, Hasher};

use morf::prelude::*;
use morf::widgets::{BinSpectrum, FreqScale, NUM_BINS};
use morf_kit::{Ink, Role, Shape, Tone, Type, art, container};

use crate::layout::{
    Response, a11y_role, color_box, dim, hhair, on_plane, place_at, pointer_local, tinted,
    tone_box, vtight,
};
use crate::tokens::{
    CONTROL, HAIR, LookSet, MARK, NOTCH, Palette, SMALL, SPACE, TIGHT, accent, edges, fade_color,
    hairline, key_black_border, key_black_held, key_label_light, key_tint_color, kit, kit_with_ink,
    linear_alpha, palette, resolve_fill,
};

pub use crate::tokens::tint_key;

const BLACK: [bool; 12] = [
    false, true, false, true, false, false, true, false, true, false, true, false,
];

#[must_use]
fn is_black(note: u8) -> bool {
    BLACK.get(usize::from(note % 12)).copied().unwrap_or(false)
}

/// `note`'s name with middle C as C3.
#[must_use]
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = NAMES.get(usize::from(note % 12)).copied().unwrap_or("?");
    format!("{name}{}", i32::from(note / 12) - 2)
}

/// Data displayed on the piano keybed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keys {
    pub range: (u8, u8),
    pub held: Vec<u8>,
    pub spans: Vec<(Vec<(u8, u8)>, Color)>,
    pub switches: Vec<(u8, Color)>,
    pub script: Vec<(u8, Color)>,
    pub declared: Vec<(u8, bool)>,
    pub names: Vec<(u8, String)>,
}

fn rect_contour(x: f32, y: f32, w: f32, h: f32) -> Vec<(f32, f32)> {
    vec![(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}

fn filled_outline_box(
    w: f32,
    h: f32,
    fill_color: Color,
    fill_alpha: f32,
    border_color: Color,
    border_w: f32,
) -> El {
    let mut t = kit_with_ink(fill_color);
    t.color.accent = border_color;
    let pts = rect_contour(0.0, 0.0, w, h);
    let shapes = vec![
        Shape::Fill {
            contours: vec![pts.clone()],
            ink: Ink::Tone(Tone::Ink),
            alpha: fill_alpha,
        },
        Shape::Line {
            pts,
            width: border_w,
            closed: true,
            ink: Ink::Tone(Tone::Accent),
            alpha: 1.0,
        },
    ];
    art(
        &t,
        shapes,
        (w.max(1.0), h.max(1.0)),
        (w.max(1.0), h.max(1.0)),
        false,
    )
    .pass_through()
}

fn key_layout(range: (u8, u8), width: f32) -> Vec<(u8, f32, f32)> {
    let whites = (range.0..=range.1).filter(|&n| !is_black(n)).count().max(1);
    let kw = width / whites as f32;
    let mut x = 0.0_f32;
    (range.0..=range.1)
        .map(|n| {
            if is_black(n) {
                (n, x - kw * 0.3, kw * 0.6)
            } else {
                x += kw;
                (n, x - kw, kw)
            }
        })
        .collect()
}

fn band_span(all: &[(u8, f32, f32)], lo: u8, hi: u8) -> Option<(f32, f32)> {
    let key = |n: u8| all.iter().find(|k| k.0 == n);
    let first = all.iter().find(|k| k.0 >= lo)?;
    let last = all.iter().rev().find(|k| k.0 <= hi)?;
    let x0 = match lo.checked_sub(1).filter(|&n| is_black(n)).and_then(key) {
        Some(b) => first.1.max(b.1 + b.2),
        None => first.1,
    };
    let x1 = match hi.checked_add(1).filter(|&n| is_black(n)).and_then(key) {
        Some(b) => (last.1 + last.2).min(b.1),
        None => last.1 + last.2,
    };
    Some((x0, x1))
}

fn note_at(range: (u8, u8), w: f32, key_h: f32, top: f32, px: f32, py: f32) -> Option<u8> {
    if py < top || w <= 0.0 || key_h <= 0.0 {
        return None;
    }
    let whites = (range.0..=range.1).filter(|&n| !is_black(n)).count().max(1);
    let kw = w / whites as f32;
    let upper = (py - top) < key_h * 0.62;
    let mut x = 0.0_f32;
    let mut hit_white = None;
    for n in range.0..=range.1 {
        if is_black(n) {
            let (bx, bw) = (x - kw * 0.3, kw * 0.6);
            if upper && px >= bx && px < bx + bw {
                return Some(n);
            }
        } else {
            if px >= x && px < x + kw {
                hit_white = Some(n);
            }
            x += kw;
        }
    }
    hit_white
}

#[derive(Default)]
struct FnvHasher(u64);

impl FnvHasher {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    fn new() -> Self {
        Self(Self::OFFSET)
    }
}

impl Hasher for FnvHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }
}

fn hash_color(h: &mut FnvHasher, c: Color) {
    for v in [c.0.l, c.0.c, c.0.h, c.0.a] {
        v.to_bits().hash(h);
    }
}

fn keybed_memo_id(id: &str) -> u64 {
    let mut h = FnvHasher::new();
    0x4B45_5942_4544_0001_u64.hash(&mut h);
    id.hash(&mut h);
    h.finish()
}

fn keybed_visual_key(keys: &Keys, total_w: f32, height: f32, pal: &Palette) -> u64 {
    let mut h = FnvHasher::new();
    (keys.range, total_w.to_bits(), height.to_bits()).hash(&mut h);
    for c in [
        pal.ground,
        pal.accent,
        pal.key_white,
        pal.key_white_unplayed,
        pal.key_black,
        pal.key_black_unplayed,
        pal.key_held,
        pal.key_label,
    ] {
        hash_color(&mut h, c);
    }
    keys.held.hash(&mut h);
    for slice in [&keys.script, &keys.switches] {
        slice.len().hash(&mut h);
        for &(n, c) in slice {
            n.hash(&mut h);
            hash_color(&mut h, c);
        }
    }
    keys.spans.len().hash(&mut h);
    for (ranges, c) in &keys.spans {
        ranges.hash(&mut h);
        hash_color(&mut h, *c);
    }
    keys.declared.hash(&mut h);
    h.finish()
}

fn fill_first<T: Copy>(lut: &mut [Option<T>; 128], pairs: impl IntoIterator<Item = (u8, T)>) {
    for (n, val) in pairs {
        if let Some(s) = lut.get_mut(usize::from(n))
            && s.is_none()
        {
            *s = Some(val);
        }
    }
}

fn build_keybed_layers(
    keys: &Keys,
    total_w: f32,
    height: f32,
    top: f32,
    key_h: f32,
    pal: &Palette,
) -> El {
    let mut held_lut = [false; 128];
    for &n in &keys.held {
        if let Some(s) = held_lut.get_mut(usize::from(n)) {
            *s = true;
        }
    }
    let (mut script_lut, mut switch_lut, mut span_lut, mut declared_lut) =
        ([None; 128], [None; 128], [None; 128], [None; 128]);
    fill_first(&mut script_lut, keys.script.iter().copied());
    fill_first(&mut switch_lut, keys.switches.iter().copied());
    fill_first(
        &mut span_lut,
        keys.spans.iter().flat_map(|(ranges, c)| {
            ranges
                .iter()
                .flat_map(move |&(lo, hi)| (lo..=hi.min(127)).map(move |n| (n, *c)))
        }),
    );
    fill_first(&mut declared_lut, keys.declared.iter().copied());

    let any_span = !keys.spans.is_empty();
    let key_face = |note: u8, black: bool| -> Color {
        let idx = usize::from(note.min(127));
        if held_lut.get(idx).copied().unwrap_or(false) {
            return if black {
                key_black_held()
            } else {
                pal.key_held
            };
        }
        if let Some(c) = script_lut.get(idx).copied().flatten() {
            return tint_key(c, black);
        }
        if let Some(c) = switch_lut.get(idx).copied().flatten() {
            return key_tint_color(c, black, true);
        }
        let dead = declared_lut.get(idx).copied().flatten().map_or(
            any_span && span_lut.get(idx).copied().flatten().is_none(),
            |on| !on,
        );
        if dead {
            return if black {
                pal.key_black_unplayed
            } else {
                pal.key_white_unplayed
            };
        }
        if let Some(c) = span_lut.get(idx).copied().flatten() {
            return key_tint_color(c, black, false);
        }
        if black { pal.key_black } else { pal.key_white }
    };

    let all = key_layout(keys.range, total_w);
    let mut layers = Vec::new();
    let bar_h = (MARK - HAIR).max(1.0);
    let has_switches = !keys.switches.is_empty();
    if has_switches {
        for &(n, x, kw) in &all {
            if let Some(c) = switch_lut.get(usize::from(n.min(127))).copied().flatten() {
                layers.push(
                    place_at(
                        color_box(kw.max(HAIR), bar_h, c).pass_through(),
                        x.max(0.0),
                        0.0,
                    )
                    .pass_through(),
                );
            }
        }
    }
    let skip_rows = usize::from(has_switches);
    for (row_idx, (ranges, color)) in keys.spans.iter().take(4 - skip_rows).enumerate() {
        let y = (row_idx + skip_rows) as f32 * MARK;
        for &(lo, hi) in ranges {
            if let Some((x0, x1)) = band_span(&all, lo, hi)
                && x1 > x0
            {
                layers.push(
                    place_at(
                        color_box((x1 - x0).max(HAIR), bar_h, *color).pass_through(),
                        x0.max(0.0),
                        y,
                    )
                    .pass_through(),
                );
            }
        }
    }

    let white_keys: Vec<El> = (keys.range.0..=keys.range.1)
        .filter(|&n| !is_black(n))
        .map(|n| {
            color_box(0.0, key_h, key_face(n, false))
                .grow(1.0)
                .basis(0.0)
                .pass_through()
        })
        .collect();
    layers.push(
        place_at(
            hhair(white_keys)
                .align(Align::Stretch)
                .w(Len::Pct(100.0))
                .h(key_h)
                .pass_through(),
            0.0,
            top,
        )
        .pass_through(),
    );

    let octaves: Vec<El> = (keys.range.0..=keys.range.1)
        .step_by(12)
        .map(|n| {
            let ink = if key_face(n, false).0.l > 0.55 {
                pal.key_label
            } else {
                key_label_light()
            };
            col![
                spacer(),
                tinted(note_name(n), Type::Micro, ink)
                    .text_size(SMALL - NOTCH)
                    .lines(1)
            ]
            .align(Align::Start)
            .pad(edges(0.0, 0.0, TIGHT, TIGHT))
            .grow(1.0)
            .basis(0.0)
            .w(0.0)
            .h(key_h)
            .pass_through()
        })
        .collect();
    layers.push(
        place_at(
            row(octaves)
                .align(Align::Stretch)
                .w(Len::Pct(100.0))
                .h(key_h)
                .pass_through(),
            0.0,
            top,
        )
        .pass_through(),
    );

    let (black_h, black_border) = (key_h * 0.62, key_black_border());
    for &(n, x, kw) in all.iter().filter(|k| is_black(k.0)) {
        let key_el = filled_outline_box(
            kw.max(NOTCH),
            black_h,
            key_face(n, true),
            1.0,
            black_border,
            HAIR,
        );
        layers.push(place_at(key_el, x.max(0.0), top).pass_through());
    }
    stack(layers).w(Len::Pct(100.0)).h(height).pass_through()
}

/// Interactive piano keybed with `Ui::memo` caching.
pub fn keyboard(
    ui: &mut Ui,
    id: &str,
    keys: &Keys,
    playing: &mut Option<u8>,
    height: f32,
) -> Response<Vec<(u8, bool)>> {
    let pal = palette(LookSet::Kontra);
    let band_count = (usize::from(!keys.switches.is_empty()) + keys.spans.len()).min(4);
    let top = band_count as f32 * MARK;
    let key_h = (height - top).max(CONTROL);

    let rect = ui.rect(id);
    let dragging = ui.active(id);
    let under = pointer_local(ui, id).zip(rect).and_then(|((px, py), r)| {
        let (px, py) = if dragging {
            (
                px.clamp(0.0, (r.w - 0.001).max(0.0)),
                py.clamp(top, (r.h - 0.001).max(top)),
            )
        } else {
            (px, py)
        };
        note_at(keys.range, r.w, (r.h - top).max(1.0), top, px, py)
    });
    let pressed = ui.active(id) || (ui.hovered(id) && ui.last_buttons().primary);
    let mut events = Vec::new();
    let want = if pressed { under } else { None };
    if want != *playing {
        events.extend(playing.map(|n| (n, false)));
        events.extend(want.map(|n| (n, true)));
        *playing = want;
    }

    let total_w = rect.map_or(CONTROL * 28.0, |r| r.w.max(1.0));
    let visual = ui.memo(
        keybed_memo_id(id),
        keybed_visual_key(keys, total_w, height, &pal),
        |_| build_keybed_layers(keys, total_w, height, top, key_h, &pal),
    );

    let tip_text = under.map(|n| {
        keys.names.iter().find(|(k, _)| *k == n).map_or_else(
            || note_name(n),
            |(_, name)| format!("{} · {name}", note_name(n)),
        )
    });

    let mut bed = on_plane(Role::Canvas, stack![visual].w(Len::Pct(100.0)).h(height))
        .clip()
        .cursor(Cursor::Pointer)
        .focusable()
        .a11y(a11y_role("Keyboard", "group", under.map(note_name)))
        .id(id);
    if let Some(t) = tip_text {
        bed = bed.tip(t);
    }
    Response {
        changed: events,
        el: bed,
    }
}

/// One zone rectangle for [`mapping_grid`].
#[derive(Clone, Copy, Debug)]
pub struct ZoneBox {
    pub index: usize,
    pub key_lo: u8,
    pub key_hi: u8,
    pub vel_lo: u8,
    pub vel_hi: u8,
}

/// Interactive key × velocity mapping grid over the full `0..=127` MIDI span.
pub fn mapping_grid(
    ui: &mut Ui,
    id: &str,
    zones: &[ZoneBox],
    selected: Option<usize>,
    tint: Color,
    height: f32,
) -> (El, Option<usize>) {
    let colored: Vec<(ZoneBox, Color)> = zones.iter().copied().map(|z| (z, tint)).collect();
    mapping_grid_ranged(ui, id, &colored, (0, 127), selected, height)
}

/// Interactive key × velocity mapping grid over `range` (`(lo, hi)` inclusive).
pub fn mapping_grid_ranged(
    ui: &mut Ui,
    id: &str,
    zones: &[(ZoneBox, Color)],
    range: (u8, u8),
    selected: Option<usize>,
    height: f32,
) -> (El, Option<usize>) {
    let lo = range.0;
    let hi = range.1.max(lo);
    let keys = f32::from(hi - lo + 1);
    let rect = ui.rect(id);
    let clicked = if ui.clicked(id) {
        pointer_local(ui, id).zip(rect).and_then(|((px, py), r)| {
            if r.w <= 1.0 || r.h <= 1.0 {
                return None;
            }
            let key = lo + ((px / r.w) * keys).floor().clamp(0.0, keys - 1.0) as u8;
            let vel = (127.0 - (py / r.h) * 127.0).floor().clamp(1.0, 127.0) as u8;
            zones
                .iter()
                .find(|(z, _)| {
                    key >= z.key_lo && key <= z.key_hi && vel >= z.vel_lo && vel <= z.vel_hi
                })
                .map(|(z, _)| z.index)
        })
    } else {
        None
    };

    let pal = palette(LookSet::Kontra);
    let mut layers = Vec::with_capacity(zones.len() + 2);
    layers.push(tone_box(Len::Fill, Len::Fill, Tone::Surface).pass_through());

    let octaves = usize::from((hi - lo + 1) / 12);
    if octaves > 1 {
        let oct_cols: Vec<El> = (0..octaves)
            .flat_map(|o| {
                let mut cell = vec![spacer().flex(1.0)];
                if o + 1 < octaves {
                    cell.push(tone_box(HAIR, Len::Fill, Tone::Hairline).pass_through());
                }
                cell
            })
            .collect();
        layers.push(
            row(oct_cols)
                .w(Len::Fill)
                .h(Len::Fill)
                .align(Align::Stretch)
                .pass_through(),
        );
    }

    let ordered = zones
        .iter()
        .filter(|(z, _)| selected != Some(z.index))
        .chain(zones.iter().filter(|(z, _)| selected == Some(z.index)));
    for &(z, tint) in ordered {
        if z.key_hi < lo || z.key_lo > hi || z.vel_hi < z.vel_lo {
            continue;
        }
        let x0 = (f32::from(z.key_lo.saturating_sub(lo)) / keys).clamp(0.0, 1.0);
        let x1 = (f32::from(z.key_hi.min(hi).saturating_sub(lo) + 1) / keys).clamp(x0, 1.0);
        let y0 = (1.0 - f32::from(z.vel_hi) / 127.0).clamp(0.0, 1.0);
        let y1 = (1.0 - f32::from(z.vel_lo.saturating_sub(1)) / 127.0).clamp(y0, 1.0);
        let is_sel = selected == Some(z.index);
        let zone_fill = resolve_fill(&fade_color(tint, if is_sel { 0.55 } else { 0.35 }));
        let box_el = color_box(Len::Fill, Len::Fill, zone_fill)
            .min_w(MARK)
            .min_h(MARK)
            .inset_shadow(
                0.0,
                0.0,
                0.0,
                if is_sel { NOTCH } else { HAIR },
                if is_sel { pal.ink } else { tint },
            )
            .pass_through();
        layers.push(
            col![
                spacer().flex(y0),
                row![
                    spacer().flex(x0),
                    box_el.flex((x1 - x0).max(1e-4)).h(Len::Fill),
                    spacer().flex(1.0 - x1),
                ]
                .flex((y1 - y0).max(1e-4))
                .w(Len::Fill)
                .align(Align::Stretch)
                .pass_through(),
                spacer().flex(1.0 - y1),
            ]
            .w(Len::Fill)
            .h(Len::Fill)
            .align(Align::Stretch)
            .pass_through(),
        );
    }

    let grid = stack(layers)
        .w(Len::Fill)
        .h(height)
        .clip()
        .cursor(Cursor::Pointer)
        .focusable()
        .a11y(a11y_role("Mapping grid", "group", None))
        .id(id);
    (grid, clicked)
}

/// Waveform markers in sample frames for [`wave_loop`].
#[derive(Clone, Copy, Debug, Default)]
pub struct WaveMarkers {
    pub frames: u64,
    pub start: u64,
    pub end: u64,
    pub loop_start: Option<u64>,
    pub loop_end: Option<u64>,
}

/// Waveform & loop preview built from MORF 2 `BinSpectrum` + `morf_kit_data::bars`.
#[must_use]
pub fn wave_loop(_ui: &mut Ui, id: &str, peaks: &[f32], markers: WaveMarkers, height: f32) -> El {
    let pal = palette(LookSet::Kontra);
    let mut spec = BinSpectrum::new(FreqScale::Linear);
    if !peaks.is_empty() {
        let len = peaks.len();
        for (i, slot) in spec.bins.iter_mut().enumerate() {
            let src = (i * len) / NUM_BINS;
            *slot = peaks.get(src).copied().unwrap_or(0.0).abs().clamp(0.0, 1.0);
        }
    }
    let levels: Vec<(f32, Color)> = spec
        .coalesce_to_pixels(48)
        .iter()
        .map(|bar| (bar.amplitude, pal.accent))
        .collect();
    let t = kit();
    let total = markers.frames.max(1) as f32;
    let footer = dim(format!(
        "Frames {}  Start {}  End {}{}",
        markers.frames,
        markers.start,
        markers.end,
        match (markers.loop_start, markers.loop_end) {
            (Some(a), Some(b)) => format!("  Loop {a}..{b}"),
            _ => String::new(),
        }
    ))
    .lines(1);

    let start_frac = (markers.start as f32 / total).clamp(0.0, 1.0);
    let end_frac = (markers.end as f32 / total).clamp(start_frac, 1.0);
    let region = row![
        spacer().grow(start_frac),
        color_box(Len::Pct(0.0), MARK, accent()).grow((end_frac - start_frac).max(0.02)),
        spacer().grow((1.0 - end_frac).max(0.0)),
    ]
    .w(Len::Pct(100.0))
    .h(MARK)
    .pass_through();

    vtight([
        container::well(&t, [morf_kit_data::bars(&t, &levels, Tone::Well)])
            .pad(TIGHT)
            .w(Len::Pct(100.0))
            .h((height - CONTROL).max(CONTROL * 2.0)),
        region,
        footer,
    ])
    .w(Len::Pct(100.0))
    .id(id)
}

/// Crisp vector curve + translucent fill + hairline grid + draggable handle boxes.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn sound_graph(
    ui: &Ui,
    id: &str,
    height: f32,
    line: &[(f32, f32)],
    handles: &[(f32, f32)],
    focus: usize,
    tint: Color,
    grid_x: &[f32],
    grid_y: &[f32],
    close_to_floor: bool,
) -> El {
    let pal = palette(LookSet::Kontra);
    let rect = ui.rect(id);
    let w = rect.map_or(CONTROL * 12.0, |r| r.w.max(1.0));
    let h = rect.map_or(height, |r| r.h.max(1.0));
    let pad = SPACE;
    let place = |(nx, ny): (f32, f32)| -> (f32, f32) {
        (
            pad + nx.clamp(0.0, 1.0) * (w - 2.0 * pad).max(1.0),
            pad + (1.0 - ny.clamp(0.0, 1.0)) * (h - 2.0 * pad).max(1.0),
        )
    };

    let mut shapes = Vec::new();
    for &gx in grid_x {
        let x = place((gx, 0.0)).0;
        shapes.push(Shape::Line {
            pts: vec![(x, 0.0), (x, h)],
            width: HAIR,
            closed: false,
            ink: Ink::Tone(Tone::Hairline),
            alpha: 1.0,
        });
    }
    for &gy in grid_y {
        let y = place((0.0, gy)).1;
        shapes.push(Shape::Line {
            pts: vec![(0.0, y), (w, y)],
            width: HAIR,
            closed: false,
            ink: Ink::Tone(Tone::Hairline),
            alpha: 1.0,
        });
    }
    if line.len() >= 2 {
        let pts: Vec<(f32, f32)> = line.iter().copied().map(place).collect();
        let mut fill_pts = pts.clone();
        if close_to_floor {
            fill_pts.push(place((1.0, 0.0)));
            fill_pts.push(place((0.0, 0.0)));
        }
        shapes.push(Shape::Fill {
            contours: vec![fill_pts],
            ink: Ink::Tone(Tone::Accent),
            alpha: linear_alpha(tint, 0.14),
        });
        shapes.push(Shape::Line {
            pts,
            width: 1.5,
            closed: false,
            ink: Ink::Tone(Tone::Accent),
            alpha: 1.0,
        });
    }
    for (i, &hp) in handles.iter().enumerate() {
        let (hx, hy) = place(hp);
        let side = if i == focus {
            TIGHT * 2.25
        } else {
            TIGHT * 1.75
        };
        let box_pts = rect_contour(hx - side * 0.5, hy - side * 0.5, side, side);
        shapes.push(Shape::Fill {
            contours: vec![box_pts.clone()],
            ink: Ink::Tone(Tone::Accent),
            alpha: 1.0,
        });
        shapes.push(Shape::Line {
            pts: box_pts,
            width: HAIR,
            closed: true,
            ink: Ink::Tone(Tone::Ink),
            alpha: 1.0,
        });
    }

    let mut t = kit();
    t.color.accent = tint;
    t.color.ink = pal.ink;
    t.color.hairline = resolve_fill(&hairline());
    let canvas = art(&t, shapes, (w, h), (w, h), false).pass_through();
    on_plane(Role::Group, stack![canvas].w(Len::Pct(100.0)).h(height))
        .clip()
        .id(id)
}

/// ADSR / breakpoint curve display rendered with crisp vector line.
#[must_use]
pub fn envelope_curve(ui: &mut Ui, id: &str, points: &[(f32, f32)], height: f32) -> El {
    let pal = palette(LookSet::Kontra);
    sound_graph(ui, id, height, points, &[], 0, pal.accent, &[], &[], false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hue_delta(a: f32, b: f32) -> f32 {
        let d = (a - b).abs() % 360.0;
        d.min(360.0 - d)
    }

    #[test]
    fn tint_key_separates_white_and_black_for_all_sources() {
        let samples: &[u32] = &[
            0x4E_9AF1, 0xFF_0000, 0x00_00FF, 0x00_FF00, 0xFF_FF00, 0xFF_00FF, 0x00_FFFF, 0xDA_CD81,
            0xB6_DA81, 0xDA_918F, 0x95_B0DA, 0x81_D2D2, 0xDA_A491, 0xD9_B285, 0xDA_DA81, 0x98_DA98,
            0x81_D2B6, 0x81_C7DA, 0xAA_A3DA, 0xBE_A2DA, 0xCD_9CDA, 0xDA_98D4, 0xDA_93A9,
        ];
        for &hex in samples {
            let r = ((hex >> 16) & 0xFF) as u8;
            let g = ((hex >> 8) & 0xFF) as u8;
            let b = (hex & 0xFF) as u8;
            let raw = Color::from_rgba8(r, g, b, 255);
            let w = tint_key(raw, false);
            let bk = tint_key(raw, true);
            assert!(
                (0.72..=0.88).contains(&w.0.l),
                "white tint L out of Kontakt pastel range for #{hex:06x}: {}",
                w.0.l
            );
            assert!(
                (0.24..=0.42).contains(&bk.0.l),
                "black tint L out of dark ebony range for #{hex:06x}: {}",
                bk.0.l
            );
            assert!(
                w.0.l - bk.0.l >= 0.35,
                "white/black separation too small for #{hex:06x}: w={}, b={}",
                w.0.l,
                bk.0.l
            );
            assert!(w.0.c <= 0.105 && bk.0.c <= 0.105, "chroma cap #{hex:06x}");
            assert!(
                hue_delta(raw.0.h, w.0.h) <= 1.0 && hue_delta(raw.0.h, bk.0.h) <= 1.0,
                "hue drift for #{hex:06x}"
            );

            let ksp_dark = Color::from_rgba8(
                r.saturating_sub(98),
                g.saturating_sub(98),
                b.saturating_sub(98),
                255,
            );
            let bk_ksp = tint_key(ksp_dark, true);
            assert!(
                (0.24..=0.42).contains(&bk_ksp.0.l),
                "KSP black key double-darkened for #{hex:06x}: {}",
                bk_ksp.0.l
            );
        }
    }

    #[test]
    fn tint_key_preserves_ksp_black_inversion_and_white_override() {
        let ksp_black_on_white = tint_key(Color::from_rgba8(0x2D, 0x2D, 0x2D, 255), false);
        let ksp_black_on_black = tint_key(Color::from_rgba8(0xC6, 0xC6, 0xC6, 255), true);
        assert!(ksp_black_on_white.0.l <= 0.35);
        assert!(ksp_black_on_black.0.l >= 0.75);

        let ksp_white_on_white = tint_key(Color::from_rgba8(0xEA, 0xEA, 0xEA, 255), false);
        let ksp_white_on_black = tint_key(Color::from_rgba8(0x29, 0x29, 0x29, 255), true);
        assert!(ksp_white_on_white.0.l >= 0.76);
        assert!(ksp_white_on_black.0.l <= 0.28);
    }

    #[test]
    fn keybed_visual_key_ignores_tooltips_and_detects_state_changes() {
        let pal = palette(LookSet::Kontra);
        let mut a = Keys {
            range: (36, 96),
            script: vec![(60, Color::from_rgba8(0x4E, 0x9A, 0xF1, 255))],
            names: vec![(60, "Kick".into())],
            ..Keys::default()
        };
        let k1 = keybed_visual_key(&a, 600.0, 42.0, &pal);
        a.names.push((61, "Snare".into()));
        let k2 = keybed_visual_key(&a, 600.0, 42.0, &pal);
        assert_eq!(k1, k2, "tooltip names must not invalidate keybed memo");

        a.held.push(60);
        let k3 = keybed_visual_key(&a, 600.0, 42.0, &pal);
        assert_ne!(k1, k3, "held note must invalidate keybed memo");
    }

    #[test]
    fn note_at_respects_top_band_and_black_key_priority() {
        let range = (60, 71);
        let top = 3.0;
        let key_h = 40.0;
        assert_eq!(note_at(range, 70.0, key_h, top, 10.0, 1.0), None);
        assert_eq!(note_at(range, 70.0, key_h, top, 10.0, top + 5.0), Some(61));
        assert_eq!(note_at(range, 70.0, key_h, top, 11.0, top + 30.0), Some(62));
    }

    #[test]
    fn mapping_grid_ranged_skips_out_of_range_and_inverted_zones() {
        let mut ui = crate::ui();
        let tint = Color::from_rgba8(0x4E, 0x9A, 0xF1, 255);
        let zones = vec![
            (
                ZoneBox {
                    index: 0,
                    key_lo: 12,
                    key_hi: 24,
                    vel_lo: 1,
                    vel_hi: 127,
                },
                tint,
            ),
            (
                ZoneBox {
                    index: 1,
                    key_lo: 96,
                    key_hi: 108,
                    vel_lo: 1,
                    vel_hi: 127,
                },
                tint,
            ),
            (
                ZoneBox {
                    index: 2,
                    key_lo: 60,
                    key_hi: 72,
                    vel_lo: 100,
                    vel_hi: 50,
                },
                tint,
            ),
        ];
        let (el, picked) = mapping_grid_ranged(&mut ui, "map", &zones, (48, 72), None, 120.0);
        assert_eq!(picked, None);
        assert_eq!(el.children.len(), 2, "unexpected phantom zone layer");
    }
}
