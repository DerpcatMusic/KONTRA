//! Native MORF 2 Ample Sound instrument view.
//!
//! Reads and drives the live [`kontra_ui_model::Interface`] produced by
//! `kontra_face::ample` using exclusively KONTRA's real MORF 2 components
//! (`kontra_design::ui::*`, `morf_kit_data::stereo`, and
//! `kontra_ui_view::ample_fretboard`) and existing [`Action`] variants
//! (`Action::Control`, `Action::Rebuild`, `Action::PartNote`).

use kontra_design::ui::{self, ParamKind, Plane, SwitchKind, TextSize, TextTone};
use kontra_design::{
    CONTROL, KnobSize, NOTCH, SPACE, TEXT, TIGHT, a11y_button, activated, edges, hstrip, htight,
    note_name, pointer_local, vgroup, vtight,
};
use kontra_ui_model::{
    Binding, Display, Interface, Kind, PageRef, Presentation, Range, UiModifiers, Value,
};
use kontra_ui_view::{
    AmpleFretboardSpec, Shown, ample_fret_norm, ample_fretboard, ample_fretboard_hit,
};
use morf::prelude::*;
use morf_kit::{ScalarValue, Tokens, container};
use morf_kit_data::{Ballistics, stereo};

use super::super::{Action, FACE_SCALES, Face, View};
use super::{fit_for_dpr, fit_single_for_dpr};
use crate::{input, view};

/// Dim factor for disabled/muted controls, matching `kontra_design::ui`.
const MUTED_OPACITY: f32 = 0.42;

/// Returns `true` when `tree` was constructed by `kontra_face::ample`.
pub(super) fn is_ample(tree: &Interface) -> bool {
    tree.widgets.iter().any(|w| w.name == "ample_fretboard")
}

/// Per-part local pointer audition state for the interactive fretboard.
#[derive(Default)]
struct FretAuditionState {
    held_note: Option<u8>,
}

/// Active tab in Ample Sound's Original Guitar Panel (`Main` / `Amp` / `FX` / `Mechanics`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AmpleTab {
    #[default]
    Main,
    Amp,
    Fx,
    Mechanics,
}

impl AmpleTab {
    fn from_widget_name(name: &str) -> Option<Self> {
        match name {
            "ample_tab_main" => Some(Self::Main),
            "ample_tab_amp" => Some(Self::Amp),
            "ample_tab_fx" => Some(Self::Fx),
            "ample_tab_mechanics" => Some(Self::Mechanics),
            _ => None,
        }
    }

    fn widget_name(self) -> &'static str {
        match self {
            Self::Main => "ample_tab_main",
            Self::Amp => "ample_tab_amp",
            Self::Fx => "ample_tab_fx",
            Self::Mechanics => "ample_tab_mechanics",
        }
    }

    fn owns_widget(self, name: &str) -> Option<bool> {
        let tab = if name.starts_with("ample_main_")
            || name.starts_with("ample_mics")
            || name.starts_with("ample_play_mode_")
            || name.starts_with("ample_sound_mode_")
            || name.starts_with("ample_bus_vol_")
            || name.starts_with("ample_bus_pan_")
            || name.starts_with("ample_width_")
        {
            Self::Main
        } else if name.starts_with("ample_amp_") {
            Self::Amp
        } else if name.starts_with("ample_fx_") {
            Self::Fx
        } else if name.starts_with("ample_mech_")
            || name.starts_with("ample_capo_") && !name.starts_with("ample_capo_bar_")
            || name == "ample_capo"
            || name == "ample_fret_pos"
            || name.starts_with("ample_attack_mode_")
            || name.starts_with("ample_play_style_")
            || name == "ample_rel_gain"
            || name == "ample_fr_gain"
            || name == "ample_res_gain"
        {
            Self::Mechanics
        } else {
            return None;
        };
        Some(tab == self)
    }
}

/// Applies `active` tab visibility (`hidden`) to an Ample Original `Interface`
/// without rebuilding the instrument. Returns `true` if any widget changed.
pub(super) fn apply_original_tab(tree: &mut Interface, active: AmpleTab) -> bool {
    let mut changed = false;
    for w in &mut tree.widgets {
        if let Some(tab) = AmpleTab::from_widget_name(&w.name) {
            let want = i32::from(tab == active);
            if w.value != Some(Value::Integer(want)) {
                w.value = Some(Value::Integer(want));
                changed = true;
            }
            continue;
        }
        if let Some(show) = active.owns_widget(&w.name) {
            let want_hidden = !show;
            if w.hidden != want_hidden {
                w.hidden = want_hidden;
                changed = true;
            }
        }
    }
    changed
}

