//! An open part's stage under its strip: its own face, what it is played with, or the editor.

use kontra_design::ui::{self, ParamKind, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{
    CONTROL, HAIR, Icon, SPACE, TEXT, TIGHT, a11y_button, activated, edges, htight, note_name,
    part_color, tab,
};
use kontra_protocol::edit::EditorPillar;
use kontra_protocol::mixer::MixerStrip;
use kontra_ui_model::{Binding, Interface, Kind, PageRef, Value, VelocityFrom, WidgetRef};
use morf::geometry::Point;
use morf::prelude::*;
use morf_kit::behavior::{Cx, Edit, Reorder, Target, edge_scroll, move_item, moved_index};
use morf_kit::container::strip_nowrap;
use morf_kit::{ScalarValue, Tokens, Tone};
use morf_kit_controls::s2_glyph;
use morf_kit_data::S2Icon;
use morf_kit_overlay::{
    MenuItem, MenuPlace, action_menu_at, context_menu, heading, item, separator, submenu,
};

mod ample;

use super::{Action, App, FACE_SCALES, Part, PartTab, View};
use crate::{input, view};

#[derive(Default)]
struct PartHeaderMenuState {
    open: bool,
    part: usize,
    pos: Point,
}

#[derive(Clone, Debug)]
enum PartHeaderCtxAction {
    Reveal(String),
    Duplicate(usize),
    Mute(usize, bool),
    Solo(usize, bool),
    Remove(usize),
}

/// Right-click context menu for loaded Part headers (`part-{n}-band` and its controls),
/// offering `Open File Location` (when `part.file_path` is known) plus part actions.
pub(super) fn header_context_menu(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    out: &mut Vec<Action>,
) -> Option<El> {
    for n in 0..app.parts.len() {
        let slot = super::selection::slot_id_of(&app.parts, n);
        let mut hit = [
            format!("part-{n}-band"),
            format!("part-{n}-fold"),
            format!("part-{n}-preset"),
            format!("part-{n}-more"),
            format!("part-{n}-tab-Face"),
            format!("part-{n}-tab-Play"),
            format!("part-{n}-strip-views"),
            format!("part-{n}-strip-edits"),
            format!("ed-{n}-undo"),
            format!("ed-{n}-redo"),
            format!("ed-{n}-ab"),
            format!("ed-{n}-save-delta"),
            format!("parts-row-{slot}"),
            format!("parts-row-{slot}-pick"),
        ]
        .iter()
        .any(|id| ui.clicked_with(id.as_str(), Button::Secondary));
        if !hit {
            hit = (0..8).any(|i| ui.clicked_with(format!("ed-{n}-tabs:{i}"), Button::Secondary));
        }
        if hit {
            let pos = ui
                .last_pointer()
                .map_or(Point::new(0.0, 0.0), |p| Point::new(p.x, p.y));
            let state = ui.local::<PartHeaderMenuState>("part-header-ctx-state");
            state.open = true;
            state.part = n;
            state.pos = pos;
        }
    }
    let (mut open, part_idx, pos) = {
        let state = ui.local::<PartHeaderMenuState>("part-header-ctx-state");
        if !state.open {
            return None;
        }
        (state.open, state.part, state.pos)
    };
    let Some(p) = app.parts.get(part_idx) else {
        ui.local::<PartHeaderMenuState>("part-header-ctx-state")
            .open = false;
        return None;
    };
    let mut rows: Vec<MenuItem<PartHeaderCtxAction>> = vec![heading(if p.name.is_empty() {
        format!("Part {}", part_idx + 1)
    } else {
        p.name.clone()
    })];
    if let Some(path) = p.file_path.as_ref().filter(|s| !s.is_empty()) {
        rows.push(item(
            "Open File Location",
            PartHeaderCtxAction::Reveal(path.clone()),
        ));
        rows.push(separator());
    }
    let rack_full = app.parts.len() >= kontra_protocol::MAX_PARTS;
    rows.push(
        item(
            if rack_full {
                "Duplicate (rack full)"
            } else {
                "Duplicate"
            },
            PartHeaderCtxAction::Duplicate(part_idx),
        )
        .disabled(rack_full),
    );
    rows.push(item("Solo", PartHeaderCtxAction::Solo(part_idx, !p.solo)).toggle(p.solo));
    rows.push(item("Mute", PartHeaderCtxAction::Mute(part_idx, !p.mute)).toggle(p.mute));
    if !app.single {
        rows.push(separator());
        rows.push(item("Remove", PartHeaderCtxAction::Remove(part_idx)));
    }
    let (el, picked) = context_menu(ui, t, "part-header-ctx-menu", pos, &mut open, rows);
    let el = ui::frame_menu(t, el);
    if let Some(action) = picked {
        match action {
            PartHeaderCtxAction::Reveal(path) => out.push(Action::RevealPath(path)),
            PartHeaderCtxAction::Duplicate(n) => out.push(Action::Duplicate(n)),
            PartHeaderCtxAction::Mute(n, on) => {
                if let Some(part) = app.parts.get_mut(n) {
                    part.mute = on;
                }
                out.push(Action::Mute(n, on));
            }
            PartHeaderCtxAction::Solo(n, on) => {
                if let Some(part) = app.parts.get_mut(n) {
                    part.solo = on;
                }
                out.push(Action::Solo(n, on));
            }
            PartHeaderCtxAction::Remove(n) => out.push(Action::Remove(n)),
        }
    }
    let state = ui.local::<PartHeaderMenuState>("part-header-ctx-state");
    state.open = open;
    if !open {
        return None;
    }
    Some(el)
}

#[allow(clippy::too_many_arguments)]
fn build_cc_learn_menu(
    ui: &mut Ui,
    t: &Tokens,
    part: usize,
    tree: &kontra_ui_model::Interface,
    armed: &Option<(String, Option<usize>)>,
    bindings: &[(String, Option<usize>, u8)],
    gesture: &mut input::Gesture,
    out: &mut Vec<Action>,
) -> Option<El> {
    let (widget_idx, [mx, my]) = gesture.learn_menu?;
    let Some(w) = tree
        .widgets
        .get(widget_idx)
        .filter(|w| crate::input::cc_learnable(w))
    else {
        gesture.close_learn_menu();
        return None;
    };
    let mut labels = Vec::new();
    let mut actions = Vec::new();
    let mut add_slot = |cell: Option<usize>, suffix: &str| {
        let is_armed = armed
            .as_ref()
            .is_some_and(|(name, c)| name == &w.name && *c == cell);
        if is_armed {
            labels.push(format!("Cancel MIDI Learn{suffix}"));
            actions.push(Action::CcLearnCancel);
        } else {
            labels.push(format!("Learn MIDI CC{suffix}"));
            actions.push(Action::CcLearnArm {
                part,
                widget: widget_idx,
                cell,
            });
        }
        if let Some(&(_, _, cc)) = bindings
            .iter()
            .find(|(name, c, _)| name == &w.name && *c == cell)
        {
            let lbl = if suffix.is_empty() {
                format!("Unlearn MIDI CC #{cc}")
            } else {
                format!("Unlearn{} (CC #{cc})", suffix.trim_matches([' ', '(', ')']))
            };
            labels.push(lbl);
            actions.push(Action::CcUnlearn {
                part,
                widget: widget_idx,
                cell,
            });
        }
    };
    if matches!(w.kind, Kind::Xy { .. }) {
        add_slot(Some(0), " (X1)");
        add_slot(Some(1), " (Y1)");
    } else {
        add_slot(None, "");
    }
    let menu_id = format!("kontra-cc-learn-{part}-{widget_idx}");
    let mut open = true;
    let rows = labels
        .iter()
        .enumerate()
        .map(|(i, lbl)| item(lbl.clone(), i));
    let (el, picked) = context_menu(
        ui,
        t,
        &menu_id,
        Point::new(mx as f32, my as f32),
        &mut open,
        rows,
    );
    let el = ui::frame_menu(t, el);
    if let Some(act) = picked.and_then(|pick| actions.into_iter().nth(pick)) {
        out.push(act);
    }
    if !open {
        gesture.close_learn_menu();
        return None;
    }
    Some(el)
}

/// What an open part shows, one at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// The instrument's own interface.
    Face,
    /// Its articulations, macros and sound, to play with.
    Play,
    /// The editor.
    Edit,
}

