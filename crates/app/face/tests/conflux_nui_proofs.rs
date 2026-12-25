//! Behavioral proofs for all 7 Conflux & Kontakt 8 `native_ui` data, layout,
//! and interaction fixes (#6, #7, #8, #9, #10, #11, #12).
#![allow(
    clippy::indexing_slicing,
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic
)]

use std::collections::HashMap;

use kontra_engine::{ControlLook, Key, Page, Text};
use kontra_face::{Face, Live, Looks};
use kontra_lua::nui::{DragPhase, Modifiers};
use kontra_ui_model as ui;

struct MockControl {
    value: i64,
    pars: Vec<(i32, i32)>,
    texts: Vec<(i32, Text)>,
    generation: u32,
}

struct MockLooks {
    page: Page,
    controls: HashMap<i32, MockControl>,
    cells: HashMap<usize, i64>,
}

impl MockLooks {
    fn new(width: i32, height: i32) -> Self {
        Self {
            page: Page {
                skin_offset: 0,
                color: None,
                height_rows: None,
                height_px: Some(height),
                width_px: Some(width),
                performance: true,
                title: Text::EMPTY,
                wallpaper: Text::EMPTY,
                wallpaper_frame: 0,
                icon: Text::EMPTY,
                icon_hide: 0,
            },
            controls: HashMap::new(),
            cells: HashMap::new(),
        }
    }
}

impl Looks for MockLooks {
    fn control_look(&self, _slot: u8, id: i32) -> Option<ControlLook<'_>> {
        let c = self.controls.get(&id)?;
        Some(ControlLook {
            value: Some(c.value),
            pars: &c.pars,
            texts: &c.texts,
            menu: &[],
            generation: c.generation,
        })
    }

    fn script_cell_in(&self, _slot: u8, n: usize) -> Option<i64> {
        Some(self.cells.get(&n).copied().unwrap_or(0))
    }

    fn script_text_in(&self, _slot: u8, _n: usize) -> Option<&str> {
        None
    }

    fn page(&self, _slot: u8) -> Option<&Page> {
        Some(&self.page)
    }

    fn font(&self, _slot: u8, _id: i32) -> Option<&str> {
        None
    }

    fn keys(&self) -> &[Key] {
        &[]
    }

    fn pressed_support(&self) -> bool {
        false
    }

    fn message(&self) -> &str {
        ""
    }
}

fn compile_nui(ksp: &str, main_nui: &str) -> (kontra_ksp::Script, Face) {
    let script = kontra_ksp::compile(ksp, &[]).expect("compile ksp");
    let data = vec![
        ("native_ui.entry".to_owned(), b"main".to_vec()),
        (
            "native_ui/main.nui".to_owned(),
            main_nui.as_bytes().to_vec(),
        ),
    ];
    let face = Face::of(&script, &data);
    (script, face)
}

fn ui_id(script: &kontra_ksp::Script, name: &str) -> i32 {
    let var = script
        .variables
        .iter()
        .position(|v| v.name.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("variable {name} not found"));
    kontra_ksp::FIRST_UI_ID + var as i32
}

fn array_base(script: &kontra_ksp::Script, name: &str) -> usize {
    let var = script
        .variables
        .iter()
        .find(|v| v.name.eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("array {name} not found"));
    match var.cells {
        kontra_ksp::Cells::Int { base, .. } | kontra_ksp::Cells::Real { base, .. } => base as usize,
        other => panic!("expected array cells for {name}, got {other:?}"),
    }
}

fn par_id(script: &kontra_ksp::Script, name: &str) -> i32 {
    if let Some(pos) = script
        .symbols
        .iter()
        .position(|s| s.eq_ignore_ascii_case(name))
    {
        return kontra_ksp::SYMBOL_BASE + pos as i32;
    }
    if let Some(pos) = kontra_face::LOOK
        .iter()
        .position(|s| s.eq_ignore_ascii_case(name))
    {
        return kontra_ksp::SYMBOL_BASE + (script.symbols.len() + pos) as i32;
    }
    panic!("parameter symbol {name} not found");
}

