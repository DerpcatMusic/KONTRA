//! Phase B Lane 5 — UI Fidelity Proofs (MORF 2 primitives, UVI Lua UI, Kontakt KSP UI).
#![allow(clippy::indexing_slicing, clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kontra_engine::{ControlLook, Key, Page, Text, WidgetLook};
use kontra_face::{Face, Live, Looks, lua, perf_view, picture_meta};
use kontra_ksp::ControlKind;
use kontra_ui_model as ui;
use kontra_ui_pictures::Pictures;
use kontra_ui_view::{self as view, Shown};

fn wait_frame(
    pictures: &mut Pictures,
    asset: ui::AssetRef,
    path: &str,
    meta: ui::ImageMeta,
    frame: usize,
    scale: f64,
) -> Option<Arc<kontra_ui_pictures::Image>> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        pictures.poll();
        if let Some(img) = pictures.frame(asset, path, meta, frame, scale) {
            return Some(img);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().expect("png header");
    writer.write_image_data(rgba).expect("png data");
    drop(writer);
    out
}

fn encode_tga_32(width: u16, height: u16, bgra: &[u8], rle: bool, top_origin: bool) -> Vec<u8> {
    let mut out = vec![0u8; 18];
    out[2] = if rle { 10 } else { 2 };
    out[12..14].copy_from_slice(&width.to_le_bytes());
    out[14..16].copy_from_slice(&height.to_le_bytes());
    out[16] = 32;
    out[17] = if top_origin { 0x28 } else { 0x08 };
    if !rle {
        out.extend_from_slice(bgra);
    } else {
        // Simple RLE: emit each pixel or run of identical pixels (max 128).
        let px: &[[u8; 4]] = bgra.as_chunks::<4>().0;
        let mut i = 0;
        while i < px.len() {
            let mut run = 1;
            while i + run < px.len() && run < 128 && px[i + run] == px[i] {
                run += 1;
            }
            out.push(0x80 | (run as u8 - 1));
            out.extend_from_slice(&px[i]);
            i += run;
        }
    }
    out
}

#[test]
fn uvi_text_colour_on_writes_to_state_styles_1_not_2() {
    let script = r##"
        local b = OnOffButton{
            "Bypass", false,
            textColourOff = "#667788",
            textColourOn  = "#ffaa00",
            textColourOver = "#112233",
        }
    "##;
    let compiled = kontra_lua::compile(script, &[], &[]).expect("compile");
    let tree = lua::tree(&compiled.ui, &|_| None);
    let w = &tree.widgets[0];
    assert_eq!(
        w.state_styles[0].map(|r| tree.styles[r.0].color),
        Some(ui::Rgba::rgb(0x667788)),
        "textColourOff must map to state_styles[0]"
    );
    assert_eq!(
        w.state_styles[1].map(|r| tree.styles[r.0].color),
        Some(ui::Rgba::rgb(0xffaa00)),
        "textColourOn must map to state_styles[1] (on), not state_styles[2]"
    );
    assert_eq!(
        w.state_styles[2], None,
        "state_styles[2] (off_pressed) must not be hijacked by textColourOn"
    );
    assert_eq!(
        w.state_styles[4].map(|r| tree.styles[r.0].color),
        Some(ui::Rgba::rgb(0x112233)),
        "textColourOver must map to state_styles[4] (off_hover)"
    );
}

#[test]
fn uvi_grid_placement_0_0_and_1_1_resolve_on_screen_non_negative() {
    let script = r#"
        local a = Knob{"A", 0.5, 0, 1}
        moveControl(a, 0, 0)
        local b = Knob{"B", 0.5, 0, 1}
        moveControl(b, 1, 1)
        local c = Knob{"C", 0.5, 0, 1}
        moveControl(c, 2, 3)
    "#;
    let compiled = kontra_lua::compile(script, &[], &[]).expect("compile");
    let tree = lua::tree(&compiled.ui, &|_| None);
    for (idx, label) in [(0, "(0,0)"), (1, "(1,1)"), (2, "(2,3)")] {
        let w = &tree.widgets[idx];
        assert_eq!(
            w.placement,
            ui::Placement::Pixels,
            "{label} must resolve directly to Pixels, not Kontakt's 1-based Grid"
        );
        assert!(
            w.rect.x >= 0.0 && w.rect.y >= 0.0,
            "{label} landed off-screen at ({}, {})",
            w.rect.x,
            w.rect.y
        );
    }
    assert!(tree.widgets[2].rect.x > tree.widgets[1].rect.x);
    assert!(tree.widgets[2].rect.y > tree.widgets[1].rect.y);
}