/// Renders the authentic Ample-styled Original Guitar Panel (`Presentation::Original`)
/// backed by `kontra_face::ample`'s rich wood/fretboard/metallic vector `Interface`
/// with instant client-side `Main` / `Amp` / `FX` / `Mechanics` tab switching.
#[allow(clippy::too_many_arguments)]
pub(super) fn view_original(
    ui: &mut Ui,
    face: &mut Face,
    levels: &[[f64; 2]],
    n: usize,
    room: (f64, f64),
    single: bool,
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    let tab_state_id = format!("part-{n}-ample-orig-tab");
    let mut active_tab = *ui.local::<AmpleTab>(tab_state_id.as_str());
    if apply_original_tab(&mut face.tree, active_tab) {
        face.gesture.note_tree_change(true);
    }

    let pad = if single {
        edges(0., SPACE, 0., SPACE)
    } else {
        edges(TIGHT, SPACE, SPACE, SPACE)
    };
    let size = face
        .tree
        .pages
        .first()
        .map_or((0., 0.), |pg| (pg.size.width, pg.shown_height()));
    let page_index = face.gesture.sync_index(n, &face.tree, PageRef(0));
    let below = room.1 - f64::from(pad.0[0] + pad.0[2]);
    let avail = (room.0, below.max(0.));
    let raw_dpr = ui.viewport().ui_scale();
    let dpr = if raw_dpr.is_finite() && raw_dpr > 0.0 {
        raw_dpr.clamp(0.5, 4.0)
    } else {
        1.0
    };
    let scale = if single {
        fit_single_for_dpr(avail, size, dpr)
    } else {
        let chosen = FACE_SCALES.get(v.face_scale).copied().unwrap_or(0.);
        fit_for_dpr(chosen, avail, size, dpr)
    };

    face.gesture.latest = v.pointer;
    let (mut edits, popup) = input::read_with_index(
        ui,
        n,
        &face.tree,
        &page_index,
        scale,
        Some(&face.pictures),
        &mut face.gesture,
        kontra_ui_view::GeometryMode::Exact,
    );

    // Intercept clicks on `Main` / `Amp` / `FX` / `Mechanics` mode tabs locally
    // so tab switching is instant (same-frame) with zero instrument rebuild.
    let mut tab_switched = false;
    edits.retain(|e| {
        if let Some(w) = face.tree.widgets.get(e.widget.0)
            && let Some(clicked_tab) = AmpleTab::from_widget_name(&w.name)
        {
            if clicked_tab != active_tab {
                active_tab = clicked_tab;
                tab_switched = true;
            }
            return false;
        }
        true
    });

    if !edits.is_empty() {
        input::apply(&mut face.tree, &edits);
        face.gesture.note_edits(&edits);
    }
    if tab_switched {
        *ui.local::<AmpleTab>(tab_state_id.as_str()) = active_tab;
        apply_original_tab(&mut face.tree, active_tab);
        face.gesture.note_tree_change(true);
        ui.request_frame();
    }

    // Given back first, so the new index can keep what this one knew.
    drop(page_index);
    let page_index = face.gesture.sync_index(n, &face.tree, PageRef(0));
    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let shown = if page_index.has_meter {
        let (shown, moving) = face.meters.update(levels, now_s);
        if moving {
            ui.request_frame();
        }
        shown
    } else {
        &[]
    };
    let flashed = face.gesture.active_flash(now_s);
    let content_rev = face.gesture.content_rev();
    let (page, _) = view::page_as_flashed_exact_indexed(
        ui,
        n,
        &face.tree,
        &page_index,
        content_rev,
        &mut face.pictures,
        (scale, shown),
        Presentation::Original,
        flashed,
    );
    let page = if let Some(menu) = popup {
        stack![page, menu]
    } else {
        page
    };

    for e in edits {
        let (widget, keys) = (e.widget.0, e.keys);
        let action = match e.to {
            input::Set::Value(value) => Action::Control {
                part: n,
                widget,
                cell: None,
                value,
                keys,
            },
            input::Set::Cell(k, value) => Action::Control {
                part: n,
                widget,
                cell: Some(k),
                value,
                keys,
            },
            input::Set::MouseCell(k, value, event) => Action::ControlMouse {
                part: n,
                widget,
                cell: k,
                value,
                keys,
                event,
            },
            input::Set::Text(text) => Action::ControlText {
                part: n,
                widget,
                text,
            },
            input::Set::Drop { drop, over, items } => Action::ControlDrop {
                part: n,
                widget,
                drop,
                over,
                items,
            },
            input::Set::Drag {
                phase,
                position,
                start_position,
                delta,
            } => Action::ControlDrag {
                part: n,
                widget,
                phase,
                position,
                start_position,
                delta,
                keys,
            },
            input::Set::DoubleTap { position } => Action::ControlDoubleTap {
                part: n,
                widget,
                position,
                keys,
            },
            input::Set::Note { key, velocity, on } => Action::PartNote {
                part: n,
                key,
                velocity,
                on,
            },
            input::Set::Rebuild { option, value } => Action::Rebuild {
                part: n,
                option,
                value,
            },
            input::Set::MidiExportDrag { area_idx } => Action::MidiExportDrag {
                part: n,
                widget,
                area_idx,
            },
            input::Set::Browse(..) => continue,
        };
        out.push(action);
    }

    let overflow_x = size.0 * scale > avail.0 + 0.5 && avail.0 > 0.;
    let overflow_y = size.1 * scale > avail.1 + 0.5 && avail.1 > 0.;
    let body = match (overflow_x, overflow_y) {
        (true, true) => col![page.shrink(0)]
            .w(Len::Pct(100.))
            .h(avail.1)
            .scroll_both()
            .id(format!("part-{n}-ample-orig-y")),
        (true, false) => row![page.shrink(0)]
            .w(Len::Pct(100.))
            .scroll_x()
            .id(format!("part-{n}-ample-orig-x")),
        (false, overflow_y) => {
            let line = row![spacer(), page.shrink(0), spacer()]
                .w(Len::Pct(100.))
                .id(format!("part-{n}-ample-orig-x"));
            if overflow_y {
                col![line]
                    .w(Len::Pct(100.))
                    .h(avail.1)
                    .scroll_y()
                    .id(format!("part-{n}-ample-orig-y"))
            } else {
                line
            }
        }
    };
    let _ = AmpleTab::widget_name;
    body.pad(pad).w(Len::Pct(100.))
}

/// Renders the native KONTRA MORF 2 Ample Sound instrument stage (`Presentation::Kontra`).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(super) fn view(
    ui: &mut Ui,
    t: &Tokens,
    part_name: &str,
    part_mute: bool,
    n: usize,
    tree: &mut Interface,
    shown: &[Shown],
    single: bool,
    out: &mut Vec<Action>,
) -> El {
    let header = build_header(ui, t, part_name, part_mute, n, tree, shown, out);
    let capo_strip = build_capo_strip(ui, t, n, tree, out);
    let fretboard = build_fretboard(ui, t, n, tree, out);
    let keyswitches = build_keyswitch_bar(ui, t, n, tree, out);
    let controls = build_control_strip(ui, t, n, tree, out);

    let deck =
        ui::down(t, [header, capo_strip, fretboard, keyswitches, controls]).w(Len::Pct(100.));

    let pad = if single {
        edges(0., SPACE, 0., SPACE)
    } else {
        edges(TIGHT, SPACE, SPACE, SPACE)
    };
    ui::region(t, Plane::Stage, deck.pad(pad)).w(Len::Pct(100.))
}

fn find_text<'a>(tree: &'a Interface, name: &str) -> Option<&'a str> {
    tree.widgets
        .iter()
        .find(|w| w.name == name)
        .map(|w| w.text.as_str())
        .filter(|s| !s.is_empty())
}

fn find_index(tree: &Interface, name: &str) -> Option<usize> {
    tree.widgets.iter().position(|w| w.name == name)
}

