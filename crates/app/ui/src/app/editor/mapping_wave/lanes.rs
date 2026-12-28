//! The lanes of a group: one row per zone on a shared time axis, the selected one open with its
//! waveform and handles. Only the rows in view are built, so a group of thousands costs what a
//! screenful does.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;

use kontra_design::ui::{
    self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone, across, down, num, param,
    region, switch, text,
};
use kontra_design::{CONTROL, HAIR, SPACE, TEXT, note_name};
use kontra_protocol::edit::{EditOp, EditorSelection, EditorSnapshot, EditorZone};
use morf::prelude::*;
use morf_kit::behavior::{Cx, PanZoom, Span as PanSpan};
use morf_kit::container::strip_nowrap;
use morf_kit::{ScalarValue, Tokens, Tone};
use morf_kit_data::axis;

use super::super::super::Action;
use super::super::beside_thumb;
use super::super::widgets::{WorkbenchUiState, emit_edit};
use super::{
    KeyswitchInfo, MappingWaveLocal, build_aligned_piano, build_zone_waveform_plot,
    drive_wave_handle_drag, sample_frames, sample_rate, short_sample_name, wave_window_for,
    zone_row_input, zone_wave,
};

/// The height of the open lane.
const OPEN_H: f32 = CONTROL * 5.0;
/// The columns of a waveform one control high.
const THUMB_COLUMNS: usize = 384;
/// The room a time on the ruler needs, with the gap to the next.
const TICK_W: f32 = TEXT * 5.5;
/// Rows built above and below the ones in view, so that a wheel step shows no hole.
const SPARE: usize = 2;

const SORTS: [&str; 4] = ["By key", "By velocity", "By name", "By length"];
const HEADINGS: [&str; 3] = ["No headings", "Per velocity", "Per root"];

/// What the lanes show and in which order.
#[derive(Default)]
pub(super) struct LaneState {
    search: String,
    /// Only the zones on this key.
    key: Option<u8>,
    /// Only the zones that sound at this velocity; 0 for all.
    velocity: u8,
    sort: usize,
    heading: usize,
    /// The last note seen on the keyboard under the part.
    played: Option<u8>,
    /// The lane last brought into view.
    followed: Option<usize>,
    list: LaneList,
}

/// The rows of the current filter, kept until what they come from changes.
#[derive(Default)]
struct LaneList {
    key: u64,
    rows: Vec<LaneRow>,
    zones: usize,
    /// The bytes every name of the group starts with.
    prefix: usize,
    /// The length of the longest sample in seconds: the time axis.
    seconds: f64,
}

#[derive(Debug, PartialEq)]
enum LaneRow {
    Heading(String),
    /// A zone, by its place among the group's.
    Zone(usize),
}

/// The rows to build and the room the others take, above and below.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Slice {
    pub(super) rows: Range<usize>,
    pub(super) above: f32,
    pub(super) below: f32,
}

/// Which of `count` rows, each `row` high, stand in the `room` below `scrolled`. The row `open.0` is
/// higher by `open.1`.
pub(super) fn in_view(
    count: usize,
    open: Option<(usize, f32)>,
    row: f32,
    scrolled: f32,
    room: f32,
) -> Slice {
    let top =
        |i: usize| i as f32 * row + open.map_or(0.0, |(o, more)| if o < i { more } else { 0.0 });
    let at = |y: f32| {
        let y = y.max(0.0);
        let i = match open {
            Some((o, more)) if y >= top(o) + row + more => (y - more) / row,
            Some((o, _)) if y >= top(o) => return o,
            _ => y / row,
        };
        i as usize
    };
    // A list that got shorter keeps its old offset for one frame.
    let scrolled = scrolled.min((top(count) - room).max(0.0));
    let first = at(scrolled).saturating_sub(SPARE).min(count);
    let last = (at(scrolled + room) + 1 + SPARE).min(count);
    Slice {
        rows: first..last,
        above: top(first),
        below: top(count) - top(last),
    }
}

/// Scrolls the list `id` by the least that shows the row at `top`, `h` high.
pub(super) fn bring_into_view(ui: &mut Ui, id: &str, top: f32, h: f32, room: f32) {
    let scrolled = ui.scroll_y(id);
    if top < scrolled {
        ui.set_scroll_y(id, top);
    } else if top + h > scrolled + room {
        ui.set_scroll_y(id, top + h - room);
    }
}

