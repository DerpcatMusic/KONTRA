//! Headless proof of the MORF 2 editor, on a rack of the KSP UI probe
//! instruments ([`views`]):
//! - every view, page and modal renders at 1x and 2x with a non-empty
//!   frame, saved as `<view>@<scale>x.png`;
//! - every control origin/main's editor showed in the window (its rects in
//!   `fixtures/origin-main-rects.txt`) is laid out, inside the window, and
//!   within a window-derived tolerance of where origin/main put it;
//! - every host param control (the master gain, and each face control
//!   through the macro it takes) drives its own param in a gesture that
//!   begins and ends;
//! - each view's GPU frame matches its CPU frame (`MORF_REQUIRE_GPU=1`
//!   makes a missing adapter a failure). A frame the GPU encoder could not
//!   take whole falls back to the CPU and is recorded, not compared.
//!
//! Shots and reports go to `$MATARI_ARTIFACTS/kontra/morf2-shots`
//! (defaults to the system temporary directory).

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use moose::core::editor::ClosureBridge;
#[cfg(target_os = "linux")]
use moose_morf::GpuActiveBackend;
use moose_morf::{MorfEditor, ParentWindow};
use morf::{Button, Buttons, PointerInput, Rect, Vec2};

use super::views;
use super::*;
use crate::Tick;
use crate::tests::{activate, block, settle};

/// The reference: origin/main's control rects per view, `view id x y w h`,
/// dumped by a scratch test on an origin/main worktree that built each
/// [`views::cases`] view with the old editor.
const ORIGIN_MAIN: &str = include_str!("../../fixtures/origin-main-rects.txt");

