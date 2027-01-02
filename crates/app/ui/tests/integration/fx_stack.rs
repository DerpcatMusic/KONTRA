//! Integration tests for Wave 12 Lane W12-2:
//! - Edit → FX Phase Plant / Falcon stacked active FX modules (only active slots, no 8-slot void)
//! - Signal-hierarchy breadcrumb (`Group → Bus → Main | Inserts Sends | + Bus`)
//! - Reusable `mixer::strip::render_channel_strip` with ZERO fake voice-count meters
//! - `mod_link::target` modulation badge on Group FX parameters
//! - Shared searchable/writable `ui::effect_picker` in both Edit → FX and Console Mixer (`+ FX`)
//! - 8/8 slots-full guard (never silently overwrites slot 8)

use std::path::PathBuf;

use kontra_design::Look;
use kontra_protocol::edit::{
    EditOp, EditScope, EditorBus, EditorEffectSlot, EditorFilterShape, EditorGroup, EditorModRoute,
    EditorParam, EditorPillar, EditorRack, EditorShape, EditorSnapshot, EditorTaper,
};
use kontra_protocol::mixer::{
    ChannelRoute, ConsoleChannel, ConsoleMixer, ConsoleTarget, InsertSlot, MixerModel, MixerRack,
    MixerStrip, SlotChoice, StripKind,
};
use kontra_ui::app::{self, Action, App, Part, PartTab};
use morf::prelude::*;
use morf_kit::testing::{Bench, Host, centre};

fn param(id: u16, name: &str, norm: f32, display: &str) -> EditorParam {
    EditorParam {
        id,
        name: name.into(),
        norm,
        default_norm: 0.5,
        display: display.into(),
        pinned: false,
        // As the plot reads a cutoff.
        phys: if name == "Cutoff" { 1800.0 } else { norm },
        taper: EditorTaper::Unit,
    }
}