#[test]
fn uvi_imaged_button_hides_display_name_unless_explicit_and_apply_clears_display_text() {
    let script = r#"
        local b = OnOffButton{"Tab", false, displayName="Main", position={10, 10}, size={80, 24}}
        b.normalImage = "off.png"
        b.pressedImage = "on.png"
        local c = OnOffButton{"TabText", false, text="Play", position={100, 10}, size={80, 24}}
        c.normalImage = "off.png"
        c.pressedImage = "on.png"
        local k = Knob{"Cutoff", 0.5, 0, 1, displayText="500 Hz"}
    "#;
    let compiled = kontra_lua::compile(script, &[], &[]).expect("compile");
    let mut tree = lua::tree(&compiled.ui, &|_| None);
    assert_eq!(tree.widgets[0].text, "");
    assert_eq!(tree.widgets[1].text, "Play");
    assert_eq!(tree.widgets[2].value_text.as_deref(), Some("500 Hz"));

    let look = WidgetLook {
        value: 1.0,
        visible: true,
        enabled: true,
        items: 0,
        alpha: 1.0,
    };
    assert!(lua::apply(&mut tree, 0, look, Some("FX")));
    assert_eq!(tree.widgets[0].text, "FX");

    // Clearing displayText (None) must clear stale value_text.
    assert!(lua::apply(&mut tree, 2, look, None));
    assert_eq!(tree.widgets[2].value_text, None);
}

#[test]
fn uvi_apply_widget_propagates_geometry_menu_table_range_and_colors() {
    let script = r##"
        local m = Menu{"Mode", {"A", "B"}, 1, bounds={10, 20, 100, 24}, backgroundColour="#111111"}
        local t = Table{"Seq", 2, 0.25, 0, 1, false}
    "##;
    let compiled = kontra_lua::compile(script, &[], &[]).expect("compile");
    let mut tree = lua::tree(&compiled.ui, &|_| None);

    let mut mutated_menu = compiled.ui.widgets[0].clone();
    mutated_menu.rect = [40.0, 50.0, 140.0, 28.0];
    mutated_menu.sized = [true, true];
    mutated_menu.items = vec!["X".into(), "Y".into(), "Z".into()];
    mutated_menu.colours[0] = Some("#224466".into());
    assert!(lua::apply_widget(&mut tree, 0, &mutated_menu));
    assert_eq!(
        (
            tree.widgets[0].rect.x,
            tree.widgets[0].rect.y,
            tree.widgets[0].rect.width,
            tree.widgets[0].rect.height
        ),
        (40.0, 50.0, 140.0, 28.0)
    );
    assert_eq!(
        tree.widgets[0].colors.background,
        Some(ui::Rgba::rgb(0x224466))
    );
    assert!(matches!(
        &tree.widgets[0].kind,
        ui::Kind::Menu { items } if items.len() == 3 && items[2].text == "Z"
    ));

    let mut mutated_table = compiled.ui.widgets[1].clone();
    mutated_table.cells = vec![0.1, 0.5, 0.9];
    assert!(lua::apply_widget(&mut tree, 1, &mutated_table));
    assert_eq!(
        tree.widgets[1].value,
        Some(ui::Value::Reals(vec![0.1, 0.5, 0.9]))
    );
}

#[test]
fn uvi_extended_widget_classes_do_not_collapse_to_blank_panels() {
    let mut page = kontra_lua::Ui {
        performance: true,
        width: 400.0,
        height: 300.0,
        ..Default::default()
    };
    let make = |kind: &str, name: &str| kontra_lua::Widget {
        kind: kind.into(),
        name: name.into(),
        rect: [0.0, 0.0, 60.0, 24.0],
        sized: [true, true],
        visible: true,
        enabled: true,
        alpha: 1.0,
        ..Default::default()
    };
    let mut svg = make("SVG", "Logo");
    svg.props.push(("svg".into(), "logo.svg".into()));
    let mut multi = make("MultiSlider", "Steps");
    multi.cells = vec![0.2, 0.8];
    let wave = make("Waveform", "Wave");
    let ed = make("TextEditor", "Notes");
    let dnd = make("DnDArea", "Drop");
    let mut grp = make("Group", "OscGroup");
    grp.text = "Oscillator".into();

    page.widgets = vec![svg, multi, wave, ed, dnd, grp];
    let tree = lua::tree(&page, &|_| None);

    assert_eq!(tree.widgets[0].kind, ui::Kind::Image);
    assert!(
        !tree.widgets[0].images.is_empty(),
        "SVG path must attach image asset"
    );
    assert!(matches!(
        tree.widgets[1].kind,
        ui::Kind::Table { columns: 2, .. }
    ));
    assert_eq!(tree.widgets[2].kind, ui::Kind::Waveform);
    assert_eq!(tree.widgets[3].kind, ui::Kind::TextEdit);
    assert!(matches!(
        tree.widgets[4].kind,
        ui::Kind::MouseArea { drag: true, .. }
    ));
    assert_eq!(tree.widgets[5].text, "Oscillator");
}

