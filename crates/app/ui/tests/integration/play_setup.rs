//! Integration and visual-contract tests for Wave 12 Lane W12-1:
//! - Play view (`sound.rs`): breathable layout at `1000×700` & `1280×820`, horizontal `A H D S R`,
//!   searchable `ui::effect_picker`, duplicate-kind slot preservation (no dedup bug), and slot-8
//!   full guard (never overwrites slot 7).
//! - Edit → Setup (`signal_flow.rs`): left-to-right `SOURCE & AMP → GROUP FX → OUTPUT` flow,
//!   reusable `mixer::strip`, `ParamKind::Level` left-to-right fill, `mod_link::target` badges &
//!   click-to-connect, searchable `+ Add effect`, and breathable `4 px` gutters between param wells.

use kontra_design::Look;
use kontra_design::ui::{Plane, bar_fill};
use kontra_protocol::edit::{
    EditOp, EditScope, EditorEffectSlot, EditorParam, EditorPillar, EditorRack,
};
use kontra_ui::app::{self, Action, App, Envelope, Filter, Part, PartTab, Sound, Zone};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre, pixel};

use crate::snapshot;

const VIEWPORTS: [(f32, f32); 2] = [(1000.0, 700.0), (1280.0, 820.0)];

fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2)
}

fn maybe_save_shot(px: &morf::Pixmap, name: &str) {
    let Ok(dir) = std::env::var("KONTRA_PLAY_SETUP_SHOTS") else {
        return;
    };
    let path = std::path::PathBuf::from(dir).join(name);
    if let Ok(file) = std::fs::File::create(path) {
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), px.width(), px.height());
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        if let Ok(mut w) = enc.write_header() {
            let _ = w.write_image_data(px.data());
        }
    }
}

fn play_app() -> App {
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.parts.push(Part {
        name: "Strings".into(),
        open: true,
        tab: PartTab::Sound,
        articulations: vec![
            ("Sustain".into(), Some(24)),
            ("Spiccato".into(), Some(26)),
            ("Marcato".into(), Some(28)),
        ],
        groups: vec!["Strings Legato".into(), "Strings Spiccato".into()],
        zones: vec![Zone {
            group: 0,
            sample: "Violin_C3.wav".into(),
            keys: (36, 84),
            velocities: (1, 127),
            root: 60,
            ..Zone::default()
        }],
        sounds: vec![
            Sound {
                envelope: Some(Envelope {
                    attack: 0.04,
                    hold: 0.01,
                    decay: 0.35,
                    sustain: 0.75,
                    release: 0.5,
                }),
                filters: vec![Filter {
                    hz: 2400.0,
                    q: 1.2,
                    poles: 4,
                    ..Filter::default()
                }],
                ..Sound::default()
            },
            Sound {
                envelope: Some(Envelope {
                    attack: 0.01,
                    hold: 0.0,
                    decay: 0.15,
                    sustain: 0.5,
                    release: 0.25,
                }),
                ..Sound::default()
            },
        ],
        editor: Some(snapshot::sample_snapshot()),
        ..Part::default()
    });
    app
}

fn setup_app() -> App {
    let mut app = App::default();
    app.view.browser_hidden = true;
    app.view.keys_hidden = true;
    app.parts.push(Part {
        name: "Mega Synth".into(),
        open: true,
        tab: PartTab::Editor,
        editor: Some(snapshot::sample_snapshot()),
        ..Part::default()
    });
    app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
    app.view.editor_selection.pillar = EditorPillar::SignalFlow;
    app
}

fn pump(bench: &mut Bench, app: &mut App, input: Input) -> Vec<Action> {
    let mut actions = Vec::new();
    bench.frame(input, &mut |ui| {
        let resp = app::view(ui, app);
        actions.extend(resp.changed);
        resp.el
    });
    actions
}

fn settle(bench: &mut Bench, app: &mut App) {
    for _ in 0..4 {
        let _ = pump(bench, app, Input::default());
    }
}

fn click_id(bench: &mut Bench, app: &mut App, id: &str) -> Vec<Action> {
    let at = centre(bench.rect(id));
    let mut out = Vec::new();
    bench.hover(at, &mut |ui| {
        let resp = app::view(ui, app);
        out.extend(resp.changed);
        resp.el
    });
    bench.press(at, &mut |ui| {
        let resp = app::view(ui, app);
        out.extend(resp.changed);
        resp.el
    });
    bench.release(at, &mut |ui| {
        let resp = app::view(ui, app);
        out.extend(resp.changed);
        resp.el
    });
    out
}