impl Stage {
    pub(super) const ALL: [(Self, &str, PartTab); 3] = [
        (Self::Face, "Face", PartTab::Interface),
        (Self::Play, "Play", PartTab::Sound),
        (Self::Edit, "Edit", PartTab::Editor),
    ];

    /// Whether `p` has anything to show here.
    pub(super) fn shows(self, p: &Part) -> bool {
        match self {
            Self::Face => p.face.is_some(),
            Self::Play => {
                !p.macros.is_empty()
                    || !p.sounds.is_empty()
                    || !p.articulations.is_empty()
                    || !p.info.is_empty()
                    || p.zone_count > 0
                    || p.key_range.is_some()
                    || p.editor.as_ref().is_some_and(|e| !e.macros.is_empty())
            }
            Self::Edit => true,
        }
    }

    /// The stage `p.tab` asks for, or the first one that has something to show.
    pub(super) fn of(p: &Part) -> Self {
        let asked = match p.tab {
            PartTab::Interface => Self::Face,
            PartTab::Sound | PartTab::Articulations | PartTab::Info => Self::Play,
            PartTab::Mapping | PartTab::Scripts | PartTab::Editor => Self::Edit,
        };
        let mut stages = [asked, Self::Face, Self::Play].into_iter();
        stages.find(|s| s.shows(p)).unwrap_or(Self::Edit)
    }
}

/// Mapping and scripts are views of the editor: a part that asks for one opens it there.
pub(super) fn open_in_editor(p: &mut Part, v: &mut View) {
    v.editor_selection.pillar = match p.tab {
        PartTab::Mapping => EditorPillar::Components,
        PartTab::Scripts => EditorPillar::Scripting,
        _ => return,
    };
    p.tab = PartTab::Editor;
}