fn fx_editor_app(active_voices: u16) -> App {
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.editor_selection.pillar = EditorPillar::Processing;
    app.view.editor_selection.active_rack = EditorRack::Group(0);
    app.view.editor_selection.rack_fx_slot = 0;

    let snap = EditorSnapshot {
        part: 0,
        library_name: "Javelin Strings".into(),
        format_tag: "Kontakt".into(),
        buses: vec![
            EditorBus {
                index: 0,
                name: "Main".into(),
                volume_db: -1.5,
                pan: 0.0,
                muted: false,
                solo: false,
                output: 0,
                sends: vec![(0, 1, "Hall".into(), -12.0)],
            },
            EditorBus {
                index: 1,
                name: "Close".into(),
                volume_db: -3.0,
                pan: -0.2,
                muted: false,
                solo: false,
                output: 1,
                sends: Vec::new(),
            },
        ],
        groups: vec![
            EditorGroup {
                index: 0,
                name: "Strings".into(),
                zone_count: 12,
                active_voices,
                bus: 0,
                volume_db: -2.0,
                pan: 0.1,
                keytrack: 1.0,
                speed: 1.0,
                ..EditorGroup::default()
            },
            EditorGroup {
                index: 1,
                name: "Legato".into(),
                zone_count: 8,
                active_voices: 0,
                bus: 1,
                volume_db: 0.0,
                pan: 0.0,
                keytrack: 1.0,
                speed: 1.0,
                ..EditorGroup::default()
            },
        ],
        effects: vec![
            EditorEffectSlot {
                rack: EditorRack::Group(0),
                slot: 0,
                kind: "LP Filter".into(),
                shape: EditorShape::Filter(EditorFilterShape {
                    stages: 1,
                    damping: [1.0; 3],
                    ..EditorFilterShape::default()
                }),
                empty: false,
                bypassed: false,
                params: vec![
                    param(0, "Cutoff", 0.55, "1.80 kHz"),
                    param(1, "Resonance", 0.35, "35%"),
                    param(2, "Output", 0.5, "0.0 dB"),
                ],
            },
            EditorEffectSlot {
                rack: EditorRack::Group(0),
                slot: 1,
                kind: "Tape Saturator".into(),
                empty: false,
                bypassed: false,
                params: vec![param(0, "Drive", 0.62, "62%"), param(1, "Mix", 0.75, "75%")],
                ..EditorEffectSlot::default()
            },
            EditorEffectSlot {
                rack: EditorRack::Bus(0),
                slot: 0,
                kind: "Solid EQ".into(),
                empty: false,
                bypassed: false,
                params: vec![
                    param(0, "Low Freq", 0.25, "120 Hz"),
                    param(1, "Low Gain", 0.60, "+2.4 dB"),
                    param(2, "Low Q", 0.45, "1.10"),
                    param(3, "Mid Freq", 0.50, "1.20 kHz"),
                    param(4, "Mid Gain", 0.45, "-1.2 dB"),
                    param(5, "Mid Q", 0.50, "1.41"),
                    param(6, "High Freq", 0.80, "8.00 kHz"),
                    param(7, "High Gain", 0.65, "+3.6 dB"),
                    param(8, "High Q", 0.40, "0.85"),
                ],
                ..EditorEffectSlot::default()
            },
            EditorEffectSlot {
                rack: EditorRack::Main,
                slot: 0,
                kind: "Compressor".into(),
                empty: false,
                bypassed: false,
                params: vec![
                    param(0, "Threshold", 0.55, "-18.0 dB"),
                    param(1, "Ratio", 0.50, "4.0x"),
                    param(2, "Attack", 0.25, "12 ms"),
                    param(3, "Release", 0.40, "120 ms"),
                    param(4, "Makeup", 0.55, "+2.0 dB"),
                    param(5, "Mix", 1.0, "100%"),
                ],
                ..EditorEffectSlot::default()
            },
        ],
        available_effects: vec![
            "LP Filter".into(),
            "HP Filter".into(),
            "Solid EQ".into(),
            "Compressor".into(),
            "Limiter".into(),
            "Tape Saturator".into(),
            "Chorus".into(),
            "Convolution Reverb".into(),
            "Delay".into(),
            "Stereo Modeler".into(),
        ],
        mod_routes: vec![EditorModRoute {
            index: 0,
            group: 0,
            source: "LFO 1".into(),
            target: "Filter Cutoff".into(),
            depth: 0.45,
            bypassed: false,
            telemetry_slot: None,
            script_driven: false,
        }],
        ..EditorSnapshot::default()
    };

    let mut part = Part {
        name: "Javelin Strings".into(),
        open: true,
        tab: PartTab::Editor,
        editor: Some(snap),
        ..Part::default()
    };
    part.groups = vec!["Strings".into(), "Legato".into()];
    app.parts.push(part);
    app
}

fn console_mixer_app() -> App {
    let kinds: Vec<SlotChoice> = [
        ("", 0, true),
        ("LP Filter", 1, false),
        ("Solid EQ", 2, false),
        ("Compressor", 3, false),
        ("Tape Saturator", 4, false),
        ("Chorus", 5, false),
        ("Plate Reverb", 6, false),
        ("Stereo Modeler", 7, false),
    ]
    .into_iter()
    .map(|(name, ty, empty)| SlotChoice {
        name: name.into(),
        ty,
        empty,
    })
    .collect();

    let slot = |idx: u8, name: &str| InsertSlot {
        slot: idx,
        name: name.into(),
        empty: name.is_empty(),
        bypassed: false,
        rack: None,
        params: Vec::new(),
        ..InsertSlot::default()
    };

    App {
        parts: vec![Part {
            name: "Javelin Strings".into(),
            output: 1,
            mixer_expanded: true,
            mixer: MixerModel {
                strips: vec![MixerStrip {
                    name: "Close".into(),
                    kind: StripKind::Bus,
                    bus: Some(1),
                    rack: Some(MixerRack::Bus(1)),
                    meter_bus: Some(0),
                    inserts: vec![slot(0, "Compressor"), slot(1, "")],
                    ..Default::default()
                }],
                kinds: kinds.clone(),
                stems: 4,
            },
            ..Part::default()
        }],
        console: ConsoleMixer {
            channels: vec![
                ConsoleChannel {
                    index: 0,
                    name: "Ch 1".into(),
                    visible: true,
                    route: ChannelRoute::Master,
                    inserts: vec![slot(0, "Solid EQ"), slot(1, "")],
                    ..ConsoleChannel::default()
                },
                ConsoleChannel {
                    index: 1,
                    name: "Ch 2".into(),
                    visible: true,
                    route: ChannelRoute::Direct,
                    inserts: vec![slot(0, "")],
                    ..ConsoleChannel::default()
                },
            ],
            master: ConsoleChannel {
                index: 0,
                name: "Master".into(),
                visible: true,
                route: ChannelRoute::Master,
                inserts: vec![slot(0, "Compressor"), slot(1, "")],
                ..ConsoleChannel::default()
            },
            kinds,
        },
        view: kontra_ui::app::View {
            browser_hidden: true,
            mixer_open: true,
            mixer_height: 360.0,
            ..Default::default()
        },
        ..App::default()
    }
}