fn assert_rect_valid_in_viewport(r: Rect, size: (f32, f32), label: &str) {
    assert!(
        r.x.is_finite() && r.y.is_finite() && r.w.is_finite() && r.h.is_finite(),
        "{label} at {size:?} has non-finite geometry: {r:?}"
    );
    assert!(
        r.w > 0.0 && r.h > 0.0,
        "{label} at {size:?} collapsed: {r:?}"
    );
    assert!(
        r.x >= -0.5 && r.x + r.w <= size.0 + 0.5,
        "{label} at {size:?} overflows viewport horizontally: {r:?}"
    );
}

#[test]
fn play_view_renders_cleanly_at_both_viewports_with_horizontal_ahdsr_and_breathable_fields() {
    for size in VIEWPORTS {
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = play_app();
        settle(&mut bench, &mut app);

        for id in [
            "part-0-stage-macro-0",
            "part-0-art-0",
            "part-0-envelope",
            "part-0-envelope-Attack",
            "part-0-envelope-Sustain",
            "part-0-envelope-Release",
            "part-0-response",
            "part-0-response-Frequency",
            "part-0-play-vol",
            "part-0-play-pan",
            "part-0-play-tune",
            "part-0-play-fx-add",
            "part-0-play-mapping-bar",
        ] {
            let r = bench.rect(id);
            assert_rect_valid_in_viewport(r, size, id);
        }

        // Horizontal A H D S R row sits BELOW the envelope curve, never in a vertical left rail.
        let env = bench.rect("part-0-envelope");
        let a = bench.rect("part-0-envelope-Attack");
        let r = bench.rect("part-0-envelope-Release");
        assert!(
            a.y >= env.y + env.h - 0.5,
            "{size:?}: Attack ({a:?}) must sit below envelope graph ({env:?})"
        );
        assert!(
            r.x > a.x,
            "{size:?}: Release ({r:?}) must stand right of Attack ({a:?})"
        );

        // Old hardcoded quick-add buttons are completely gone.
        assert!(bench.ui.rect("part-0-stage-add-fx-filter").is_none());
        assert!(bench.ui.rect("part-0-stage-add-fx-eq").is_none());
        assert!(bench.ui.rect("part-0-stage-add-fx-reverb").is_none());

        let px = bench.render(1.0);
        assert!(px.width() > 0 && px.height() > 0);
        maybe_save_shot(
            &px,
            &format!("play-{}x{}.png", size.0 as u32, size.1 as u32),
        );
    }
}