fn format_widget_value(val: f64, display: &Display, range: Range) -> String {
    match display.unit.as_str() {
        "Decibels" | "dB" => format!("{val:.1} dB"),
        "LinearGain" => {
            if val <= 1e-4 {
                "-inf dB".to_owned()
            } else {
                let db = 20.0 * val.log10();
                if db.abs() < 0.05 {
                    "0.0 dB".to_owned()
                } else {
                    format!("{db:.1} dB")
                }
            }
        }
        "Pan" => {
            if val.abs() < 0.015 {
                "C".to_owned()
            } else if val < 0.0 {
                format!("L{:.0}", (-val * 100.0).round())
            } else {
                format!("R{:.0}", (val * 100.0).round())
            }
        }
        "PercentNormalized" => format!("{:.0}%", (val * 100.0).round()),
        "Percent" | "%" => {
            if range.max <= 2.0 && range.min >= 0.0 {
                format!("{:.0}%", (val * 100.0).round())
            } else {
                format!("{val:.0}%")
            }
        }
        "MilliSeconds" | "Milliseconds" | "ms" => {
            if val >= 1000.0 {
                format!("{:.2} s", val / 1000.0)
            } else {
                format!("{val:.0} ms")
            }
        }
        "Seconds" => {
            if val.abs() < 1.0 {
                format!("{:.0} ms", val * 1000.0)
            } else {
                format!("{val:.2} s")
            }
        }
        "Hertz" | "Hz" => {
            if val >= 1000.0 {
                format!("{:.1} kHz", val / 1000.0)
            } else {
                format!("{val:.0} Hz")
            }
        }
        "SemiTones" => format!("{val:+.1} st"),
        "Ratio" => format!("{val:.1}:1"),
        "" | "Generic" | "UviFilter" => {
            if (range.max - range.min).abs() <= 2.5 {
                format!("{val:.2}")
            } else {
                format!("{val:.1}")
            }
        }
        unit => format!("{val:.1} {unit}"),
    }
}

fn widest_for_display(display: &Display, range: Range) -> &'static str {
    match display.unit.as_str() {
        "Decibels" | "dB" | "LinearGain" => "-24.0 dB",
        "Pan" => "L100",
        "Percent" | "PercentNormalized" | "%" => "100%",
        "MilliSeconds" | "Milliseconds" | "ms" => "500 ms",
        "Seconds" => "2.50 s",
        "Hertz" | "Hz" => "12.0 kHz",
        "SemiTones" => "+12.0 st",
        "Ratio" => "20.0:1",
        "" | "Generic" | "UviFilter" if (range.max - range.min).abs() <= 2.5 => "-1.00",
        "" | "Generic" | "UviFilter" => "10.0",
        _ => "100.0",
    }
}

fn parse_leading_number(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.eq_ignore_ascii_case("c") || trimmed.eq_ignore_ascii_case("center") {
        return Some(0.0);
    }
    let sign = if trimmed.starts_with(['l', 'L']) {
        -0.01
    } else if trimmed.starts_with(['r', 'R']) {
        0.01
    } else {
        1.0
    };
    let rest = if trimmed.starts_with(['l', 'L', 'r', 'R']) {
        trimmed[1..].trim()
    } else {
        trimmed
    };
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c)))
        .unwrap_or(rest.len());
    rest.get(..end)?.parse::<f64>().ok().map(|v| v * sign)
}

#[allow(clippy::too_many_arguments)]
fn widget_dial(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    tree: &mut Interface,
    idx: usize,
    size: KnobSize,
    label_override: Option<&str>,
    out: &mut Vec<Action>,
) -> Option<El> {
    let (id, label, range, display, mut val, muted) = {
        let w = tree.widgets.get(idx)?;
        let (range, display) = match &w.kind {
            Kind::Knob { range, display } => (*range, display.clone()),
            Kind::Slider { range, .. } => (
                *range,
                Display {
                    ratio: 1.0,
                    unit: "Decibels".to_owned(),
                    format: kontra_ui_model::ValueFormat::CompactTrimmed,
                },
            ),
            _ => return None,
        };
        let muted = w.text.ends_with("(Off)");
        let clean = label_override
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| w.text.trim_end_matches(" (Off)").to_owned());
        (
            format!("part-{part}-ample-dial-{}", w.name),
            clean,
            range,
            display,
            w.number().clamp(range.min, range.max),
            muted,
        )
    };
    let disp_fmt = display.clone();
    let widest = widest_for_display(&display, range);
    let scale_pct = matches!(display.unit.as_str(), "Percent" | "PercentNormalized" | "%")
        && range.max <= 2.0
        && range.min >= 0.0;
    let is_linear_gain = display.unit == "LinearGain";
    let resp = {
        let mut sv = ScalarValue::new(Id::from(id), &mut val, range.min..=range.max)
            .label(label)
            .default(range.default.clamp(range.min, range.max))
            .format_with(move |v| format_widget_value(v, &disp_fmt, range))
            .parse_with(move |s| {
                parse_leading_number(s).map(|v| {
                    if is_linear_gain {
                        10.0_f64.powf(v / 20.0)
                    } else if scale_pct {
                        v / 100.0
                    } else {
                        v
                    }
                })
            })
            .widest_text(widest);
        ui::dial(ui, t, size, &mut sv, None)
    };
    if resp.changed {
        let snapped = match range.step {
            Some(step) if step > 0.0 => ((val / step).round() * step).clamp(range.min, range.max),
            _ => val.clamp(range.min, range.max),
        };
        if let Some(w) = tree.widgets.get_mut(idx) {
            w.value = Some(Value::Real(snapped));
        }
        out.push(Action::Control {
            part,
            widget: idx,
            cell: None,
            value: snapped,
            keys: UiModifiers::default(),
        });
    }
    let el = if muted {
        resp.el.opacity(MUTED_OPACITY)
    } else {
        resp.el
    };
    Some(el)
}

fn shown_to_ballistics(s: Shown) -> Ballistics {
    const FLOOR_DB: f32 = -60.0;
    let mut b = Ballistics::new(FLOOR_DB);
    b.shown = FLOOR_DB + (s.level as f32).clamp(0.0, 1.0) * (-FLOOR_DB);
    b.hold = FLOOR_DB + (s.peak as f32).clamp(0.0, 1.0) * (-FLOOR_DB);
    b
}

