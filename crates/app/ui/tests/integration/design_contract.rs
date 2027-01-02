//! The editor's look as a contract: views written only in `kontra_design::ui`, regions on the eight
//! planes, one face for every mixer strip, and rails and tree rows that leave room for what they name.

use std::path::Path;

use kontra_design::Look;
use kontra_design::ui::Plane;
use kontra_protocol::edit::{
    EditScope, EditorGroup, EditorParam, EditorPillar, EditorRack, EditorSnapshot,
};
use kontra_protocol::mixer::{MixerModel, MixerRack, MixerStrip, StripKind};
use kontra_ui::app::{self, App, Envelope, Filter, Part, PartTab, Sound};
use morf::prelude::{Input, Rect};
use morf_kit::testing::{Bench, centre, pixel};

use crate::snapshot;

/// The default window and the smallest one the editor is drawn for.
const WINDOWS: [(f32, f32); 2] = [(1280.0, 820.0), (1000.0, 700.0)];

// --- The source ---

/// What a view must not name: surfaces that step from their parent, and the mixer's old faces.
const LEGACY: [&str; 8] = [
    "Role::",
    "Skin::",
    "plate(",
    ".space =",
    "patch_tint",
    "StripStyle",
    "mixer_tokens",
    "ACTIVE_LOOK",
];

/// The lines of `source` before its tests that name something in [`LEGACY`], as a whole word.
fn legacy_lines(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let code = source.split("#[cfg(test)]\nmod tests").next();
    let lines = code.unwrap_or_default().lines().enumerate();
    lines
        .filter(|(_, line)| !line.trim_start().starts_with("//"))
        .filter(|(_, line)| {
            LEGACY.iter().any(|name| {
                line.match_indices(name).any(|(at, _)| {
                    let before = line.get(..at).and_then(|s| s.chars().next_back());
                    name.starts_with('.')
                        || !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                })
            })
        })
        .map(|(n, line)| (n + 1, line.trim()))
}

fn scan(dir: &Path, files: &mut usize, found: &mut Vec<String>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            scan(&path, files, found)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            *files += 1;
            let source = std::fs::read_to_string(&path)?;
            let lines = legacy_lines(&source);
            found.extend(lines.map(|(n, line)| format!("{}:{n}: {line}", path.display())));
        }
    }
    Ok(())
}

#[test]
fn app_views_use_zero_legacy_surface_primitives() {
    let (mut files, mut found) = (0, Vec::new());
    let views = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
    scan(&views, &mut files, &mut found).expect("the views' sources");
    assert!(files > 10, "only {files} views in {}", views.display());
    assert!(found.is_empty(), "use `ui::*`:\n{}", found.join("\n"));
}

#[test]
fn the_source_gate_tells_code_from_comments_tests_and_longer_names() {
    let count = |s| legacy_lines(s).count();
    assert_eq!(count("let a = Skin::new(Role::Group);"), 1);
    assert_eq!(
        count("t.space = Space::on(HAIR);\nmorf_kit::plate(c, [])"),
        2
    );
    assert_eq!(count("// plate(c, [])\nA11yRole::Button; template(x)"), 0);
    assert_eq!(count("ok();\n#[cfg(test)]\nmod tests {\nplate(c, [])}"), 0);
}

// --- The pictures ---

struct Window {
    bench: Bench,
    app: App,
    size: (f32, f32),
}