/// Bug #6: Indexed `ui_table` parameters read via `Parameter:value(idx)`,
/// refresh incrementally when cells change, and write `(ui_id, idx, raw)` via
/// `Parameter:set_value(v, idx)` while scalar controls called with `value(0)`
/// keep reading their scalar value.
#[test]
fn bug6_indexed_ui_table_read_refresh_and_write_roundtrip() {
    let ksp = r#"
        on init
            make_perfview
            declare ui_table %Edit__Anim__Table[4](2, 2, -100)
            declare ui_knob $Scalar(0, 100, 1)
        end on
    "#;
    let nui = r#"
        local ui = require "native_ui"
        local kontakt = require "kontakt"
        return function()
            local tbl = kontakt.connect_parameter("Edit__Anim__Table")
            local scalar = kontakt.connect_parameter("Scalar")
            return @ui.VStack {
                @ui.Text { text = tostring(tbl:value(0)) .. "," .. tostring(tbl:value(1)) .. "," .. tostring(tbl:value(2)) .. "," .. tostring(tbl:value(3)) }
                @ui.Text { text = "scalar=" .. tostring(scalar:value(0)) }
            }
            .on_tap_gesture(
                start = function() tbl:set_value(-40, 2) end
            )
        end
    "#;
    let (script, face) = compile_nui(ksp, nui);
    let tbl_id = ui_id(&script, "%Edit__Anim__Table");
    let scalar_id = ui_id(&script, "$Scalar");
    let base = array_base(&script, "%Edit__Anim__Table");

    let mut mock = MockLooks::new(400, 200);
    mock.controls.insert(
        tbl_id,
        MockControl {
            value: 0,
            pars: vec![],
            texts: vec![],
            generation: 1,
        },
    );
    mock.controls.insert(
        scalar_id,
        MockControl {
            value: 50,
            pars: vec![],
            texts: vec![],
            generation: 1,
        },
    );
    for (i, val) in [50, -25, 100, 0].into_iter().enumerate() {
        mock.cells.insert(base + i, val);
    }

    let mut live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");
    let texts: Vec<&str> = live
        .tree
        .widgets
        .iter()
        .filter(|w| !w.hidden && matches!(w.kind, ui::Kind::Label))
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(texts, ["50,-25,100,0", "scalar=0.5"]);

    // Mutate table cell 1 and refresh incrementally.
    mock.cells.insert(base + 1, 75);
    let changes = live.refresh(&face, 0, &mock, &|_| None);
    assert!(
        !changes.widgets.is_empty(),
        "table cell edit must trigger refresh"
    );
    let texts_after: Vec<&str> = live
        .tree
        .widgets
        .iter()
        .filter(|w| !w.hidden && matches!(w.kind, ui::Kind::Label))
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(texts_after, ["50,75,100,0", "scalar=0.5"]);

    // Trigger tap calling tbl:set_value(-40, 2) and verify (ui_id, cell=2, raw=-40).
    let tap_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| !w.hidden && w.name.starts_with("native_ui tap"))
        .expect("tap area emitted");
    let writes = live.tap_writes(tap_idx, 1.0).expect("tap_writes");
    assert_eq!(writes, vec![(tbl_id, 2, -40)]);
}