/// `room`: the width and height the rack has for a library's view (0 while unknown).
#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)]
pub(super) fn view(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    p: &mut Part,
    n: usize,
    room: (f64, f64),
    single: bool,
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    let stage = Stage::of(p);
    let el = match (stage, &mut p.face) {
        (Stage::Face, Some(face)) => {
            let look = p.look.unwrap_or(v.face_look);
            if ample::is_ample(&face.tree) {
                if look == kontra_ui_model::Presentation::Kontra {
                    let now_s = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0.0, |d| d.as_secs_f64());
                    let (shown, moving) = face.meters.update(&p.level, now_s);
                    if moving {
                        ui.request_frame();
                    }
                    let pair: [view::Shown; 2] = shown.first().copied().unwrap_or_default();
                    let sent = out.len();
                    let el = ample::view(
                        ui,
                        t,
                        &p.name,
                        p.mute,
                        n,
                        &mut face.tree,
                        &pair,
                        single,
                        out,
                    );
                    // It moves the controls behind its actions as it sends them.
                    if out.len() != sent {
                        face.gesture.note_tree_change(false);
                    }
                    return el.w(Len::Pct(100.));
                }
                return ample::view_original(ui, face, &p.level, n, room, single, v, out);
            }
            // The rack already took the sides off `room`; what the foot and head
            // take here comes off it too, or a lone face overflows by that much.
            let pad = if single {
                edges(0., SPACE, 0., SPACE)
            } else {
                edges(TIGHT, SPACE, SPACE, SPACE)
            };
            let size = face
                .tree
                .pages
                .first()
                .map_or((0., 0.), |p| (p.size.width, p.shown_height()));
            let page_index = face.gesture.sync_index(n, &face.tree, PageRef(0));
            let drums = drum_menus(&face.tree, &page_index.tray_menus);
            let perf_strip = p.health_summary.as_mut().and_then(|health| {
                if health.perf_slots.len() <= 1 {
                    return None;
                }
                let mut picked = None;
                let mut slot_tabs = Vec::with_capacity(health.perf_slots.len());
                for (slot, label) in &health.perf_slots {
                    let display = if label.is_empty() {
                        format!("Script {}", slot + 1)
                    } else {
                        label.clone()
                    };
                    let r = tab(
                        ui,
                        format!("part-{n}-perf-slot-{slot}"),
                        &display,
                        *slot == health.active_perf_slot,
                    );
                    if r.changed {
                        picked = Some(*slot);
                    }
                    slot_tabs.push(r.el);
                }
                if let Some(slot) = picked {
                    health.active_perf_slot = slot;
                    out.push(Action::SelectPerfSlot(n, slot));
                }
                let bar_h = CONTROL + TIGHT;
                Some(
                    ui::region(
                        t,
                        Plane::Sidebar,
                        htight(slot_tabs).pad((SPACE, 0.)).h(bar_h),
                    )
                    .h(bar_h)
                    .w(Len::Pct(100.))
                    .shrink(0)
                    .id(format!("part-{n}-perf-slots")),
                )
            });
            let perf_strip_h = if perf_strip.is_some() {
                CONTROL + TIGHT + HAIR
            } else {
                0.
            };
            let dock_h = if drums.is_empty() { 0. } else { DOCK_H + HAIR };
            let below = room.1 - f64::from(pad.0[0] + pad.0[2] + dock_h + perf_strip_h);
            let room = (room.0, below.max(0.));
            let raw_dpr = ui.viewport().ui_scale();
            let dpr = if raw_dpr.is_finite() && raw_dpr > 0.0 {
                raw_dpr.clamp(0.5, 4.0)
            } else {
                1.0
            };
            let scale = if single {
                fit_single_for_dpr(room, size, dpr)
            } else {
                let chosen = FACE_SCALES.get(v.face_scale).copied().unwrap_or(0.);
                fit_for_dpr(chosen, room, size, dpr)
            };
            let look = p.look.unwrap_or(v.face_look);
            face.gesture.latest = v.pointer;
            let (mut edits, mut popup) = input::read_with_index(
                ui,
                n,
                &face.tree,
                &page_index,
                scale,
                Some(&face.pictures),
                &mut face.gesture,
                kontra_ui_view::GeometryMode::Exact,
            );
            let state_id = format!("part-{n}-drums");
            let mut drum = std::mem::take(ui.local::<DrumState>(state_id.as_str()));
            if let Some(m) = face.gesture.menu.filter(|m| drums.contains(m)) {
                face.gesture.menu = None;
                popup = None;
                let at = ui.last_pointer().unwrap_or_default();
                drum.menu = Some(Point::new(at.x, at.y));
                drum.select(&face.tree, m);
                ui.request_frame();
            }
            for e in &mut edits {
                let input::Set::Note {
                    velocity, on: true, ..
                } = &mut e.to
                else {
                    continue;
                };
                let hit = face.tree.widgets.get(e.widget.0);
                let Some(WidgetRef(m)) = hit.and_then(|w| w.context_menu) else {
                    continue;
                };
                if drums.contains(&m) {
                    drum.select(&face.tree, m);
                    if e.keys.shift {
                        *velocity = (*velocity / GHOST).max(1);
                    }
                }
            }
            if let Some(drag) = &v.files {
                edits.extend(input::files(
                    ui,
                    n,
                    (&face.tree, PageRef(0)),
                    scale,
                    drag,
                    &mut face.gesture,
                ));
            }
            if !edits.is_empty() {
                input::apply(&mut face.tree, &edits);
                face.gesture.note_edits(&edits);
            }
            let now_s = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let shown = if page_index.has_meter {
                let (shown, moving) = face.meters.update(&p.level, now_s);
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
                look,
                flashed,
            );
            let sent = out.len();
            let (dock, drum_menu) = match drum.selected(&face.tree, &drums) {
                Some(m) => {
                    let mut bench = DrumBench {
                        n,
                        m,
                        tree: &mut face.tree,
                        strips: &mut p.mixer.strips,
                        state: &mut drum,
                        out,
                    };
                    let menu = bench.context_menu(ui, t);
                    (Some(bench.dock(ui, t, &drums)), menu)
                }
                None => (None, None),
            };
            // The bench moves the controls behind its actions as it sends them.
            if out.len() != sent {
                face.gesture.note_tree_change(false);
            }
            *ui.local::<DrumState>(state_id.as_str()) = drum;
            let learn_popup = build_cc_learn_menu(
                ui,
                t,
                n,
                &face.tree,
                &p.cc_learn_armed,
                &p.cc_bindings,
                &mut face.gesture,
                out,
            );
            let floating = [popup, drum_menu, learn_popup];
            let page = floating
                .into_iter()
                .flatten()
                .fold(page, |page, menu| stack![page, menu]);
            let overflow_x = size.0 * scale > room.0 + 0.5 && room.0 > 0.;
            let overflow_y = size.1 * scale > room.1 + 0.5 && room.1 > 0.;
            let edit_to_action = |e: input::Edit| {
                let (widget, keys) = (e.widget.0, e.keys);
                Some(match e.to {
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
                    input::Set::Browse(..) => return None,
                })
            };
            out.extend(edits.into_iter().filter_map(edit_to_action));
            let face_body = match (overflow_x, overflow_y) {
                (true, true) => col![page.shrink(0)]
                    .w(Len::Pct(100.))
                    .h(room.1)
                    .scroll_both()
                    .id(format!("part-{n}-face-y")),
                (true, false) => row![page.shrink(0)]
                    .w(Len::Pct(100.))
                    .scroll_x()
                    .id(format!("part-{n}-face-x")),
                (false, overflow_y) => {
                    let line = row![spacer(), page.shrink(0), spacer()]
                        .w(Len::Pct(100.))
                        .id(format!("part-{n}-face-x"));
                    if overflow_y {
                        col![line]
                            .w(Len::Pct(100.))
                            .h(room.1)
                            .scroll_y()
                            .id(format!("part-{n}-face-y"))
                    } else {
                        line
                    }
                }
            };
            let stage = ui::region(t, Plane::Stage, face_body.pad(pad));
            match (perf_strip, dock) {
                (Some(strip), Some(dock)) => ui::down(t, [strip, stage, dock]),
                (Some(strip), None) => ui::down(t, [strip, stage]),
                (None, Some(dock)) => ui::down(t, [stage, dock]),
                (None, None) => stage,
            }
        }
        (Stage::Edit, _) => super::editor::view(ui, t, p, n, room.1 as f32, v, out),
        // Clear of the rack's scroll thumb, as the editor's pane is.
        (Stage::Face | Stage::Play, _) => {
            super::sound::view(ui, t, p, n, v, out).pad(edges(0., SPACE, 0., 0.))
        }
    };
    el.w(Len::Pct(100.))
}

// --- A drum kit: the selected drum's inspector and context menu ---

/// The inspector under a kit: two rows and the seam between them, inset.
const DOCK_H: f32 = CONTROL * 2. + HAIR + TIGHT * 2.;
/// How much softer a Shift-click plays a drum than a click at the same spot.
const GHOST: u8 = 4;
/// What the context menu offers of each number; the inspector has the rest.
const TUNES: [f64; 13] = [12., 7., 5., 3., 2., 1., 0., -1., -2., -3., -5., -7., -12.];
const SHARES: [f64; 5] = [1., 0.75, 0.5, 0.25, 0.1];

/// The swap menus of a kit's drums among a face's rebuild `menus`.
fn drum_menus(tree: &Interface, menus: &[usize]) -> Vec<usize> {
    let swaps = |m: &usize| {
        tree.widgets.get(*m).is_some_and(|w| {
            w.name.starts_with("swap_")
                && matches!(&w.binding, Binding::Rebuild { option, .. } if option.starts_with("drum."))
        })
    };
    menus.iter().copied().filter(swaps).collect()
}

/// What a part's kit remembers between frames. Drums go by the name of their
/// swap menu: a swap rebuilds the face, and the same drum stays selected.
#[derive(Default)]
struct DrumState {
    selected: String,
    /// Where the context menu of the selected drum is open.
    menu: Option<Point>,
    /// The number under the hand, by option: a rebuild waits for the release.
    draft: Option<(String, f64)>,
}

impl DrumState {
    fn select(&mut self, tree: &Interface, m: usize) {
        if let Some(w) = tree.widgets.get(m) {
            self.selected.clone_from(&w.name);
        }
    }

    /// The selected drum's swap menu, else the first drum that is not empty.
    fn selected(&self, tree: &Interface, drums: &[usize]) -> Option<usize> {
        let find = |want: &dyn Fn(&kontra_ui_model::Widget) -> bool| {
            let mut all = drums.iter().copied();
            all.find(|&m| tree.widgets.get(m).is_some_and(want))
        };
        find(&|w| w.name == self.selected)
            .or_else(|| find(&|w| !current_value(w).is_empty()))
            .or_else(|| drums.first().copied())
    }
}

/// The option value `menu` stands at; empty for no drum.
fn current_value(menu: &kontra_ui_model::Widget) -> &str {
    usize::try_from(menu.number() as i64)
        .ok()
        .and_then(|i| menu.rebuild_values.get(i))
        .map_or("", String::as_str)
}

/// The labels of a hidden menu and the one it stands at.
fn choices(menu: &kontra_ui_model::Widget) -> (Vec<String>, usize) {
    let Kind::Menu { items } = &menu.kind else {
        return (Vec::new(), 0);
    };
    let at = items.iter().position(|i| i.value == menu.number() as i32);
    (
        items.iter().map(|i| i.text.clone()).collect(),
        at.unwrap_or(0),
    )
}

