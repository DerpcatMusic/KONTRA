//! Headless layout, dB calibration alignment, sticky clip, exclusive solo,
//! and Pre/Post send tests for the unified MORF 2 console mixer.

mod common;

use common::{click, frame, frame_at, settle};
use kontra_design::ui::Plane;
use kontra_protocol::mixer::{
    ChannelMode, ChannelRoute, ConsoleChannel, ConsoleMixer, InsertSlot, MixerModel, MixerRack,
    MixerSend, MixerStrip, SendTarget, SlotChoice, StripKind,
};
use kontra_ui::app::{Action, App, Part};
use kontra_ui::meter;
use kontra_ui::theme::{HAIR, Look, part_color};
use morf::prelude::{Button, Buttons, Input, Mods, PointerInput, Rect, Size, Vec2};
use morf_kit::testing::{Bench, pixel};

fn pt(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn click_with_mods(ui: &mut morf::Ui, app: &mut App, id: &str, mods: Mods) -> Vec<Action> {
    let Some(r) = ui.rect(id) else {
        return Vec::new();
    };
    let at = pt(r.x + r.w * 0.5, r.y + r.h * 0.5);
    let mut out = Vec::new();
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        out.extend(
            frame(
                ui,
                app,
                Input {
                    pointer: PointerInput {
                        pos: Some(at),
                        down,
                        pressed,
                        released,
                        mods,
                    },
                    ..Default::default()
                },
            )
            .0,
        );
    }
    out.extend(settle(ui, app));
    out
}