#[allow(clippy::too_many_arguments)]
fn build_header(
    ui: &mut Ui,
    t: &Tokens,
    part_name: &str,
    part_mute: bool,
    n: usize,
    tree: &mut Interface,
    shown: &[Shown],
    out: &mut Vec<Action>,
) -> El {
    let title = find_text(tree, "ample_title")
        .unwrap_or(if part_name.is_empty() {
            "Ample Sound"
        } else {
            part_name
        })
        .to_owned();
    let subtitle = find_text(tree, "ample_subtitle")
        .unwrap_or("Ample Sound Guitar")
        .to_owned();
    let tuning = find_text(tree, "ample_tuning_line").map(ToOwned::to_owned);

    let mut left_rows = vec![
        ui::text(t, title, TextSize::Title, TextTone::Primary),
        ui::text(t, subtitle, TextSize::Caption, TextTone::Secondary),
    ];
    if let Some(line) = tuning {
        left_rows.push(ui::text(t, line, TextSize::Caption, TextTone::Secondary));
    }
    let left = vtight(left_rows).flex(1.0).min_w(0);

    let mut right_items = Vec::new();
    if let Some(vol_idx) = find_index(tree, "ample_master_vol")
        && let Some(el) = widget_dial(
            ui,
            t,
            n,
            tree,
            vol_idx,
            KnobSize::Compact,
            Some("Master"),
            out,
        )
    {
        right_items.push(el);
    }
    if let Some(pan_idx) = find_index(tree, "ample_master_pan")
        && let Some(el) = widget_dial(ui, t, n, tree, pan_idx, KnobSize::Compact, Some("Pan"), out)
    {
        right_items.push(el);
    }

    let ch_l = shown.first().copied().unwrap_or_default();
    let ch_r = shown.get(1).copied().unwrap_or(ch_l);
    let meter_el = ui::region(
        t,
        Plane::Well,
        stereo(
            t,
            shown_to_ballistics(ch_l),
            shown_to_ballistics(ch_r),
            part_mute,
        )
        .pad(NOTCH),
    )
    .h(CONTROL * 2.0)
    .shrink(0);
    right_items.push(meter_el);

    let right = hstrip(right_items).align(Align::Center).shrink(0);
    let body = container::strip_nowrap(t, [left, right])
        .align(Align::Center)
        .pad((SPACE, SPACE + TIGHT));
    ui::region(t, Plane::Panel, body).w(Len::Pct(100.))
}

fn read_fretboard_meta(tree: &Interface) -> (usize, i8, Vec<u8>) {
    const DEFAULT_TUNING: [u8; 6] = [64, 59, 55, 50, 45, 40];
    let Some(w) = tree.widgets.iter().find(|w| w.name == "ample_fretboard") else {
        return (6, 0, DEFAULT_TUNING.to_vec());
    };
    if let Some(Value::Integers(meta)) = w.value.as_ref()
        && let [strings, capo, rest @ ..] = meta.as_slice()
    {
        let count = (*strings).clamp(4, 9) as usize;
        let capo_i8 = (*capo).clamp(0, 12) as i8;
        let open_pitches = if rest.len() >= count {
            rest.iter()
                .take(count)
                .map(|&v| v.clamp(0, 127) as u8)
                .collect()
        } else {
            DEFAULT_TUNING.iter().copied().take(count).collect()
        };
        return (count, capo_i8, open_pitches);
    }
    (6, 0, DEFAULT_TUNING.to_vec())
}

fn build_capo_strip(
    ui: &mut Ui,
    t: &Tokens,
    n: usize,
    tree: &mut Interface,
    out: &mut Vec<Action>,
) -> El {
    let (_, active_capo, _) = read_fretboard_meta(tree);
    let clamped = active_capo.clamp(0, 12);

    let caption = row([ui::text(t, "Capo", TextSize::Caption, TextTone::Secondary)])
        .center()
        .w(CONTROL * 2.0)
        .shrink(0);

    let mut cells = Vec::with_capacity(13);
    for fret in 0..=12i8 {
        let label = if fret == 0 {
            "Off".to_owned()
        } else {
            fret.to_string()
        };
        let mut on = clamped == fret;
        let id = format!("part-{n}-ample-capo-{fret}");
        let r = ui::switch(ui, t, id, SwitchKind::Plain, &label, &mut on, true);
        if r.changed {
            // Update local fretboard metadata immediately for crisp feedback and emit Rebuild.
            if let Some(fb) = tree
                .widgets
                .iter_mut()
                .find(|w| w.name == "ample_fretboard")
                && let Some(Value::Integers(meta)) = fb.value.as_mut()
                && let Some(slot) = meta.get_mut(1)
            {
                *slot = i32::from(fret);
            }
            out.push(Action::Rebuild {
                part: n,
                option: "capo".to_owned(),
                value: fret.to_string(),
            });
        }
        cells.push(r.el.flex(1.0).min_w(0));
    }

    let bar = ui::across(t, [caption, ui::across(t, cells).flex(1.0).min_w(0)]);
    ui::region(t, Plane::Sidebar, bar).w(Len::Pct(100.))
}

fn build_fretboard(
    ui: &mut Ui,
    t: &Tokens,
    n: usize,
    tree: &Interface,
    out: &mut Vec<Action>,
) -> El {
    let (strings, capo, open_pitches) = read_fretboard_meta(tree);
    let neck_id = format!("part-{n}-ample-neck");
    let state_id = format!("part-{n}-ample-fret-state");

    // Pointer hover & click-to-audition over the fretted neck canvas.
    let neck_rect = ui.rect(neck_id.as_str());
    let local_pt = pointer_local(ui, neck_id.as_str());
    let hover_cell = match (neck_rect, local_pt) {
        (Some(r), Some((px, py))) => ample_fretboard_hit(r.w, r.h, strings, px, py),
        _ => None,
    };

    let mut audition = std::mem::take(ui.local::<FretAuditionState>(state_id.as_str()));
    let mut pressed_note = None;

    let fb_h = if strings > 6 {
        CONTROL * 7.5
    } else {
        CONTROL * 5.5
    };
    let row_h = fb_h / (strings as f32);

    // Left nut rail: clickable open-string tuning labels aligned 1:1 with each string row.
    let mut nut_cells = Vec::with_capacity(strings);
    for (s, &open_midi) in open_pitches.iter().take(strings).enumerate() {
        let cell_id = format!("part-{n}-ample-open-{s}");
        let label = note_name(open_midi);
        let is_lit = tree
            .key_pressed
            .as_ref()
            .is_some_and(|keys| keys.contains(&open_midi))
            || audition.held_note == Some(open_midi);
        let plane = if is_lit {
            Plane::Control
        } else {
            Plane::Sidebar
        };
        let tone = if is_lit {
            TextTone::Primary
        } else {
            TextTone::Secondary
        };
        if ui.active(cell_id.as_str())
            || (ui.hovered(cell_id.as_str()) && ui.last_buttons().primary)
        {
            pressed_note = Some(open_midi);
        }
        let cell = ui::region(
            t,
            plane,
            row([ui::text(t, label.as_str(), TextSize::Caption, tone)])
                .center()
                .w(Len::Pct(100.))
                .h(row_h),
        )
        .w(Len::Pct(100.))
        .h(row_h)
        .shrink(0)
        .cursor(Cursor::Pointer)
        .control(a11y_button(format!("Play open string {} ({label})", s + 1)))
        .id(cell_id);
        nut_cells.push(cell);
    }

    if pressed_note.is_none()
        && (ui.active(neck_id.as_str())
            || (ui.hovered(neck_id.as_str()) && ui.last_buttons().primary))
        && let Some((s, fret)) = hover_cell
        && let Some(&open_midi) = open_pitches.get(s)
    {
        let uncapo = i16::from(open_midi) - i16::from(capo.max(0));
        let midi = (uncapo + fret as i16).clamp(0, 127) as u8;
        pressed_note = Some(midi);
    }

    if let Some(midi) = pressed_note {
        if audition.held_note != Some(midi) {
            if let Some(prev) = audition.held_note.take() {
                out.push(Action::PartNote {
                    part: n,
                    key: prev,
                    velocity: 0,
                    on: false,
                });
            }
            audition.held_note = Some(midi);
            out.push(Action::PartNote {
                part: n,
                key: midi,
                velocity: 100,
                on: true,
            });
        }
    } else if !ui.last_buttons().primary
        && let Some(prev) = audition.held_note.take()
    {
        out.push(Action::PartNote {
            part: n,
            key: prev,
            velocity: 0,
            on: false,
        });
    }

    let mut active_notes: Vec<u8> = tree.key_pressed.clone().unwrap_or_default();
    if let Some(held) = audition.held_note
        && !active_notes.contains(&held)
    {
        active_notes.push(held);
    }
    *ui.local::<FretAuditionState>(state_id.as_str()) = audition;

    let nut_col = ui::region(
        t,
        Plane::Sidebar,
        col(nut_cells)
            .align(Align::Stretch)
            .w(Len::Pct(100.))
            .h(fb_h),
    )
    .w(CONTROL * 2.0)
    .h(fb_h)
    .shrink(0);

    let spec = AmpleFretboardSpec {
        strings,
        capo,
        open_pitches,
        active_notes,
        hover_cell,
    };
    let neck = ui::region(
        t,
        Plane::Well,
        ample_fretboard(t, spec)
            .w(Len::Pct(100.))
            .h(fb_h)
            .cursor(Cursor::Pointer)
            .control(a11y_button("Interactive guitar fretboard"))
            .id(neck_id),
    )
    .flex(1.0)
    .min_w(0);

    // Compact fret reference ruler beneath the fretboard.
    let fret_ruler = build_fret_ruler(t);

    ui::down(
        t,
        [ui::across(t, [nut_col, neck]).w(Len::Pct(100.)), fret_ruler],
    )
}