/// One of the selected drum's numbers (`adjust_<what>_<drum>`).
#[derive(Clone)]
struct Adjust {
    widget: usize,
    label: String,
    option: String,
    value: f64,
    range: kontra_ui_model::Range,
}

#[derive(Clone, Copy, PartialEq)]
enum Amount {
    Semitones,
    Share,
}

impl Amount {
    fn text(self, v: f64) -> String {
        match self {
            Self::Semitones if v == 0. => "0 st".into(),
            Self::Semitones if v.fract().abs() < 0.005 => format!("{v:+.0} st"),
            Self::Semitones => format!("{v:+.2} st"),
            Self::Share if v <= 0. => "Off".into(),
            Self::Share => format!("{:.0}%", v * 100.),
        }
    }
}

fn typed_number(s: &str) -> Option<f64> {
    let end = s
        .trim()
        .find(|c: char| !(c.is_ascii_digit() || "+-.".contains(c)))
        .unwrap_or(s.trim().len());
    s.trim().get(..end)?.parse().ok()
}

fn typed_share(s: &str) -> Option<f64> {
    if s.trim().eq_ignore_ascii_case("off") {
        return Some(0.);
    }
    typed_number(s).map(|v| v / 100.)
}

#[derive(Clone)]
enum DrumAct {
    /// Entry `at` of the hidden menu `menu`.
    Choose {
        menu: usize,
        at: usize,
    },
    Play(u8, u8),
    Solo(bool),
    Mute(bool),
    Set(Adjust, f64),
    Reset,
}

/// The selected drum with all it can change.
struct DrumBench<'a> {
    n: usize,
    /// Its swap menu.
    m: usize,
    tree: &'a mut Interface,
    strips: &'a mut Vec<MixerStrip>,
    state: &'a mut DrumState,
    out: &'a mut Vec<Action>,
}