fn settle(bench: &mut Bench, app: &mut App) {
    for _ in 0..3 {
        bench.frame(Input::default(), &mut |ui| app::view(ui, app).el);
    }
}

fn click_id(bench: &mut Bench, app: &mut App, id: &str) -> Vec<Action> {
    let p = centre(bench.rect(id));
    let mut acts = Vec::new();
    bench.hover(p, &mut |ui| {
        let r = app::view(ui, app);
        acts.extend(r.changed);
        r.el
    });
    bench.press(p, &mut |ui| {
        let r = app::view(ui, app);
        acts.extend(r.changed);
        r.el
    });
    bench.release(p, &mut |ui| {
        let r = app::view(ui, app);
        acts.extend(r.changed);
        r.el
    });
    acts
}

#[test]
fn edit_fx_renders_stacked_active_cards_breadcrumb_and_reusable_strip_at_both_sizes() {
    for size in [(1000.0, 700.0), (1280.0, 820.0)] {
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = fx_editor_app(4);
        settle(&mut bench, &mut app);

        // Route breadcrumb nodes are present and ordered left-to-right.
        let g_crumb = bench.rect("ed-0-fxc-crumb-group");
        let b_crumb = bench.rect("ed-0-fxc-crumb-bus");
        let m_crumb = bench.rect("ed-0-fxc-crumb-main");
        assert!(g_crumb.x < b_crumb.x && b_crumb.x < m_crumb.x, "{size:?}");

        // Duplicate conditional bus shelf is eliminated — FX stack gets full vertical room.
        assert!(
            bench.ui.rect("ed-0-fxc-shelf").is_none(),
            "duplicate fx_chain bus shelf must be removed"
        );
        assert!(bench.ui.rect("ed-0-fxc-ch-0-strip").is_none());
        let _stack_scroll = bench.rect("ed-0-fxc-scroll");

        // ONLY active slots (0 and 1) render compact horizontal chain cards; empty slots 2..8 produce zero cards.
        let card0 = bench.rect("ed-0-fxc-rack-card-0");
        let card1 = bench.rect("ed-0-fxc-rack-card-1");
        assert!(
            card0.w < size.0 * 0.35 && card1.w < size.0 * 0.35,
            "compact FX chain devices must stay ~1/3 pane width at {size:?}: {card0:?} {card1:?}"
        );
        assert!(
            card0.x + card0.w < card1.x,
            "horizontal left-to-right chain order at {size:?}: {card0:?} -> {card1:?}"
        );
        for empty_slot in 2..8 {
            assert!(
                bench
                    .ui
                    .rect(format!("ed-0-fxc-rack-card-{empty_slot}"))
                    .is_none(),
                "empty slot {empty_slot} must not render a card"
            );
        }

        // Group FX Cutoff has a `mod_link` drop target and depth badge for the LFO 1 route.
        assert!(bench.ui.rect("ed-0-fxc-rack-s-0-p-0-mod").is_some());
        assert!(bench.ui.rect("ed-0-fxc-rack-s-0-p-0-mod-mod-0").is_some());

        // Single + Add Effect trigger sits immediately after the last device in the chain.
        let add_btn = bench.rect("ed-0-fxc-rack-add");
        assert!(
            add_btn.x >= card1.x + card1.w || add_btn.y >= card1.y + card1.h,
            "add trigger follows active cards at {size:?}: {card1:?} {add_btn:?}"
        );

        let pix = bench.render(1.0);
        assert!(pix.width() > 0 && pix.height() > 0);
    }
}