/// The bytes all `names` start with, up to the last separator, so that no word or number is cut.
fn common_prefix<'a>(mut names: impl Iterator<Item = &'a str>) -> usize {
    let Some(first) = names.next() else {
        return 0;
    };
    let mut len = first.len();
    let mut more = false;
    for name in names {
        more = true;
        len = first
            .bytes()
            .zip(name.bytes())
            .take(len)
            .take_while(|(a, b)| a == b)
            .count();
    }
    if !more {
        return 0;
    }
    first
        .char_indices()
        .take_while(|&(i, _)| i < len)
        .filter(|&(_, c)| matches!(c, '_' | '-' | ' ' | '.'))
        .last()
        .map_or(0, |(i, c)| i + c.len_utf8())
}

/// The name of `z` in its group: without the start all share and without the file's ending.
fn lane_name(z: &EditorZone, prefix: usize) -> String {
    let full = short_sample_name(&z.sample_name, z.index);
    let own = full.get(prefix..).unwrap_or(&full);
    let own = own.rsplit_once('.').map_or(own, |(stem, _)| stem);
    if own.is_empty() { full } else { own.to_owned() }
}

fn seconds(z: &EditorZone) -> f64 {
    f64::from(sample_frames(z)) / f64::from(sample_rate(z))
}

fn span(lo: String, hi: String) -> String {
    if lo == hi { lo } else { format!("{lo}–{hi}") }
}

fn key_text(z: &EditorZone) -> String {
    span(note_name(z.key_lo), note_name(z.key_hi))
}

fn velocity_text(z: &EditorZone) -> String {
    span(z.vel_lo.to_string(), z.vel_hi.to_string())
}

fn hash_of(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

impl LaneState {
    /// Brings the rows up to date with the group and the filter.
    fn refresh(&mut self, revision: u64, group: usize, zones: &[&EditorZone]) {
        let key = hash_of((
            (revision, group, zones.len()),
            (&self.search, self.key, self.velocity),
            (self.sort, self.heading),
        ));
        if self.list.key == key && !self.list.rows.is_empty() {
            return;
        }
        let find = self.search.trim().to_lowercase();
        let mut shown: Vec<(usize, &EditorZone)> = zones
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, z)| self.key.is_none_or(|k| (z.key_lo..=z.key_hi).contains(&k)))
            .filter(|(_, z)| self.velocity == 0 || (z.vel_lo..=z.vel_hi).contains(&self.velocity))
            .filter(|(_, z)| {
                find.is_empty()
                    || short_sample_name(&z.sample_name, z.index)
                        .to_lowercase()
                        .contains(&find)
            })
            .collect();
        let by_key = |z: &EditorZone| (z.key_lo, z.key_hi, z.vel_lo);
        match self.sort {
            1 => shown.sort_by_key(|(_, z)| (z.vel_lo, z.vel_hi, z.key_lo)),
            2 => shown.sort_by_cached_key(|(_, z)| z.sample_name.to_lowercase()),
            3 => shown.sort_by_key(|(_, z)| sample_frames(z)),
            _ => shown.sort_by_key(|(_, z)| by_key(z)),
        }
        let heading = |z: &EditorZone| match self.heading {
            1 => Some((z.vel_lo, z.vel_hi)),
            2 => Some((z.root, z.root)),
            _ => None,
        };
        // The sort above stays the order inside a heading.
        shown.sort_by_key(|(_, z)| heading(z));
        let mut rows = Vec::with_capacity(shown.len());
        for run in shown.chunk_by(|a, b| heading(a.1) == heading(b.1)) {
            if let Some((_, z)) = run.first()
                && self.heading != 0
            {
                let name = if self.heading == 1 {
                    format!("Velocity {}", velocity_text(z))
                } else {
                    format!("Root {}", note_name(z.root))
                };
                rows.push(LaneRow::Heading(format!("{name} · {}", run.len())));
            }
            rows.extend(run.iter().map(|&(i, _)| LaneRow::Zone(i)));
        }
        let names: Vec<String> = zones
            .iter()
            .map(|z| short_sample_name(&z.sample_name, z.index))
            .collect();
        self.list = LaneList {
            key,
            zones: shown.len(),
            rows,
            prefix: common_prefix(names.iter().map(String::as_str)),
            seconds: zones.iter().map(|z| seconds(z)).fold(0.0, f64::max),
        };
    }
}