impl DrumBench<'_> {
    fn suffix(&self) -> &str {
        let w = self.tree.widgets.get(self.m);
        w.and_then(|w| w.name.strip_prefix("swap_"))
            .unwrap_or_default()
    }

    fn named(&self, name: &str) -> Option<(usize, &kontra_ui_model::Widget)> {
        let mut all = self.tree.widgets.iter().enumerate();
        all.find(|(_, w)| w.name == name)
    }

    fn adjust(&self, name: &str) -> Option<Adjust> {
        let (widget, w) = self.named(name)?;
        let (Kind::Slider { range, .. }, Binding::Rebuild { option, .. }) = (&w.kind, &w.binding)
        else {
            return None;
        };
        Some(Adjust {
            widget,
            label: w.text.clone(),
            option: option.clone(),
            value: w.number(),
            range: *range,
        })
    }

    /// Tune, bleed and decay, in that order. An empty position has none.
    fn adjusts(&self) -> Vec<(Adjust, Amount)> {
        let of = |what: &str| self.adjust(&format!("adjust_{what}_{}", self.suffix()));
        [
            ("tune", Amount::Semitones),
            ("bleed", Amount::Share),
            ("env", Amount::Share),
        ]
        .into_iter()
        .filter_map(|(what, amount)| Some((of(what)?, amount)))
        .collect()
    }

    /// `(label, key, velocity)` of each articulation.
    fn articulations(&self) -> Vec<(String, u8, u8)> {
        let prefix = format!("preview_{}_", self.suffix());
        let all = self.tree.widgets.iter();
        all.filter(|w| w.name.starts_with(&prefix))
            .filter_map(|w| {
                let Binding::Note { key, velocity } = w.binding else {
                    return None;
                };
                let velocity = match velocity {
                    VelocityFrom::Fixed(v) => v,
                    _ => 100,
                };
                let label = if w.text.is_empty() {
                    note_name(key)
                } else {
                    w.text.clone()
                };
                Some((label, key, velocity))
            })
            .collect()
    }

    /// The mixer strips of the drum's close mics, either side of a pair.
    fn mics(&self) -> Vec<usize> {
        let Some((_, w)) = self.named(&format!("mic_ind_{}", self.suffix())) else {
            return Vec::new();
        };
        let (mics, _) = choices(w);
        let own = |s: &MixerStrip| {
            s.bus.is_some()
                && s.read_only_reason.is_none()
                && mics
                    .iter()
                    .any(|m| s.name == *m || s.name.strip_suffix('R') == Some(m))
        };
        let strips = self.strips.iter().enumerate();
        strips.filter(|(_, s)| own(s)).map(|(i, _)| i).collect()
    }

    fn all_mics(&self, is: impl Fn(&MixerStrip) -> bool) -> bool {
        let mics = self.mics();
        !mics.is_empty() && mics.iter().all(|&i| self.strips.get(i).is_some_and(&is))
    }

    fn mic_names(&self) -> String {
        let mics = self.mics();
        let names = mics.iter().filter_map(|&i| self.strips.get(i));
        names
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The menu of sticks or beaters the drum is played with, when it has one.
    fn tool(&self) -> Option<usize> {
        let w = self.tree.widgets.get(self.m)?;
        w.context_menu.map(|WidgetRef(tool)| tool)
    }

    fn rebuild(&mut self, option: String, value: String) {
        self.out.push(Action::Rebuild {
            part: self.n,
            option,
            value,
        });
    }

    fn run(&mut self, act: DrumAct) {
        let part = self.n;
        match act {
            DrumAct::Choose { menu, at } => {
                let Some(w) = self.tree.widgets.get_mut(menu) else {
                    return;
                };
                let (Binding::Rebuild { option, .. }, Some(value)) = (
                    &w.binding,
                    w.rebuild_values.get(at).cloned().or_else(|| {
                        let (labels, _) = choices(w);
                        labels.get(at).cloned()
                    }),
                ) else {
                    return;
                };
                let option = option.clone();
                w.value = i32::try_from(at).ok().map(Value::Integer);
                self.rebuild(option, value);
            }
            DrumAct::Play(key, velocity) => {
                for (velocity, on) in [(velocity, true), (0, false)] {
                    self.out.push(Action::PartNote {
                        part,
                        key,
                        velocity,
                        on,
                    });
                }
            }
            DrumAct::Solo(solo) => {
                for i in self.mics() {
                    if let Some(s) = self.strips.get_mut(i)
                        && let Some(bus) = s.bus
                    {
                        s.solo = solo;
                        self.out.push(Action::BusSolo { part, bus, solo });
                    }
                }
            }
            DrumAct::Mute(mute) => {
                for i in self.mics() {
                    if let Some(s) = self.strips.get_mut(i)
                        && let Some(bus) = s.bus
                    {
                        s.mute = mute;
                        self.out.push(Action::BusMute { part, bus, mute });
                    }
                }
            }
            DrumAct::Set(adjust, value) => {
                if let Some(w) = self.tree.widgets.get_mut(adjust.widget) {
                    w.value = Some(Value::Real(value));
                }
                // The default is the empty value: the kit's own again.
                let text = if value == adjust.range.default {
                    String::new()
                } else {
                    format!("{value:.3}")
                };
                self.rebuild(adjust.option, text);
            }
            DrumAct::Reset => {
                for (adjust, _) in self.adjusts() {
                    if adjust.value != adjust.range.default {
                        let plain = adjust.range.default;
                        self.run(DrumAct::Set(adjust, plain));
                    }
                }
            }
        }
    }

    fn is_adjusted(&self) -> bool {
        let all = self.adjusts();
        all.iter().any(|(a, _)| a.value != a.range.default)
    }

    fn context_menu(&mut self, ui: &mut Ui, t: &Tokens) -> Option<El> {
        let at = self.state.menu?;
        let w = self.tree.widgets.get(self.m)?;
        let (drums, now) = choices(w);
        let title = match drums.get(now) {
            Some(drum) => format!("{} · {drum}", w.text),
            None => w.text.clone(),
        };
        let choose = |menu: usize, labels: Vec<String>, now: usize| {
            let row = move |(at, label): (usize, String)| {
                item(label, DrumAct::Choose { menu, at }).selected(at == now)
            };
            labels.into_iter().enumerate().map(row).collect::<Vec<_>>()
        };
        let mut rows = vec![
            heading(title),
            submenu("Swap Drum", choose(self.m, drums, now)),
        ];
        if let Some((tool, w)) = self
            .tool()
            .and_then(|m| Some((m, self.tree.widgets.get(m)?)))
        {
            let (labels, now) = choices(w);
            rows.push(submenu(w.text.clone(), choose(tool, labels, now)));
        }
        let arts = self.articulations();
        let quiet = arts.is_empty();
        let arts = arts.into_iter();
        let arts = arts.map(|(label, key, vel)| {
            item(label, DrumAct::Play(key, vel))
                .shortcut(note_name(key))
                .stays()
        });
        rows.push(submenu("Audition", arts).disabled(quiet));
        rows.push(separator());
        let (solo, mute) = (self.all_mics(|s| s.solo), self.all_mics(|s| s.mute));
        let mics = self.mic_names();
        for (label, act, on) in [
            ("Solo Close Mics", DrumAct::Solo(!solo), solo),
            ("Mute Close Mics", DrumAct::Mute(!mute), mute),
        ] {
            let row = item(label, act).toggle(on).disabled(mics.is_empty());
            rows.push(row.tip(mics.clone()));
        }
        rows.push(separator());
        for (adjust, amount) in self.adjusts() {
            let steps: &[f64] = match amount {
                Amount::Semitones => &TUNES,
                Amount::Share => &SHARES,
            };
            let off = (adjust.range.min <= 0. && amount == Amount::Share).then_some(0.);
            let rung = |v: f64| {
                item(amount.text(v), DrumAct::Set(adjust.clone(), v))
                    .selected((adjust.value - v).abs() < 0.005)
            };
            let rungs: Vec<_> = steps.iter().copied().chain(off).map(rung).collect();
            rows.push(submenu(adjust.label.clone(), rungs));
        }
        rows.push(item("Reset Drum", DrumAct::Reset).disabled(!self.is_adjusted()));

        let mut open = true;
        let id = format!("part-{}-drum-menu", self.n);
        let (el, picked) = context_menu(ui, t, id, at, &mut open, rows);
        if let Some(act) = picked {
            self.run(act);
        }
        if !open {
            self.state.menu = None;
            return None;
        }
        Some(ui::frame_menu(t, el))
    }

    /// One picker over a hidden menu. `None` when it has nothing to choose.
    fn pick(&mut self, ui: &mut Ui, t: &Tokens, what: &str, menu: usize) -> Option<El> {
        let w = self.tree.widgets.get(menu)?;
        let name = w.text.clone();
        let (labels, mut at) = choices(w);
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let id = format!("part-{}-drum-{what}", self.n);
        let r = ui::pick(ui, t, &id, &name, &mut at, &labels);
        if r.changed {
            self.run(DrumAct::Choose { menu, at });
        }
        Some(r.el.min_w(0))
    }

    /// One number. It follows the hand at once and rebuilds the kit when let go.
    fn number(&mut self, ui: &mut Ui, t: &Tokens, adjust: Adjust, amount: Amount) -> El {
        // The other numbers share the draft: take it only when it is this one's.
        let mine = |(option, _): &mut (String, f64)| *option == adjust.option;
        let mut draft = self.state.draft.take_if(mine);
        let mut value = draft.as_ref().map_or(adjust.value, |(_, v)| *v);
        let (kind, parse, widest): (_, fn(&str) -> Option<f64>, _) = match amount {
            Amount::Semitones => (ParamKind::Box, typed_number, "-24.00 st"),
            Amount::Share => (ParamKind::Bar, typed_share, "100%"),
        };
        let id = format!("part-{}-{}", self.n, adjust.option);
        let mut scalar = ScalarValue::new(id, &mut value, adjust.range.min..=adjust.range.max)
            .label(adjust.label.clone())
            .default(adjust.range.default)
            .bipolar(amount == Amount::Semitones)
            .format_with(move |v| amount.text(v))
            .parse(parse)
            .widest_text(widest);
        let r = ui::param(ui, t, kind, &mut scalar, None);
        drop(scalar);
        if r.changed {
            draft = Some((adjust.option.clone(), value));
        }
        if draft.is_some() && !ui.last_buttons().primary {
            draft = None;
            if value != adjust.value {
                self.run(DrumAct::Set(adjust, value));
            }
        }
        if draft.is_some() {
            self.state.draft = draft;
        }
        r.el
    }

    fn dock(&mut self, ui: &mut Ui, t: &Tokens, drums: &[usize]) -> El {
        let n = self.n;
        let pieces: Vec<String> = drums
            .iter()
            .filter_map(|&m| self.tree.widgets.get(m))
            .map(|w| match current_value(w) {
                "" if !w.rebuild_values.is_empty() => format!("{} (empty)", w.text),
                _ => w.text.clone(),
            })
            .collect();
        let labels: Vec<&str> = pieces.iter().map(String::as_str).collect();
        let mut at = drums.iter().position(|&m| m == self.m).unwrap_or(0);
        let id = format!("part-{n}-drum-piece");
        let piece = ui::pick(ui, t, &id, "Drum", &mut at, &labels);
        if piece.changed
            && let Some(&m) = drums.get(at)
        {
            self.state.select(self.tree, m);
            ui.request_frame();
        }

        let mut line = vec![piece.el.w(TEXT * 11.).shrink(0)];
        let swap = self.pick(ui, t, "swap", self.m);
        line.extend(swap.map(|el| el.grow(1).shrink(1).basis(0.)));
        if let Some(tool) = self.tool() {
            let tool = self.pick(ui, t, "tool", tool);
            line.extend(tool.map(|el| el.w(TEXT * 10.).shrink(0)));
        }
        let mics = self.mic_names();
        let (mut solo, mut mute) = (self.all_mics(|s| s.solo), self.all_mics(|s| s.mute));
        let has = !mics.is_empty();
        let mut cell = |what: &str, kind, name: &str, on: &mut bool| {
            let name = format!("{name} {}", if has { &mics } else { "close mics" });
            ui::switch(ui, t, format!("part-{n}-drum-{what}"), kind, &name, on, has)
        };
        let s = cell("solo", SwitchKind::Solo, "Solo", &mut solo);
        let m = cell("mute", SwitchKind::Mute, "Mute", &mut mute);
        if s.changed {
            self.run(DrumAct::Solo(solo));
        }
        if m.changed {
            self.run(DrumAct::Mute(mute));
        }
        line.push(ui::tight([s.el, m.el]));

        let mut chips = Vec::new();
        for (i, (label, key, velocity)) in self.articulations().into_iter().enumerate() {
            let id = format!("part-{n}-drum-art-{i}");
            let chip = ui::press(ui, t, id, None, &label, PressTone::Quiet);
            if chip.changed {
                self.run(DrumAct::Play(key, velocity));
            }
            chips.push(chip.el.tip(format!("Play {label} ({})", note_name(key))));
        }
        if chips.is_empty() {
            let none = ui::text(t, "No drum here", TextSize::Caption, TextTone::Secondary);
            chips.push(none.pad((0., SPACE)));
        }
        let chips = row(chips)
            .align(Align::Center)
            .grow(1)
            .shrink(1)
            .basis(0.)
            .min_w(0)
            .scroll_x()
            .id(format!("part-{n}-drum-arts"));
        let mut under = vec![chips];
        for (adjust, amount) in self.adjusts() {
            // "Tune" beside "-24.00 st", or a share's name beside "100%".
            let wide = match amount {
                Amount::Semitones => TEXT * 11.,
                Amount::Share => TEXT * 8.5,
            };
            let el = self.number(ui, t, adjust, amount);
            under.push(el.w(wide).shrink(0));
        }
        if !ui.last_buttons().primary {
            // Its drum was swapped or deselected under the hand.
            self.state.draft = None;
        }
        if let Some(all) = self.adjust("adjust_bleed_all") {
            let mut on = all.value > 0.;
            let id = format!("part-{n}-drum-kit-bleed");
            let r = ui::switch(ui, t, id, SwitchKind::Plain, &all.label, &mut on, true);
            if r.changed {
                self.run(DrumAct::Set(all, if on { 1. } else { 0. }));
            }
            under.push(r.el.tip("Every drum's spill into the other drums' mics"));
        }
        let id = format!("part-{n}-drum-reset");
        let reset = ui::press(ui, t, id, None, "Reset", PressTone::Quiet);
        if reset.changed {
            self.run(DrumAct::Reset);
        }
        under.push(reset.el.tip("This drum's own tune, bleed and decay"));

        let rows = ui::down(t, [ui::across(t, line), ui::across(t, under)]);
        ui::region(t, Plane::Panel, rows.pad((TIGHT, SPACE)))
            .w(Len::Pct(100.))
            .h(DOCK_H)
            .shrink(0)
            .id(format!("part-{n}-drum-dock"))
    }
}