/// Bug #7: Named-arg `.overlay(node, alignment = ...)` and
/// `.background(node, alignment = ...)` extract the child node from `Prop::Table`
/// and place it at the requested alignment (including camelCase `topTrailing` /
/// `bottomLeading`), and an overlay's drag gesture does not steal the host knob.
#[test]
fn bug7_named_arg_overlay_and_background_respect_alignment() {
    let ksp = r#"
        on init
            make_perfview
            declare ui_knob $Cutoff(0, 1000000, 1)
        end on
    "#;
    let nui = r#"
        local ui = require "native_ui"
        local kontakt = require "kontakt"

        local ModOverlay = function()
            return @ui.Rectangle { color = ui.Color.red }
                .frame(width = 16, height = 12)
                .on_drag_gesture(
                    update = function(e) end
                )
        end

        return function()
            local cutoff = kontakt.connect_parameter("Cutoff")
            local _ = cutoff:value()
            return @ui.ZStack {
                @ui.Rectangle { color = ui.Color.white }
                    .frame(width = 100, height = 80)
                    .on_drag_gesture(update = function(e) end)
                    .background(
                        @ui.Rectangle { color = ui.Color.blue }
                            .frame(width = 20, height = 10),
                        alignment = "bottomLeading"
                    )
                    .overlay(
                        @ModOverlay {},
                        alignment = "topTrailing"
                    )
            }
            .frame(width = 100, height = 80)
        end
    "#;
    let (script, face) = compile_nui(ksp, nui);
    let cutoff_id = ui_id(&script, "$Cutoff");
    let mut mock = MockLooks::new(100, 80);
    mock.controls.insert(
        cutoff_id,
        MockControl {
            value: 500_000,
            pars: vec![],
            texts: vec![],
            generation: 1,
        },
    );

    let live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");
    let visible: Vec<&ui::Widget> = live.tree.widgets.iter().filter(|w| !w.hidden).collect();

    let bg_pos = visible
        .iter()
        .position(|w| w.colors.background == Some(ui::Rgba::rgb(0x0000FF)))
        .expect("background blue rect must be emitted");
    let body_pos = visible
        .iter()
        .position(|w| w.colors.background == Some(ui::Rgba::rgb(0xFFFFFF)))
        .expect("body white rect must be emitted");
    let ov_pos = visible
        .iter()
        .position(|w| w.colors.background == Some(ui::Rgba::rgb(0xFF0000)))
        .expect("overlay red rect must be emitted");

    assert!(bg_pos < body_pos, "background must draw behind body");
    assert!(ov_pos > body_pos, "overlay must draw over body");

    let bg = visible[bg_pos].rect;
    assert_eq!((bg.x, bg.y, bg.width, bg.height), (0.0, 70.0, 20.0, 10.0));

    let ov = visible[ov_pos].rect;
    assert_eq!((ov.x, ov.y, ov.width, ov.height), (84.0, 0.0, 16.0, 12.0));

    // Host body keeps native Knob rebind while overlay keeps Lua `native_ui drag`.
    assert!(
        visible
            .iter()
            .any(|w| matches!(w.kind, ui::Kind::Knob { .. }) && w.rect.width == 100.0),
        "host knob drag must remain bound to Cutoff"
    );
    assert!(
        visible
            .iter()
            .any(|w| w.name.starts_with("native_ui drag") && w.rect.x == 84.0 && w.rect.y == 0.0),
        "ModOverlay drag must emit native_ui drag rather than stealing host knob"
    );
}