fn multi_mic_session() -> App {
    let kinds = vec![
        SlotChoice {
            ty: 0,
            name: "Empty".into(),
            empty: true,
        },
        SlotChoice {
            ty: 1,
            name: "EQ".into(),
            empty: false,
        },
        SlotChoice {
            ty: 2,
            name: "Compressor".into(),
            empty: false,
        },
    ];
    let slot = |s: u8, name: &str| InsertSlot {
        slot: s,
        name: name.into(),
        empty: name.is_empty(),
        ..InsertSlot::default()
    };

    App {
        parts: vec![
            Part {
                name: "Studio Drums".into(),
                output: 1,
                mixer_expanded: true,
                level: vec![[0.5, 0.45], [0.4, 0.4], [0.6, 0.55], [0.25, 0.25]],
                mixer: MixerModel {
                    strips: vec![
                        MixerStrip {
                            name: "Main".into(),
                            kind: StripKind::Main,
                            bus: Some(0),
                            rack: Some(MixerRack::Bus(0)),
                            meter_bus: Some(0),
                            inserts: vec![slot(0, "EQ"), slot(1, "")],
                            ..Default::default()
                        },
                        MixerStrip {
                            name: "Kick".into(),
                            kind: StripKind::Bus,
                            bus: Some(1),
                            rack: Some(MixerRack::Bus(1)),
                            meter_bus: Some(1),
                            mode: ChannelMode::Mono,
                            sends: vec![
                                MixerSend {
                                    target: SendTarget::BusSend {
                                        send: 0,
                                        dest_bus: 3,
                                    },
                                    name: "Plate".into(),
                                    level_db: -12.0,
                                    post_fader: true,
                                },
                                MixerSend {
                                    target: SendTarget::BusSend {
                                        send: 1,
                                        dest_bus: 3,
                                    },
                                    name: "Cue".into(),
                                    level_db: -6.0,
                                    post_fader: false,
                                },
                            ],
                            ..Default::default()
                        },
                        MixerStrip {
                            name: "Room".into(),
                            kind: StripKind::Bus,
                            bus: Some(2),
                            rack: Some(MixerRack::Bus(2)),
                            meter_bus: Some(2),
                            ..Default::default()
                        },
                        MixerStrip {
                            name: "Plate".into(),
                            kind: StripKind::Aux,
                            bus: Some(3),
                            rack: Some(MixerRack::Bus(3)),
                            meter_bus: Some(2),
                            ..Default::default()
                        },
                        MixerStrip {
                            name: "Main FX".into(),
                            kind: StripKind::Rack,
                            bus: None,
                            rack: Some(MixerRack::Main),
                            read_only_reason: Some("instrument effect rack".into()),
                            ..Default::default()
                        },
                    ],
                    kinds: kinds.clone(),
                    stems: 8,
                },
                ..Part::default()
            },
            Part {
                name: "Strings".into(),
                output: 2,
                level: vec![[0.3, 0.3]],
                ..Part::default()
            },
        ],
        console: ConsoleMixer {
            channels: vec![
                ConsoleChannel {
                    index: 0,
                    name: "Ch 1".into(),
                    visible: true,
                    route: ChannelRoute::Master,
                    inserts: vec![slot(0, "Compressor"), slot(1, "")],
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
                inserts: vec![slot(0, "EQ"), slot(1, "")],
                ..ConsoleChannel::default()
            },
            kinds,
        },
        view: kontra_ui::app::View {
            mixer_open: true,
            ..Default::default()
        },
        ..App::default()
    }
}

#[test]
fn meter_and_db_scale_ticks_align_at_every_calibration_point() {
    let mut ui = kontra_ui::ui();
    let mut app = multi_mic_session();
    app.view.mixer_height = 360.0;
    let size = Size::new(1280., 800.);
    for _ in 0..4 {
        frame_at(&mut ui, &mut app, size, Input::default(), 1. / 60.);
    }

    let meter_rect = ui
        .rect("mix-master-volume")
        .expect("master fader/meter drawn");
    assert!(
        meter_rect.h >= 122.0,
        "tall dock should expose all 5 dB marks including -6 dB, got h={}",
        meter_rect.h
    );

    for (db, tick_id) in [
        (0.0_f64, "mix-db-tick-0"),
        (-6.0, "mix-db-tick--6"),
        (-12.0, "mix-db-tick--12"),
        (-24.0, "mix-db-tick--24"),
        (-48.0, "mix-db-tick--48"),
    ] {
        let linear_peak = 10.0_f64.powf(db / 20.0);
        assert!(
            (meter::peak_to_norm(linear_peak) - meter::db_to_norm(db)).abs() < 1e-12,
            "shared transfer curve must match at {db} dB"
        );
        let tick = ui
            .rect(tick_id)
            .unwrap_or_else(|| panic!("missing tick {tick_id}"));
        let expected_y = meter_rect.y + meter::db_scale_y(meter_rect.h, HAIR, db);
        let actual_y = tick.y + tick.h * 0.5;
        assert!(
            (actual_y - expected_y).abs() <= 0.6,
            "tick {tick_id} ({db} dB) center y={actual_y:.2} must align with meter bar y={expected_y:.2}"
        );
    }
}

#[test]
fn master_part_bus_and_console_strips_render_without_overlap_across_narrow_and_wide_viewports() {
    let ordered_strips = [
        "mix-0-strip",
        "mix-0-bus-0-strip",
        "mix-0-bus-1-strip",
        "mix-0-bus-2-strip",
        "mix-0-bus-3-strip",
        "mix-0-bus-4-strip",
        "mix-1-strip",
        "mix-ch-0-strip",
        "mix-ch-1-strip",
    ];
    let aligned_faders = [
        "mix-0-volume",
        "mix-0-bus-0-volume",
        "mix-0-bus-1-volume",
        "mix-1-volume",
        "mix-ch-0-volume",
        "mix-ch-1-volume",
        "mix-master-volume",
    ];

    for &(w, h) in &[(940.0_f32, 600.0_f32), (2124.0_f32, 1404.0_f32)] {
        for wide in [false, true] {
            let mut app = multi_mic_session();
            app.view.mixer_wide = wide;
            let mut bench = Bench::new((w, h));
            for _ in 0..3 {
                bench.frame(Input::default(), &mut |ui| {
                    kontra_ui::app::view(ui, &mut app).el
                });
            }

            let rects: Vec<(&str, Rect)> = ordered_strips
                .iter()
                .map(|&id| {
                    let r = bench.rect(id);
                    assert!(r.w > 20.0 && r.h > 80.0, "degenerate strip {id}: {r:?}");
                    (id, r)
                })
                .collect();

            for pair in rects.windows(2) {
                let (id_a, a) = pair[0];
                let (id_b, b) = pair[1];
                assert!(
                    a.x + a.w <= b.x + 0.5,
                    "strips {id_a} ({a:?}) and {id_b} ({b:?}) overlap at {w}x{h} wide={wide}"
                );
            }

            let scroll = bench.rect("mixer-strip-scroll");
            let master = bench.rect("mix-master");
            assert!(
                scroll.x + scroll.w <= master.x + 0.5,
                "strip scroll ({scroll:?}) overlaps Master ({master:?}) at {w}x{h} wide={wide}"
            );
            assert!(
                master.x + master.w <= w + 0.5 && master.y + master.h <= h + 0.5,
                "Master strip ({master:?}) overflows viewport {w}x{h} wide={wide}"
            );

            let master_vol = bench.rect("mix-master-volume");
            let master_bottom = master_vol.y + master_vol.h;
            for id in aligned_faders {
                let r = bench.rect(id);
                assert!(
                    ((r.y + r.h) - master_bottom).abs() <= 0.6,
                    "fader {id} bottom {} misaligned with Master bottom {master_bottom} at {w}x{h} wide={wide}",
                    r.y + r.h
                );
            }
        }
    }
}

#[test]
fn sticky_clip_indicator_latches_and_clears_on_click() {
    let mut ui = kontra_ui::ui();
    let mut app = multi_mic_session();
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("mix-master-volume-clip").is_none(),
        "no clip clear target before overload"
    );

    // Feed > 0 dBFS peak on Master -> clip latches.
    app.master_level = [1.25, 0.4];
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("mix-master-volume-clip").is_some(),
        "clip indicator latches when peak exceeds 0 dBFS"
    );

    // Return to silence -> clip indicator stays latched until clicked.
    app.master_level = [0.0, 0.0];
    settle(&mut ui, &mut app);
    assert!(
        ui.rect("mix-master-volume-clip").is_some(),
        "clip indicator remains sticky after peak returns to silence"
    );

    // Clicking the clip indicator clears it.
    click(&mut ui, &mut app, "mix-master-volume-clip");
    assert!(
        ui.rect("mix-master-volume-clip").is_none(),
        "clicking clip indicator clears sticky clip"
    );
}