impl Window {
    fn new(size: (f32, f32), app: App) -> Self {
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut window = Self { bench, app, size };
        window.settle();
        window
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.bench
                .frame(Input::default(), &mut |ui| app::view(ui, &mut self.app).el);
        }
    }

    fn click(&mut self, id: &str) {
        let at = centre(self.bench.rect(id));
        self.bench
            .click(at, &mut |ui| app::view(ui, &mut self.app).el);
        self.settle();
    }

    fn rect(&self, id: &str) -> Rect {
        self.bench.rect(id)
    }

    /// Asserts that each point shows its plane, but for the one level the renderer dithers by.
    fn assert_planes(&mut self, view: &str, points: &[(&str, (f32, f32), Plane)]) {
        let t = Look::GRAPHITE.kit();
        let px = self.bench.render(1.0);
        for &(what, (x, y), plane) in points {
            let (got, want) = (pixel(&px, x, y), plane.color(&t).to_srgb_rgba8());
            assert!(
                got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1),
                "{view} {:?}: {what} at ({x}, {y}) is {got:?}, not {plane:?} {want:?}",
                self.size
            );
        }
    }

    /// [`Self::assert_planes`] just inside the top right corner of each element, clear of its text.
    fn assert_corners(&mut self, view: &str, corners: &[(&str, Plane)]) {
        let points: Vec<_> = corners
            .iter()
            .map(|&(id, plane)| {
                let r = self.rect(id);
                (id, (r.x + r.w - 2.5, r.y + 2.5), plane)
            })
            .collect();
        self.assert_planes(view, &points);
    }
}

/// The names of a real library's groups, long enough to be cut in a narrow tree.
const GROUPS: [&str; 4] = [
    "1st Violins Sus",
    "2nd Violins",
    "Violas Con Sord",
    "Celli & Basses",
];

fn strings() -> EditorSnapshot {
    let mut snap = snapshot::sample_snapshot();
    let like = snap.groups.first().cloned().unwrap_or_default();
    snap.groups = GROUPS
        .into_iter()
        .enumerate()
        .map(|(index, name)| EditorGroup {
            index,
            name: name.into(),
            zone_count: 12,
            ..like.clone()
        })
        .collect();
    // One more value than the filter's dials, so that its response has a rail.
    for fx in &mut snap.effects {
        fx.params.push(EditorParam {
            id: 1,
            name: "Gain".into(),
            ..EditorParam::default()
        });
    }
    snap
}

/// One open part that shows `tab`, without the browser, the keyboard or the mixer.
fn part_on(tab: PartTab) -> App {
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.parts.push(Part {
        name: "Strings".into(),
        open: true,
        tab,
        sounds: vec![Sound {
            envelope: Some(Envelope {
                attack: 0.04,
                hold: 0.01,
                decay: 0.35,
                sustain: 0.75,
                release: 0.5,
            }),
            filters: vec![Filter {
                hz: 2000.0,
                q: 1.0,
                poles: 2,
                ..Filter::default()
            }],
            ..Sound::default()
        }],
        editor: Some(strings()),
        ..Part::default()
    });
    let picked = &mut app.view.editor_selection;
    picked.scope = EditScope::Group { part: 0, group: 0 };
    picked.pillar = EditorPillar::SignalFlow;
    picked.active_rack = EditorRack::Group(0);
    picked.rack_fx_slot = 0;
    app
}

/// The six kinds of strip: the part's own, then one of each kind its mixer has, then the master.
const STRIPS: [&str; 6] = [
    "mix-0-strip",
    "mix-0-bus-0-strip",
    "mix-0-bus-1-strip",
    "mix-0-bus-2-strip",
    "mix-0-bus-3-strip",
    "mix-master",
];

fn console() -> App {
    let kinds = [
        StripKind::Main,
        StripKind::Bus,
        StripKind::Aux,
        StripKind::Rack,
    ];
    let strips = kinds.into_iter().zip(0..).map(|(kind, bus)| MixerStrip {
        name: format!("Channel {bus}"),
        kind,
        bus: Some(bus),
        rack: Some(MixerRack::Bus(bus)),
        ..MixerStrip::default()
    });
    let mut app = part_on(PartTab::Sound);
    app.view.mixer_open = true;
    app.view.mixer_height = 360.0;
    for part in &mut app.parts {
        part.open = false;
        part.mixer_expanded = true;
        part.mixer = MixerModel {
            strips: strips.clone().collect(),
            ..MixerModel::default()
        };
    }
    app
}