#[test]
fn play_view_effect_picker_adds_effects_and_tracks_duplicate_kinds_and_slot_8_full_guard() {
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = play_app();

    // Bug Fix #1: Add TWO "Solid EQ" slots to the same Group(0) rack — BOTH must appear!
    if let Some(ed) = app.parts[0].editor.as_mut() {
        ed.effects = vec![
            EditorEffectSlot {
                rack: EditorRack::Group(0),
                slot: 0,
                kind: "Solid EQ".into(),
                empty: false,
                bypassed: false,
                params: vec![EditorParam {
                    id: 0,
                    name: "Low Gain".into(),
                    norm: 0.6,
                    default_norm: 0.5,
                    display: "+2.0 dB".into(),
                    pinned: false,
                    ..EditorParam::default()
                }],
                ..EditorEffectSlot::default()
            },
            EditorEffectSlot {
                rack: EditorRack::Group(0),
                slot: 1,
                kind: "Solid EQ".into(),
                empty: false,
                bypassed: false,
                params: vec![EditorParam {
                    id: 0,
                    name: "High Gain".into(),
                    norm: 0.7,
                    default_norm: 0.5,
                    display: "+4.0 dB".into(),
                    pinned: false,
                    ..EditorParam::default()
                }],
                ..EditorEffectSlot::default()
            },
        ];
    }
    settle(&mut bench, &mut app);

    let eq0 = bench.rect("part-0-play-fx-grp-0");
    let eq1 = bench.rect("part-0-play-fx-grp-1");
    assert!(
        eq1.x > eq0.x + eq0.w,
        "2nd Solid EQ ({eq1:?}) must render distinctly beside 1st Solid EQ ({eq0:?})"
    );

    // Clicking the 2nd EQ expands its inline drawer and Bypass targets slot 1 specifically.
    let _ = click_id(&mut bench, &mut app, "part-0-play-fx-grp-1");
    settle(&mut bench, &mut app);
    let acts = click_id(&mut bench, &mut app, "part-0-play-fx-sel-byp");
    assert!(
        acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::SetEffectBypass {
                    slot: 1,
                    bypassed: true,
                    ..
                },
                ..
            }
        )),
        "Bypass in 2nd EQ drawer must target slot 1: {acts:?}"
    );

    // Clicking `+` opens searchable effect_picker; typing "comp" + Enter inserts into slot 2!
    let _ = click_id(&mut bench, &mut app, "part-0-play-fx-add");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("part-0-play-fx-add-popup").is_some(),
        "clicking + must open ui::effect_picker popup"
    );
    let _ = pump(
        &mut bench,
        &mut app,
        Input {
            text: "comp".into(),
            ..Default::default()
        },
    );
    let insert_acts = pump(
        &mut bench,
        &mut app,
        Input {
            keys: vec![KeyPress {
                key: Key::Enter,
                mods: Mods::default(),
            }],
            ..Default::default()
        },
    );
    assert!(
        insert_acts.iter().any(|a| matches!(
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
        "typing comp + Enter must insert Compressor into first free slot (2): {insert_acts:?}"
    );

    // Bug Fix #2: Fill all 8 slots (0..8) in Group(0) — `+` must disable and NEVER overwrite slot 7!
    if let Some(ed) = app.parts[0].editor.as_mut() {
        ed.effects = (0..8u8)
            .map(|slot| EditorEffectSlot {
                rack: EditorRack::Group(0),
                slot,
                kind: format!("FX {slot}"),
                empty: false,
                bypassed: false,
                params: Vec::new(),
                ..EditorEffectSlot::default()
            })
            .collect();
    }
    settle(&mut bench, &mut app);
    let full_acts = click_id(&mut bench, &mut app, "part-0-play-fx-add");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("part-0-play-fx-add-popup").is_none(),
        "when all 8 slots are occupied, + must stay disabled and not open picker"
    );
    assert!(
        !full_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                op: EditOp::InsertEffect { .. },
                ..
            }
        )),
        "slot-8 full must never emit InsertEffect overwriting slot 7"
    );
}