#[test]
fn edit_fx_channel_strip_has_zero_fake_voice_count_meters() {
    let render_meter_pixels = |voices: u16| -> Vec<[u8; 4]> {
        let mut bench = Bench::new((1280.0, 820.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = fx_editor_app(voices);
        app.view.mixer_open = true;
        app.parts[0].mixer_expanded = true;
        app.parts[0].mixer = MixerModel {
            strips: vec![MixerStrip {
                name: "Main".into(),
                bus: Some(0),
                ..MixerStrip::default()
            }],
            ..MixerModel::default()
        };
        settle(&mut bench, &mut app);
        let vol = bench.rect("mix-0-bus-0-volume");
        let pix = bench.render(1.0);
        let mut samples = Vec::new();
        for sy in (vol.y as u32 + 2)..((vol.y + vol.h) as u32 - 2) {
            for sx in (vol.x as u32 + 2)..((vol.x + vol.w) as u32 - 2) {
                samples.push(morf_kit::testing::pixel(&pix, sx as f32, sy as f32));
            }
        }
        samples
    };

    let silent = render_meter_pixels(0);
    let busy = render_meter_pixels(12);
    assert!(!silent.is_empty());
    assert_eq!(
        silent, busy,
        "channel strip meter must NEVER fake levels from active_voices"
    );
}

fn host_step(
    host: &mut Host,
    app: &mut App,
    actions: &mut Vec<Action>,
    act: impl FnOnce(&mut Host, &mut dyn FnMut(&mut Ui) -> El),
) {
    actions.clear();
    act(host, &mut |ui| {
        let r = app::view(ui, app);
        actions.extend(r.changed);
        r.el
    });
}

#[test]
fn edit_fx_module_header_actions_collapse_and_searchable_picker_work() {
    let mut host = Host::sized((1280.0, 820.0), &mut |_| row([]));
    Look::GRAPHITE.sync(&mut host.bench.ui);
    let mut app = fx_editor_app(2);
    let mut actions = Vec::new();

    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));

    // Bypass slot 0
    let p = centre(host.bench.rect("ed-0-fxc-rack-byp-0"));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.click(p, b));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::SetEffectBypass {
                slot: 0,
                bypassed: true,
                ..
            },
            ..
        }
    )));

    // Move Down on slot 0 swaps with slot 1
    let p = centre(host.bench.rect("ed-0-fxc-rack-mv-r-0"));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.click(p, b));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::MoveEffect { from: 0, to: 1, .. },
            ..
        }
    )));

    // Collapse & expand slot 0
    assert!(host.bench.ui.rect("ed-0-fxc-rack-plot-0").is_some());
    let p = centre(host.bench.rect("ed-0-fxc-rack-fold-0"));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.click(p, b));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(host.bench.ui.rect("ed-0-fxc-rack-plot-0").is_none());
    let p = centre(host.bench.rect("ed-0-fxc-rack-fold-0"));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.click(p, b));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(host.bench.ui.rect("ed-0-fxc-rack-plot-0").is_some());

    // Remove slot 1
    let p = centre(host.bench.rect("ed-0-fxc-rack-rem-1"));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.click(p, b));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::Edit {
            part: 0,
            op: EditOp::RemoveEffect { slot: 1, .. },
            ..
        }
    )));

    // Open searchable + Add Effect picker, type "comp", press Enter -> inserts Compressor into slot 2
    let p = centre(host.bench.rect("ed-0-fxc-rack-add"));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.click(p, b));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(
        host.bench.ui.rect("ed-0-fxc-rack-add-popup").is_some(),
        "searchable effect_picker popup must open"
    );
    assert!(
        host.bench
            .ui
            .rect("ed-0-fxc-rack-add-popup-search")
            .is_some(),
        "searchable effect_picker must render its search entry"
    );
    host_step(&mut host, &mut app, &mut actions, |h, b| {
        h.type_text("comp", b)
    });
    host_step(&mut host, &mut app, &mut actions, |h, b| {
        h.key(Key::Enter, "", b)
    });
    assert!(
        actions.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::InsertEffect {
                    slot: 2,
                    effect_kind,
                    ..
                },
                ..
            } if effect_kind == "Compressor"
        )),
        "expected InsertEffect(slot=2, Compressor), got {actions:?}"
    );
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(host.bench.ui.rect("ed-0-fxc-rack-add-popup").is_none());
}