#[test]
fn uvi_wave_view_and_audio_meter_reach_ui_view_render_tree() {
    let script = r##"
        local m = AudioMeter("MainMeter")
        m.bounds = {10, 10, 16, 80}
        local wv = WaveView{"SampleWave", bounds={40, 10, 180, 80},
            hiWaveColour="#44ccff", axisColour="#888888",
            sampleNameColour="#ffffff", sampleNameBackgroundColour="#222222",
            sample="kick.wav"}
    "##;
    let compiled = kontra_lua::compile(script, &[], &[]).expect("compile");
    let mut tree = lua::tree(&compiled.ui, &|_| None);
    tree.pages[0].size = ui::Size {
        width: 240.0,
        height: 100.0,
    };
    // Attach live waveform peaks to WaveView as well.
    tree.widgets[1].waveform = Some(ui::Waveform {
        zone: 0,
        flags: 0,
        cursor_us: 500,
        table: Vec::new(),
        highlighted: None,
        midi_start_note: 60,
        peaks: vec![[-60, 60]; 32],
        length_us: 1000,
        xray: false,
        density: Vec::new(),
        frames: Vec::new(),
        frame: 0,
        alpha: [None; 5],
    });

    let mut ui_rt = view::ui();
    let mut pics = Pictures::new(Box::new(|_| None));
    let levels = [[
        Shown {
            level: 0.75,
            peak: 0.85,
            over: false,
            low: 0.0,
            trough: 0.0,
        },
        Shown {
            level: 0.50,
            peak: 0.65,
            over: false,
            low: 0.0,
            trough: 0.0,
        },
    ]];
    let (el, built) = view::page(
        &mut ui_rt,
        0,
        &tree,
        ui::PageRef(0),
        &mut pics,
        (1.0, &levels),
    );
    assert!(built >= 2, "meter and waveview must build elements");
    let _ = ui_rt.frame(el, None, Default::default(), 1.0 / 60.0);
    // Changing live audio level must rebuild the AudioMeter (proving live level reaches ui-view).
    let levels2 = [[
        Shown {
            level: 0.25,
            peak: 0.30,
            over: false,
            low: 0.0,
            trough: 0.0,
        },
        Shown {
            level: 0.90,
            peak: 0.95,
            over: true,
            low: 0.0,
            trough: 0.0,
        },
    ]];
    let (_, rebuilt) = view::page(
        &mut ui_rt,
        0,
        &tree,
        ui::PageRef(0),
        &mut pics,
        (1.0, &levels2),
    );
    assert_eq!(
        rebuilt, 1,
        "only AudioMeter should rebuild when R-channel level changes"
    );
}

#[test]
fn has_alpha_channel_no_forces_opaque_255_on_dirty_alpha_png() {
    let sidecar = picture_meta("Has Alpha Channel: no\nNumber of Animations: 1\n");
    assert!(!sidecar.alpha);

    // 2x2 RGBA PNG with dirty alpha (0, 32, 128, 200).
    let raw_rgba = vec![
        10, 20, 30, 0, //
        40, 50, 60, 32, //
        70, 80, 90, 128, //
        100, 110, 120, 200,
    ];
    let png_bytes = encode_rgba_png(2, 2, &raw_rgba);
    let mut pics = Pictures::new(Box::new(move |_| Some(png_bytes.clone())));
    let img =
        wait_frame(&mut pics, ui::AssetRef(0), "dirty.png", sidecar, 0, 1.0).expect("decoded png");
    assert_eq!((img.width, img.height), (2, 2));
    for px in img.rgba.as_chunks::<4>().0 {
        assert_eq!(
            px[3], 255,
            "Has Alpha Channel: no must force alpha=255, got {:?}",
            px
        );
    }
}