/// Bug #8: `.position(x, y)` uses Kontakt 8 top-left anchor semantics (not
/// center), and `.position(...).frame(...)` (as in Conflux's `animator.nui`)
/// does not recenter or collapse column height.
#[test]
fn bug8_position_top_left_and_animator_step_bars() {
    let ksp = r#"
        on init
            make_perfview
            declare ui_table %Steps[3](2, 2, -100)
        end on
    "#;
    let nui = r#"
        local ui = require "native_ui"
        local kontakt = require "kontakt"
        return function()
            local steps = kontakt.connect_parameter("Steps")
            local h = 80
            local function step_col(idx)
                local nv = steps:value(idx) / 100
                local sy = nv > 0 and (1 - nv) * (h / 2) or (h / 2)
                local sh = math.abs(nv * (h / 2))
                return @ui.ZStack {
                    alignment = "top left"
                    @ui.Rectangle { color = ui.Color(255, 255, 255, 0.1) }
                    @ui.Rectangle { color = ui.Color.red }
                        .position(x = 0, y = sy)
                        .frame(height = sh)
                }
            end
            return @ui.ZStack {
                alignment = "top left"
                @ui.Rectangle { color = ui.Color.blue }
                    .frame(width = 20, height = 10)
                    .position(x = 30, y = 40)
                @ui.HStack {
                    alignment = "center"
                    spacing = 0
                    step_col(0)
                    step_col(1)
                    step_col(2)
                }
                .frame(width = 120, height = 80)
                .position(x = 0, y = 0)
            }
            .frame(width = 200, height = 100)
        end
    "#;
    let (script, face) = compile_nui(ksp, nui);
    let steps_id = ui_id(&script, "%Steps");
    let base = array_base(&script, "%Steps");

    let mut mock = MockLooks::new(200, 100);
    mock.controls.insert(
        steps_id,
        MockControl {
            value: 0,
            pars: vec![],
            texts: vec![],
            generation: 1,
        },
    );
    mock.cells.insert(base, 50); // +0.5 -> y=20, h=20
    mock.cells.insert(base + 1, -100); // -1.0 -> y=40, h=40
    mock.cells.insert(base + 2, 0); // 0.0 -> h=0 (hidden)

    let live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");
    let visible: Vec<&ui::Widget> = live.tree.widgets.iter().filter(|w| !w.hidden).collect();

    // Case A: `.frame(20, 10).position(30, 40)` anchors top-left at (30, 40).
    let dot = visible
        .iter()
        .find(|w| w.colors.background == Some(ui::Rgba::rgb(0x0000FF)))
        .expect("positioned blue dot");
    assert_eq!(
        (dot.rect.x, dot.rect.y, dot.rect.width, dot.rect.height),
        (30.0, 40.0, 20.0, 10.0)
    );

    // Case B: All 3 Animator step background tracks fill the full 80px height.
    let tracks: Vec<ui::Rect> = visible
        .iter()
        .filter(|w| {
            w.colors
                .background
                .is_some_and(|c| c.r == 255 && c.g == 255 && c.b == 255)
        })
        .map(|w| w.rect)
        .collect();
    assert_eq!(tracks.len(), 3);
    for (i, r) in tracks.iter().enumerate() {
        assert_eq!(
            (r.x, r.y, r.width, r.height),
            (i as f64 * 40.0, 0.0, 40.0, 80.0),
            "step {i} background track must fill full column height"
        );
    }

    // Active red bars: step 0 at (0, 20, 40, 20), step 1 at (40, 40, 40, 40), step 2 omitted.
    let bars: Vec<ui::Rect> = visible
        .iter()
        .filter(|w| w.colors.background == Some(ui::Rgba::rgb(0xFF0000)))
        .map(|w| w.rect)
        .collect();
    assert_eq!(
        bars.len(),
        2,
        "zero-height step 2 bar should not be emitted"
    );
    assert_eq!(
        (bars[0].x, bars[0].y, bars[0].width, bars[0].height),
        (0.0, 20.0, 40.0, 20.0)
    );
    assert_eq!(
        (bars[1].x, bars[1].y, bars[1].width, bars[1].height),
        (40.0, 40.0, 40.0, 40.0)
    );
}

/// Bug #9: Real Noto Sans glyph advance metrics (`LazyLock` over `NotoSans.ttf`)
/// replace the hardcoded heuristic so `1/16`, `1/32`, and wide glyphs like `%`
/// measure accurately and never collide with trailing chevron icons.
#[test]
fn bug9_real_noto_sans_glyph_advances_prevent_chevron_collision() {
    let ksp = r#"
        on init
            make_perfview
        end on
    "#;
    let nui = r#"
        local ui = require "native_ui"
        return function()
            return @ui.VStack {
                alignment = "leading"
                @ui.HStack {
                    spacing = 4
                    @ui.Text { text = "1/16" }.font_size(16)
                    @ui.Rectangle { color = ui.Color.red }.frame(width = 10, height = 10)
                }
                @ui.HStack {
                    spacing = 0
                    @ui.Text { text = "%%%%" }.font_size(20)
                    @ui.Rectangle { color = ui.Color.blue }.frame(width = 10, height = 10)
                }
            }
            .frame(width = 200, height = 80, alignment = "top left")
        end
    "#;
    let (_script, face) = compile_nui(ksp, nui);
    let mock = MockLooks::new(200, 80);
    let live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");
    let visible: Vec<&ui::Widget> = live.tree.widgets.iter().filter(|w| !w.hidden).collect();

    let chevron = visible
        .iter()
        .find(|w| w.colors.background == Some(ui::Rgba::rgb(0xFF0000)))
        .expect("chevron rect");
    // Real Noto Sans "1/16" = (0.572 + 0.372 + 0.572 + 0.572) * 16 = 33.408px, + 4px spacing = 37.408px.
    // Old heuristic was (0.57 + 0.36 + 0.57 + 0.57) * 16 = 33.12px -> 37.12px.
    assert!(
        (chevron.rect.x - 37.408).abs() < 0.05,
        "chevron x should reflect real Noto Sans advance for 1/16 (expected ~37.408, got {})",
        chevron.rect.x
    );

    let after_pct = visible
        .iter()
        .find(|w| w.colors.background == Some(ui::Rgba::rgb(0x0000FF)))
        .expect("after-percent rect");
    // Real Noto Sans '%' = 0.831 em -> 4 * 0.831 * 20 = 66.48px (old heuristic was 4 * 0.56 * 20 = 44.8px!).
    assert!(
        (after_pct.rect.x - 66.48).abs() < 0.1,
        "%%%% must use real Noto Sans advance ~66.48px, got {}",
        after_pct.rect.x
    );
}