/// Controls that moved on purpose, as `(view, ids, why)`.
const DEPARTURES: &[(&str, &[&str], &str)] = &[
    (
        "sheet-settings",
        &[
            "sheet",
            "sheet-close",
            "rescan",
            "add-folder",
            "snapshot-folder",
            "settings-thru",
            "settings-next-channel",
            "settings-own-output",
            "settings-about",
            "scale",
            "face-scale",
            "face-look",
            "theme-preset",
            "theme-reset",
            "theme-tint",
            "theme-ground",
            "theme-accent",
            "theme-secondary",
            "theme-warning",
        ],
        "runs on morf_kit_shell::Shell, with General, Library, and MIDI & Output tabs",
    ),
    (
        "sheet-about",
        &["sheet", "sheet-close"],
        "runs on morf_kit_shell::Shell",
    ),
    (
        "sheet-save-preset",
        &["sheet-close", "preset-name", "preset-go"],
        "origin/main laid the sheet out 564x295 around a 432x141 card and centred the box, so the card sat high; MORF 2 centres the card",
    ),
    (
        "part-editor",
        &[
            "ed-0-pillar-Components",
            "ed-0-pillar-Processing",
            "ed-0-pillar-Scripting",
            "ed-0-grp-0",
            "ed-0-grp-0-m",
            "ed-0-grp-0-s",
            "ed-0-automap",
            "ed-0-undo",
            "ed-0-redo",
            "ed-0-ab",
            "ed-0-save-delta",
            "part-1-fold",
            "part-1-preset",
            "part-1-prev",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-tune",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "Edit Tab Pro rebuilt part-editor into a 5-pillar studio console with persistent Structure Tree and redesigned toolbar, scrolling subsequent rack strips below the initial 800pt viewport",
    ),
    (
        "*",
        &["part-0-prev", "part-0-tune", "part-1-prev", "part-1-tune"],
        "rack header tightly groups [prev, preset, next] and places secondary controls (ch/output/pan/tune) inside responsive fits![] tiers left of vol_pair so remove never clips at 940px",
    ),
    (
        "*",
        &[
            "format-All",
            "format-Kontakt",
            "format-Toontrack",
            "empty-scan-machine",
            "empty-add-folder",
            "browser-split",
        ],
        "dynamic format filter chips hide when 0–1 formats are present, tightening empty-browser header height by 44pt",
    ),
    (
        "*",
        &[
            "part-0-tab-Mapping",
            "part-0-tab-Info",
            "part-0-tab-Scripts",
            "part-0-tab-Sound",
            "part-0-tab-Editor",
            "part-0-look",
        ],
        "dead unpopulated PartTab buttons (Mapping/Info/Scripts/Articulations) are hidden when empty, collapsing the tab bar left onto [Interface | Sound | Editor | Mixer]",
    ),
    (
        "part-articulations",
        &[
            "part-1-fold",
            "part-1-preset",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "unpopulated Articulations tab falls back via cascading resolved_tab to the live Interface face, shifting part-1 down",
    ),
    (
        "part-mapping",
        &[
            "part-1-fold",
            "part-1-preset",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "unpopulated Mapping tab falls back via cascading resolved_tab to the live Interface face, shifting part-1 down",
    ),
    (
        "part-info",
        &[
            "part-1-fold",
            "part-1-preset",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "unpopulated Info tab falls back via cascading resolved_tab to the live Interface face, shifting part-1 down",
    ),
    (
        "part-scripts",
        &[
            "part-1-fold",
            "part-1-preset",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "unpopulated Scripts tab falls back via cascading resolved_tab to the live Interface face, shifting part-1 down",
    ),
    (
        "*",
        &[
            "master",
            "tab-Rack",
            "tab-Report",
            "part-0-tab-Interface",
            "part-0-velocity",
        ],
        "From-Zero UI (#1236/#1277/#1331/#1345) merged Rack/Report tabs into the top header, renamed Face|Play|Edit stage tabs (part-0-tab-Face), and moved mapping velocity into Edit -> Map",
    ),
    (
        "report",
        &[
            "report-copy",
            "report-export",
            "report-logs",
            "report-refresh",
            "report-developer",
            "report-search",
        ],
        "Report toolbar moved up 49pt into the space reclaimed from the removed second header row (#1236)",
    ),
    (
        "mixer",
        &["mixer-strips"],
        "Unified single-face graphite mixer strips (#1331) align flush with the stage floor",
    ),
    (
        "part-sound",
        &[
            "part-0-response",
            "part-0-sound-Zones",
            "part-0-sound-Modulation",
            "part-0-sound-Effects",
            "part-0-sound-prev",
            "part-0-sound-next",
            "part-0-sound-all",
            "part-0-sound-one",
            "part-0-envelope",
            "part-1-fold",
            "part-1-preset",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "From-Zero Play stage (#1244/#1301/#1330) replaced nested Sound sub-tabs with a compact vertical ADSR rail beside the Well curve, inline Effects strip, and Zones dock",
    ),
];

/// Non-sheet views in [`views::cases`] that render the unified 1.5 masthead.
const MAIN_SHELL_VIEWS: &[&str] = &[
    "rack",
    "report",
    "mixer",
    "browser-hidden",
    "part-interface",
    "part-articulations",
    "part-mapping",
    "part-sound",
    "part-info",
    "part-scripts",
    "part-editor",
    "face-original",
    "face-kontra",
    "pick-open",
    "pick-save",
];

/// Views that render the active Perform part header on stage.
const PERFORM_RACK_VIEWS: &[&str] = &[
    "rack",
    "mixer",
    "browser-hidden",
    "part-interface",
    "part-articulations",
    "part-sound",
    "part-info",
    "face-original",
    "face-kontra",
    "pick-open",
    "pick-save",
];

/// Views that enter `Workspace::Edit` and replace the Perform part header with the 4-tool strip.
const EDIT_WORKSPACE_VIEWS: &[&str] = &["part-mapping", "part-scripts", "part-editor"];

/// Pre-1.5.0 controls genuinely retired from explicit views in the unified Perform|Edit|Mix shell (#1687).
const RETIRED_1_5: &[(&[&str], &[&str], &str)] = &[
    (
        MAIN_SHELL_VIEWS,
        &["mixer", "midi-thru"],
        "Unified Perform|Edit|Mix shell (#1687) replaced the header mixer toggle with primary workspace tabs and hid unsupported MIDI Thru",
    ),
    (
        PERFORM_RACK_VIEWS,
        &[
            "part-0-fold",
            "part-0-remove",
            "part-1-fold",
            "part-1-preset",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "Unified Perform|Edit|Mix shell (#1687) moved fold/remove and multi-part strips into the Parts rail and More menu, rendering one active part on stage by default",
    ),
    (
        EDIT_WORKSPACE_VIEWS,
        &[
            "part-0-fold",
            "part-0-preset",
            "part-0-next",
            "part-0-channel",
            "part-0-output",
            "part-0-pan",
            "part-0-volume",
            "part-0-sm-solo",
            "part-0-sm-mute",
            "part-0-more",
            "part-0-remove",
            "part-1-fold",
            "part-1-preset",
            "part-1-next",
            "part-1-channel",
            "part-1-output",
            "part-1-pan",
            "part-1-volume",
            "part-1-sm-solo",
            "part-1-sm-mute",
            "part-1-more",
            "part-1-remove",
            "rack-drop",
        ],
        "Unified Perform|Edit|Mix shell (#1687) replaces the Perform part header row in Workspace::Edit with the compact 4-tool Edit strip",
    ),
    (
        &["report"],
        &[
            "search",
            "browser-scan-machine",
            "browser-add",
            "browser-hide",
            "shelf-All",
            "shelf-Favorites",
            "shelf-Recent",
            "filter",
            "browser-tiles",
            "browser-edge",
        ],
        "Unified Perform|Edit|Mix shell (#1687) maps Report to Workspace::Health with LeftRail::None for full-width diagnostics",
    ),
];

/// Retained pre-1.5.0 controls whose position intentionally changed in #1687.
/// These still run presence (`ui.rect`) and window containment (`inside`) checks;
/// only the origin/main centre-delta tolerance check is skipped.
const MOVED_1_5: &[(&[&str], &[&str], &str)] = &[
    (
        MAIN_SHELL_VIEWS,
        &["browser", "master-level", "keyboard"],
        "Unified Perform|Edit|Mix shell (#1687) shifted masthead controls around the centered Perform|Edit|Mix tabs",
    ),
    (
        PERFORM_RACK_VIEWS,
        &["part-0-volume"],
        "Unified Perform|Edit|Mix shell (#1687) shifted part-0-volume inside the active part header after removing fold/remove buttons",
    ),
    (
        &["report"],
        &["pitch", "modulation", "keybed"],
        "Unified Perform|Edit|Mix shell (#1687) expanded the bottom keyboard bar across the full Health viewport width",
    ),
];

fn departed(view: &str, id: &str) -> bool {
    DEPARTURES
        .iter()
        .any(|(v, ids, _)| (*v == "*" || *v == view) && ids.contains(&id))
        || RETIRED_1_5
            .iter()
            .any(|(views, ids, _)| views.contains(&view) && ids.contains(&id))
}

fn moved_on_purpose(view: &str, id: &str) -> bool {
    MOVED_1_5
        .iter()
        .any(|(views, ids, _)| views.contains(&view) && ids.contains(&id))
}

/// Views whose entire pre-1.5 reference was replaced by `morf_kit_shell::Shell`
/// and verified via dedicated replacement checks below.
const FULLY_REPLACED_VIEWS: &[&str] = &["sheet-settings", "sheet-about"];

/// What the host saw from the editor's param gestures.
#[derive(Clone, Debug, PartialEq)]
enum HostEdit {
    Begin(u32),
    Set(u32, f64),
    End(u32),
}

type Log = Arc<Mutex<Vec<HostEdit>>>;

fn normalized(params: &KontraParams, id: u32) -> f64 {
    moose::params::Params::get_normalized(params, id).unwrap_or(0.)
}

/// A host for the editor: it records every gesture and applies each set to
/// the plugin's params, as a host's automation echo would.
fn context(params: &Arc<KontraParams>, log: &Log) -> PluginContext {
    let note = || {
        let log = Arc::clone(log);
        move |e: HostEdit| lock(&log).push(e)
    };
    let (begin, set, end) = (note(), note(), note());
    let (store, get, plain, text) = (
        Arc::clone(params),
        Arc::clone(params),
        Arc::clone(params),
        Arc::clone(params),
    );
    let bridge = ClosureBridge {
        begin_edit: Box::new(move |id| begin(HostEdit::Begin(id))),
        set_param: Box::new(move |id, v| {
            set(HostEdit::Set(id, v));
            moose::params::Params::set_normalized(&*store, id, v);
        }),
        end_edit: Box::new(move |id| end(HostEdit::End(id))),
        request_resize: Box::new(|_, _| false),
        get_param: Box::new(move |id| normalized(&get, id)),
        get_param_plain: Box::new(move |id| normalized(&plain, id)),
        format_param: Box::new(move |id| format!("{:.3}", normalized(&text, id))),
        get_meter: Box::new(|_| 0.),
        get_state: Box::new(Vec::new),
        set_state: Box::new(|_| {}),
        transport: Box::new(|| None),
    };
    let store: Arc<dyn moose::params::Params> = Arc::clone(params) as _;
    PluginContext::from_closures(bridge, store)
}

struct Harness {
    ed: MorfEditor<KontraView>,
    params: Arc<KontraParams>,
    dsp: crate::Dsp,
    log: Log,
}

impl Harness {
    fn open(scale: f64) -> Self {
        let (params, mut dsp) = activate(&views::rack());
        settle(&params, &mut dsp);
        let params = Arc::new(params);
        let log = Log::default();
        let view = KontraView::new(
            &params,
            context(&params, &log),
            Arc::new(AtomicU32::new(100)),
        );
        let ed = MorfEditor::open(
            ParentWindow::Headless,
            SIZE.0,
            SIZE.1,
            scale,
            "KONTRA",
            view,
        )
        .expect("a headless editor");
        let mut h = Self {
            ed,
            params,
            dsp,
            log,
        };
        h.settle();
        h
    }

    fn app(&mut self) -> &mut App {
        &mut self.ed.driver_mut().view_mut().kept.app
    }

    fn ui(&self) -> &morf::Ui {
        self.ed.driver().ui()
    }

    fn frame(&mut self) {
        self.ed.driver_mut().mark_dirty();
        self.ed.tick(1. / 60.).expect("a frame");
    }

    /// The rack carries out what the editor asked, and the editor draws it.
    fn tick(&mut self) {
        Tick.run(&self.params);
        block(&self.params, &mut self.dsp, &[]);
        Tick.run(&self.params);
        self.frame();
    }

    /// Frames until no picture is on its way, then two more.
    fn settle(&mut self) {
        let until = Instant::now() + Duration::from_secs(20);
        for _ in 0..4 {
            self.tick();
        }
        loop {
            let pending: usize = (self.app().parts.iter())
                .filter_map(|p| p.face.as_ref())
                .map(|f| f.pictures.pending())
                .sum();
            if pending == 0 || Instant::now() > until {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
            self.frame();
        }
        // A second of frames: tweens (the browser's width) finish.
        for _ in 0..60 {
            self.frame();
        }
    }

    fn show(&mut self, case: &views::Case) {
        self.ed.driver_mut().view_mut().surfaces.shell().close();
        views::reset(self.app());
        (case.set)(self.app());
        self.settle();
    }

    fn push(&mut self, at: Vec2, down: bool, pressed: Option<Button>, released: Option<Button>) {
        let z = self.ed.driver().zoom() as f32;
        let pointer = PointerInput {
            pos: Some(Vec2::new(at.x * z, at.y * z)),
            down: Buttons {
                primary: down,
                ..Buttons::default()
            },
            pressed,
            released,
            ..PointerInput::default()
        };
        self.ed.driver_mut().push_input(pointer.into());
        self.ed.tick(1. / 60.).expect("a frame");
    }

    fn click(&mut self, at: Vec2) {
        self.push(at, false, None, None);
        self.push(at, true, Some(Button::Primary), None);
        self.push(at, false, None, Some(Button::Primary));
        self.tick();
        self.tick();
    }

    /// Press, drag `by` in steps, let go.
    fn drag(&mut self, at: Vec2, by: Vec2) {
        self.push(at, false, None, None);
        self.push(at, true, Some(Button::Primary), None);
        for k in 1..=6 {
            let t = k as f32 / 6.;
            self.push(
                Vec2::new(at.x + by.x * t, at.y + by.y * t),
                true,
                None,
                None,
            );
        }
        let end = Vec2::new(at.x + by.x, at.y + by.y);
        self.push(end, false, None, Some(Button::Primary));
        self.tick();
        self.tick();
    }
}

fn shots() -> std::path::PathBuf {
    let root = std::env::var_os("MATARI_ARTIFACTS")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = root.join("kontra/morf2-shots");
    std::fs::create_dir_all(&dir).expect("the shots directory");
    dir
}

fn save_png(path: &std::path::Path, (w, h): (u32, u32), rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("a png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header()
        .and_then(|mut wr| wr.write_image_data(rgba))
        .expect("png written");
}

/// How far a pixel strays from `bg`, summed over its colour channels.
fn off(px: &[u8], bg: &[u8]) -> u32 {
    px.iter()
        .zip(bg)
        .take(3)
        .map(|(a, b)| u32::from(a.abs_diff(*b)))
        .sum()
}

/// The frame's most common colour: what is left where nothing is drawn.
fn background(rgba: &[u8]) -> [u8; 4] {
    let mut counts = std::collections::HashMap::<[u8; 4], usize>::new();
    for p in rgba.as_chunks::<4>().0 {
        *counts.entry(*p).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(_, n)| n)
        .map_or([0; 4], |(p, _)| p)
}

fn reference(view: &str) -> Vec<(&'static str, Rect)> {
    (ORIGIN_MAIN.lines())
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n = |i: usize| f[i].parse::<f32>().expect("a number");
            // Old MORF named unkeyed nodes by their tree path (`/0/3/1`);
            // MORF 2 has no such ids, so only named controls compare.
            (f.len() == 6 && f[0] == view && !f[1].starts_with('/')).then(|| {
                (
                    f[1],
                    Rect {
                        x: n(2),
                        y: n(3),
                        w: n(4),
                        h: n(5),
                    },
                )
            })
        })
        .collect()
}

fn window() -> (f32, f32) {
    (SIZE.0 as f32, SIZE.1 as f32)
}

fn inside(r: Rect, (w, h): (f32, f32)) -> bool {
    r.w > 0.
        && r.h > 0.
        && r.x >= -0.5
        && r.y >= -0.5
        && r.x + r.w <= w + 0.5
        && r.y + r.h <= h + 0.5
}

fn centre(r: Rect) -> Vec2 {
    Vec2::new(r.x + r.w / 2., r.y + r.h / 2.)
}

fn case(name: &str) -> views::Case {
    (views::cases().into_iter())
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("the `{name}` view"))
}

#[test]
fn every_view_renders_at_1x_and_2x_and_keeps_origin_mains_controls() {
    // anti-slop:allow-silent-return optional local UI probe fixtures (absent in public mirror)
    if !views::PROBES.iter().all(|p| views::probe(p).is_file()) {
        return;
    }
    let dir = shots();
    let window = window();
    // A control may sit within a twentieth of the window of where
    // origin/main put it: the chrome reflows by content, not by design size.
    let (tol_x, tol_y) = (window.0 / 20., window.1 / 20.);
    let mut report = format!(
        "view | painted @1x | painted @2x | controls | missing | outside | moved (> {tol_x:.0}x{tol_y:.0} pt) | worst offset\n---|---|---|---|---|---|---|---\n"
    );
    let mut failures = Vec::new();
    let mut eds = [Harness::open(1.0), Harness::open(2.0)];
    for case in views::cases() {
        let mut painted = [0.; 2];
        for (h, scale) in eds.iter_mut().zip([1.0_f64, 2.0]) {
            h.show(&case);
            let (pw, ph) = (
                (f64::from(SIZE.0) * scale).round() as u32,
                (f64::from(SIZE.1) * scale).round() as u32,
            );
            let px =
                h.ed.window()
                    .headless_pixels()
                    .expect("headless pixels")
                    .to_vec();
            assert_eq!(
                px.len(),
                (pw * ph * 4) as usize,
                "{} @{scale}x: the frame is the physical size",
                case.name
            );
            let bg = background(&px);
            let lit = (px.as_chunks::<4>().0.iter())
                .filter(|p| off(p.as_slice(), &bg) > 24)
                .count();
            let share = lit as f64 / f64::from(pw * ph);
            painted[usize::from(scale > 1.)] = share;
            // A blank frame is all background. Under a modal's scrim only
            // the card stands out (7-11% of the window), so the floor is low.
            if h.ui().scene().node_count == 0 || share < 0.02 {
                failures.push(format!(
                    "{} @{scale}x: an empty frame ({:.1}% painted)",
                    case.name,
                    share * 100.
                ));
            }
            save_png(
                &dir.join(format!("{}@{scale}x.png", case.name)),
                (pw, ph),
                &px,
            );
        }
        let ui = eds[0].ui();
        let ref_rects = reference(&case.name);
        if ref_rects.is_empty() {
            failures.push(format!("{}: no origin/main reference", case.name));
        }
        let want: Vec<_> = (ref_rects.into_iter())
            .filter(|(id, r)| inside(*r, window) && !departed(&case.name, id))
            .collect();
        if want.is_empty() && !FULLY_REPLACED_VIEWS.contains(&case.name.as_str()) {
            failures.push(format!(
                "{}: no retained origin/main reference controls",
                case.name
            ));
        }
        let (mut missing, mut outside, mut moved, mut worst) =
            (Vec::new(), Vec::new(), Vec::new(), 0.0_f32);
        for (id, old) in &want {
            let Some(r) = ui.rect(*id) else {
                missing.push((*id).to_owned());
                continue;
            };
            if !inside(r, window) {
                outside.push(format!(
                    "{id}@({:.0},{:.0} {:.0}x{:.0})",
                    r.x, r.y, r.w, r.h
                ));
                continue;
            }
            if moved_on_purpose(&case.name, id) {
                continue;
            }
            let (dx, dy) = (centre(r).x - centre(*old).x, centre(r).y - centre(*old).y);
            worst = worst.max(dx.hypot(dy));
            if dx.abs() > tol_x || dy.abs() > tol_y {
                moved.push(format!("{id}({dx:+.0},{dy:+.0})"));
            }
        }
        let _ = writeln!(
            report,
            "{} | {:.1}% | {:.1}% | {} | {} | {} | {} | {worst:.1} pt",
            case.name,
            painted[0] * 100.,
            painted[1] * 100.,
            want.len(),
            missing.join(" "),
            outside.join(" "),
            moved.join(" "),
        );
        for (what, list) in [
            ("missing", &missing),
            ("outside the window", &outside),
            ("moved", &moved),
        ] {
            if !list.is_empty() {
                failures.push(format!("{}: {what}: {}", case.name, list.join(" ")));
            }
        }
        if case.name == "sheet-settings" {
            for id in [
                "settings",
                "settings.close",
                "settings.body.common",
                "settings.tab.library",
                "settings.tab.common",
                "settings.tab.midi",
            ] {
                match ui.rect(id) {
                    Some(r) if inside(r, window) => {}
                    Some(r) => failures.push(format!(
                        "sheet-settings: {id}@({:.0},{:.0} {:.0}x{:.0}) outside window {window:?}",
                        r.x, r.y, r.w, r.h
                    )),
                    None => failures.push(format!("sheet-settings: missing {id}")),
                }
            }
        }
        if case.name == "sheet-about" {
            for id in ["about", "about.close", "about.changelog"] {
                match ui.rect(id) {
                    Some(r) if inside(r, window) => {}
                    Some(r) => failures.push(format!(
                        "sheet-about: {id}@({:.0},{:.0} {:.0}x{:.0}) outside window {window:?}",
                        r.x, r.y, r.w, r.h
                    )),
                    None => failures.push(format!("sheet-about: missing {id}")),
                }
            }
        }
        if MAIN_SHELL_VIEWS.contains(&case.name.as_str()) {
            for id in [
                "browser",
                "parts-rail",
                "tab-Perform",
                "tab-Edit",
                "tab-Mix",
                "master",
                "master-level",
                "keyboard",
            ] {
                match ui.rect(id) {
                    Some(r) if inside(r, window) => {}
                    Some(r) => failures.push(format!(
                        "{}: {id}@({:.0},{:.0} {:.0}x{:.0}) outside window {window:?}",
                        case.name, r.x, r.y, r.w, r.h
                    )),
                    None => failures.push(format!("{}: missing {id}", case.name)),
                }
            }
        }
        if EDIT_WORKSPACE_VIEWS.contains(&case.name.as_str()) {
            for id in ["ed-0-tabs:0", "ed-0-tabs:1", "ed-0-tabs:2", "ed-0-tabs:3"] {
                match ui.rect(id) {
                    Some(r) if inside(r, window) => {}
                    Some(r) => failures.push(format!(
                        "{}: {id}@({:.0},{:.0} {:.0}x{:.0}) outside window {window:?}",
                        case.name, r.x, r.y, r.w, r.h
                    )),
                    None => failures.push(format!("{}: missing {id}", case.name)),
                }
            }
        }
        if case.name == "part-editor" {
            match (ui.rect("ed-0-sf-env-0-r"), ui.rect("ed-0-sf-lfo-add-0")) {
                (Some(env_r), Some(lfo_add)) => {
                    if env_r.y + env_r.h > lfo_add.y + 0.5 {
                        failures.push(format!(
                            "part-editor: ed-0-sf-env-0-r bottom ({:.1}) overlaps ed-0-sf-lfo-add-0 top ({:.1})",
                            env_r.y + env_r.h,
                            lfo_add.y
                        ));
                    }
                    if lfo_add.w <= 0. || lfo_add.x < -0.5 || lfo_add.x + lfo_add.w > window.0 + 0.5
                    {
                        failures.push(format!(
                            "part-editor: ed-0-sf-lfo-add-0@({:.0},{:.0} {:.0}x{:.0}) clips window width {:.0}",
                            lfo_add.x, lfo_add.y, lfo_add.w, lfo_add.h, window.0
                        ));
                    }
                }
                (env_r, lfo_add) => failures.push(format!(
                    "part-editor: missing non-overlap targets (env-r={}, lfo-add={})",
                    env_r.is_some(),
                    lfo_add.is_some()
                )),
            }
        }
    }
    for (view, ids, why) in DEPARTURES {
        let _ = writeln!(report, "departure | {view} | {} | {why}", ids.join(" "));
    }
    std::fs::write(dir.join("parity.md"), &report).expect("the parity report");
    assert!(failures.is_empty(), "{}\n\n{report}", failures.join("\n"));
}

/// `log` holds one gesture on `id`: begun, set at least once, ended, in
/// that order, and nothing on any other param.
fn one_gesture(log: &[HostEdit], id: u32) -> bool {
    let begin = log.iter().position(|e| *e == HostEdit::Begin(id));
    let set = log
        .iter()
        .rposition(|e| matches!(e, HostEdit::Set(p, _) if *p == id));
    let end = log.iter().rposition(|e| *e == HostEdit::End(id));
    let stray = log.iter().any(|e| match e {
        HostEdit::Begin(p) | HostEdit::Set(p, _) | HostEdit::End(p) => *p != id,
    });
    matches!((begin, set, end), (Some(b), Some(s), Some(e)) if b < s && s < e) && !stray
}

#[test]
fn every_param_control_drives_its_own_param_in_a_gesture_that_begins_and_ends() {
    // anti-slop:allow-silent-return optional local UI probe fixtures (absent in public mirror)
    if !views::PROBES.iter().all(|p| views::probe(p).is_file()) {
        return;
    }
    let mut h = Harness::open(1.0);
    let mut failures = Vec::new();
    let mut tried = 0;

    // The master gain: the header's wedge and the mixer's master fader.
    let volume: u32 = P::Volume.into();
    for (id, view) in [("master", "rack"), ("mix-master-volume", "mixer")] {
        h.show(&case(view));
        let r = h
            .ui()
            .rect(id)
            .unwrap_or_else(|| panic!("`{id}` is laid out"));
        let before = normalized(&h.params, volume);
        lock(&h.log).clear();
        let by = if r.h > r.w {
            Vec2::new(0., -r.h)
        } else {
            Vec2::new(-r.w / 3., -40.)
        };
        h.drag(centre(r), by);
        let log = std::mem::take(&mut *lock(&h.log));
        let after = normalized(&h.params, volume);
        tried += 1;
        if !one_gesture(&log, volume) || (after - before).abs() < 1e-6 {
            failures.push(format!("`{id}`: {before:.3} -> {after:.3}, log {log:?}"));
        }
    }

    // Each face control the host may automate takes a macro and drives it.
    h.show(&case("face-original"));
    let widgets: Vec<_> = (h.app().parts[0].face.as_ref())
        .map(|f| f.tree.widgets.iter().cloned().enumerate().collect())
        .unwrap_or_default();
    for (n, w) in widgets {
        use kontra_ui_model::Kind;
        let drag = match w.kind {
            Kind::Knob { .. } | Kind::Slider { .. } => true,
            Kind::Switch | Kind::Button { .. } => false,
            _ => continue,
        };
        if !w.automation.allowed || w.hidden || !w.enabled {
            continue;
        }
        let id = kontra_ui::input::surface(0, n);
        let Some(r) = h.ui().rect(&id).filter(|r| inside(*r, window())) else {
            continue;
        };
        lock(&h.log).clear();
        if drag {
            h.drag(centre(r), Vec2::new(0., -40.));
        } else {
            h.click(centre(r));
        }
        let log = std::mem::take(&mut *lock(&h.log));
        tried += 1;
        // The macro the editor took for this widget, by the macro table.
        let table = h
            .params
            .macros
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let taken = (crate::macros::read(&table).iter()).position(|m| {
            m.as_ref()
                .is_some_and(|m| m.part == 0 && m.widget == w.name)
        });
        match taken {
            Some(m) if one_gesture(&log, crate::macros::id(m)) => {}
            _ => failures.push(format!(
                "{} `{}` ({id}): macro {taken:?}, log {log:?}",
                if drag { "drag" } else { "click" },
                w.name
            )),
        }
    }
    assert!(tried > 2, "the probe rack has param controls to try");
    assert!(
        failures.is_empty(),
        "{} of {tried} controls failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The GPU frame against the CPU frame, per view. A missing adapter skips
/// the test unless `MORF_REQUIRE_GPU` is set. A frame the encoder could not
/// take whole is drawn on the CPU: recorded, not compared.
#[cfg(target_os = "linux")]
#[test]
fn every_view_on_the_gpu_matches_the_cpu() {
    let mut h = Harness::open(1.0);
    if h.ed.gpu_backend() != GpuActiveBackend::Vulkan {
        assert!(
            std::env::var_os("MORF_REQUIRE_GPU").is_none(),
            "MORF_REQUIRE_GPU set but the editor is on {:?}",
            h.ed.gpu_backend()
        );
        // silent-skip-ok: no Vulkan adapter on this host; MORF_REQUIRE_GPU=1 makes it a failure.
        eprintln!("no Vulkan adapter: GPU-vs-CPU skipped");
        return;
    }
    h.ed.set_present_config(Some(moose_morf::PresentConfig {
        dither: false,
        ..moose_morf::PresentConfig::default()
    }));
    let mut report = String::from(
        "view | frame | mean abs diff per channel | px off by > 48 (summed RGB) | worst\n---|---|---|---|---\n",
    );
    let mut failures = Vec::new();
    for case in views::cases() {
        h.show(&case);
        h.frame();
        if !h.ed.gpu_encoder().is_complete() {
            let _ = writeln!(
                report,
                "{} | CPU fallback (the encoder could not take the scene whole) | - | - | -",
                case.name
            );
            continue;
        }
        // The editor skips its CPU pass while the GPU draws: draw the same
        // scene on the CPU here.
        let mut px = morf::Pixmap::new(SIZE.0, SIZE.1);
        morf::SoftwareRenderer::new(SIZE.0, SIZE.1).render_scene(h.ui().scene(), &mut px);
        let cpu = px.data().to_vec();
        save_png(
            &shots().join(format!("{}@cpu.png", case.name)),
            (SIZE.0, SIZE.1),
            &cpu,
        );
        let gpu = (h.ed.gpu_presenter_mut().vulkan_device_mut())
            .expect("a Vulkan device")
            .read_present_rgba8()
            .expect("present readback");
        assert_eq!(
            gpu.len(),
            cpu.len(),
            "{}: the GPU frame is the CPU frame's size",
            case.name
        );
        let diffs: Vec<u32> = (gpu.as_chunks::<4>().0.iter())
            .zip(cpu.as_chunks::<4>().0.iter())
            .map(|(g, c)| off(g, c))
            .collect();
        let mean = diffs.iter().map(|&d| f64::from(d)).sum::<f64>() / (diffs.len() * 3) as f64;
        let far = diffs.iter().filter(|&&d| d > 48).count();
        let worst = diffs.iter().copied().max().unwrap_or(0);
        save_png(
            &shots().join(format!("{}@gpu.png", case.name)),
            (SIZE.0, SIZE.1),
            &gpu,
        );
        let _ = writeln!(report, "{} | GPU | {mean:.2} | {far} | {worst}", case.name);
        // The two may differ in anti-aliasing, not in what they show.
        if mean > 2.0 || far * 100 > diffs.len() {
            failures.push(format!("{}: mean {mean:.2}, {far} px far off", case.name));
        }
    }
    std::fs::write(shots().join("gpu-vs-cpu.md"), &report).expect("the GPU report");
    eprintln!("{report}");
    assert!(failures.is_empty(), "{}\n\n{report}", failures.join("\n"));
}

/// Env-gated Edit Tab Pro screenshot capture across Kontakt, UVI, and generic patches.
/// Run with:
/// `KONTRA_EDIT_SHOT_DIR=/tmp/out KONTRA_EDIT_KONTAKT=... KONTRA_EDIT_UVI=... cargo test -p kontra-plugin --lib capture_edit_tab_pro_screenshots -- --ignored --nocapture`
#[test]
#[ignore = "manual Edit Tab Pro screenshot capture tool (KONTRA_EDIT_SHOT_DIR/KONTRA_EDIT_KONTAKT/KONTRA_EDIT_UVI)"]
fn capture_edit_tab_pro_screenshots() {
    use kontra_host::state::{Saved, SavedPart};
    use kontra_protocol::edit::EditorPillar;
    use kontra_ui::app::PartTab;

    let out_dir = std::env::var_os("KONTRA_EDIT_SHOT_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| shots().join("edit-tab-pro"));
    std::fs::create_dir_all(&out_dir).expect("create shot dir");

    let capture_patch = |prefix: &str, saved: &str, pillars: &[(EditorPillar, &str)]| {
        let (params, mut dsp) = activate(saved);
        settle(&params, &mut dsp);
        let params = Arc::new(params);
        let log = Log::default();
        let view = KontraView::new(
            &params,
            context(&params, &log),
            Arc::new(AtomicU32::new(100)),
        );
        let ed = MorfEditor::open(ParentWindow::Headless, 1360, 860, 1.0, "KONTRA", view)
            .expect("headless editor");
        let mut h = Harness {
            ed,
            params,
            dsp,
            log,
        };
        h.settle();
        for &(pillar, slug) in pillars {
            views::reset(h.app());
            h.app().view.browser_hidden = true;
            h.app().view.editor_selection.pillar = pillar;
            if let Some(p) = h.app().parts.first_mut() {
                p.open = true;
                p.tab = PartTab::Editor;
            }
            h.tick();
            h.tick();
            h.settle();
            let px =
                h.ed.window()
                    .headless_pixels()
                    .expect("headless pixels")
                    .to_vec();
            let path = out_dir.join(format!("{prefix}-{slug}.png"));
            save_png(&path, (1360, 860), &px);
            eprintln!("saved {}", path.display());
        }
    };

    let all_pillars = [
        (EditorPillar::SignalFlow, "signal-flow"),
        (EditorPillar::Components, "mapping"),
        (EditorPillar::Processing, "fx-buses"),
        (EditorPillar::Modulation, "modulation"),
        (EditorPillar::Scripting, "scripts"),
    ];

    if let Some(kontakt) = std::env::var_os("KONTRA_EDIT_KONTAKT") {
        let saved = Saved::new(vec![SavedPart::new(
            0,
            std::path::PathBuf::from(kontakt),
            kontra_host::rack::Mix::DEFAULT,
        )])
        .write();
        capture_patch("kontakt", &saved, &all_pillars);
    }

    if let Some(uvi) = std::env::var_os("KONTRA_EDIT_UVI") {
        let saved = Saved::new(vec![SavedPart::new(
            0,
            std::path::PathBuf::from(uvi),
            kontra_host::rack::Mix::DEFAULT,
        )])
        .write();
        capture_patch(
            "uvi",
            &saved,
            &[
                (EditorPillar::SignalFlow, "signal-flow"),
                (EditorPillar::Processing, "fx-buses"),
                (EditorPillar::Scripting, "scripts"),
            ],
        );
    }

    // Generic / synthetic fallback patch (always runs with zero external files)
    let saved = views::rack();
    capture_patch(
        "generic",
        &saved,
        &[
            (EditorPillar::SignalFlow, "signal-flow"),
            (EditorPillar::Processing, "fx-buses"),
        ],
    );
}