type PageSpec = (&'static str, bool, &'static [(&'static str, Plane)]);

/// The planes each 4-tool `Edit` page shows, by its place in the strip of tabs (`Map · Sound · Mod · Script`).
const PAGES: [PageSpec; 4] = [
    (
        "Map",
        true,
        &[
            ("ed-0-z-0-rev", Plane::Panel),
            ("ed-0-wave-plot-0", Plane::Well),
            ("ed-0-tree-zone-0-0", Plane::Control),
        ],
    ),
    (
        "Sound",
        true,
        &[
            ("ed-0-sf-grp-0-s", Plane::Panel),
            ("ed-0-sf-env-curve-0", Plane::Well),
        ],
    ),
    (
        "Mod",
        false,
        &[
            ("ed-0-mod-lfo-add", Plane::Panel),
            ("ed-0-mod-lfo-0-curve", Plane::Well),
        ],
    ),
    (
        "Script",
        false,
        &[
            ("ed-0-scr-0-compile", Plane::Panel),
            ("ed-0-scr-0-src", Plane::Well),
        ],
    ),
];

#[test]
fn all_views_obey_eight_plane_ladder_and_unified_mixer_face() {
    for size in WINDOWS {
        let bar = ("top bar", (size.0 - 2.5, 2.5), Plane::Shell);

        let mut play = Window::new(size, part_on(PartTab::Sound));
        play.assert_planes("Play", &[bar]);
        play.assert_corners(
            "Play",
            &[
                ("part-0-velocity", Plane::Sidebar),
                ("part-0-stage-macro-0", Plane::Panel),
                ("part-0-envelope", Plane::Well),
                ("part-0-response", Plane::Well),
            ],
        );

        let mut edit = Window::new(size, part_on(PartTab::Editor));
        for (n, (page, has_tree, planes)) in PAGES.into_iter().enumerate() {
            let tab = format!("ed-0-tabs:{n}");
            edit.click(&tab);
            if page == "Map" {
                // Select zone 0 explicitly (Map collapses its sample bed when no zone is selected).
                edit.click("ed-0-tree-zone-0-0");
            }
            edit.assert_planes(page, &[bar]);
            if has_tree {
                edit.assert_corners(
                    page,
                    &[
                        (&tab, Plane::Control),
                        ("ed-0-tree-add-grp", Plane::Sidebar),
                        ("ed-0-tree-filter", Plane::Well),
                    ],
                );
            } else {
                edit.assert_corners(page, &[(&tab, Plane::Control)]);
            }
            edit.assert_corners(page, planes);
            if page == "Mod" {
                // Selecting a macro chip opens the embedded macro precision & binding editor inside Mod.
                edit.click("ed-0-mod-chip-macro-0");
                for id in [
                    "ed-0-mod-macro-val-0",
                    "ed-0-macro-bind-tgt",
                    "ed-0-macro-bind-min",
                    "ed-0-macro-bind-max",
                    "ed-0-macro-bind-add",
                ] {
                    let r = edit.rect(id);
                    assert!(
                        r.w > 0.0 && r.h > 0.0,
                        "ModMacro {size:?}: `{id}` must render with non-zero bounds, got {r:?}"
                    );
                }
                edit.assert_planes("ModMacro", &[bar]);
                edit.assert_corners(
                    "ModMacro",
                    &[
                        ("ed-0-mod-chip-macro-0", Plane::Control),
                        ("ed-0-mod-macro-curve-0", Plane::Well),
                        ("ed-0-mod-macro-val-0", Plane::Well),
                        ("ed-0-mod-macro-add", Plane::Panel),
                    ],
                );
            }
        }
        // Direct MixInspector (`EditorPillar::Processing`) entry also obeys the eight-plane ladder.
        edit.app.view.editor_selection.pillar = EditorPillar::Processing;
        edit.settle();
        edit.assert_planes("MixInspector", &[bar]);
        edit.assert_corners(
            "MixInspector",
            &[
                ("ed-0-fxc-bus-add", Plane::Panel),
                ("ed-0-fxc-rack-plot-0", Plane::Well),
            ],
        );

        let mut mixer = Window::new(size, console());
        let last = mixer.rect("mix-0-bus-3-strip");
        let master = mixer.rect("mix-master");
        let stage = ((last.x + last.w + master.x) * 0.5, last.y + last.h * 0.5);
        mixer.assert_planes("Mixer", &[bar, ("mixer stage", stage, Plane::Stage)]);
        // The face left of each fader, at half its height.
        let faces = STRIPS.map(|id| {
            let name = id.trim_end_matches("-strip");
            let fader = mixer.rect(&format!("{name}-volume"));
            (mixer.rect(id).x + 3.0, fader.y + fader.h * 0.5)
        });
        let points: Vec<_> = STRIPS
            .into_iter()
            .zip(faces)
            .map(|(id, at)| (id, at, Plane::Panel))
            .collect();
        mixer.assert_planes("Mixer", &points);
        let px = mixer.bench.render(1.0);
        // The renderer dithers by one level, so a face is its most common pixel.
        let mut colours = faces.into_iter().map(|(x, y)| {
            let column: Vec<_> = (0..64u8)
                .map(|down| pixel(&px, x, y + f32::from(down)))
                .collect();
            let count = |c: &[u8; 4]| column.iter().filter(|other| *other == c).count();
            column.iter().copied().max_by_key(count)
        });
        let first = colours.next();
        assert!(colours.all(|c| Some(c) == first), "one face for every kind");
    }
}

/// Every rail of the 4-tool Edit views: its tab index (`1 = Sound`, `2 = Mod`), one of its values,
/// and its canvas.
const RAILS: [(usize, &str, &str); 4] = [
    (1, "ed-0-sf-grpfx-0-s-0-p-1", "ed-0-sf-grpfx-0-s-0-plot"),
    (1, "ed-0-sf-env-0-a", "ed-0-sf-env-curve-0"),
    (1, "ed-0-sf-lfo-0-0-rate", "ed-0-sf-lfo-0-0-curve"),
    (2, "ed-0-mod-lfo-0-freq", "ed-0-mod-lfo-0-curve"),
];

#[test]
fn rails_preserve_canvas_width_and_tree_group_names_stay_legible() {
    let names = |w: &Window| {
        [0, 1, 2, 3].map(|g| {
            let r = w.rect(&format!("ed-0-tree-grp-{g}-name"));
            let solo = w.rect(&format!("ed-0-tree-grp-{g}-s"));
            let mute = w.rect(&format!("ed-0-tree-grp-{g}-m"));
            assert!(solo.x < mute.x, "solo stands left of mute");
            assert!(r.x + r.w <= solo.x, "{} runs under its switches", GROUPS[g]);
            r.w
        })
    };
    // As wide as the names want to be, where nothing presses on them.
    let whole = names(&Window::new((2400.0, 820.0), part_on(PartTab::Editor)));
    for size in WINDOWS {
        let wider = |w: &Window, value: &str, canvas: &str| {
            let (rail, plot) = (w.rect(value), w.rect(canvas));
            assert!(rail.w > 0.0 && plot.h > 0.0, "{size:?}: {canvas} collapsed");
            assert!(
                plot.w > rail.w,
                "{size:?}: {canvas} is {} wide beside a rail of {}",
                plot.w,
                rail.w
            );
        };
        let play = Window::new(size, part_on(PartTab::Sound));
        wider(&play, "part-0-envelope-Attack", "part-0-envelope");
        wider(&play, "part-0-response-Frequency", "part-0-response");

        let mut edit = Window::new(size, part_on(PartTab::Editor));
        for (name, (w, whole)) in GROUPS.iter().zip(names(&edit).into_iter().zip(whole)) {
            assert!(w >= 55.0, "{size:?}: {name} has {w} px");
            assert!((w - whole).abs() < 0.5, "{size:?}: {name} is cut");
        }
        for (page, value, canvas) in RAILS {
            edit.click(&format!("ed-0-tabs:{page}"));
            wider(&edit, value, canvas);
        }
        // MixInspector (`EditorPillar::Processing`) FX rail beside its response plot.
        edit.app.view.editor_selection.pillar = EditorPillar::Processing;
        edit.settle();
        wider(&edit, "ed-0-fxc-rack-s-0-p-0", "ed-0-fxc-rack-plot-0");
    }
}