/// Bug #10: Lua `on_drag_gesture` (`start`, `update`/`change`, `complete`) and
/// `on_tap_gesture(double = ...)` dispatch with `position`, `start_position`,
/// `delta`, `frame`, and `modifiers`, emitting indexed table writes and
/// updating Lua component state.
#[test]
fn bug10_lua_on_drag_gesture_and_double_tap_dispatch() {
    let ksp = r#"
        on init
            make_perfview
            declare ui_table %Edit__Anim__Table[4](2, 2, -100)
            declare ui_knob $ResetMe(0, 1000, 1)
        end on
    "#;
    let nui = r#"
        local ui = require "native_ui"
        local kontakt = require "kontakt"
        return function()
            local tbl = kontakt.connect_parameter("Edit__Anim__Table")
            local reset = kontakt.connect_parameter("ResetMe")
            local phase, set_phase = ui.create_state("idle")
            local start_idx, set_start_idx = ui.create_state(0)
            local _ = tbl:value(0)
            return @ui.VStack {
                @ui.Text { text = phase() .. ":" .. tostring(start_idx()) }
                @ui.Rectangle { color = ui.Color.white }
                    .frame(width = 160, height = 80)
                    .on_drag_gesture(
                        start = function(e)
                            set_phase("start")
                            set_start_idx(math.floor(e.start_position.x / (e.frame.width / 4)))
                        end,
                        update = function(e)
                            set_phase(e.modifiers.shift and "fine" or "drag")
                            local idx = math.floor(e.position.x / (e.frame.width / 4))
                            local nv = math.floor((1 - e.position.y / e.frame.height) * 200 - 100 + 0.5)
                            tbl:set_value(nv, idx)
                        end,
                        complete = function(e)
                            set_phase("done")
                        end
                    )
                    .on_tap_gesture(
                        double = function(e)
                            reset:set_value(0.5)
                        end
                    )
            }
            .frame(width = 160, height = 100)
        end
    "#;
    let (script, face) = compile_nui(ksp, nui);
    let tbl_id = ui_id(&script, "%Edit__Anim__Table");
    let reset_id = ui_id(&script, "$ResetMe");
    let mut mock = MockLooks::new(160, 100);
    mock.controls.insert(
        tbl_id,
        MockControl {
            value: 0,
            pars: vec![],
            texts: vec![],
            generation: 1,
        },
    );
    mock.controls.insert(
        reset_id,
        MockControl {
            value: 800,
            pars: vec![],
            texts: vec![],
            generation: 1,
        },
    );

    let mut live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");
    let drag_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| !w.hidden && w.name.starts_with("native_ui drag"))
        .expect("Lua drag widget must be emitted for ui_table");

    // 1. Start drag at x=100 (column 2 of 4 in 160px).
    let w_start = live
        .drag(
            drag_idx,
            DragPhase::Start,
            [100.0, 20.0],
            [100.0, 20.0],
            [0.0, 0.0],
            Modifiers::default(),
        )
        .expect("drag start");
    assert!(w_start.is_empty());
    let _ = live.refresh(&face, 0, &mock, &|_| None);
    let label = |live: &Live| {
        live.tree
            .widgets
            .iter()
            .find(|w| !w.hidden && matches!(w.kind, ui::Kind::Label))
            .map(|w| w.text.clone())
    };
    assert_eq!(label(&live).as_deref(), Some("start:2"));

    // 2. Update drag with Shift held at x=140 (column 3), y=20 (nv = +50).
    let drag_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| !w.hidden && w.name.starts_with("native_ui drag"))
        .expect("drag widget after refresh");
    let w_update = live
        .drag(
            drag_idx,
            DragPhase::Update,
            [140.0, 20.0],
            [100.0, 20.0],
            [40.0, 0.0],
            Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        )
        .expect("drag update");
    assert_eq!(w_update, vec![(tbl_id, 3, 50)]);
    let _ = live.refresh(&face, 0, &mock, &|_| None);
    assert_eq!(label(&live).as_deref(), Some("fine:2"));

    // 3. Complete drag.
    let drag_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| !w.hidden && w.name.starts_with("native_ui drag"))
        .expect("drag widget before complete");
    let _ = live
        .drag(
            drag_idx,
            DragPhase::Complete,
            [140.0, 20.0],
            [100.0, 20.0],
            [0.0, 0.0],
            Modifiers::default(),
        )
        .expect("drag complete");
    let _ = live.refresh(&face, 0, &mock, &|_| None);
    assert_eq!(label(&live).as_deref(), Some("done:2"));

    // 4. Double-click invokes `on_tap_gesture(double = ...)` and resets $ResetMe to 500.
    let tap_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| !w.hidden && w.name.starts_with("native_ui tap"))
        .expect("tap widget with double callback");
    let dbl_writes = live
        .double_tap(tap_idx, [80.0, 40.0], Modifiers::default())
        .expect("double_tap");
    assert_eq!(dbl_writes, vec![(reset_id, 0, 500)]);
}