#[test]
fn edit_fx_empty_stage_and_eight_slot_full_guard() {
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = fx_editor_app(0);
    settle(&mut bench, &mut app);

    // Switch to empty Sends stage via breadcrumb -> one quiet row to add an effect, and no empty card.
    let _ = click_id(&mut bench, &mut app, "ed-0-fxc-crumb-sends");
    settle(&mut bench, &mut app);
    assert_eq!(app.view.editor_selection.active_rack, EditorRack::Sends);
    assert!(bench.ui.rect("ed-0-fxc-rack-empty").is_none());
    assert!(bench.ui.rect("ed-0-fxc-rack-add").is_some());

    // Populate all 8 slots on Group 0 -> + Add Effect disables and never opens picker.
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    app.view.editor_selection.active_rack = EditorRack::Group(0);
    if let Some(snap) = app.parts[0].editor.as_mut() {
        snap.effects.retain(|e| e.rack != EditorRack::Group(0));
        for slot in 0u8..8 {
            snap.effects.push(EditorEffectSlot {
                rack: EditorRack::Group(0),
                slot,
                kind: "LP Filter".into(),
                shape: EditorShape::Filter(EditorFilterShape {
                    stages: 1,
                    damping: [1.0; 3],
                    ..EditorFilterShape::default()
                }),
                empty: false,
                bypassed: false,
                params: vec![param(0, "Cutoff", 0.5, "1.0 kHz")],
            });
        }
    }
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "ed-0-fxc-rack-add");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-fxc-rack-add-popup").is_none(),
        "8/8 full rack must not open picker"
    );
    assert!(
        !acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::InsertEffect { .. },
                ..
            }
        )),
        "8/8 full rack must never overwrite slot 8"
    );
}

#[test]
fn console_mixer_add_fx_uses_searchable_effect_picker_and_inserts_effect() {
    let mut host = Host::sized((1280.0, 820.0), &mut |_| row([]));
    Look::GRAPHITE.sync(&mut host.bench.ui);
    let mut app = console_mixer_app();
    let mut actions = Vec::new();

    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));

    // Click "+ FX" on Console Channel 1 -> opens shared searchable effect_picker.
    let add_pt = centre(host.bench.rect("mix-ch-0-fx-add"));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.click(add_pt, b));
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(
        host.bench.ui.rect("mix-ch-0-fx-add-popup").is_some(),
        "Console Mixer + FX must open ui::effect_picker"
    );
    assert!(
        host.bench.ui.rect("mix-ch-0-fx-add-popup-search").is_some(),
        "Console Mixer + FX picker must have a searchable entry field"
    );

    // Type "rev" and press Enter -> inserts Plate Reverb (ty = 6) into slot 1.
    host_step(&mut host, &mut app, &mut actions, |h, b| {
        h.type_text("rev", b)
    });
    host_step(&mut host, &mut app, &mut actions, |h, b| {
        h.key(Key::Enter, "", b)
    });
    assert!(
        actions.contains(&Action::ConsoleFxSwap {
            target: ConsoleTarget::Channel(0),
            slot: 1,
            ty: Some(6),
        }),
        "expected ConsoleFxSwap(Ch 0, slot 1, ty=Some(6)), got {actions:?}"
    );
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(host.bench.ui.rect("mix-ch-0-fx-add-popup").is_none());

    // Patch bus "+ FX" opens the same searchable effect_picker and Escape closes cleanly.
    let patch_add = centre(host.bench.rect("mix-0-bus-0-fx-add"));
    host_step(&mut host, &mut app, &mut actions, |h, b| {
        h.click(patch_add, b)
    });
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(host.bench.ui.rect("mix-0-bus-0-fx-add-popup").is_some());
    host_step(&mut host, &mut app, &mut actions, |h, b| {
        h.key(Key::Escape, "", b)
    });
    host_step(&mut host, &mut app, &mut actions, |h, b| h.wait(0.05, b));
    assert!(host.bench.ui.rect("mix-0-bus-0-fx-add-popup").is_none());
}