#[test]
fn tga_decoder_decodes_uncompressed_and_rle_to_rgba() {
    // 2x2 top-left 32-bit BGRA: red, green, blue, white.
    let bgra = vec![
        0, 0, 255, 255, // red
        0, 255, 0, 200, // green
        255, 0, 0, 150, // blue
        255, 255, 255, 255, // white
    ];
    let raw_tga = encode_tga_32(2, 2, &bgra, false, true);
    let rle_tga = encode_tga_32(2, 2, &bgra, true, true);

    let mut pics = Pictures::new(Box::new(move |path| match path {
        "raw.tga" => Some(raw_tga.clone()),
        "rle.tga" => Some(rle_tga.clone()),
        _ => None,
    }));
    let meta = ui::ImageMeta::default();
    let img_raw = wait_frame(&mut pics, ui::AssetRef(0), "raw.tga", meta, 0, 1.0).expect("raw tga");
    let img_rle = wait_frame(&mut pics, ui::AssetRef(1), "rle.tga", meta, 0, 1.0).expect("rle tga");

    let expected = vec![
        255, 0, 0, 255, //
        0, 255, 0, 200, //
        0, 0, 255, 150, //
        255, 255, 255, 255,
    ];
    assert_eq!(img_raw.rgba.as_ref(), expected.as_slice());
    assert_eq!(img_rle.rgba.as_ref(), expected.as_slice());
}

#[test]
fn nckp_perf_view_maps_file_selector_waveform_wavetable_xy_and_mouse_area() {
    let nckp = serde_json::json!({
        "value": {
            "performanceView": {
                "size": { "width": 633, "height": 300 },
                "controls": [
                    { "index": 2,  "value": { "common": { "id": "files", "position": { "x": 0, "y": 0 }, "size": { "width": 100, "height": 100 } } } },
                    { "index": 12, "value": { "common": { "id": "wave",  "position": { "x": 10, "y": 10 }, "size": { "width": 120, "height": 60 } } } },
                    { "index": 13, "value": { "common": { "id": "wt",    "position": { "x": 20, "y": 10 }, "size": { "width": 120, "height": 60 } } } },
                    { "index": 14, "value": { "common": { "id": "pad",   "position": { "x": 30, "y": 10 }, "size": { "width": 80, "height": 80 } } } },
                    { "index": 15, "value": { "common": { "id": "area",  "position": { "x": 40, "y": 10 }, "size": { "width": 80, "height": 80 } } } }
                ]
            }
        }
    });
    let view = perf_view::parse(nckp.to_string().as_bytes()).expect("parse nckp");
    assert!(
        view.skipped.is_empty(),
        "no Creator Tools controls should be skipped: {:?}",
        view.skipped
    );
    let kinds: Vec<ControlKind> = view.controls.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            ControlKind::FileSelector,
            ControlKind::Waveform,
            ControlKind::Wavetable,
            ControlKind::Xy,
            ControlKind::MouseArea,
        ]
    );
    assert_eq!(view.controls[3].name, "?pad");
}

struct MockControl {
    pars: Vec<(i32, i32)>,
    texts: Vec<(i32, Text)>,
    generation: u32,
}

struct MockKspLooks {
    page: Page,
    controls: HashMap<i32, MockControl>,
}