/// Bug #11: Live audio peak levels feed `__meters`, triggering incremental
/// re-renders of NUI components connected via `kontakt.connect_level_meter`.
#[test]
fn bug11_live_level_meters_drive_nui_reactive_updates() {
    let ksp = r#"
        on init
            make_perfview
            declare ui_level_meter $Edit__Synth__Src__WTMeterL
            declare ui_level_meter $Edit__Synth__Src__WTMeterR
        end on
    "#;
    let nui = r#"
        local ui = require "native_ui"
        local kontakt = require "kontakt"
        return function()
            local ml = kontakt.connect_level_meter("Edit__Synth__Src__WTMeterL")
            local mr = kontakt.connect_level_meter("Edit__Synth__Src__WTMeterR")
            local avg = (ml:level_value() + mr:level_value()) / 2
            return @ui.Rectangle { color = ui.Color.white }
                .frame(width = 100, height = 20)
                .opacity(avg)
        end
    "#;
    let (script, face) = compile_nui(ksp, nui);
    let ml_id = ui_id(&script, "$Edit__Synth__Src__WTMeterL");
    let mr_id = ui_id(&script, "$Edit__Synth__Src__WTMeterR");
    let par_ch = par_id(&script, "level_meter");
    let par_grp = par_id(&script, "level_meter_group");
    let par_gen = par_id(&script, "level_meter_generic");

    let mut mock = MockLooks::new(100, 20);
    // Attach both meters to instrument bus 0 (IR bus 1), channels L=0 and R=1.
    mock.controls.insert(
        ml_id,
        MockControl {
            value: 0,
            pars: vec![(par_ch, 0), (par_grp, -1), (par_gen, 0)],
            texts: vec![],
            generation: 1,
        },
    );
    mock.controls.insert(
        mr_id,
        MockControl {
            value: 0,
            pars: vec![(par_ch, 1), (par_grp, -1), (par_gen, 0)],
            texts: vec![],
            generation: 1,
        },
    );

    let mut live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");
    let glow_opacity = |live: &Live| {
        live.tree
            .widgets
            .iter()
            .find(|w| !w.hidden && matches!(w.kind, ui::Kind::Shape(_)))
            .map(|w| w.opacity)
    };
    // Initial silence -> opacity 0 (rect is not emitted when opacity == 0).
    assert_eq!(glow_opacity(&live), None);

    // Feed live peak audio on bus 1: L=0.24, R=0.36 -> avg=0.30.
    let dirty = live.set_meters(&[[0.0, 0.0], [0.24, 0.36]], &|_| None);
    assert!(!dirty.is_empty(), "non-zero meter update must re-render");
    let op = glow_opacity(&live).expect("glow rect must appear on live audio");
    assert!(
        (op - 0.30).abs() < 1e-4,
        "expected reactive opacity 0.30, got {op}"
    );

    // Identical levels must not re-render.
    let idle = live.set_meters(&[[0.0, 0.0], [0.24, 0.36]], &|_| None);
    assert!(
        idle.is_empty(),
        "unchanged meters should not dirty the tree"
    );
}