fn save_pixmap_png(path: PathBuf, pix: &morf::Pixmap) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::fs::File::create(&path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pix.width(), pix.height());
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(pix.data())?;
    Ok(())
}

#[test]
fn visual_shots_render_cleanly_at_1280x820_and_1000x700() {
    let out_dir = std::env::var("KONTRA_W12_2_SHOTS").ok().map(PathBuf::from);
    if let Some(dir) = &out_dir {
        assert!(std::fs::create_dir_all(dir).is_ok());
    }

    // 1. Edit -> FX (Group stack with 2 active modules + docked channel strip + breadcrumb)
    for (label, size) in [("1280x820", (1280.0, 820.0)), ("1000x700", (1000.0, 700.0))] {
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = fx_editor_app(4);
        settle(&mut bench, &mut app);
        let pix = bench.render(2.0);
        assert!(pix.width() > 0 && pix.height() > 0);
        if let Some(dir) = &out_dir {
            assert!(save_pixmap_png(dir.join(format!("edit-fx-group-{label}.png")), &pix).is_ok());
        }

        // Open + Add Effect picker screenshot at 1280x820
        if label == "1280x820" {
            let _ = click_id(&mut bench, &mut app, "ed-0-fxc-rack-add");
            settle(&mut bench, &mut app);
            let pix_pick = bench.render(2.0);
            assert!(pix_pick.width() > 0 && pix_pick.height() > 0);
            if let Some(dir) = &out_dir {
                assert!(
                    save_pixmap_png(dir.join("edit-fx-picker-1280x820.png"), &pix_pick).is_ok()
                );
            }
        }
    }

    // 2. Edit -> FX (Bus 0 with Solid EQ 3-column table + Sends)
    {
        let mut bench = Bench::new((1280.0, 820.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = fx_editor_app(0);
        app.view.editor_selection.active_rack = EditorRack::Bus(0);
        settle(&mut bench, &mut app);
        let pix = bench.render(2.0);
        assert!(pix.width() > 0 && pix.height() > 0);
        if let Some(dir) = &out_dir {
            assert!(save_pixmap_png(dir.join("edit-fx-bus-eq-1280x820.png"), &pix).is_ok());
        }
    }

    // 3. Console Mixer with searchable + FX picker open at 1280x820
    {
        let mut bench = Bench::new((1280.0, 820.0));
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = console_mixer_app();
        settle(&mut bench, &mut app);
        let _ = click_id(&mut bench, &mut app, "mix-ch-0-fx-add");
        settle(&mut bench, &mut app);
        assert!(bench.ui.rect("mix-ch-0-fx-add-popup").is_some());
        let pix = bench.render(2.0);
        assert!(pix.width() > 0 && pix.height() > 0);
        if let Some(dir) = &out_dir {
            assert!(
                save_pixmap_png(dir.join("console-mixer-fx-picker-1280x820.png"), &pix).is_ok()
            );
        }
    }
}