#[test]
fn setup_view_three_stage_flow_reusable_output_strip_level_fill_and_mod_link() {
    let t = Look::GRAPHITE.kit();
    let fill_rgba = bar_fill(&t).to_srgb_rgba8();
    let well_rgba = Plane::Well.color(&t).to_srgb_rgba8();
    let panel_rgba = Plane::Panel.color(&t).to_srgb_rgba8();

    for size in VIEWPORTS {
        let mut bench = Bench::new(size);
        Look::GRAPHITE.sync(&mut bench.ui);
        let mut app = setup_app();
        // Set group Volume to -24 dB (halfway from -60 to +12 dB -> 50% fill from left edge!)
        if let Some(ed) = app.parts[0].editor.as_mut() {
            ed.groups[0].volume_db = -24.0;
        }
        settle(&mut bench, &mut app);

        // 3-Stage left-to-right order: SOURCE & AMP -> GROUP FX -> OUTPUT
        let vol = bench.rect("ed-0-sf-grp-0-vol");
        let pan = bench.rect("ed-0-sf-grp-0-pan");
        let fx0 = bench.rect("ed-0-sf-grpfx-0-slot-0");
        let out_strip = bench.rect("ed-0-sf-out-bus-0-strip");
        let out_solo = bench.rect("ed-0-sf-out-bus-0-solo");
        let out_mute = bench.rect("ed-0-sf-out-bus-0-mute");

        for (lbl, r) in [
            ("vol", vol),
            ("pan", pan),
            ("fx0", fx0),
            ("out_strip", out_strip),
            ("out_solo", out_solo),
            ("out_mute", out_mute),
        ] {
            assert_rect_valid_in_viewport(r, size, lbl);
        }
        assert!(
            vol.x + vol.w < fx0.x,
            "{size:?}: Source & Amp ({vol:?}) must sit left of Group FX ({fx0:?})"
        );
        assert!(
            fx0.x + fx0.w < out_strip.x,
            "{size:?}: Group FX ({fx0:?}) must sit left of Output strip ({out_strip:?})"
        );
        assert!(
            out_solo.x < out_mute.x,
            "{size:?}: Output strip Solo ({out_solo:?}) must stand left of Mute ({out_mute:?})"
        );

        // Zero touching black brick walls: `ui::fields` separates vol and pan by a >=3px Panel gutter.
        let px = bench.render(1.0);
        maybe_save_shot(
            &px,
            &format!("setup-{}x{}.png", size.0 as u32, size.1 as u32),
        );
        if (vol.y - pan.y).abs() < 1.0 {
            let gutter = pan.x - (vol.x + vol.w);
            assert!(
                gutter >= 3.5,
                "{size:?}: vol and pan must have breathable gutter, got {gutter}"
            );
            let mid_x = vol.x + vol.w + gutter * 0.5;
            let mid_y = vol.y + vol.h * 0.5;
            assert!(
                close(pixel(&px, mid_x, mid_y), panel_rgba),
                "{size:?}: gutter between param wells must show Plane::Panel"
            );
        }

        // ParamKind::Level on Volume (-24 dB = 50% of -60..+12 dB) fills from LEFT edge in bar fill
        // and leaves Well plane on the right (never bipolar from center).
        let left_px = pixel(&px, vol.x + 2.0, vol.y + 2.0);
        let right_px = pixel(&px, vol.x + vol.w - 2.0, vol.y + 2.0);
        assert!(
            close(left_px, fill_rgba),
            "{size:?}: ParamKind::Level Volume must fill from left edge in bar fill ({fill_rgba:?}), got {left_px:?}"
        );
        assert!(
            close(right_px, well_rgba),
            "{size:?}: ParamKind::Level Volume unfilled right edge must be Well ({well_rgba:?}), got {right_px:?}"
        );

        // Existing route LFO 1 -> Cutoff paints a right-edge depth badge via `mod_link::target`.
        assert!(
            bench.ui.rect("ed-0-sf-grpfx-0-s-0-p-0-mod-mod-0").is_some(),
            "{size:?}: modulated Cutoff must render mod_link right-edge depth badge"
        );
    }

    // Interactive checks on Setup at 1280×820:
    let mut bench = Bench::new((1280.0, 820.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut app = setup_app();
    settle(&mut bench, &mut app);

    // 1. Clicking Mute on reusable Output strip emits EditOp::SetBusMute.
    let mute_acts = click_id(&mut bench, &mut app, "ed-0-sf-out-bus-0-mute");
    assert!(
        mute_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::SetBusMute {
                    bus: 0,
                    muted: true
                },
                ..
            }
        )),
        "Output strip Mute must emit SetBusMute: {mute_acts:?}"
    );

    // 2. Clicking a modulator source (`Velocity`) then clicking Volume target connects via `mod_link`.
    let _ = click_id(&mut bench, &mut app, "ed-0-sf-modsrc-0-1");
    settle(&mut bench, &mut app);
    let mod_acts = click_id(&mut bench, &mut app, "ed-0-sf-grp-0-vol-mod");
    assert!(
        mod_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::AddModRoute {
                    group: 0,
                    source,
                    target,
                    ..
                },
                ..
            } if source == "Velocity" && target == "Volume"
        )),
        "arming Velocity and clicking Volume must emit AddModRoute via mod_link: {mod_acts:?}"
    );

    // 3. Clicking `+` in Group FX opens searchable `ui::effect_picker` and inserts into slot 1.
    let _ = click_id(&mut bench, &mut app, "ed-0-sf-fx-add");
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-sf-fx-add-popup").is_some(),
        "Group FX + button must open ui::effect_picker"
    );
    let _ = pump(
        &mut bench,
        &mut app,
        Input {
            text: "delay".into(),
            ..Default::default()
        },
    );
    let fx_acts = pump(
        &mut bench,
        &mut app,
        Input {
            keys: vec![KeyPress {
                key: Key::Enter,
                mods: Mods::default(),
            }],
            ..Default::default()
        },
    );
    assert!(
        fx_acts.iter().any(|a| matches!(
            a,
            Action::Edit {
                part: 0,
                op: EditOp::InsertEffect {
                    slot: 1,
                    effect_kind,
                    ..
                },
                ..
            } if effect_kind == "Delay"
        )),
        "Group FX searchable picker must emit InsertEffect for Delay into slot 1: {fx_acts:?}"
    );

    // 4. With zero group effects, Stage 2 renders ZERO empty placeholder slots.
    if let Some(ed) = app.parts[0].editor.as_mut() {
        ed.effects.clear();
    }
    settle(&mut bench, &mut app);
    assert!(
        bench.ui.rect("ed-0-sf-grpfx-0-slot-0").is_none(),
        "empty Group FX lane must not render empty placeholder slots"
    );
}