/// Bug #12: `$CONTROL_PAR_DEFAULT_VALUE` (`ksp_control_property(16)`) exposes
/// the true KSP default (e.g. `500_000` on `0..1_000_000`) instead of `min`,
/// and returns `nil` when unset so Conflux's `range_config().default` applies.
#[test]
fn bug12_control_par_default_value_exposed_for_double_click_reset() {
    let ksp = r#"
        on init
            make_perfview
            declare ui_knob $Bipolar(0, 1000000, 1)
            declare ui_knob $Unset(0, 1000000, 1)
            set_control_par(get_ui_id($Bipolar), $CONTROL_PAR_DEFAULT_VALUE, 500000)
        end on
    "#;
    let nui = r#"
        local ui = require "native_ui"
        local kontakt = require "kontakt"
        return function()
            local bip = kontakt.connect_parameter("Bipolar")
            local unset = kontakt.connect_parameter("Unset")
            local bip_def = (bip:ksp_control_property(16) - bip:ksp_control_property(21))
                / (bip:ksp_control_property(22) - bip:ksp_control_property(21))
            local unset_def = unset:ksp_control_property(16) ~= nil
                and unset:ksp_control_property(16)
                or 0.25
            return @ui.VStack {
                @ui.Text { text = "bip=" .. tostring(bip_def) .. ",unset=" .. tostring(unset_def) }
            }
            .on_tap_gesture(
                double = function() bip:set_value(bip_def) end
            )
        end
    "#;
    let (script, face) = compile_nui(ksp, nui);
    let bip_id = ui_id(&script, "$Bipolar");
    let unset_id = ui_id(&script, "$Unset");
    let par_def = par_id(&script, "$CONTROL_PAR_DEFAULT_VALUE");

    let mut mock = MockLooks::new(300, 80);
    mock.controls.insert(
        bip_id,
        MockControl {
            value: 900_000,
            pars: vec![(par_def, 500_000)],
            texts: vec![],
            generation: 1,
        },
    );
    mock.controls.insert(
        unset_id,
        MockControl {
            value: 100_000,
            pars: vec![],
            texts: vec![],
            generation: 1,
        },
    );

    let mut live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");
    let label = live
        .tree
        .widgets
        .iter()
        .find(|w| !w.hidden && matches!(w.kind, ui::Kind::Label))
        .expect("default label");
    assert_eq!(label.text, "bip=0.5,unset=0.25");

    let tap_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| !w.hidden && w.name.starts_with("native_ui tap"))
        .expect("double tap reset area");
    let writes = live
        .double_tap(tap_idx, [10.0, 10.0], Modifiers::default())
        .expect("double_tap reset");
    assert_eq!(writes, vec![(bip_id, 0, 500_000)]);
}