fn build_fret_ruler(t: &Tokens) -> El {
    let open_lbl = row([ui::text(t, "Nut", TextSize::Caption, TextTone::Secondary)])
        .center()
        .w(CONTROL * 2.0)
        .shrink(0);
    // Exact logarithmic fret flex weights so each fret number sits dead-center
    // beneath its corresponding fret wire & inlay dot at any window width.
    let markers: Vec<El> = (1..=22usize)
        .map(|fret| {
            let weight = (ample_fret_norm(fret) - ample_fret_norm(fret - 1)).max(0.01);
            let shown = matches!(fret, 3 | 5 | 7 | 9 | 12 | 15 | 17 | 19 | 21);
            let child = if shown {
                vec![ui::text(
                    t,
                    fret.to_string(),
                    TextSize::Caption,
                    TextTone::Secondary,
                )]
            } else {
                Vec::new()
            };
            row(child).center().flex(weight).min_w(0)
        })
        .collect();
    let strip = row([open_lbl, row(markers).flex(1.0).min_w(0)])
        .align(Align::Center)
        .h(TEXT + TIGHT * 2.0);
    ui::region(t, Plane::Sidebar, strip).w(Len::Pct(100.))
}

fn build_keyswitch_bar(
    ui: &mut Ui,
    t: &Tokens,
    n: usize,
    tree: &mut Interface,
    out: &mut Vec<Action>,
) -> El {
    let ks_indices: Vec<usize> = tree
        .widgets
        .iter()
        .enumerate()
        .filter(|(_, w)| w.name.starts_with("ample_ks_") && matches!(w.kind, Kind::Button { .. }))
        .map(|(i, _)| i)
        .collect();

    if ks_indices.is_empty() {
        let msg = ui::text(
            t,
            "Single-articulation instrument (no keyswitches)",
            TextSize::Caption,
            TextTone::Secondary,
        );
        return ui::region(t, Plane::Sidebar, row([msg]).pad((TIGHT, SPACE))).w(Len::Pct(100.));
    }

    let mut picked: Option<(usize, u8, u8)> = None;
    let mut cells = Vec::with_capacity(ks_indices.len());

    for &idx in &ks_indices {
        let Some(w) = tree.widgets.get(idx) else {
            continue;
        };
        let active = w.number() >= 0.5;
        let id = format!("part-{n}-ample-ks-{idx}");
        let label = w.text.clone();
        let binding = w.binding.clone();

        if activated(ui, id.as_str())
            && let Binding::Note { key, velocity } = binding
        {
            let vel = match velocity {
                kontra_ui_model::VelocityFrom::Fixed(v) => v,
                _ => 100,
            };
            picked = Some((idx, key, vel));
        }

        // Calm KONTRA active state: Plane::Control fill + primary ink (compact padding so
        // 8–9 articulations fit cleanly without ellipsis).
        let plane = if active {
            Plane::Control
        } else {
            Plane::Sidebar
        };
        let tone = if active {
            TextTone::Primary
        } else {
            TextTone::Secondary
        };
        let cell = ui::region(
            t,
            plane,
            row([ui::text(t, label.as_str(), TextSize::Caption, tone)])
                .center()
                .pad((0.0, TIGHT))
                .w(Len::Pct(100.))
                .h(CONTROL + TIGHT),
        )
        .h(CONTROL + TIGHT)
        .flex(1.0)
        .min_w(0)
        .cursor(Cursor::Pointer)
        .control(a11y_button(label))
        .id(id);
        cells.push(cell);
    }

    if let Some((active_idx, key, velocity)) = picked {
        for &idx in &ks_indices {
            if let Some(w) = tree.widgets.get_mut(idx) {
                w.value = Some(Value::Integer(i32::from(idx == active_idx)));
            }
        }
        out.push(Action::PartNote {
            part: n,
            key,
            velocity,
            on: true,
        });
        out.push(Action::PartNote {
            part: n,
            key,
            velocity: 0,
            on: false,
        });
    }

    ui::region(t, Plane::Sidebar, ui::across(t, cells)).w(Len::Pct(100.))
}

fn build_control_strip(
    ui: &mut Ui,
    t: &Tokens,
    n: usize,
    tree: &mut Interface,
    out: &mut Vec<Action>,
) -> El {
    let col1 = build_mode_and_mix_col(ui, t, n, tree, out);
    let col2 = build_mechanics_col(ui, t, n, tree, out);
    let col3 = build_tone_fx_col(ui, t, n, tree, out);

    ui::region(
        t,
        Plane::Panel,
        ui::across(
            t,
            [
                col1.flex(1.0).min_w(0),
                col2.flex(1.0).min_w(0),
                col3.flex(1.0).min_w(0),
            ],
        )
        .w(Len::Pct(100.)),
    )
    .w(Len::Pct(100.))
}