#[test]
fn alt_click_exclusive_solo_works_across_parts_buses_and_console_channels() {
    let mut ui = kontra_ui::ui();
    let mut app = multi_mic_session();
    app.parts[0].solo = true;
    app.parts[0].mixer.strips[0].solo = true;
    app.console.channels[0].solo = true;
    settle(&mut ui, &mut app);

    let alt = Mods {
        alt: true,
        ..Mods::default()
    };

    // Exclusive solo on Part 1 clears Part 0 and solos Part 1.
    let part_actions = click_with_mods(&mut ui, &mut app, "mix-1-sm-solo", alt);
    assert!(!app.parts[0].solo && app.parts[1].solo);
    assert!(part_actions.contains(&Action::Solo(0, false)));
    assert!(part_actions.contains(&Action::Solo(1, true)));

    // Exclusive solo on Bus 1 clears Bus 0 and solos Bus 1.
    let bus_actions = click_with_mods(&mut ui, &mut app, "mix-0-bus-1-solo", alt);
    assert!(!app.parts[0].mixer.strips[0].solo && app.parts[0].mixer.strips[1].solo);
    assert!(bus_actions.contains(&Action::BusSolo {
        part: 0,
        bus: 0,
        solo: false,
    }));
    assert!(bus_actions.contains(&Action::BusSolo {
        part: 0,
        bus: 1,
        solo: true,
    }));

    // Exclusive solo on Console Ch 2 clears Ch 1 and solos Ch 2.
    let ch_actions = click_with_mods(&mut ui, &mut app, "mix-ch-1-solo", alt);
    assert!(!app.console.channels[0].solo && app.console.channels[1].solo);
    assert!(ch_actions.contains(&Action::ConsoleSolo {
        channel: 0,
        solo: false,
    }));
    assert!(ch_actions.contains(&Action::ConsoleSolo {
        channel: 1,
        solo: true,
    }));
}