/// The least step of 1, 2 or 5 times a power of ten that is no less than `least`.
fn nice_step(least: f64) -> f64 {
    let ten = 10_f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0]
        .into_iter()
        .map(|m| m * ten)
        .find(|step| *step >= least * (1.0 - 1e-9))
        .unwrap_or(10.0 * ten)
}

/// The times to write on a ruler `width` wide that shows `lo..=hi` seconds, each with its place.
fn time_ticks([lo, hi]: [f64; 2], width: f32) -> Vec<(f32, String)> {
    let across = hi - lo;
    if !across.is_finite() || across <= 0.0 || width < TICK_W {
        return Vec::new();
    }
    let step = nice_step(across * f64::from(TICK_W / width));
    let (scale, unit) = if hi < 1.0 { (1000.0, "ms") } else { (1.0, "s") };
    let digits = (-(step * scale).log10().floor()).max(0.0) as usize;
    let (first, last) = ((lo / step).ceil() as i64, (hi / step + 1e-9).floor() as i64);
    (first..=last)
        .map(|n| n as f64 * step)
        .map(|at| {
            let place = ((at - lo) / across) as f32;
            (place, format!("{:.digits$} {unit}", at * scale))
        })
        .collect()
}

/// The part of `z` that stands under `view`, a part of the shared axis of `axis` seconds. Past 1
/// where the sample is over.
fn zone_view(z: &EditorZone, view: [f32; 2], axis: f64) -> [f32; 2] {
    let k = (axis / seconds(z)) as f32;
    view.map(|v| v * k)
}

fn thumbnail(t: &Tokens, part: usize, z: &EditorZone, view: [f32; 2]) -> El {
    if z.peaks.is_empty() {
        return row([]).full();
    }
    let id = format!("ed-{part}-lane-wave-{}", z.index);
    let tone = if z.purged { Tone::Dim } else { Tone::Accent };
    zone_wave(t, &id, z, view, THUMB_COLUMNS, tone)
}

/// What every row of the list is drawn with.
struct Rows {
    part: usize,
    track: f32,
    prefix: usize,
}

impl Rows {
    fn id(&self, z: &EditorZone) -> String {
        format!("ed-{}-lane-hdr-{}", self.part, z.index)
    }

    fn name(&self, t: &Tokens, z: &EditorZone, size: TextSize) -> El {
        let tone = if z.purged {
            TextTone::Secondary
        } else {
            TextTone::Primary
        };
        text(t, lane_name(z, self.prefix), size, tone)
            .shrink(1.0)
            .grow(1.0)
            .min_w(0)
    }

    fn compact(&self, t: &Tokens, z: &EditorZone, selected: bool, view: [f32; 2]) -> El {
        let facts = strip_nowrap(
            t,
            [
                self.name(t, z, TextSize::Caption),
                num(t, key_text(z), "G#2–G#2"),
                num(t, velocity_text(z), "100–127"),
            ],
        )
        .align(Align::Center)
        .pad((SPACE, 0.0))
        .h(CONTROL);
        let plane = if selected {
            Plane::Control
        } else {
            Plane::Sidebar
        };
        across(
            t,
            [
                region(t, plane, facts).w(self.track).fixed(),
                region(t, Plane::Well, thumbnail(t, self.part, z, view))
                    .grow(1.0)
                    .min_w(0),
            ],
        )
        .h(CONTROL)
        .shrink(0)
        .cursor(Cursor::Pointer)
        .id(self.id(z))
        .control(A11y::new(format!("Open lane {}", z.index + 1), "button"))
        .tip(z.sample_name.clone())
    }

    /// The left side of the open lane: what the columns of a closed one say, by name.
    fn facts(&self, t: &Tokens, z: &EditorZone, purge: El) -> El {
        let fact = |name: &str, value: String| {
            row([
                text(t, name, TextSize::Caption, TextTone::Secondary),
                spacer(),
                num(t, value, ""),
            ])
            .align(Align::Center)
            .h(CONTROL)
            .pad((SPACE, 0.0))
        };
        let title = strip_nowrap(t, [self.name(t, z, TextSize::Body), purge])
            .align(Align::Center)
            .pad((SPACE, 0.0))
            .h(CONTROL)
            .id(self.id(z))
            .tip(z.sample_name.clone());
        let length = format!("{:.2} s", seconds(z));
        let rows = col([
            region(t, Plane::Control, title),
            fact("Root", note_name(z.root)),
            fact("Keys", key_text(z)),
            fact("Velocity", velocity_text(z)),
            fact("Length", length),
        ])
        .align(Align::Stretch);
        region(t, Plane::Sidebar, rows).w(self.track).fixed()
    }
}