/// Kontakt 8 `native_ui` replaces the legacy KSP/`.nckp` performance view
/// canvas, so boilerplate `.nckp` `"background": { "image": "wallpaper" }`
/// (as in Conflux) must not register a phantom unresolved wallpaper asset or
/// populate `page.background.image`, while keeping the rack header `icon`.
#[test]
fn native_ui_skips_legacy_nckp_wallpaper_asset_and_keeps_icon() {
    let ksp = r#"
        on init
            make_perfview
        end on
    "#;
    let nckp = br#"{
        "value": {
            "performanceView": {
                "size": { "width": 970, "height": 499 },
                "background": { "color": 15790052, "image": "wallpaper" },
                "icon": { "image": "inst_icon", "show": true },
                "controls": []
            }
        }
    }"#;
    let nui = r#"
        local ui = require "native_ui"
        return function()
            return @ui.Rectangle { color = ui.Color(255, 144, 65, 255) }
                .frame(width = 970, height = 499)
        end
    "#;
    let script = kontra_ksp::compile(ksp, &[]).expect("compile ksp");
    let data = vec![
        ("performance_view/conflux.nckp".to_owned(), nckp.to_vec()),
        ("native_ui.entry".to_owned(), b"main".to_vec()),
        ("native_ui/main.nui".to_owned(), nui.as_bytes().to_vec()),
    ];
    let face = Face::of(&script, &data);
    let mut mock = MockLooks::new(970, 499);
    let mut live = Live::new(&face, 0, &mock, &|_| None).expect("build nui");

    assert_eq!(
        live.tree.pages[0].background.image, None,
        "active native_ui must not attach legacy .nckp/KSP wallpaper to page.background.image"
    );
    assert!(
        !live
            .tree
            .assets
            .iter()
            .any(|a| a.path.contains("wallpaper")),
        "active native_ui must not register phantom wallpaper asset; got {:?}",
        live.tree
            .assets
            .iter()
            .map(|a| a.path.as_str())
            .collect::<Vec<_>>()
    );
    let icon_ref = live.tree.icon.expect("rack header icon must be preserved");
    assert_eq!(
        live.tree.assets[icon_ref.0].path,
        "Resources/pictures/inst_icon.png"
    );

    // Trigger a page refresh (e.g. skin_offset / wallpaper update in KSP) and
    // verify `Live::refresh` continues to omit the legacy wallpaper asset.
    mock.page.skin_offset = 12;
    let changes = live.refresh(&face, 0, &mock, &|_| None);
    assert!(changes.page);
    assert_eq!(live.tree.pages[0].background.image, None);
    assert!(
        !live
            .tree
            .assets
            .iter()
            .any(|a| a.path.contains("wallpaper")),
        "Live::refresh with active native_ui must not register wallpaper asset"
    );
}

/// If a `native_ui` entry fails to load and falls back to the legacy KSP/`.nckp`
/// performance view, the fallback page must recover its legacy wallpaper and
/// standard Kontakt header origin.
#[test]
fn broken_native_ui_falls_back_to_legacy_nckp_wallpaper_and_header_origin() {
    let ksp = r#"
        on init
            make_perfview
        end on
    "#;
    let nckp = br#"{
        "value": {
            "performanceView": {
                "size": { "width": 633, "height": 300 },
                "background": { "color": 15790052, "image": "legacy_wall" },
                "controls": []
            }
        }
    }"#;
    let broken_nui = "this is not valid lua syntax {{{";
    let script = kontra_ksp::compile(ksp, &[]).expect("compile ksp");
    let data = vec![
        ("performance_view/fallback.nckp".to_owned(), nckp.to_vec()),
        ("native_ui.entry".to_owned(), b"main".to_vec()),
        (
            "native_ui/main.nui".to_owned(),
            broken_nui.as_bytes().to_vec(),
        ),
    ];
    let face = Face::of(&script, &data);
    let mut mock = MockLooks::new(633, 300);
    let mut live = Live::new(&face, 0, &mock, &|_| None).expect("build fallback");

    let bg_ref = live.tree.pages[0]
        .background
        .image
        .expect("fallback KSP page must recover legacy .nckp wallpaper");
    assert_eq!(
        live.tree.assets[bg_ref.0].path,
        "Resources/pictures/legacy_wall.png"
    );
    assert_eq!(live.tree.pages[0].background.origin_y, 68);

    mock.page.skin_offset = 4;
    let changes = live.refresh(&face, 0, &mock, &|_| None);
    assert!(changes.page);
    let bg_ref_after = live.tree.pages[0]
        .background
        .image
        .expect("Live::refresh on fallback KSP page must keep legacy wallpaper");
    assert_eq!(
        live.tree.assets[bg_ref_after.0].path,
        "Resources/pictures/legacy_wall.png"
    );
    assert_eq!(live.tree.pages[0].background.origin_y, 68);
}