fn section_heading(t: &Tokens, title: &str) -> El {
    ui::text(t, title, TextSize::Caption, TextTone::Secondary)
}

fn build_mode_and_mix_col(
    ui: &mut Ui,
    t: &Tokens,
    n: usize,
    tree: &mut Interface,
    out: &mut Vec<Action>,
) -> El {
    let mode_indices: Vec<usize> = tree
        .widgets
        .iter()
        .enumerate()
        .filter(|(_, w)| w.name.starts_with("ample_play_mode_"))
        .map(|(i, _)| i)
        .collect();

    let title = if mode_indices.len() > 1 {
        "Playing & Mic Mix"
    } else {
        "Pickup & Mic Mix"
    };

    let mut rows = vec![section_heading(t, title)];

    if mode_indices.len() > 1 {
        let mut picked_mode: Option<(usize, String, String)> = None;
        let mut mode_cells = Vec::with_capacity(mode_indices.len());
        for &idx in &mode_indices {
            let Some(w) = tree.widgets.get(idx) else {
                continue;
            };
            let mut on = w.number() >= 0.5;
            let id = format!("part-{n}-ample-mode-{idx}");
            let label = w.text.clone();
            let binding = w.binding.clone();
            let r = ui::switch(ui, t, id, SwitchKind::Plain, &label, &mut on, true);
            if r.changed
                && let Binding::Rebuild { option, value } = binding
            {
                picked_mode = Some((idx, option, value));
            }
            mode_cells.push(r.el.flex(1.0).min_w(0));
        }
        if let Some((active_idx, option, value)) = picked_mode {
            for &idx in &mode_indices {
                if let Some(w) = tree.widgets.get_mut(idx) {
                    w.value = Some(Value::Integer(i32::from(idx == active_idx)));
                }
            }
            out.push(Action::Rebuild {
                part: n,
                option,
                value,
            });
        }
        rows.push(ui::region(t, Plane::Well, ui::across(t, mode_cells)).w(Len::Pct(100.)));
    }

    let mix_indices: Vec<usize> = tree
        .widgets
        .iter()
        .enumerate()
        .filter(|(_, w)| {
            w.name.starts_with("ample_bus_vol_") || w.name.starts_with("ample_bus_pan_")
        })
        .map(|(i, _)| i)
        .collect();

    if mix_indices.is_empty() {
        rows.push(ui::text(
            t,
            "Direct stereo signal",
            TextSize::Caption,
            TextTone::Secondary,
        ));
    } else {
        let mut dials = Vec::with_capacity(mix_indices.len());
        for idx in mix_indices {
            if let Some(el) = widget_dial(ui, t, n, tree, idx, KnobSize::Regular, None, out) {
                dials.push(el);
            }
        }
        rows.push(
            hstrip(dials)
                .justify(Justify::SpaceEvenly)
                .align(Align::Center)
                .w(Len::Pct(100.))
                .pad((TIGHT, 0.0)),
        );
    }

    vgroup(rows).pad(SPACE + TIGHT)
}

fn menu_pick_widget(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    tree: &mut Interface,
    name: &str,
    label: &str,
    out: &mut Vec<Action>,
) -> Option<El> {
    let idx = find_index(tree, name)?;
    let (items, mut selected, rebuild_option, rebuild_values) = {
        let w = tree.widgets.get(idx)?;
        let Kind::Menu { items } = &w.kind else {
            return None;
        };
        let labels: Vec<String> = items.iter().map(|i| i.text.clone()).collect();
        let cur = w.number() as i32;
        let sel = items.iter().position(|i| i.value == cur).unwrap_or(0);
        let opt = match &w.binding {
            Binding::Rebuild { option, .. } => Some(option.clone()),
            _ => None,
        };
        (labels, sel, opt, w.rebuild_values.clone())
    };
    let refs: Vec<&str> = items.iter().map(String::as_str).collect();
    let id = format!("part-{part}-ample-pick-{name}");
    let r = ui::pick(ui, t, &id, label, &mut selected, &refs);
    if r.changed {
        if let Some(w) = tree.widgets.get_mut(idx)
            && let Kind::Menu { items } = &w.kind
            && let Some(item) = items.get(selected)
        {
            w.value = Some(Value::Integer(item.value));
            w.text.clone_from(&item.text);
        }
        if let Some(option) = rebuild_option {
            let val = rebuild_values
                .get(selected)
                .cloned()
                .unwrap_or_else(|| selected.to_string());
            out.push(Action::Rebuild {
                part,
                option,
                value: val,
            });
        } else {
            out.push(Action::Control {
                part,
                widget: idx,
                cell: None,
                value: selected as f64,
                keys: UiModifiers::default(),
            });
        }
    }
    Some(r.el.flex(1.0).min_w(0))
}

