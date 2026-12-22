//! Musical composites (piano keybed, key×velocity mapping grid, waveform loop
//! strip, ADSR/filter curve view, XY pad) built from MORF 2 primitives and
//! `morf_kit::art` so pre-MORF-2 KONTRA visuals stay pixel-faithful.

use std::hash::{Hash, Hasher};

use morf::prelude::*;

use crate::controls::slider;
use crate::layout::{Response, a11y_role, place_at, pointer_local};
use crate::tokens::{
    CONTROL, HAIR, LookSet, MARK, NOTCH, Palette, SMALL, SPACE, TIGHT, accent, edges, fade_color,
    ground, hairline, ink, key_black_border, key_black_held, key_label_light, key_tint_color, kit,
    kit_with_ink, palette, secondary, surface,
};
use morf::widgets::{BinSpectrum, FreqScale, NUM_BINS};
use morf_kit::{Ink, Shape, Tone, art};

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
    /// First and last MIDI note shown; first should be a C.
    pub range: (u8, u8),
    /// Notes currently sounding.
    pub held: Vec<u8>,
    /// Each part's key ranges and part colour.
    pub spans: Vec<(Vec<(u8, u8)>, Color)>,
    /// Focused part's keyswitches.
    pub switches: Vec<(u8, Color)>,
    /// Focused part's script-coloured keys.
    pub script: Vec<(u8, Color)>,
    /// Focused part's declared playable/unplayable keys.
    pub declared: Vec<(u8, bool)>,
    /// Focused part's script key names (shown in tooltip).
    pub names: Vec<(u8, String)>,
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

/// Kontakt-style tinting for any key colour (`script`, `switches`, `spans`),
/// keeping white keys pastel and black keys distinctly dark shaded ebony so
/// black keys never merge into white keys.
pub use crate::tokens::tint_key;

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
            let bx = x - kw * 0.3;
            let bw = kw * 0.6;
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
    c.0.l.to_bits().hash(h);
    c.0.c.to_bits().hash(h);
    c.0.h.to_bits().hash(h);
    c.0.a.to_bits().hash(h);
}

fn keybed_memo_id(id: &str) -> u64 {
    let mut h = FnvHasher::new();
    0x4B45_5942_4544_0001_u64.hash(&mut h);
    id.hash(&mut h);
    h.finish()
}

fn keybed_visual_key(keys: &Keys, total_w: f32, height: f32, pal: &Palette) -> u64 {
    let mut h = FnvHasher::new();
    keys.range.hash(&mut h);
    total_w.to_bits().hash(&mut h);
    height.to_bits().hash(&mut h);
    hash_color(&mut h, pal.ground);
    hash_color(&mut h, pal.accent);
    hash_color(&mut h, pal.key_white);
    hash_color(&mut h, pal.key_white_unplayed);
    hash_color(&mut h, pal.key_black);
    hash_color(&mut h, pal.key_black_unplayed);
    hash_color(&mut h, pal.key_held);
    hash_color(&mut h, pal.key_label);
    keys.held.hash(&mut h);
    keys.script.len().hash(&mut h);
    for &(n, c) in &keys.script {
        n.hash(&mut h);
        hash_color(&mut h, c);
    }
    keys.switches.len().hash(&mut h);
    for &(n, c) in &keys.switches {
        n.hash(&mut h);
        hash_color(&mut h, c);
    }
    keys.spans.len().hash(&mut h);
    for (ranges, c) in &keys.spans {
        ranges.hash(&mut h);
        hash_color(&mut h, *c);
    }
    keys.declared.hash(&mut h);
    h.finish()
}