#[test]
fn pre_post_send_tooltip_and_shift_fine_fader_drag() {
    let mut ui = kontra_ui::ui();
    let mut app = multi_mic_session();
    settle(&mut ui, &mut app);

    let hover_tip = |ui: &mut morf::Ui, app: &mut App, id: &str| {
        let r = ui.rect(id)?;
        let mut tip = None;
        for _ in 0..3 {
            let (_, _, t) = frame_at(
                ui,
                app,
                Size::new(900., 600.),
                Input {
                    pointer: PointerInput {
                        pos: Some(pt(r.x + r.w * 0.5, r.y + r.h * 0.5)),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                0.5,
            );
            tip = t;
        }
        tip
    };

    let post_tip = hover_tip(&mut ui, &mut app, "mix-0-bus-1-send-0").unwrap_or_default();
    let pre_tip = hover_tip(&mut ui, &mut app, "mix-0-bus-1-send-1").unwrap_or_default();
    assert!(
        post_tip.contains("Post-fader"),
        "post-fader send tooltip missing mode: {post_tip:?}"
    );
    assert!(
        pre_tip.contains("Pre-fader"),
        "pre-fader send tooltip missing mode: {pre_tip:?}"
    );

    // Drag Master fader by 24 px with normal vs Shift fine-drag sensitivity.
    let drag_delta = |ui: &mut morf::Ui, app: &mut App, mods: Mods| -> f64 {
        app.master = 0.0;
        settle(ui, app);
        let r = ui.rect("mix-master-volume").expect("master fader");
        let cx = r.x + r.w * 0.5;
        let y0 = r.y + r.h * 0.4;
        for (y, down, pressed, released) in [
            (y0, Buttons::PRIMARY, Some(Button::Primary), None),
            (y0 + 12.0, Buttons::PRIMARY, None, None),
            (y0 + 24.0, Buttons::PRIMARY, None, None),
            (y0 + 24.0, Buttons::default(), None, Some(Button::Primary)),
        ] {
            frame(
                ui,
                app,
                Input {
                    pointer: PointerInput {
                        pos: Some(pt(cx, y)),
                        down,
                        pressed,
                        released,
                        mods,
                    },
                    ..Default::default()
                },
            );
        }
        app.master.abs()
    };

    let coarse = drag_delta(&mut ui, &mut app, Mods::default());
    let fine = drag_delta(
        &mut ui,
        &mut app,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert!(coarse > 2.0, "normal drag should move fader, got {coarse}");
    assert!(
        fine > 0.0 && fine < coarse * 0.5,
        "Shift fine drag ({fine}) should be substantially finer than normal drag ({coarse})"
    );
}

#[test]
fn all_six_mixer_strip_kinds_resolve_to_neutral_panel_plane() {
    let mut app = multi_mic_session();
    app.view.browser_hidden = true;
    app.view.mixer_height = 360.0;
    let t = Look::GRAPHITE.kit();
    let mut bench = Bench::new((1280.0, 800.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    for _ in 0..4 {
        bench.frame(Input::default(), &mut |ui| {
            kontra_ui::app::view(ui, &mut app).el
        });
    }

    let px = bench.render(1.0);
    let panel = Plane::Panel.color(&t).to_srgb_rgba8();
    let bar = part_color(0).to_srgb_rgba8();
    let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);

    let six_kinds = [
        ("Instrument", "mix-0-strip", "mix-0-volume", true),
        ("Main", "mix-0-bus-0-strip", "mix-0-bus-0-volume", true),
        ("Bus", "mix-0-bus-1-strip", "mix-0-bus-1-volume", true),
        ("Aux", "mix-0-bus-3-strip", "mix-0-bus-3-volume", true),
        ("Rack", "mix-0-bus-4-strip", "mix-0-bus-4-volume", true),
        ("Master", "mix-master", "mix-master-volume", false),
    ];

    let first_strip = bench.rect(six_kinds[0].1);
    for (kind, strip_id, vol_id, has_part_bar) in six_kinds {
        let strip_r = bench.rect(strip_id);
        let vol_r = bench.rect(vol_id);
        assert!(
            (strip_r.y - first_strip.y).abs() <= 0.5 && (strip_r.h - first_strip.h).abs() <= 0.5,
            "{kind} strip ({strip_r:?}) must align top & height with Instrument ({first_strip:?})"
        );
        // Sample the neutral Panel face cleanly inside the strip beside the fader well.
        let sample_x = strip_r.x + 3.0;
        let sample_y = vol_r.y + vol_r.h * 0.5;
        let got = pixel(&px, sample_x, sample_y);
        assert!(
            close(got, panel),
            "{kind} ({strip_id}) face at ({sample_x:.1}, {sample_y:.1}) is {got:?}, expected neutral Plane::Panel {panel:?}"
        );
        if has_part_bar {
            let bar_px = pixel(&px, strip_r.x + strip_r.w * 0.5, strip_r.y + 1.5);
            assert!(
                close(bar_px, bar),
                "{kind} ({strip_id}) top bar is {bar_px:?}, expected part_color(0) {bar:?}"
            );
        }
    }
}

#[test]
fn mixer_drops_trailing_seam_before_master_and_syncs_strip_scope() {
    let mut bench = Bench::new((1280.0, 820.0));
    let mut app = multi_mic_session();
    let mut build = |ui: &mut morf::Ui| kontra_ui::app::view(ui, &mut app).el;
    bench.frame(Input::default(), &mut build);
    bench.frame(Input::default(), &mut build);

    // Master strip is at right edge and immediately follows the `ui::across` divider.
    let master_r = bench.rect("mix-master");
    let last_r = bench.rect("mix-ch-0-strip");
    assert!(
        last_r.x + last_r.w <= master_r.x + 0.5,
        "last strip {last_r:?} must not overlap master {master_r:?}"
    );

    // Clicking a patch bus strip ("Kick", bus 1) syncs `editor_selection.scope` and `active_rack`.
    let title_pos = morf_kit::testing::centre(bench.rect("mix-0-bus-1-title"));
    bench.click(title_pos, &mut build);
    bench.frame(Input::default(), &mut build);
    assert_eq!(
        app.view.editor_selection.active_rack,
        kontra_protocol::edit::EditorRack::Bus(1)
    );
    assert_eq!(
        app.view.editor_selection.scope,
        kontra_protocol::edit::EditScope::Bus { part: 0, bus: 1 }
    );
}