fn build_mechanics_col(
    ui: &mut Ui,
    t: &Tokens,
    n: usize,
    tree: &mut Interface,
    out: &mut Vec<Action>,
) -> El {
    let mut rows = vec![section_heading(t, "Guitar Mechanics")];

    // Row 1: Capo + Fret Position pickers.
    let mut r1 = Vec::new();
    if let Some(el) = menu_pick_widget(ui, t, n, tree, "ample_capo", "Capo", out) {
        r1.push(el);
    }
    if let Some(el) = menu_pick_widget(ui, t, n, tree, "ample_fret_pos", "Position", out) {
        r1.push(el);
    }
    if !r1.is_empty() {
        rows.push(htight(r1).w(Len::Pct(100.)));
    }

    // Row 2: Full Attack / Post-Attack segmented toggle.
    let atk_indices: Vec<usize> = tree
        .widgets
        .iter()
        .enumerate()
        .filter(|(_, w)| w.name.starts_with("ample_attack_mode_"))
        .map(|(i, _)| i)
        .collect();
    if !atk_indices.is_empty() {
        let mut picked_atk: Option<(usize, String, String)> = None;
        let mut atk_cells = Vec::with_capacity(atk_indices.len());
        for &idx in &atk_indices {
            let Some(w) = tree.widgets.get(idx) else {
                continue;
            };
            let mut on = w.number() >= 0.5;
            let id = format!("part-{n}-ample-atk-{idx}");
            let label = w.text.clone();
            let binding = w.binding.clone();
            let r = ui::switch(ui, t, id, SwitchKind::Plain, &label, &mut on, true);
            if r.changed
                && let Binding::Rebuild { option, value } = binding
            {
                picked_atk = Some((idx, option, value));
            }
            atk_cells.push(r.el.flex(1.0).min_w(0));
        }
        if let Some((active_idx, option, value)) = picked_atk {
            for &idx in &atk_indices {
                if let Some(w) = tree.widgets.get_mut(idx) {
                    w.value = Some(Value::Integer(i32::from(idx == active_idx)));
                }
            }
            out.push(Action::Rebuild {
                part: n,
                option,
                value,
            });
        }
        rows.push(ui::region(t, Plane::Well, ui::across(t, atk_cells)).w(Len::Pct(100.)));
    }

    // Row 3: Release + Fret Noise trims.
    let mut r3 = Vec::new();
    if let Some(el) = menu_pick_widget(ui, t, n, tree, "ample_rel_gain", "Release", out) {
        r3.push(el);
    }
    if let Some(el) = menu_pick_widget(ui, t, n, tree, "ample_fr_gain", "Fret Noise", out) {
        r3.push(el);
    }
    if !r3.is_empty() {
        rows.push(htight(r3).w(Len::Pct(100.)));
    }

    // Row 4: Resonance + Width (recessed bar param or menu picker).
    let mut r4 = Vec::new();
    if let Some(el) = menu_pick_widget(ui, t, n, tree, "ample_res_gain", "Resonance", out) {
        r4.push(el);
    }
    if let Some(w_idx) = find_index(tree, "ample_width_slider") {
        let (range, mut val) = match tree.widgets.get(w_idx) {
            Some(w) => match w.kind {
                Kind::Slider { range, .. } => (range, w.number().clamp(range.min, range.max)),
                _ => (
                    Range {
                        min: 0.0,
                        max: 2.0,
                        default: 1.0,
                        step: Some(0.05),
                    },
                    1.0,
                ),
            },
            None => (
                Range {
                    min: 0.0,
                    max: 2.0,
                    default: 1.0,
                    step: Some(0.05),
                },
                1.0,
            ),
        };
        let resp = {
            let mut sv = ScalarValue::new(
                Id::from(format!("part-{n}-ample-width")),
                &mut val,
                range.min..=range.max,
            )
            .label("Width")
            .default(range.default.clamp(range.min, range.max))
            .format(|v| format!("{:.0}%", (v * 100.0).round()))
            .parse(|s| parse_leading_number(s).map(|v| v / 100.0))
            .widest_text("200%");
            ui::param(ui, t, ParamKind::Bar, &mut sv, None)
        };
        if resp.changed {
            let clamped = val.clamp(range.min, range.max);
            if let Some(w) = tree.widgets.get_mut(w_idx) {
                w.value = Some(Value::Real(clamped));
            }
            out.push(Action::Control {
                part: n,
                widget: w_idx,
                cell: None,
                value: clamped,
                keys: UiModifiers::default(),
            });
        }
        r4.push(resp.el.flex(1.0).min_w(0));
    } else if let Some(el) = menu_pick_widget(ui, t, n, tree, "ample_width_menu", "Width", out) {
        r4.push(el);
    }
    if !r4.is_empty() {
        rows.push(htight(r4).w(Len::Pct(100.)));
    }

    vgroup(rows).pad(SPACE + TIGHT)
}