/// The filters over the lanes.
fn filters(ui: &mut Ui, t: &Tokens, part: usize, state: &mut LaneState) -> El {
    let search = ui::entry(
        ui,
        t,
        &format!("ed-{part}-lanes-search"),
        "Search",
        &mut state.search,
    );
    let mut velocity = f64::from(state.velocity);
    let vel = param(
        ui,
        t,
        ParamKind::Box,
        &mut ScalarValue::new(
            format!("ed-{part}-lanes-velocity"),
            &mut velocity,
            0.0..=127.0,
        )
        .label("Vel")
        .default(0.0)
        .steps(127)
        .widest_text("127")
        .format(|v| {
            if v < 0.5 {
                "All".to_owned()
            } else {
                format!("{v:.0}")
            }
        }),
        None,
    );
    if vel.changed {
        state.velocity = velocity.round().clamp(0.0, 127.0) as u8;
    }
    let sort_id = format!("ed-{part}-lanes-sort");
    let sort = ui::pick(ui, t, &sort_id, "Order", &mut state.sort, &SORTS);
    let heading_id = format!("ed-{part}-lanes-headings");
    let heading = ui::pick(
        ui,
        t,
        &heading_id,
        "Headings",
        &mut state.heading,
        &HEADINGS,
    );
    ui::fields(
        t,
        CONTROL * 4.0,
        vec![search.el, vel.el, sort.el, heading.el],
    )
    .shrink(0)
    .id(format!("ed-{part}-lanes-filters"))
}