fn build_keybed_layers(
    keys: &Keys,
    total_w: f32,
    height: f32,
    top: f32,
    key_h: f32,
    pal: &Palette,
) -> El {
    // O(K) stack-allocated lookup tables replace O(120 × N) linear scans.
    let mut held_lut = [false; 128];
    for &n in &keys.held {
        if let Some(slot) = held_lut.get_mut(usize::from(n)) {
            *slot = true;
        }
    }
    let mut script_lut: [Option<Color>; 128] = [None; 128];
    for &(n, c) in &keys.script {
        if let Some(slot) = script_lut.get_mut(usize::from(n))
            && slot.is_none()
        {
            *slot = Some(c);
        }
    }
    let mut switch_lut: [Option<Color>; 128] = [None; 128];
    for &(n, c) in &keys.switches {
        if let Some(slot) = switch_lut.get_mut(usize::from(n))
            && slot.is_none()
        {
            *slot = Some(c);
        }
    }
    let mut span_lut: [Option<Color>; 128] = [None; 128];
    for (ranges, c) in &keys.spans {
        for &(lo, hi) in ranges {
            let hi = hi.min(127);
            for n in lo..=hi {
                if let Some(slot) = span_lut.get_mut(usize::from(n))
                    && slot.is_none()
                {
                    *slot = Some(*c);
                }
            }
        }
    }
    let mut declared_lut: [Option<bool>; 128] = [None; 128];
    for &(n, ok) in &keys.declared {
        if let Some(slot) = declared_lut.get_mut(usize::from(n))
            && slot.is_none()
        {
            *slot = Some(ok);
        }
    }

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
        let dead = match declared_lut.get(idx).copied().flatten() {
            Some(on) => !on,
            None => any_span && span_lut.get(idx).copied().flatten().is_none(),
        };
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

    let switches_row = (!keys.switches.is_empty()).then(|| (Vec::new(), accent()));
    let band_rows: Vec<(Vec<(u8, u8)>, Color)> = switches_row
        .into_iter()
        .chain(keys.spans.iter().cloned())
        .take(4)
        .collect();

    let all = key_layout(keys.range, total_w);

    let mut layers = Vec::new();
    let bar_h = (MARK - HAIR).max(1.0);
    if !keys.switches.is_empty() {
        for &(n, x, kw) in &all {
            if let Some(c) = switch_lut.get(usize::from(n.min(127))).copied().flatten() {
                layers.push(
                    place_at(
                        block(kw.max(HAIR), bar_h).fill(c).pass_through(),
                        x.max(0.0),
                        0.0,
                    )
                    .pass_through(),
                );
            }
        }
    }
    let skip = usize::from(!keys.switches.is_empty());
    for (row_idx, (ranges, color)) in band_rows.iter().enumerate().skip(skip) {
        let y = row_idx as f32 * MARK;
        for &(lo, hi) in ranges {
            if let Some((x0, x1)) = band_span(&all, lo, hi)
                && x1 > x0
            {
                layers.push(
                    place_at(
                        block((x1 - x0).max(HAIR), bar_h)
                            .fill(*color)
                            .pass_through(),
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
            let bg = key_face(n, false);
            block(0.0, key_h)
                .grow(1.0)
                .basis(0.0)
                .fill(bg)
                .pass_through()
        })
        .collect();

    let white_row = place_at(
        row(white_keys)
            .gap(HAIR)
            .align(Align::Stretch)
            .w(Len::Pct(100.0))
            .h(key_h)
            .pass_through(),
        0.0,
        top,
    )
    .pass_through();
    layers.push(white_row);

    let octaves: Vec<El> = (keys.range.0..=keys.range.1)
        .step_by(12)
        .map(|n| {
            let bg = key_face(n, false);
            let label_ink = if bg.0.l > 0.55 {
                pal.key_label
            } else {
                key_label_light()
            };
            col([
                spacer(),
                caption(note_name(n))
                    .text_size(SMALL - NOTCH)
                    .fill(label_ink)
                    .lines(1),
            ])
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

    let black_h = key_h * 0.62;
    let black_border = key_black_border();
    for &(n, x, kw) in all.iter().filter(|k| is_black(k.0)) {
        let bg = key_face(n, true);
        layers.push(
            place_at(
                block(kw.max(NOTCH), black_h)
                    .fill(bg)
                    .stroke(black_border, HAIR)
                    .pass_through(),
                x.max(0.0),
                top,
            )
            .pass_through(),
        );
    }

    stack(layers).w(Len::Pct(100.0)).h(height).pass_through()
}

/// Interactive piano keybed rendered from MORF 2 layout blocks and captions,
/// with Kontakt-style white/black tinting, crisp black-key borders, and
/// `Ui::memo` caching so steady-state frames do zero keybed rebuilds.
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
    let memo_id = keybed_memo_id(id);
    let visual_key = keybed_visual_key(keys, total_w, height, &pal);
    let visual = ui.memo(memo_id, visual_key, |_| {
        build_keybed_layers(keys, total_w, height, top, key_h, &pal)
    });

    let tip_text = under.map(|n| {
        keys.names.iter().find(|(k, _)| *k == n).map_or_else(
            || note_name(n),
            |(_, name)| format!("{} · {name}", note_name(n)),
        )
    });

    let mut bed = stack([visual])
        .w(Len::Pct(100.0))
        .h(height)
        .fill(ground())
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

/// Interactive key × velocity mapping grid over `range` (`(lo, hi)` inclusive)
/// with per-zone colours, octave dividers, and crisp pre-MORF-2 styling.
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

    let mut layers = Vec::with_capacity(zones.len() + 2);
    layers.push(block(Len::Fill, Len::Fill).fill(surface()).pass_through());

    let octaves = usize::from((hi - lo + 1) / 12);
    if octaves > 1 {
        let oct_cols: Vec<El> = (0..octaves)
            .flat_map(|o| {
                let mut cell = vec![spacer().flex(1.0)];
                if o + 1 < octaves {
                    cell.push(block(HAIR, Len::Fill).fill(hairline()).pass_through());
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
        let box_el = block(Len::Fill, Len::Fill)
            .min_w(MARK)
            .min_h(MARK)
            .fill(fade_color(tint, 0.35))
            .stroke(
                if is_sel { ink() } else { Fill::from(tint) },
                if is_sel { NOTCH } else { HAIR },
            )
            .pass_through();
        layers.push(
            col([
                spacer().flex(y0),
                row([
                    spacer().flex(x0),
                    box_el.flex((x1 - x0).max(1e-4)).h(Len::Fill),
                    spacer().flex(1.0 - x1),
                ])
                .flex((y1 - y0).max(1e-4))
                .w(Len::Fill)
                .align(Align::Stretch)
                .pass_through(),
                spacer().flex(1.0 - y1),
            ])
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

/// Waveform & loop preview built from MORF 2 `BinSpectrum` + `meter` bars +
/// marker strips.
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
    let coalesced = spec.coalesce_to_pixels(48);
    let levels: Vec<(f32, Color)> = coalesced
        .iter()
        .map(|bar| (bar.amplitude, pal.accent))
        .collect();
    let t = kit();
    let total = markers.frames.max(1) as f32;
    let footer = caption(format!(
        "Frames {}  Start {}  End {}{}",
        markers.frames,
        markers.start,
        markers.end,
        match (markers.loop_start, markers.loop_end) {
            (Some(a), Some(b)) => format!("  Loop {a}..{b}"),
            _ => String::new(),
        }
    ))
    .text_size(SMALL)
    .fill(secondary())
    .lines(1);

    let start_frac = (markers.start as f32 / total).clamp(0.0, 1.0);
    let end_frac = (markers.end as f32 / total).clamp(start_frac, 1.0);
    let region = row([
        spacer().grow(start_frac),
        block(Len::Pct(0.0), MARK)
            .grow((end_frac - start_frac).max(0.02))
            .fill(Fill::from(accent())),
        spacer().grow((1.0 - end_frac).max(0.0)),
    ])
    .w(Len::Pct(100.0))
    .h(MARK)
    .pass_through();

    col([
        stack([morf_kit_data::bars(&t, &levels, Tone::Well)])
            .w(Len::Pct(100.0))
            .h((height - CONTROL).max(CONTROL * 2.0))
            .pad(TIGHT)
            .fill(Fill::from(pal.well))
            .stroke(hairline(), HAIR),
        region,
        footer,
    ])
    .gap(NOTCH)
    .w(Len::Pct(100.0))
    .id(id)
}

/// Crisp vector curve + translucent fill + optional hairline grid + draggable
/// square handle boxes, matching pre-MORF-2 `sound.rs`.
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

    let mut layers = Vec::new();
    for &gx in grid_x {
        let x = place((gx, 0.0)).0;
        layers.push(
            place_at(
                block(HAIR, Len::Pct(100.0)).fill(hairline()).pass_through(),
                x,
                0.0,
            )
            .pass_through(),
        );
    }
    for &gy in grid_y {
        let y = place((0.0, gy)).1;
        layers.push(
            place_at(
                block(Len::Pct(100.0), HAIR).fill(hairline()).pass_through(),
                0.0,
                y,
            )
            .pass_through(),
        );
    }

    if line.len() >= 2 {
        let pts: Vec<(f32, f32)> = line.iter().copied().map(place).collect();
        let mut fill_pts = pts.clone();
        if close_to_floor {
            fill_pts.push(place((1.0, 0.0)));
            fill_pts.push(place((0.0, 0.0)));
        }
        let t_curve = kit_with_ink(tint);
        let fill_alpha = crate::tokens::linear_alpha(tint, 0.14);
        let shapes = vec![
            Shape::Fill {
                contours: vec![fill_pts],
                ink: Ink::Tone(Tone::Ink),
                alpha: fill_alpha,
            },
            Shape::Line {
                pts,
                width: 1.5,
                closed: false,
                ink: Ink::Tone(Tone::Ink),
                alpha: 1.0,
            },
        ];
        layers.push(art(&t_curve, shapes, (w, h), (w, h), false).pass_through());
    }

    for (i, &hp) in handles.iter().enumerate() {
        let (hx, hy) = place(hp);
        let side = if i == focus {
            TIGHT * 2.25
        } else {
            TIGHT * 1.75
        };
        let box_el = block(side, side)
            .fill(tint)
            .stroke(Fill::from(pal.ink), HAIR)
            .pass_through();
        layers.push(
            place_at(
                box_el,
                (hx - side * 0.5).max(0.0),
                (hy - side * 0.5).max(0.0),
            )
            .pass_through(),
        );
    }

    stack(layers)
        .w(Len::Pct(100.0))
        .h(height)
        .fill(surface())
        .clip()
        .id(id)
}

/// ADSR / breakpoint curve display rendered with crisp pre-MORF-2 vector line.
#[must_use]
pub fn envelope_curve(ui: &mut Ui, id: &str, points: &[(f32, f32)], height: f32) -> El {
    let pal = palette(LookSet::Kontra);
    sound_graph(ui, id, height, points, &[], 0, pal.accent, &[], &[], false)
}

/// Interactive 2D XY pad composed from MORF 2 paired sliders + position well.
pub fn xy_pad(
    ui: &mut Ui,
    id: &str,
    x: &mut f64,
    y: &mut f64,
    (w, h): (f32, f32),
) -> Response<bool> {
    let pal = palette(LookSet::Kontra);
    let mut changed = false;
    let rect = ui.rect(id);
    if (ui.active(id) || ui.clicked(id))
        && let Some(((px, py), r)) = pointer_local(ui, id).zip(rect)
        && r.w > 1.0
        && r.h > 1.0
    {
        let nx = f64::from((px / r.w).clamp(0.0, 1.0));
        let ny = f64::from((1.0 - py / r.h).clamp(0.0, 1.0));
        if (nx - *x).abs() > 1e-4 || (ny - *y).abs() > 1e-4 {
            *x = nx;
            *y = ny;
            changed = true;
        }
    }
    let sx = slider(
        ui,
        format!("{id}-x"),
        "X",
        x,
        0.0..=1.0,
        0.5,
        (w * 0.5, CONTROL * 0.75),
    );
    let sy = slider(
        ui,
        format!("{id}-y"),
        "Y",
        y,
        0.0..=1.0,
        0.5,
        (w * 0.5, CONTROL * 0.75),
    );
    changed |= sx.changed || sy.changed;

    let dot_x = ((*x as f32).clamp(0.0, 1.0) * (w - TIGHT * 2.0).max(0.0)).max(0.0);
    let dot_y =
        ((1.0 - (*y as f32).clamp(0.0, 1.0)) * (h - CONTROL - TIGHT * 2.0).max(0.0)).max(0.0);
    let well = stack([
        block(Len::Pct(100.0), Len::Pct(100.0))
            .fill(Fill::from(pal.well))
            .pass_through(),
        col([block(SPACE, SPACE)
            .fill(Fill::from(pal.accent))
            .radius(TIGHT)
            .pass_through()])
        .pad(edges(dot_y, 0.0, 0.0, dot_x))
        .pass_through(),
    ])
    .w(w)
    .h((h - CONTROL).max(CONTROL * 2.0))
    .stroke(hairline(), HAIR)
    .clip()
    .cursor(Cursor::Crosshair)
    .focusable()
    .a11y(a11y_role(
        "XY Pad",
        "slider",
        Some(format!("{:.0}%, {:.0}%", *x * 100.0, *y * 100.0)),
    ))
    .id(id);

    let el = col([
        well,
        row([sx.el.grow(1.0).min_w(0), sy.el.grow(1.0).min_w(0)])
            .gap(HAIR)
            .w(w),
    ])
    .gap(HAIR)
    .w(w)
    .shrink(0);
    Response { changed, el }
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
        // Toontrack `#4E9AF1`, UVI primaries, and all 16 Kontakt 8 KSP colours.
        let samples: &[u32] = &[
            0x4E_9AF1, // Toontrack mapped drum key
            0xFF_0000, // UVI red
            0x00_00FF, // UVI blue
            0x00_FF00, // UVI green
            0xFF_FF00, // UVI yellow
            0xFF_00FF, // UVI magenta
            0x00_FFFF, // UVI cyan
            0xDA_CD81, // KSP WARM_YELLOW
            0xB6_DA81, // KSP LIME
            0xDA_918F, // KSP RED
            0x95_B0DA, // KSP BLUE
            0x81_D2D2, // KSP CYAN
            0xDA_A491, // KSP ORANGE
            0xD9_B285, // KSP LIGHT_ORANGE
            0xDA_DA81, // KSP YELLOW
            0x98_DA98, // KSP GREEN
            0x81_D2B6, // KSP MINT
            0x81_C7DA, // KSP TURQUOISE / DEFAULT
            0xAA_A3DA, // KSP PLUM
            0xBE_A2DA, // KSP VIOLET
            0xCD_9CDA, // KSP PURPLE
            0xDA_98D4, // KSP MAGENTA
            0xDA_93A9, // KSP FUCHSIA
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

            // Also verify already-darkened KSP black-key RGB (`-98`) is not crushed.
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
        // 1 octave C3..B3 (7 white keys, 70px wide => kw = 10px).
        let range = (60, 71);
        let top = 3.0;
        let key_h = 40.0;
        assert_eq!(note_at(range, 70.0, key_h, top, 10.0, 1.0), None);
        // x = 10.0 is the boundary of C3/D3, directly inside C#3 (x = 7..13).
        assert_eq!(note_at(range, 70.0, key_h, top, 10.0, top + 5.0), Some(61));
        // Lower portion at x = 11.0 hits white key D3 (62).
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
        // Only background surface + octave divider row; zero phantom zone layers.
        assert_eq!(el.children.len(), 2, "unexpected phantom zone layer");
    }
}