fn build_tone_fx_col(
    ui: &mut Ui,
    t: &Tokens,
    n: usize,
    tree: &mut Interface,
    out: &mut Vec<Action>,
) -> El {
    let heading = find_text(tree, "ample_fx_title")
        .map(|s| match s {
            "TONE · AMP / CAB / FX" => "Tone · Amp / Cab / FX",
            "TONE · EQ & SPACE FX" => "Tone · EQ & Space FX",
            "TONE · DIRECT SIGNAL" => "Tone · Direct Signal",
            other => other,
        })
        .unwrap_or("Tone · FX Chain");

    let mut rows = vec![section_heading(t, heading)];

    // Signal-chain module status badges (`AMP | CAB | CMP | EQ | DLY | REV`).
    let mut badges = Vec::new();
    for idx in 0..6usize {
        let lbl_name = format!("ample_fx_badge_{idx}");
        let bg_name = format!("ample_fx_badge_bg_{idx}");
        let Some(tag) = find_text(tree, &lbl_name).map(ToOwned::to_owned) else {
            continue;
        };
        let active = tree
            .widgets
            .iter()
            .find(|w| w.name == bg_name)
            .is_some_and(|w| {
                w.colors
                    .background
                    .is_some_and(|c| c.r >= 0x28 && c.g >= 0x28 && c.b >= 0x28)
            });
        let plane = if active { Plane::Control } else { Plane::Well };
        let tone = if active {
            TextTone::Primary
        } else {
            TextTone::Secondary
        };
        let badge = ui::region(
            t,
            plane,
            row([ui::text(t, tag.as_str(), TextSize::Caption, tone)])
                .center()
                .w(Len::Pct(100.))
                .h(CONTROL),
        )
        .h(CONTROL)
        .flex(1.0)
        .min_w(0);
        let badge = if active {
            badge
        } else {
            badge.opacity(MUTED_OPACITY)
        };
        badges.push(badge);
    }
    if !badges.is_empty() {
        rows.push(ui::region(t, Plane::Well, ui::across(t, badges)).w(Len::Pct(100.)));
    }

    // Tone / Amp / FX machined dials (up to 4 per row), covering both Amp and FX tabs.
    let fx_indices: Vec<usize> = tree
        .widgets
        .iter()
        .enumerate()
        .filter(|(_, w)| {
            w.name.starts_with("ample_fx_slot_") || w.name.starts_with("ample_amp_slot_")
        })
        .map(|(i, _)| i)
        .collect();

    if fx_indices.is_empty() {
        rows.push(ui::text(
            t,
            "No active tone/FX controls",
            TextSize::Caption,
            TextTone::Secondary,
        ));
    } else {
        for chunk in fx_indices.chunks(4) {
            let mut dials = Vec::with_capacity(chunk.len());
            for &idx in chunk {
                if let Some(el) = widget_dial(ui, t, n, tree, idx, KnobSize::Compact, None, out) {
                    dials.push(el);
                }
            }
            rows.push(
                hstrip(dials)
                    .justify(Justify::SpaceEvenly)
                    .align(Align::Center)
                    .w(Len::Pct(100.)),
            );
        }
    }

    vgroup(rows).pad(SPACE + TIGHT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_ui_model::{Page, PageRef, Rect, Widget};

    #[test]
    fn detects_ample_interface_by_fretboard_widget() {
        let mut tree = Interface::default();
        assert!(!is_ample(&tree));
        tree.pages.push(Page::default());
        tree.widgets.push(Widget::new(
            "ample_fretboard",
            PageRef(0),
            Rect::new(0, 0, 800, 140),
            Kind::Canvas(Vec::new()),
        ));
        assert!(is_ample(&tree));
    }

    /// The frame that switches tab shows the new tab's controls and drops the
    /// old one's.
    #[test]
    fn a_tab_switch_shows_its_own_controls_at_once() {
        let mut tree = Interface::default();
        tree.pages.push(Page {
            size: kontra_ui_model::Size {
                width: 400.,
                height: 300.,
            },
            ..Page::default()
        });
        for (i, name) in ["ample_main_x", "ample_amp_x"].into_iter().enumerate() {
            let at = Rect::new(10, 10 + 40 * i as i32, 80, 30);
            let kind = Kind::Button { momentary: false };
            tree.widgets.push(Widget::new(name, PageRef(0), at, kind));
        }
        let mut face = Face {
            tree,
            pictures: crate::Pictures::new(Box::new(|_| None)),
            gesture: input::Gesture::default(),
            meters: Default::default(),
        };
        let (mut ui, mut v, mut out) = (crate::ui(), View::default(), Vec::new());
        for (tab, shown) in [
            (AmpleTab::Main, [true, false]),
            (AmpleTab::Amp, [false, true]),
        ] {
            *ui.local::<AmpleTab>("part-0-ample-orig-tab") = tab;
            let size = morf::prelude::Size::new(400., 300.);
            ui.begin_frame(morf::Input::default(), size, 1. / 60.);
            let room = (400., 300.);
            let el = view_original(&mut ui, &mut face, &[], 0, room, false, &mut v, &mut out);
            let _ = ui.end_frame(el);
            let drawn = [0, 1].map(|n| ui.rect(view::surface(0, n)).is_some());
            assert_eq!(drawn, shown, "{tab:?}");
        }
    }

    #[test]
    fn formats_ample_values_with_clean_one_decimal_precision() {
        let db = Display {
            ratio: 1.0,
            unit: "Decibels".into(),
            ..Display::default()
        };
        let range = Range {
            min: -24.0,
            max: 6.0,
            default: 0.0,
            step: Some(0.1),
        };
        assert_eq!(format_widget_value(-3.45, &db, range), "-3.5 dB");
        assert_eq!(format_widget_value(0.0, &db, range), "0.0 dB");

        let pan = Display {
            ratio: 1.0,
            unit: "Pan".into(),
            ..Display::default()
        };
        assert_eq!(format_widget_value(0.0, &pan, range), "C");
        assert_eq!(format_widget_value(-0.5, &pan, range), "L50");
        assert_eq!(format_widget_value(0.75, &pan, range), "R75");

        let gain = Display {
            ratio: 1.0,
            unit: "LinearGain".into(),
            ..Display::default()
        };
        assert_eq!(format_widget_value(1.0, &gain, range), "0.0 dB");
        assert_eq!(format_widget_value(0.5, &gain, range), "-6.0 dB");
        assert_eq!(format_widget_value(0.0, &gain, range), "-inf dB");

        let generic = Display {
            ratio: 1.0,
            unit: "Generic".into(),
            ..Display::default()
        };
        assert_eq!(format_widget_value(6.8, &generic, range), "6.8");
    }

    #[test]
    fn original_tab_switching_toggles_visibility_without_rebuild() {
        let mut tree = Interface::default();
        tree.pages.push(Page::default());
        let mk = |name: &str, hidden: bool| {
            let mut w = Widget::new(
                name,
                PageRef(0),
                Rect::new(0, 0, 80, 24),
                Kind::Button { momentary: false },
            );
            w.hidden = hidden;
            w
        };
        tree.widgets.push(Widget::new(
            "ample_fretboard",
            PageRef(0),
            Rect::new(0, 60, 800, 140),
            Kind::Canvas(Vec::new()),
        ));
        tree.widgets.push(mk("ample_tab_main", false));
        tree.widgets.push(mk("ample_tab_amp", false));
        tree.widgets.push(mk("ample_tab_fx", false));
        tree.widgets.push(mk("ample_tab_mechanics", false));
        tree.widgets.push(mk("ample_bus_vol_0", false));
        tree.widgets.push(mk("ample_sound_mode_ms1", false));
        tree.widgets.push(mk("ample_amp_slot_0", true));
        tree.widgets.push(mk("ample_fx_slot_0", true));
        tree.widgets.push(mk("ample_play_style_0", true));
        tree.widgets.push(mk("ample_ks_24", false));

        assert!(is_ample(&tree));
        assert_eq!(
            AmpleTab::from_widget_name("ample_tab_main"),
            Some(AmpleTab::Main)
        );
        assert_eq!(
            AmpleTab::from_widget_name("ample_tab_amp"),
            Some(AmpleTab::Amp)
        );
        assert_eq!(
            AmpleTab::from_widget_name("ample_tab_fx"),
            Some(AmpleTab::Fx)
        );
        assert_eq!(
            AmpleTab::from_widget_name("ample_tab_mechanics"),
            Some(AmpleTab::Mechanics)
        );

        let is_visible = |t: &Interface, name: &str| {
            !t.widgets
                .iter()
                .find(|w| w.name == name)
                .unwrap_or_else(|| panic!("missing {name}"))
                .hidden
        };

        assert!(apply_original_tab(&mut tree, AmpleTab::Amp));
        assert!(!is_visible(&tree, "ample_bus_vol_0"));
        assert!(!is_visible(&tree, "ample_sound_mode_ms1"));
        assert!(is_visible(&tree, "ample_amp_slot_0"));
        assert!(!is_visible(&tree, "ample_fx_slot_0"));
        assert!(!is_visible(&tree, "ample_play_style_0"));
        assert!(is_visible(&tree, "ample_fretboard"));
        assert!(is_visible(&tree, "ample_ks_24"));

        assert!(apply_original_tab(&mut tree, AmpleTab::Fx));
        assert!(!is_visible(&tree, "ample_amp_slot_0"));
        assert!(is_visible(&tree, "ample_fx_slot_0"));

        assert!(apply_original_tab(&mut tree, AmpleTab::Mechanics));
        assert!(!is_visible(&tree, "ample_fx_slot_0"));
        assert!(is_visible(&tree, "ample_play_style_0"));

        assert!(apply_original_tab(&mut tree, AmpleTab::Main));
        assert!(is_visible(&tree, "ample_bus_vol_0"));
        assert!(is_visible(&tree, "ample_sound_mode_ms1"));
        assert!(!is_visible(&tree, "ample_play_style_0"));
        // Second apply of same tab is an idempotent no-op.
        assert!(!apply_original_tab(&mut tree, AmpleTab::Main));
    }
}