/// The lanes with their filters, ruler and keyboard, `height` high.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    snap: &EditorSnapshot,
    (part, grp): (usize, usize),
    playing: Option<u8>,
    zones: &[&EditorZone],
    selected: Option<&EditorZone>,
    keys: (u8, u8),
    keyswitches: &[KeyswitchInfo],
    ctx_state_key: &str,
    height: f32,
    selection: &mut EditorSelection,
    state: &mut WorkbenchUiState,
    local: &mut MappingWaveLocal,
    out: &mut Vec<Action>,
) -> El {
    let part_u8 = u8::try_from(part).unwrap_or(0);
    // A note played on the part's keyboard shows its zones.
    if playing != local.lanes.played {
        local.lanes.played = playing;
        local.lanes.key = playing.or(local.lanes.key);
    }
    let filters = filters(ui, t, part, &mut local.lanes);
    local.lanes.refresh(snap.revision, grp, zones);
    // Borrowed away from `local`, which the rows below still change.
    let list = std::mem::take(&mut local.lanes.list);
    let place = |z: &EditorZone| {
        list.rows.iter().position(
            |r| matches!(r, LaneRow::Zone(i) if zones.get(*i).is_some_and(|x| x.index == z.index)),
        )
    };
    let open = selected.and_then(place);

    let plot_id = selected.map(|z| format!("ed-{part}-wave-plot-{}", z.index));
    let ruler_id = format!("ed-{part}-lanes-ruler");
    // Independent Lanes viewport pan/zoom (preserved separately from Map sample bed!).
    let pan_zoom = PanZoom::timeline(PanSpan::UNIT).min_span(0.02);
    for id in plot_id.iter().chain([&ruler_id]) {
        let _ = Cx::new(ui).run(id.as_str(), &pan_zoom, &mut state.wave_view_lanes);
    }
    let window = wave_window_for(&state.wave_view_lanes);

    let width = ui
        .rect(format!("ed-{part}-lanes"))
        .map_or(CONTROL * 24.0, |r| r.w);
    let rows = Rows {
        part,
        track: (width * 0.4).clamp(CONTROL * 7.0, CONTROL * 11.0),
        prefix: list.prefix,
    };
    let ruler_w = ui
        .rect(ruler_id.as_str())
        .map_or(width - rows.track - SPACE, |r| r.w);
    let count = if list.zones == zones.len() {
        format!("{} zones", zones.len())
    } else {
        format!("{} of {}", list.zones, zones.len())
    };
    let ruler_h = CONTROL;
    let mut facts = vec![text(t, count, TextSize::Caption, TextTone::Secondary)];
    if let Some(note) = local.lanes.key {
        let id = format!("ed-{part}-lanes-key");
        let label = format!("Key {} ×", note_name(note));
        let all = ui::press(ui, t, id, None, &label, PressTone::Quiet);
        if all.changed {
            local.lanes.key = None;
        }
        facts.extend([spacer(), all.el.tip("Show every key")]);
    }
    let count = row(facts)
        .align(Align::Center)
        .pad((SPACE, 0.0))
        .w(rows.track)
        .fixed()
        .tip("Click the keys below, or play a note, to see its zones only")
        .id(format!("ed-{part}-lanes-count"));
    let times = time_ticks(window.map(|v| f64::from(v) * list.seconds), ruler_w);
    let ruler = region(
        t,
        Plane::Panel,
        beside_thumb(across(
            t,
            [
                count,
                axis(t, times, false)
                    .grow(1.0)
                    .min_w(0)
                    .id(ruler_id.as_str()),
            ],
        )),
    )
    .h(ruler_h)
    .shrink(0);

    let piano_h = CONTROL * 2.0;
    let filters_h = ui
        .rect(format!("ed-{part}-lanes-filters"))
        .map_or(CONTROL, |r| r.h);
    let room = (height - filters_h - ruler_h - piano_h - HAIR * 3.0).max(CONTROL * 6.0);

    let scroll_id = format!("ed-{part}-lanes-scroll");
    let now = selected.map(|z| z.index);
    if local.lanes.followed != now {
        local.lanes.followed = now;
        if let Some(i) = open {
            bring_into_view(ui, &scroll_id, i as f32 * CONTROL, OPEN_H, room);
        }
    }
    let slice = in_view(
        list.rows.len(),
        open.map(|i| (i, OPEN_H - CONTROL)),
        CONTROL,
        ui.scroll_y(scroll_id.as_str()),
        room,
    );

    let ordered_zones: Vec<usize> = list
        .rows
        .iter()
        .filter_map(|r| match r {
            LaneRow::Zone(i) => zones.get(*i).map(|z| z.index),
            LaneRow::Heading(_) => None,
        })
        .collect();
    let mut shown = Vec::new();
    let mut els = Vec::with_capacity(slice.rows.len() + 2);
    els.push(row([]).h(slice.above).shrink(0));
    for (at, lane) in list
        .rows
        .iter()
        .enumerate()
        .skip(slice.rows.start)
        .take(slice.rows.len())
    {
        let z = match lane {
            LaneRow::Heading(name) => {
                let name = text(t, name, TextSize::Caption, TextTone::Secondary);
                els.push(ui::head(t, Plane::Panel, name, row([])));
                continue;
            }
            LaneRow::Zone(i) => match zones.get(*i) {
                Some(z) => *z,
                None => continue,
            },
        };
        shown.push(z.index);
        let id = rows.id(z);
        zone_row_input(
            ui,
            &id,
            z,
            (part_u8, grp),
            &ordered_zones,
            ctx_state_key,
            selection,
            state,
        );
        let view = zone_view(z, window, list.seconds);
        if Some(at) != open {
            let picked = state.selected_zones.contains(&z.index);
            let key = hash_of((
                (&z.sample_name, z.key_lo, z.key_hi, z.vel_lo, z.vel_hi),
                (z.purged, picked, rows.prefix, rows.track.to_bits()),
                (Arc::as_ptr(&z.peaks).addr(), z.peaks.len()),
                view.map(f32::to_bits),
                (part, z.index),
            ));
            let memo = hash_of(("lane", part, z.index));
            els.push(ui.memo(memo, key, |_| rows.compact(t, z, picked, view)));
            continue;
        }

        let mut purged = z.purged;
        let purge = switch(
            ui,
            t,
            format!("ed-{part}-lane-{}-purge", z.index),
            SwitchKind::Plain,
            "P",
            &mut purged,
            true,
        );
        if purge.changed {
            let op = EditOp::SetZonePurged {
                group: grp,
                zone: z.index,
                purged,
            };
            emit_edit(out, part, 0, op);
        }
        let plot_id = format!("ed-{part}-wave-plot-{}", z.index);
        let handle = drive_wave_handle_drag(ui, t, part, grp, &plot_id, z, view, state, local, out);
        let slice_at = Some(state.wave_slice_norm);
        let plot = build_zone_waveform_plot(t, &plot_id, z, view, slice_at, handle, OPEN_H);
        let facts = rows.facts(t, z, purge.el.tip("Purge the sample from memory"));
        els.push(
            across(t, [facts, region(t, Plane::Well, plot).grow(1.0).min_w(0)])
                .h(OPEN_H)
                .shrink(0),
        );
    }
    els.push(row([]).h(slice.below).shrink(0));
    let open = open.and_then(|at| match list.rows.get(at) {
        Some(LaneRow::Zone(i)) => zones.get(*i).map(|z| z.index),
        _ => None,
    });
    snap.peak_wants.show(shown, open);

    let empty = list.rows.is_empty();
    local.lanes.list = list;
    let body = if empty {
        let text = text(
            t,
            if zones.is_empty() {
                "No zones"
            } else {
                "No zone matches"
            },
            TextSize::Caption,
            TextTone::Secondary,
        );
        row([text]).center().h(room)
    } else {
        beside_thumb(col(els).align(Align::Stretch))
            .h(room)
            .scroll_y()
            .id(scroll_id)
    };

    let before = local.piano_playing;
    let piano = build_aligned_piano(
        ui,
        t,
        &format!("ed-{part}-lane-piano"),
        zones,
        selected,
        keys,
        keyswitches,
        part_u8,
        grp,
        selection,
        state,
        local,
        piano_h,
    );
    if let Some(note) = local.piano_playing
        && before != Some(note)
    {
        local.lanes.key = Some(note);
    }
    down(t, [filters, ruler, body, piano]).id(format!("ed-{part}-lanes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_in_view_and_the_room_of_the_rest_make_the_whole_list() {
        let (row, more, room) = (24.0, 96.0, 400.0);
        for count in [0_usize, 1, 7, 441, 17_084] {
            for open in [None, Some(0), Some(count / 2), count.checked_sub(1)] {
                let open = open.filter(|&o| o < count).map(|o| (o, more));
                let total = count as f32 * row + open.map_or(0.0, |o| o.1);
                let height = |r: Range<usize>| {
                    r.len() as f32 * row
                        + open.map_or(0.0, |(o, m)| if r.contains(&o) { m } else { 0.0 })
                };
                for step in 0..=20 {
                    let scrolled = (total - room).max(0.0) * step as f32 / 20.0;
                    let s = in_view(count, open, row, scrolled, room);
                    let built = height(s.rows.clone());
                    assert!((s.above + built + s.below - total).abs() < 1.0);
                    assert!(s.above <= scrolled, "a hole at the top: {s:?}");
                    let bottom = (scrolled + room).min(total);
                    assert!(s.above + built >= bottom - 1.0, "a hole below: {s:?}");
                    assert!(s.rows.len() <= (room / row).ceil() as usize + 2 * SPARE + 2);
                }
            }
        }
    }

    #[test]
    fn the_ruler_has_round_steps_that_never_touch() {
        for width in [120.0, 300.0, 640.0, 1400.0_f32] {
            for (lo, hi) in [
                (0.0, 0.08),
                (0.0, 0.9),
                (0.4, 5.0),
                (0.0, 61.0),
                (1.2, 1.25),
            ] {
                let ticks = time_ticks([lo, hi], width);
                assert!(!ticks.is_empty(), "{width} {lo}..{hi}");
                // A step of 1, 2 or 5 leaves at most 2.5 times the room asked for.
                assert!(
                    ticks.len() as f32 >= (width / TICK_W / 2.5).floor(),
                    "{ticks:?}"
                );
                for (a, b) in ticks.iter().zip(ticks.iter().skip(1)) {
                    // A character of the caption is at most 0.62 em wide.
                    let label = a.1.chars().count().max(b.1.chars().count()) as f32 * TEXT * 0.62;
                    assert!(
                        (b.0 - a.0) * width >= label,
                        "{a:?} touches {b:?} at {width}"
                    );
                    assert_ne!(a.1, b.1);
                }
            }
        }
    }

    #[test]
    fn a_shared_start_is_cut_at_a_separator() {
        let prefix = |names: &[&str]| common_prefix(names.iter().copied());
        assert_eq!(prefix(&["Piano_021_v1", "Piano_022_v1"]), "Piano_".len());
        assert_eq!(
            prefix(&["Piano_021_v1", "Piano_021_v2"]),
            "Piano_021_".len()
        );
        assert_eq!(prefix(&["Kick", "Kick"]), 0);
        assert_eq!(prefix(&["Only_one.wav"]), 0);
        assert_eq!(prefix(&["é_1", "è_1"]), 0);
    }
}