fn snap_integer_scale(raw: f64, dpr: f64) -> f64 {
    // At 1× display density (`dpr <= 1.0`), keep 1.0..=1.15 snapped to native 1.0×
    // so an 800 px Kontakt face inside an ~899 px rack stays razor-sharp 1:1 instead
    // of micro-zooming to 1.12375×.
    let one_hi = if dpr <= 1.0 + 1e-3 { 1.15 } else { 1.04 };
    if (1.0..=one_hi).contains(&raw) {
        1.0
    } else if (2.0..=2.04).contains(&raw) {
        2.0
    } else {
        raw
    }
}

fn fit_single_for_dpr(room: (f64, f64), size: (f64, f64), dpr: f64) -> f64 {
    if room.0 <= 0. || room.1 <= 0. || size.0 <= 0. || size.1 <= 0. {
        return 1.;
    }
    let raw = (room.0 / size.0).min(room.1 / size.1).clamp(0.1, 3.0);
    snap_integer_scale(raw, dpr)
}

#[cfg(test)]
fn fit_single(room: (f64, f64), size: (f64, f64)) -> f64 {
    fit_single_for_dpr(room, size, 1.0)
}

pub(crate) fn fit_for_dpr(chosen: f64, room: (f64, f64), size: (f64, f64), dpr: f64) -> f64 {
    if chosen > 0. {
        return chosen;
    }
    let width = if room.0 > 0. && size.0 > 0. {
        room.0 / size.0
    } else {
        1.
    };
    let height = if room.1 > 0. && size.1 > 0. {
        room.1 / size.1
    } else {
        width
    };
    let raw = width.min(height);
    if !raw.is_finite() || raw <= 0. {
        1.
    } else {
        snap_integer_scale(raw.clamp(0.25, 3.), dpr)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fit(chosen: f64, room: (f64, f64), size: (f64, f64)) -> f64 {
    fit_for_dpr(chosen, room, size, 1.0)
}

/// Articulations shown before their list scrolls.
const LISTED: f32 = 6.;

fn articulations_id(part: usize) -> String {
    format!("part-{part}-articulations-list")
}

fn grip_id(part: usize, name: &str) -> Id {
    Id::from(format!("part-{part}-grip-{name}"))
}

/// Rows move while the hand holds one; the drop is one action, and Escape puts them back.
fn drag_articulations(ui: &mut Ui, p: &mut Part, n: usize, v: &mut View, out: &mut Vec<Action>) {
    let grips: Vec<Id> = p
        .articulations
        .iter()
        .map(|(name, _)| grip_id(n, name))
        .collect();
    let mut cx = Cx::new(ui);
    let slots = cx.rects(&grips);
    let list = Target::new(format!("part-{n}-articulations")).handles(&grips);
    let drag = cx.run(list, &Reorder::vertical(&slots), &mut ());
    for edit in drag.out {
        let to = *edit.value();
        if let Edit::Begin { before } = edit {
            v.grip = before;
        }
        move_item(&mut p.articulations, v.grip, to);
        for i in [&mut p.articulation, &mut p.default_articulation] {
            *i = moved_index(*i, v.grip, to);
        }
        v.grip = to;
        if let Some((&from, &to)) = edit.committed() {
            out.push(Action::MoveArticulation { part: n, from, to });
        }
    }
    if drag.open
        && let Some(at) = ui.last_pointer()
        && edge_scroll(ui, articulations_id(n), at, CONTROL, SPACE) == Some(true)
    {
        ui.request_frame();
    }
}

/// The part's articulations on `Plane::Panel`: click one to play it, drag its grip to move it.
pub(super) fn articulations(
    ui: &mut Ui,
    t: &Tokens,
    p: &mut Part,
    n: usize,
    v: &mut View,
    out: &mut Vec<Action>,
) -> El {
    let mut show_keys = !v.keys_hidden;
    let keys = ui::switch(
        ui,
        t,
        format!("part-{n}-keys"),
        SwitchKind::Plain,
        "Show notes",
        &mut show_keys,
        true,
    );
    if keys.changed {
        v.keys_hidden = !show_keys;
    }
    let playable = p.articulations_playable || p.articulations.iter().any(|(_, key)| key.is_some());
    let head_lead = if playable {
        strip_nowrap(
            t,
            [
                ui::text(t, "Keyswitches", TextSize::Caption, TextTone::Secondary),
                ui::num(t, p.articulations.len().to_string(), "0"),
            ],
        )
    } else {
        strip_nowrap(
            t,
            [
                ui::text(t, "Articulations", TextSize::Caption, TextTone::Secondary),
                ui::text(t, "Filter only", TextSize::Caption, TextTone::Secondary),
            ],
        )
    };
    let head = ui::head(
        t,
        Plane::Panel,
        head_lead,
        keys.el.tip("Show keyswitch note labels"),
    );

    if playable {
        drag_articulations(ui, p, n, v, out);
    }
    let mut picked = None;
    let mut rows: Vec<El> = Vec::new();
    let mut menus: Vec<El> = Vec::new();
    for a in 0..p.articulations.len() {
        let Some((name, key)) = p.articulations.get(a) else {
            continue;
        };
        let id = format!("part-{n}-art-{a}");
        let selected = a == p.articulation;
        if activated(ui, &id) {
            picked = Some(a);
        }
        let grip = grip_id(n, name);
        let more_id = format!("{id}-more");
        let mut open = playable && v.menu.as_deref() == Some(more_id.as_str());
        let mut end_items: Vec<El> = Vec::new();
        if playable && a == p.default_articulation {
            end_items
                .push(ui::text(t, "Default", TextSize::Caption, TextTone::Secondary).shrink(0));
        }
        if !v.keys_hidden
            && let Some(ks) = key
        {
            end_items.push(ui::num(t, note_name(*ks), "C#-2"));
        }
        if playable {
            let more = ui::press(
                ui,
                t,
                more_id.clone(),
                Some(Icon::More),
                if open { "" } else { "More" },
                PressTone::Quiet,
            );
            if more.changed {
                open = !open;
                v.menu = open.then(|| more_id.clone());
            }
            end_items.push(more.el);
            if open {
                let (menu_el, chosen) = action_menu_at(
                    ui,
                    t,
                    &more_id,
                    MenuPlace::default(),
                    &mut open,
                    vec![item("Make default", ())],
                );
                if chosen.is_some() {
                    p.default_articulation = a;
                    out.push(Action::DefaultArticulation(n, a));
                }
                if !open {
                    v.menu = None;
                }
                menus.push(ui::frame_menu(t, menu_el));
            }
        }

        let lead = if playable {
            let grip_el =
                stack![s2_glyph(t, S2Icon::DragHandle, t.tone(Tone::Dim), TEXT).centered()]
                    .size(CONTROL, CONTROL)
                    .shrink(0)
                    .cursor(Cursor::Grab)
                    .tip("Drag to reorder")
                    .id(grip);
            strip_nowrap(
                t,
                [
                    grip_el,
                    ui::text(
                        t,
                        name.as_str(),
                        TextSize::Body,
                        if selected {
                            TextTone::Primary
                        } else {
                            TextTone::Secondary
                        },
                    )
                    .tip(name.clone()),
                ],
            )
        } else {
            strip_nowrap(
                t,
                [ui::text(
                    t,
                    name.as_str(),
                    TextSize::Body,
                    if selected {
                        TextTone::Primary
                    } else {
                        TextTone::Secondary
                    },
                )
                .tip(name.clone())],
            )
        }
        .flex(1.0)
        .min_w(0);
        let row_el = ui::item(
            t,
            &id,
            selected,
            Some(part_color(a)),
            lead,
            strip_nowrap(t, end_items),
        )
        .control(a11y_button(name.clone()));
        rows.push(row_el);
    }
    if let Some(a) = picked {
        p.articulation = a;
        if playable {
            out.push(Action::Articulation(n, a));
        }
    }

    let list = col(rows)
        .align(Align::Stretch)
        .max_h(CONTROL * LISTED)
        .scroll_y()
        .id(articulations_id(n));
    let panel = ui::region(t, Plane::Panel, ui::down(t, [head, list]))
        .id(format!("part-{n}-articulations"));
    if menus.is_empty() {
        panel
    } else {
        stack([panel].into_iter().chain(menus))
    }
}

#[cfg(test)]
mod tests {
    use super::{fit, fit_single};

    #[test]
    fn a_library_view_fits_the_rack_or_keeps_its_chosen_scale() {
        assert!((fit(0., (900., 500.), (730., 700.)) - 500. / 700.).abs() < 1e-9);
        assert!((fit(0., (900., 1000.), (730., 700.)) - 900. / 730.).abs() < 1e-9);
        assert!((fit(0., (1500., 1500.), (730., 700.)) - 1500. / 730.).abs() < 1e-9);
        assert_eq!(fit(0., (5000., 5000.), (730., 700.)), 3.);
        assert!((fit(0., (200., 500.), (730., 700.)) - 200. / 730.).abs() < 1e-9);
        assert_eq!(fit(0., (0., 0.), (730., 700.)), 1.);
        assert_eq!(fit(1.5, (900., 500.), (730., 700.)), 1.5);
    }

    #[test]
    fn a_single_kit_view_scales_continuously_with_the_window() {
        assert_eq!(fit_single((1016., 646.), (1000., 636.)), 1.);
        assert_eq!(fit_single((1035., 660.), (1000., 636.)), 1.);
        assert_eq!(fit_single((2030., 1300.), (1000., 636.)), 2.);
        assert_eq!(fit_single((990., 636.), (1000., 636.)), 0.99);
        assert!((fit_single((1300., 800.), (1000., 636.)) - 1.258).abs() < 1e-3);
        assert!((fit_single((600., 400.), (1000., 636.)) - 0.6).abs() < 1e-9);
        assert_eq!(fit_single((0., 0.), (1000., 636.)), 1.);
        assert_eq!(fit(0., (1035., 660.), (1000., 636.)), 1.);
        assert_eq!(fit(0., (2030., 1300.), (1000., 636.)), 2.);
        // At 1× DPR, an 800 px Kontakt face inside an 899 px rack snaps to crisp native 1.0×.
        assert_eq!(super::fit_for_dpr(0., (899., 600.), (800., 500.), 1.0), 1.0);
        // At 2× Retina DPR, smooth fit is preserved past 1.04.
        assert!(
            (super::fit_for_dpr(0., (899., 600.), (800., 500.), 2.0) - 899. / 800.).abs() < 1e-9
        );
    }

    #[test]
    fn face_without_meter_never_requests_frame_on_audio_peaks() {
        use super::super::{Face, Part, View};
        use kontra_ui_model::{Interface, Kind, Orientation, Page, PageRef, Size, Widget};
        use morf::{Input, Size as ViewSize};

        let make_part = |with_meter: bool| {
            let mut tree = Interface::default();
            tree.pages.push(Page {
                size: Size {
                    width: 400.,
                    height: 200.,
                },
                ..Page::default()
            });
            tree.widgets.push(Widget::new(
                "w",
                PageRef(0),
                kontra_ui_model::Rect {
                    x: 0.,
                    y: 0.,
                    width: 40.,
                    height: 40.,
                },
                if with_meter {
                    Kind::LevelMeter {
                        orientation: Orientation::Vertical,
                        channel: Some(0),
                        bus: None,
                    }
                } else {
                    Kind::Label
                },
            ));
            let now_s = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let mut meters = crate::meter::Meters::default();
            let _ = meters.update(&[[0.0, 0.0]], now_s - crate::meter::TICK);
            Part {
                name: "Test".into(),
                open: true,
                level: vec![[0.8, 0.8]],
                face: Some(Face {
                    tree,
                    pictures: crate::Pictures::new(Box::new(|_| None)),
                    gesture: Default::default(),
                    meters,
                }),
                ..Part::default()
            }
        };

        let mut ui = crate::ui();
        let mut view_state = View::default();
        let mut out = Vec::new();
        let t = kontra_design::Look::GRAPHITE.kit();
        let mut p_no_meter = make_part(false);
        ui.begin_frame(Input::default(), ViewSize::new(600., 400.), 1. / 60.);
        let _el = super::view(
            &mut ui,
            &t,
            &mut p_no_meter,
            0,
            (600., 400.),
            false,
            &mut view_state,
            &mut out,
        );
        assert!(
            !ui.is_animating(),
            "face with no visible LevelMeter must not spin ui.request_frame() on audio peaks"
        );

        let mut ui2 = crate::ui();
        let mut p_with_meter = make_part(true);
        ui2.begin_frame(Input::default(), ViewSize::new(600., 400.), 1. / 60.);
        let _el2 = super::view(
            &mut ui2,
            &t,
            &mut p_with_meter,
            0,
            (600., 400.),
            false,
            &mut view_state,
            &mut out,
        );
        assert!(
            ui2.is_animating(),
            "face with a visible LevelMeter must request frames while meter decays"
        );
    }

    /// The KONTRA look of an Ample part edits the same controls, so the
    /// Original look must hear of it before it is shown again.
    #[test]
    fn a_click_in_the_ample_kontra_look_is_noted() {
        use super::super::{Face, Part, View};
        use kontra_ui_model::{Interface, Kind, Page, PageRef, Presentation, Rect, Value, Widget};
        use morf::prelude::{Input, stack};

        let mut tree = Interface::default();
        tree.pages.push(Page::default());
        let button = Kind::Button { momentary: false };
        for (name, kind) in [
            ("ample_fretboard", Kind::Canvas(Vec::new())),
            ("ample_play_mode_a", button.clone()),
            ("ample_play_mode_b", button),
        ] {
            let mut w = Widget::new(name, PageRef(0), Rect::new(0, 0, 80, 30), kind);
            w.value = Some(Value::Integer(i32::from(name.ends_with("_a"))));
            w.binding = kontra_ui_model::Binding::Rebuild {
                option: "mode".into(),
                value: name.into(),
            };
            tree.widgets.push(w);
        }
        let mut part = Part {
            look: Some(Presentation::Kontra),
            open: true,
            face: Some(Face {
                tree,
                pictures: crate::Pictures::new(Box::new(|_| None)),
                gesture: Default::default(),
                meters: Default::default(),
            }),
            ..Part::default()
        };
        let (mut state, mut out) = (View::default(), Vec::new());
        let before = part.face.as_ref().map(|f| f.gesture.content_rev());
        let mut bench = morf_kit::testing::Bench::new((1000., 700.));
        let t = kontra_design::Look::GRAPHITE.kit();
        let mut build = |ui: &mut morf::prelude::Ui| {
            let room = (1000., 700.);
            stack([super::view(
                ui, &t, &mut part, 0, room, true, &mut state, &mut out,
            )])
        };
        bench.frame(Input::default(), &mut build);
        bench.frame(Input::default(), &mut build);
        let at = morf_kit::testing::centre(bench.rect("part-0-ample-mode-2"));
        bench.hover(at, &mut build);
        bench.press(at, &mut build);
        bench.release(at, &mut build);
        let face = part.face.as_ref().expect("the part has a face");
        assert_eq!(face.tree.widgets[2].value, Some(Value::Integer(1)));
        assert_eq!(out.len(), 1);
        assert_eq!(Some(face.gesture.content_rev() - 1), before);
    }

    #[test]
    fn smooth_fit_scales_continuously_without_half_step_snapping_or_overflow() {
        let s_mid = super::fit(0., (900., 580.), (633., 400.));
        assert!(
            (s_mid - 900. / 633.).abs() < 1e-9,
            "expected 900/633, got {s_mid}"
        );
        assert!(633. * s_mid <= 900. + 1e-9 && 400. * s_mid <= 580. + 1e-9);

        let s_conflux = super::fit(0., (900., 450.), (970., 600.));
        assert!(
            (s_conflux - 0.75).abs() < 1e-9,
            "expected 0.75, got {s_conflux}"
        );
        assert!(970. * s_conflux <= 900. && 600. * s_conflux <= 450.);

        assert_eq!(super::fit(1.25, (900., 580.), (633., 400.)), 1.25);
        assert_eq!(
            [
                super::FACE_SCALES[0],
                super::FACE_SCALES[1],
                super::FACE_SCALES[2],
                super::FACE_SCALES[3]
            ],
            [0., 1., 1.5, 2.]
        );
        let menu_scales: Vec<f64> = crate::app::FACE_SCALE_MENU
            .iter()
            .map(|&(idx, _)| super::FACE_SCALES[idx])
            .collect();
        assert_eq!(menu_scales, vec![0., 0.5, 0.75, 1., 1.25, 1.5, 2.]);
    }

    #[test]
    fn a_part_opens_on_the_stage_it_asks_for_or_the_first_with_something_to_show() {
        use super::super::{Face, PartTab, Sound};
        use super::Stage;

        let every = [
            PartTab::Interface,
            PartTab::Articulations,
            PartTab::Mapping,
            PartTab::Sound,
            PartTab::Info,
            PartTab::Scripts,
            PartTab::Editor,
        ];
        let mut p = super::Part::default();
        for tab in every {
            p.tab = tab;
            assert_eq!(Stage::of(&p), Stage::Edit, "{tab:?} on an empty part");
        }

        p.sounds.push(Sound::default());
        for tab in every {
            p.tab = tab;
            let editor = matches!(tab, PartTab::Mapping | PartTab::Scripts | PartTab::Editor);
            let want = if editor { Stage::Edit } else { Stage::Play };
            assert_eq!(Stage::of(&p), want, "{tab:?} without a face");
        }

        p.face = Some(Face {
            tree: kontra_ui_model::Interface::default(),
            pictures: crate::Pictures::new(Box::new(|_| None)),
            gesture: Default::default(),
            meters: Default::default(),
        });
        p.tab = PartTab::Interface;
        assert_eq!(Stage::of(&p), Stage::Face);
        p.sounds.clear();
        p.tab = PartTab::Sound;
        assert_eq!(Stage::of(&p), Stage::Face, "nothing to play with");
    }

    #[test]
    fn mapping_and_scripts_open_inside_the_editor() {
        use super::super::{Part, PartTab, View};
        use kontra_protocol::edit::EditorPillar;

        for (tab, pillar) in [
            (PartTab::Mapping, EditorPillar::Components),
            (PartTab::Scripts, EditorPillar::Scripting),
        ] {
            let (mut p, mut v) = (Part::default(), View::default());
            p.tab = tab;
            super::open_in_editor(&mut p, &mut v);
            assert_eq!(p.tab, PartTab::Editor);
            assert_eq!(v.editor_selection.pillar, pillar);
        }
    }
}