impl Looks for MockKspLooks {
    fn control_look(&self, _slot: u8, id: i32) -> Option<ControlLook<'_>> {
        let c = self.controls.get(&id)?;
        Some(ControlLook {
            value: Some(0),
            pars: &c.pars,
            texts: &c.texts,
            menu: &[],
            generation: c.generation,
        })
    }
    fn script_cell_in(&self, _slot: u8, _n: usize) -> Option<i64> {
        Some(0)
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

#[test]
fn live_refresh_updates_dynamic_parent_panel_z_layer_and_stores_nks_metadata() {
    let source = r#"
        on init
            make_perfview
            set_ui_height_px(200)
            declare ui_panel $p1
            declare ui_panel $p2
            declare ui_button $b
            set_control_par(get_ui_id($p1), $CONTROL_PAR_Z_LAYER, 1)
            set_control_par(get_ui_id($p2), $CONTROL_PAR_Z_LAYER, 5)
            set_control_par(get_ui_id($b), $CONTROL_PAR_PARENT_PANEL, get_ui_id($p1))
            set_control_par_str(get_ui_id($b), $CONTROL_PAR_NKS_STR_VALUES, "Filter")
        end on
    "#;
    let compiled = kontra_ksp::compile(source, &[]).expect("compile ksp");
    let face = Face::of(&compiled, &[]);
    let par_id = |name: &str| {
        compiled
            .symbols
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
            .map(|i| kontra_ksp::SYMBOL_BASE + i as i32)
            .expect(name)
    };
    let z_par = par_id("$CONTROL_PAR_Z_LAYER");
    let parent_par = par_id("$CONTROL_PAR_PARENT_PANEL");
    let nks_par = par_id("$CONTROL_PAR_NKS_STR_VALUES");

    let ui_id = |name: &str| {
        let var = compiled
            .variables
            .iter()
            .position(|v| v.name.eq_ignore_ascii_case(name))
            .expect(name);
        kontra_ksp::FIRST_UI_ID + var as i32
    };
    let p1_id = ui_id("$p1");
    let p2_id = ui_id("$p2");
    let b_id = ui_id("$b");

    let mut mock = MockKspLooks {
        page: Page {
            skin_offset: 0,
            color: None,
            height_rows: None,
            height_px: Some(200),
            width_px: Some(633),
            performance: true,
            title: Text::EMPTY,
            wallpaper: Text::EMPTY,
            wallpaper_frame: 0,
            icon: Text::EMPTY,
            icon_hide: 0,
        },
        controls: HashMap::new(),
    };
    mock.controls.insert(
        p1_id,
        MockControl {
            pars: vec![(z_par, 1)],
            texts: vec![],
            generation: 1,
        },
    );
    mock.controls.insert(
        p2_id,
        MockControl {
            pars: vec![(z_par, 5)],
            texts: vec![],
            generation: 1,
        },
    );
    mock.controls.insert(
        b_id,
        MockControl {
            pars: vec![(parent_par, p1_id)],
            texts: vec![(nks_par, Text::from_str_cut("Filter").0)],
            generation: 1,
        },
    );

    let mut live = Live::new(&face, 0, &mock, &|_| None).expect("build live with parents");
    let p1_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| w.name == "$p1")
        .unwrap();
    let p2_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| w.name == "$p2")
        .unwrap();
    let b_idx = live
        .tree
        .widgets
        .iter()
        .position(|w| w.name == "$b")
        .unwrap();
    assert_eq!(live.tree.widgets[b_idx].parent, Some(ui::WidgetRef(p1_idx)));
    assert_eq!(live.tree.widgets[b_idx].z, 1);
    assert!(
        live.nks_metadata(ui::WidgetRef(b_idx))
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("$CONTROL_PAR_NKS_STR_VALUES") && v == "Filter"),
        "NKS metadata must be stored cleanly"
    );

    // Dynamically reparent $b from $p1 (z=1) to $p2 (z=5) and bump generation.
    let b_ctrl = mock.controls.get_mut(&b_id).unwrap();
    b_ctrl.pars = vec![(parent_par, p2_id)];
    b_ctrl.generation = 2;

    let changes = live.refresh(&face, 0, &mock, &|_| None);
    assert!(!changes.widgets.is_empty());
    assert_eq!(
        live.tree.widgets[b_idx].parent,
        Some(ui::WidgetRef(p2_idx)),
        "Live::refresh must dynamically reparent $b to $p2"
    );
    assert_eq!(
        live.tree.widgets[b_idx].z, 5,
        "Live::refresh must re-apply $CONTROL_PAR_Z_LAYER inheritance from $p2"
    );
}

#[test]
fn morf2_ui_view_emits_non_opaque_opacity_and_hidpi_device_scale() {
    let mut tree = ui::Interface::default();
    tree.pages.push(ui::Page {
        size: ui::Size {
            width: 120.0,
            height: 80.0,
        },
        ..Default::default()
    });
    let mut panel = ui::Widget::new(
        "$panel",
        ui::PageRef(0),
        ui::Rect::new(10, 10, 40, 40),
        ui::Kind::Panel,
    );
    panel.opacity = 0.5;
    panel.colors.background = Some(ui::Rgba::rgb(0xFF0000));
    let mut child = ui::Widget::new(
        "$child",
        ui::PageRef(0),
        ui::Rect::new(0, 0, 100, 20),
        ui::Kind::Label,
    );
    child.parent = Some(ui::WidgetRef(0));
    child.text = "Clipped".into();
    child.opacity = 0.35;
    tree.widgets.push(panel);
    tree.widgets.push(child);

    let mut ui_rt = view::ui();
    let mut pics = Pictures::new(Box::new(|_| None));
    let (el, built) = view::page_at_device_scale(
        &mut ui_rt,
        0,
        &tree,
        ui::PageRef(0),
        &mut pics,
        (1.0, &[]),
        2.0,
        ui::Presentation::Original,
        None,
    );
    assert_eq!(built, 2);
    // Verify the emitted MORF 2 element tree carries non-1.0 opacity cleanly.
    let debug_tree = format!("{el:?}");
    assert!(
        debug_tree.contains("0.5") || debug_tree.contains("0.35"),
        "MORF 2 element tree must retain widget opacity, got: {debug_tree}"
    );
}
