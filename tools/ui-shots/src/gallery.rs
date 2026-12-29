//! Headless full-app MORF 2 screenshot gallery exporter (`ui-shots --app <out-dir>`).
//!
//! Renders eight crisp, settled full-application frames via `kontra_ui::app::view`
//! and `morf::SoftwareRenderer`:
//! 1. `01-browser-rack.png` — Browser sidebar + Rack with loaded multi-format parts
//! 2. `02-editor-signal-flow.png` — Mega-Patcher Editor Workbench (Signal Flow + Tree)
//! 3. `03-editor-mapping-wave.png` — Mega-Patcher Editor Workbench (Map & Wave + peaks)
//! 4. `04-editor-modulation.png` — Mega-Patcher Editor Workbench (Modulation studio + MPE)
//! 5. `05-console-mixer.png` — Unified MORF 2 Console Mixer with multi-mic strips & FX
//! 6. `06-editor-fx-buses.png` — Mega-Patcher Editor Workbench (FX Chain & Buses)
//! 7. `07-editor-macros.png` — Mega-Patcher Editor Workbench (Macros & Host Parameters)
//! 8. `08-editor-scripts.png` — Mega-Patcher Editor Workbench (Scripts & Diagnostics)

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use kontra_engine::ir;
use kontra_host::browser::Browser;
use kontra_host::kinds;
use kontra_host::rack::Rack;
use kontra_stream::{Store, StoreConfig};
use kontra_ui::app::{
    self, App, Build, Envelope, Format, Library, LibraryFolder, Part, PartTab, Protection, Sound,
    Stats, Zone,
};
use morf::prelude::{Button, Buttons, Input, PointerInput, Size, Ui, Vec2};

/// Default logical viewport width for `--app` gallery renders.
pub const DEFAULT_WIDTH: u16 = 1280;
/// Default logical viewport height for `--app` gallery renders.
pub const DEFAULT_HEIGHT: u16 = 820;
/// Default pixel scale (`1` or `2`) for `--app` gallery renders.
pub const DEFAULT_SCALE: f32 = 2.0;

fn libraries_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("KONTRA_LIBRARIES_DIR").map(std::path::PathBuf::from)
}
const SCAN_TIMEOUT: Duration = Duration::from_secs(6);
const SETTLE_FRAMES: usize = 3;

/// Options for the full-app headless gallery render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GalleryOptions {
    pub width: u16,
    pub height: u16,
    pub scale: f32,
}

impl Default for GalleryOptions {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            scale: DEFAULT_SCALE,
        }
    }
}

/// Summary of one exported gallery frame.
#[derive(Clone, Debug)]
pub struct ShotSummary {
    pub file: PathBuf,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub distinct_colors: usize,
}

/// Renders all eight full-app views into `out_dir` and verifies every PNG is non-blank.
pub fn render_gallery(
    out_dir: &Path,
    opts: GalleryOptions,
) -> Result<Vec<ShotSummary>, Box<dyn std::error::Error>> {
    std::fs::create_dir_all(out_dir)?;
    let mut app = build_demo_app(opts.width)?;
    let mut summaries = Vec::with_capacity(8);

    // 1. Main Browser sidebar open + Rack with loaded parts & header.
    {
        let mut ui = kontra_ui::ui();
        app.view.browser_hidden = false;
        app.view.mixer_open = false;
        app.view.keyboard_hidden = false;
        if let Some(p) = app.parts.first_mut() {
            p.open = true;
            p.tab = PartTab::Sound;
        }
        let file = out_dir.join("01-browser-rack.png");
        summaries.push(render_shot(&mut ui, &mut app, opts, &file)?);
    }

    // 2, 3, 4, 6, 7, 8. Mega-Patcher Editor Workbench tabs.
    let (fx_summary, macros_summary, scripts_summary) = {
        let mut ui = kontra_ui::ui();
        app.view.browser_hidden = true;
        app.view.mixer_open = false;
        app.view.keyboard_hidden = true;
        if let Some(p) = app.parts.first_mut() {
            p.open = true;
            p.tab = PartTab::Editor;
        }
        let file = out_dir.join("02-editor-signal-flow.png");
        summaries.push(render_shot(&mut ui, &mut app, opts, &file)?);

        // 6. Mega-Patcher Editor Workbench — FX & Buses inspector via "Mix FX" button in Sound.
        click_widget(&mut ui, &mut app, opts, "ed-0-sf-fx-open-rack")?;
        let file = out_dir.join("06-editor-fx-buses.png");
        let fx_summary = render_shot(&mut ui, &mut app, opts, &file)?;
        if !any_rect_present(
            &ui,
            &[
                "ed-0-fxc-scope",
                "ed-0-fxc-rack",
                "ed-0-fxc-bus-add",
                "ed-0-fxc-scroll",
            ],
        ) {
            return Err("FX & Buses tab did not activate (no `ed-0-fxc-*` sentinel found)".into());
        }

        // 3. Mega-Patcher Editor Workbench — Map & Wave tab (tab index 0 in 4-tool strip).
        click_widget(&mut ui, &mut app, opts, "ed-0-tabs:0")?;
        let file = out_dir.join("03-editor-mapping-wave.png");
        summaries.push(render_shot(&mut ui, &mut app, opts, &file)?);
        if ui.rect("ed-0-map-grid").is_none() {
            return Err("Map & Wave tab did not activate (`ed-0-map-grid` missing)".into());
        }

        // 4. Mega-Patcher Editor Workbench — Modulation tab (tab index 2 in 4-tool strip).
        click_widget(&mut ui, &mut app, opts, "ed-0-tabs:2")?;
        let file = out_dir.join("04-editor-modulation.png");
        summaries.push(render_shot(&mut ui, &mut app, opts, &file)?);
        if !any_rect_present(
            &ui,
            &[
                "ed-0-mod-src-pill-0",
                "ed-0-mod-patchbay",
                "ed-0-mod-canvas",
                "ed-0-mod-dock",
                "ed-0-mod-lfo-add",
                "ed-0-mod-routes-scroll",
                "ed-0-mod-shaper-curve",
                "ed-0-mod-matrix",
            ],
        ) {
            return Err("Modulation tab did not activate (no `ed-0-mod-*` sentinel found)".into());
        }

        // 7. Mega-Patcher Editor Workbench — Macro precision editor & bindings inside Mod.
        click_widget(&mut ui, &mut app, opts, "ed-0-mod-chip-macro-0")?;
        let file = out_dir.join("07-editor-macros.png");
        let macros_summary = render_shot(&mut ui, &mut app, opts, &file)?;
        for sentinel in [
            "ed-0-mod-macro-val-0",
            "ed-0-macro-bind-tgt",
            "ed-0-macro-bind-add",
        ] {
            if ui.rect(sentinel).is_none() {
                return Err(format!(
                    "Macro editor inside Mod did not activate (missing `{sentinel}`)"
                )
                .into());
            }
        }

        // 8. Mega-Patcher Editor Workbench — Scripts tab (tab index 3 in 4-tool strip).
        click_widget(&mut ui, &mut app, opts, "ed-0-tabs:3")?;
        let file = out_dir.join("08-editor-scripts.png");
        let scripts_summary = render_shot(&mut ui, &mut app, opts, &file)?;
        if !any_rect_present(&ui, &["ed-0-scr-slots", "ed-0-scr-new", "ed-0-scr-0-src"]) {
            return Err("Scripts tab did not activate (no `ed-0-scr-*` sentinel found)".into());
        }

        (fx_summary, macros_summary, scripts_summary)
    };

    // 5. Unified MORF 2 Console Mixer open with multi-mic strips, meters & FX bays.
    {
        let mut ui = kontra_ui::ui();
        app.view.browser_hidden = true;
        app.view.mixer_open = true;
        app.view.mixer_height = f64::from(opts.height) * 0.56;
        app.view.keyboard_hidden = false;
        if let Some(p) = app.parts.first_mut() {
            p.open = false;
            p.tab = PartTab::Sound;
            p.mixer_expanded = true;
        }
        let file = out_dir.join("05-console-mixer.png");
        summaries.push(render_shot(&mut ui, &mut app, opts, &file)?);
    }

    summaries.push(fx_summary);
    summaries.push(macros_summary);
    summaries.push(scripts_summary);

    Ok(summaries)
}

fn any_rect_present(ui: &Ui, ids: &[&str]) -> bool {
    ids.iter().any(|id| ui.rect(*id).is_some())
}

fn render_shot(
    ui: &mut Ui,
    app: &mut App,
    opts: GalleryOptions,
    file: &Path,
) -> Result<ShotSummary, Box<dyn std::error::Error>> {
    let logical = Size::new(f32::from(opts.width), f32::from(opts.height));
    for _ in 0..SETTLE_FRAMES {
        step_frame(ui, app, logical, Input::default());
    }
    let px_w = ((f32::from(opts.width) * opts.scale).round().max(1.0)) as u32;
    let px_h = ((f32::from(opts.height) * opts.scale).round().max(1.0)) as u32;
    let rgba = paint_scaled(ui, px_w, px_h, opts.scale);
    let distinct_colors = verify_non_blank(&rgba, file)?;
    save_png(file, px_w, px_h, &rgba)?;
    println!(
        "{{\"mode\":\"app\",\"shot\":{:?},\"width\":{px_w},\"height\":{px_h},\"scale\":{},\"distinct_colors\":{distinct_colors}}}",
        file, opts.scale
    );
    Ok(ShotSummary {
        file: file.to_path_buf(),
        pixel_width: px_w,
        pixel_height: px_h,
        distinct_colors,
    })
}

fn step_frame(ui: &mut Ui, app: &mut App, logical: Size, input: Input) {
    ui.begin_frame(input, logical, 1.0 / 60.0);
    let r = app::view(ui, app);
    let _ = ui.end_frame(r.el);
}

fn click_widget(
    ui: &mut Ui,
    app: &mut App,
    opts: GalleryOptions,
    id: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let logical = Size::new(f32::from(opts.width), f32::from(opts.height));
    let rect = ui
        .rect(id)
        .ok_or_else(|| format!("widget id `{id}` not laid out before click"))?;
    let center = Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
    for (down, pressed, released) in [
        (Buttons::PRIMARY, Some(Button::Primary), None),
        (Buttons::default(), None, Some(Button::Primary)),
    ] {
        let input = Input {
            pointer: PointerInput {
                pos: Some(center),
                down,
                pressed,
                released,
                ..Default::default()
            },
            ..Default::default()
        };
        step_frame(ui, app, logical, input);
    }
    step_frame(ui, app, logical, Input::default());
    Ok(())
}

fn paint_scaled(ui: &Ui, px_w: u32, px_h: u32, scale: f32) -> Vec<u8> {
    let mut px = morf::Pixmap::new(px_w, px_h);
    morf::SoftwareRenderer::new(px_w, px_h).render_scene_scaled(ui.scene(), scale, &mut px);
    px.data().to_vec()
}

/// Checks that the rendered RGBA buffer is non-empty and visually non-uniform.
pub fn verify_non_blank(rgba: &[u8], file: &Path) -> Result<usize, Box<dyn std::error::Error>> {
    if rgba.len() < 4 {
        return Err(format!("rendered image {} is empty", file.display()).into());
    }
    let mut seen = std::collections::HashSet::with_capacity(64);
    for &[r, g, b, a] in rgba.as_chunks::<4>().0.iter().step_by(19) {
        let quantized = ((u32::from(r) >> 3) << 15)
            | ((u32::from(g) >> 3) << 10)
            | ((u32::from(b) >> 3) << 5)
            | (u32::from(a) >> 3);
        seen.insert(quantized);
        if seen.len() >= 64 {
            break;
        }
    }
    if seen.len() < 8 {
        return Err(format!(
            "rendered image {} looks blank/uniform (only {} quantized colors)",
            file.display(),
            seen.len()
        )
        .into());
    }
    Ok(seen.len())
}

pub fn save_png(
    file: &Path,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let mut png = png::Encoder::new(std::io::BufWriter::new(std::fs::File::create(file)?), w, h);
    png.set_color(png::ColorType::Rgba);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()?.write_image_data(rgba)?;
    Ok(())
}

/// Builds a richly populated `App` backed by a real `Rack` + `EditorSnapshot` +
/// `ConsoleMixer` and either live-scanned `KONTRA_LIBRARIES_DIR` or a rich
/// multi-format fallback catalog.
fn build_demo_app(width: u16) -> Result<App, Box<dyn std::error::Error>> {
    let store = Store::new(StoreConfig::DEFAULT)?;
    let (mut rack, _audio) = Rack::new(48_000, store, 512);
    rack.load_ir(0, demo_strings_ir(), None)?;
    rack.load_ir(1, demo_brass_ir(), None)?;
    rack.load_ir(2, demo_piano_ir(), None)?;

    let primary_editor = rack.editor_snapshot(0).unwrap_or_default();

    let primary_mixer = rack
        .parts()
        .first()
        .and_then(Option::as_ref)
        .map(|p| p.mixer.model().clone())
        .unwrap_or_default();
    let brass_mixer = rack
        .parts()
        .get(1)
        .and_then(Option::as_ref)
        .map(|p| p.mixer.model().clone())
        .unwrap_or_default();
    let piano_mixer = rack
        .parts()
        .get(2)
        .and_then(Option::as_ref)
        .map(|p| p.mixer.model().clone())
        .unwrap_or_default();

    let libraries = scan_or_mock_libraries();
    let selected_lib = libraries
        .iter()
        .position(|l| {
            l.name.contains("Dolce") && !l.presets.is_empty() && !l.protection.is_protected()
        })
        .or_else(|| {
            libraries
                .iter()
                .position(|l| !l.presets.is_empty() && !l.protection.is_protected())
        })
        .unwrap_or(0);

    let mut strings_part = Part {
        name: "Dolce — Ensemble Sustained".into(),
        library: "Audio Imperia Dolce".into(),
        preset: Some(0),
        channel: 1,
        output: 1,
        volume: -1.8,
        pan: -0.06,
        tune: 0.0,
        level: vec![
            [0.68, 0.64],
            [0.62, 0.59],
            [0.54, 0.58],
            [0.41, 0.44],
            [0.32, 0.35],
        ],
        articulations: vec![
            ("Sustained".into(), Some(24)),
            ("Con Sordino".into(), Some(25)),
            ("Spiccato".into(), Some(26)),
            ("Pizzicato".into(), Some(27)),
            ("Tremolo".into(), Some(28)),
        ],
        articulation: 0,
        default_articulation: 0,
        keys: vec![(36, 96)],
        groups: vec![
            "1st Violins Sus".into(),
            "2nd Violins Sus".into(),
            "Violas Con Sord".into(),
            "Celli & Basses".into(),
        ],
        zones: vec![
            Zone {
                group: 0,
                sample: "Dolce_Vln1_Sus_pp_C4.ncw".into(),
                keys: (55, 88),
                velocities: (1, 48),
                root: 60,
                ..Zone::default()
            },
            Zone {
                group: 0,
                sample: "Dolce_Vln1_Sus_mf_G4.ncw".into(),
                keys: (55, 88),
                velocities: (49, 96),
                root: 67,
                ..Zone::default()
            },
            Zone {
                group: 0,
                sample: "Dolce_Vln1_Sus_ff_C5.ncw".into(),
                keys: (55, 88),
                velocities: (97, 127),
                root: 72,
                ..Zone::default()
            },
        ],
        sounds: vec![
            Sound {
                envelope: Some(Envelope {
                    attack: 0.042,
                    hold: 0.008,
                    decay: 0.38,
                    sustain: 0.78,
                    release: 0.62,
                }),
                effects: vec!["LP Filter".into(), "Tape Saturator".into()],
                mods: vec![
                    ("LFO 1".into(), "Pitch".into(), "+24%".into()),
                    (
                        "Mod Wheel (CC1)".into(),
                        "Filter Cutoff".into(),
                        "+78%".into(),
                    ),
                ],
                ..Sound::default()
            },
            Sound {
                envelope: Some(Envelope {
                    attack: 0.055,
                    hold: 0.010,
                    decay: 0.42,
                    sustain: 0.74,
                    release: 0.68,
                }),
                ..Sound::default()
            },
        ],
        scripts: vec!["Legato Engine".into(), "Mic Blend Router".into()],
        mixer: primary_mixer,
        mixer_expanded: true,
        open: true,
        tab: PartTab::Sound,
        editor: Some(primary_editor),
        ..Part::default()
    };
    enrich_editor_snapshot_on_part(&mut strings_part);

    let brass_part = Part {
        name: "Afflatus — 2 Horns Legato".into(),
        library: "Afflatus Chapter II Brass".into(),
        preset: Some(1),
        channel: 2,
        output: 2,
        volume: -3.2,
        pan: 0.14,
        level: vec![[0.52, 0.56], [0.49, 0.51], [0.38, 0.40]],
        articulations: vec![
            ("Legato".into(), Some(24)),
            ("Marcato".into(), Some(25)),
            ("Staccato".into(), Some(26)),
        ],
        keys: vec![(41, 79)],
        groups: vec!["Horns Close".into(), "Horns Tree".into()],
        mixer: brass_mixer,
        open: false,
        tab: PartTab::Sound,
        ..Part::default()
    };

    let piano_part = Part {
        name: "Una Corda — Felt Piano".into(),
        library: "Una Corda Library".into(),
        preset: Some(0),
        channel: 3,
        output: 3,
        volume: -2.5,
        pan: -0.02,
        level: vec![[0.44, 0.46], [0.42, 0.45]],
        keys: vec![(21, 108)],
        groups: vec!["Felt Close".into(), "Felt Room".into()],
        mixer: piano_mixer,
        open: false,
        tab: PartTab::Sound,
        ..Part::default()
    };

    let mut channel_levels = [[0.0; 2]; 16];
    for (slot, lvl) in [
        (0usize, [0.68, 0.64]),
        (1, [0.52, 0.56]),
        (2, [0.44, 0.46]),
        (3, [0.36, 0.39]),
    ] {
        if let Some(dst) = channel_levels.get_mut(slot) {
            *dst = lvl;
        }
    }

    let mut app = App {
        libraries,
        recent: vec![(selected_lib, 0)],
        parts: vec![strings_part, brass_part, piano_part],
        stats: Stats {
            cpu: 0.14,
            peak: 0.22,
            voices: 18,
            ram_mb: 412,
            samples_mb: 348,
            disk_mbs: 4.8,
            cache_mb: 128,
        },
        master: -0.5,
        level: 0.72,
        master_level: [0.74, 0.71],
        channel_levels,
        bpm: 118.0,
        bpm_text: "118.0".into(),
        bpm_editable: true,
        width: f64::from(width),
        folders: vec![LibraryFolder {
            path: libraries_dir()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "/Libraries".into()),
            auto: false,
            status: "Indexed · multi-format".into(),
            hint: None,
            problem: false,
            ..LibraryFolder::default()
        }],
        build: Build {
            version: "0.7.0",
            revision: "wave4-gallery",
            built: "2026-12-25",
            target: "x86_64-unknown-linux-gnu",
            formats: "CLAP · VST3 · Standalone",
            changelog: "",
        },
        ..App::default()
    };
    app.view.library = Some(selected_lib);
    app.view.picked = Some((selected_lib, 0));
    app.view.split = 0.48;
    app.view.scale = 100;
    populate_console(&mut rack, &mut app);
    Ok(app)
}

fn demo_effect(name: &str, at: ir::RackAt) -> Option<ir::Effect> {
    kinds::unit(name, at).or_else(|| {
        kinds::all()
            .iter()
            .find(|k| {
                k.name
                    .to_ascii_lowercase()
                    .contains(&name.to_ascii_lowercase())
            })
            .map(|k| k.effect.clone())
    })
}

fn demo_sample(name: &str, frames: u64) -> ir::Sample {
    ir::Sample {
        name: name.into(),
        file: PathBuf::from(format!("/samples/{name}")),
        offset: 0,
        len: None,
        channels: 2,
        frames,
        rate: 48_000,
        keystream: None,
        raw: None,
    }
}

fn demo_strings_ir() -> ir::Instrument {
    let sample_specs = [
        (
            "Dolce_Vln1_Sus_pp_C4.ncw",
            0usize,
            55u8,
            88u8,
            1u8,
            48u8,
            60u8,
        ),
        ("Dolce_Vln1_Sus_mf_G4.ncw", 0, 55, 88, 49, 96, 67),
        ("Dolce_Vln1_Sus_ff_C5.ncw", 0, 55, 88, 97, 127, 72),
        ("Dolce_Vln1_High_mf_E5.ncw", 0, 72, 96, 32, 110, 76),
        ("Dolce_Vln2_Sus_pp_G3.ncw", 1, 50, 81, 1, 64, 55),
        ("Dolce_Vln2_Sus_ff_D4.ncw", 1, 50, 81, 65, 127, 62),
        ("Dolce_Vla_Sord_mf_C3.ncw", 2, 43, 74, 1, 127, 48),
        ("Dolce_Cello_Sus_mf_C2.ncw", 3, 36, 64, 1, 76, 36),
        ("Dolce_Cello_Sus_ff_G2.ncw", 3, 36, 64, 77, 127, 43),
    ];

    let samples: Vec<ir::Sample> = sample_specs
        .iter()
        .map(|(name, ..)| demo_sample(name, 192_000))
        .collect();

    let group_defs = [
        ("1st Violins Sus", 1usize, -1.2f32, -0.22f32),
        ("2nd Violins Sus", 1, -2.0, 0.12),
        ("Violas Con Sord", 2, -2.4, 0.18),
        ("Celli & Basses", 2, -0.8, 0.28),
    ];

    let mut groups: Vec<ir::Group> = group_defs
        .iter()
        .enumerate()
        .map(|(gi, (name, bus, vol, pan))| {
            let mut g = ir::Group {
                name: (*name).into(),
                volume_db: *vol,
                pan: *pan,
                bus: *bus,
                envelope: ir::Envelope {
                    attack: 0.042,
                    hold: 0.008,
                    decay: 0.38,
                    sustain: 0.78,
                    release: 0.62,
                    ..ir::Envelope::GATE
                },
                lfos: vec![
                    ir::Lfo {
                        wave: ir::Wave::Sine,
                        rate: ir::Rate::Hz(4.8),
                        phase: 0.0,
                        fade_ms: 180.0,
                        clock: ir::Clock::Voice,
                    },
                    ir::Lfo {
                        wave: ir::Wave::Triangle,
                        rate: ir::Rate::Hz(0.35),
                        phase: 0.25,
                        fade_ms: 60.0,
                        clock: ir::Clock::Free,
                    },
                ],
                inserts: vec![
                    demo_effect("Filter", ir::RackAt::Group(gi as u32)).map(|mut fx| {
                        if let ir::EffectKind::Filter(f) = &mut fx.kind {
                            f.hz = 4_200.0;
                        }
                        fx
                    }),
                    demo_effect("Tape", ir::RackAt::Group(gi as u32)),
                    demo_effect("EQ", ir::RackAt::Group(gi as u32)),
                ],
                ..ir::Group::DEFAULT
            };
            g.mods.push(ir::Mod {
                name: "Vibrato".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 0.24),
            });
            g
        })
        .collect();

    for (idx, &(_, grp, klo, khi, vlo, vhi, root)) in sample_specs.iter().enumerate() {
        if let Some(g) = groups.get_mut(grp) {
            g.zones.push(ir::Zone {
                id: idx as u32,
                sample: idx,
                keys: klo..=khi,
                velocities: vlo..=vhi,
                velocity_fade: (10, 10),
                key_fade: (3, 3),
                crossfades: Vec::new(),
                root,
                tune: 0.0,
                volume_db: 0.0,
                pan: 0.0,
                start: 0,
                end: 192_000,
                start_mod: 0,
                loops: vec![ir::Loop {
                    start: 48_000,
                    end: 168_000,
                    crossfade: 4_800,
                    count: 0,
                    alternating: false,
                    until_release: false,
                    tune_ratio: 1.0,
                }],
                one_shot: false,
                reverse: false,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            });
        }
    }

    let mut main_bus = ir::Bus::new("Main Mix");
    main_bus.volume_db = -1.2;
    main_bus.inserts = vec![
        demo_effect("EQ", ir::RackAt::MainBus),
        demo_effect("Compressor", ir::RackAt::MainBus),
    ];

    let mut close_bus = ir::Bus::new("Close Mics");
    close_bus.volume_db = -1.8;
    close_bus.pan = -0.10;
    close_bus.sends = vec![ir::BusSend {
        bus: 3,
        level: 0.35,
        post_fader: true,
        pan: 0.0,
        pre_fx: false,
    }];
    close_bus.inserts = vec![demo_effect("Tape", ir::RackAt::Bus(0))];

    let mut decca_bus = ir::Bus::new("Decca Tree");
    decca_bus.volume_db = -2.6;
    decca_bus.pan = 0.08;
    decca_bus.sends = vec![ir::BusSend {
        bus: 3,
        level: 0.55,
        post_fader: true,
        pan: 0.0,
        pre_fx: false,
    }];
    decca_bus.inserts = vec![demo_effect("Compressor", ir::RackAt::Bus(1))];

    let mut hall_bus = ir::Bus::new("Hall Aux");
    hall_bus.volume_db = -6.0;
    hall_bus.inserts = vec![
        demo_effect("Reverb", ir::RackAt::Bus(2)),
        demo_effect("Chorus", ir::RackAt::Bus(2)),
    ];

    ir::Instrument {
        name: "Dolce — Ensemble Sustained".into(),
        samples,
        groups,
        buses: vec![main_bus, close_bus, decca_bus, hall_bus],
        voices: 64,
        inserts: vec![
            demo_effect("EQ", ir::RackAt::Inserts),
            demo_effect("Compressor", ir::RackAt::Inserts),
            demo_effect("Tape", ir::RackAt::Inserts),
        ],
        sends: vec![
            demo_effect("Reverb", ir::RackAt::Sends),
            demo_effect("Delay", ir::RackAt::Sends),
        ],
        main: vec![demo_effect("Limiter", ir::RackAt::Main)],
        ..ir::Instrument::DEFAULT
    }
}

fn demo_brass_ir() -> ir::Instrument {
    let mut main_bus = ir::Bus::new("Main");
    main_bus.volume_db = -2.4;
    let mut close_bus = ir::Bus::new("Close");
    close_bus.volume_db = -3.0;
    close_bus.inserts = vec![demo_effect("EQ", ir::RackAt::Bus(0))];
    ir::Instrument {
        name: "Afflatus — 2 Horns Legato".into(),
        samples: vec![demo_sample("Horns_Leg_mf_F3.ncw", 144_000)],
        groups: vec![ir::Group {
            name: "Horns Legato".into(),
            bus: 1,
            ..ir::Group::DEFAULT
        }],
        buses: vec![main_bus, close_bus],
        ..ir::Instrument::DEFAULT
    }
}

fn demo_piano_ir() -> ir::Instrument {
    let mut main_bus = ir::Bus::new("Main");
    main_bus.volume_db = -1.5;
    main_bus.inserts = vec![demo_effect("Reverb", ir::RackAt::MainBus)];
    ir::Instrument {
        name: "Una Corda — Felt Piano".into(),
        samples: vec![demo_sample("UnaCorda_Felt_C4.ncw", 240_000)],
        groups: vec![ir::Group {
            name: "Felt Close".into(),
            bus: 0,
            ..ir::Group::DEFAULT
        }],
        buses: vec![main_bus],
        ..ir::Instrument::DEFAULT
    }
}

/// Generates a realistic bowed-string waveform peak envelope (`256` bins).
pub fn synthetic_waveform_peaks(bins: usize, seed: f32) -> Arc<[[f32; 2]]> {
    let denom = bins.max(1) as f32;
    let peaks: Vec<[f32; 2]> = (0..bins)
        .map(|i| {
            let t = i as f32 / denom;
            let attack = (t / 0.14).min(1.0);
            let decay = if t > 0.72 {
                ((1.0 - t) / 0.28).max(0.08)
            } else {
                1.0
            };
            let swell = 0.72 + 0.24 * (t * std::f32::consts::TAU * 1.5 + seed).sin();
            let harmonic = 0.78
                + 0.14 * (t * 47.0 + seed * 2.1).sin().abs()
                + 0.08 * (t * 113.0 + seed * 3.7).cos().abs();
            let hi = (attack * decay * swell * harmonic).clamp(0.04, 0.96);
            [-0.85 * hi, hi]
        })
        .collect();
    Arc::from(peaks)
}

/// Populates realistic telemetry, modulation cables, macros, scripts, and
/// waveform peaks onto the `EditorSnapshot` returned by `Rack::editor_snapshot`.
#[allow(clippy::too_many_lines)]
fn enrich_editor_snapshot_on_part(part: &mut Part) {
    let Some(snap) = part.editor.as_mut() else {
        return;
    };
    snap.library_name = "Audio Imperia Dolce".into();
    snap.format_tag = "Kontakt".into();
    snap.active_voices = 18;
    snap.instrument_volume_db = -1.8;
    snap.instrument_pan = -0.04;
    snap.instrument_tune_semitones = 0.0;
    snap.can_undo = true;
    snap.undo_label = "Filter Cutoff".into();
    snap.can_redo = true;
    snap.redo_label = "Bus Send".into();
    snap.delta_count = 5;
    snap.override_count = 3;
    snap.ram_bytes = 412 * 1024 * 1024;
    snap.disk_bytes = 1_840 * 1024 * 1024;
    snap.mpe_curve = [0.0, 0.18, 0.46, 0.80, 1.0];

    let zone_specs = [
        (
            "Dolce_Vln1_Sus_pp_C4.ncw",
            0usize,
            55u8,
            71u8,
            1u8,
            48u8,
            60u8,
        ),
        ("Dolce_Vln1_Sus_mf_G4.ncw", 0, 55, 76, 49, 96, 67),
        ("Dolce_Vln1_Sus_ff_C5.ncw", 0, 55, 84, 97, 127, 72),
        ("Dolce_Vln1_High_mf_E5.ncw", 0, 72, 96, 1, 96, 76),
        ("Dolce_Vln1_High_ff_A5.ncw", 0, 80, 96, 97, 127, 81),
        ("Dolce_Vln2_Sus_pp_G3.ncw", 1, 50, 81, 1, 64, 55),
        ("Dolce_Vln2_Sus_ff_D4.ncw", 1, 50, 81, 65, 127, 62),
        ("Dolce_Vla_Sord_mf_C3.ncw", 2, 43, 74, 1, 127, 48),
        ("Dolce_Cello_Sus_mf_C2.ncw", 3, 36, 64, 1, 76, 36),
        ("Dolce_Cello_Sus_ff_G2.ncw", 3, 36, 64, 77, 127, 43),
    ];
    snap.zones.clear();
    for (zi, &(sample_name, grp, klo, khi, vlo, vhi, root)) in zone_specs.iter().enumerate() {
        snap.zones.push(Default::default());
        if let Some(zone) = snap.zones.last_mut() {
            zone.group = grp;
            zone.index = zi;
            zone.sample_name = sample_name.into();
            zone.key_lo = klo;
            zone.key_hi = khi;
            zone.vel_lo = vlo;
            zone.vel_hi = vhi;
            zone.root = root;
            zone.start = 0;
            zone.end = 192_000;
            zone.loop_start = 48_000;
            zone.loop_end = 168_000;
            zone.loop_crossfade = 4_800;
            zone.crossfade = (3, 3, 12, 12);
            zone.slices = vec![0, 48_000, 96_000, 144_000];
            zone.peaks = synthetic_waveform_peaks(256, (zi as f32) * 0.65);
        }
    }

    for (gi, grp) in snap.groups.iter_mut().enumerate() {
        grp.zone_count = snap.zones.iter().filter(|z| z.group == gi).count();
        grp.source_mode = "DFD Sampler".into();
        grp.active_voices = [8u16, 4, 3, 3].get(gi).copied().unwrap_or(2);
        grp.fired_last_note = gi == 0;
        grp.ram_bytes = (120 - (gi as u64) * 18) * 1024 * 1024;
        grp.start_rule_summary = if gi == 0 {
            "KS C1 (Sustained)".into()
        } else {
            "Always".into()
        };
    }

    // Exact MOD_SOURCES / MOD_TARGETS names so `cable_overlay` draws live colored cables!
    snap.mod_routes.clear();
    let routes = [
        ("LFO 1", "Pitch", 0.24f32, false, false),
        ("Mod Wheel (CC1)", "Filter Cutoff", 0.78, false, false),
        ("Velocity", "Volume", 0.65, false, false),
        ("LFO 2", "Pan", -0.32, false, false),
        ("Aftertouch", "LFO Rate", 0.48, false, true),
        ("MPE Slide (CC74)", "Filter Resonance", 0.55, false, false),
    ];
    for (idx, &(src, tgt, depth, bypassed, script_driven)) in routes.iter().enumerate() {
        snap.mod_routes.push(Default::default());
        if let Some(r) = snap.mod_routes.last_mut() {
            r.index = idx;
            r.group = 0;
            r.source = src.into();
            r.target = tgt.into();
            r.depth = depth;
            r.bypassed = bypassed;
            r.script_driven = script_driven;
        }
    }

    snap.macros.clear();
    let macros = [
        (
            "Dynamics",
            0.72f32,
            0.50f32,
            "group.0.filter.cutoff",
            0.25f32,
            0.95f32,
        ),
        ("Expression", 0.84, 0.75, "inst.volume_db", -18.0, 0.0),
        ("Vibrato", 0.42, 0.20, "group.0.lfo.0.depth", 0.0, 0.65),
        ("Hall Space", 0.58, 0.35, "bus.2.send.0", -24.0, -2.0),
    ];
    for (idx, &(name, val, def, target, min, max)) in macros.iter().enumerate() {
        snap.macros.push(Default::default());
        if let Some(m) = snap.macros.last_mut() {
            m.index = idx;
            m.name = name.into();
            m.value = val;
            m.default_value = def;
            m.bindings.push(Default::default());
            if let Some(b) = m.bindings.last_mut() {
                b.target_id = target.into();
                b.min = min;
                b.max = max;
            }
        }
    }

    snap.scripts.clear();
    let scripts = [
        (
            0u8,
            "Legato Engine",
            "KSP",
            1_420u32,
            18.4f32,
            "on note\n  if ($PLAYED_NOTES > 1)\n    fade_out($LAST_ID, 38000, 1)\n  end if\nend on",
        ),
        (
            1,
            "Mic Blend Router",
            "Luau",
            312,
            6.2,
            "function onController(cc, val)\n  if cc == 1 then setBusGain(1, val / 127) end\nend",
        ),
    ];
    for &(slot, name, lang, runs, cpu_us, source) in &scripts {
        snap.scripts.push(Default::default());
        if let Some(s) = snap.scripts.last_mut() {
            s.slot = slot;
            s.name = name.into();
            s.language = lang.into();
            s.runs = runs;
            s.cpu_us = cpu_us;
            s.source = source.into();
            s.last_message = "Ready · 0 faults".into();
        }
    }
}

fn populate_console(rack: &mut Rack, app: &mut App) {
    for _ in 0..3 {
        let _ = rack.add_console_channel();
    }
    let mut console = rack.console_mixer();
    let specs = [
        (
            0usize,
            "Strings Bus",
            -1.4f32,
            -0.05f32,
            ["Solid EQ", "Compressor", "Tape"],
        ),
        (1, "Brass Bus", -3.2, 0.12, ["Solid EQ", "Limiter", ""]),
        (2, "Keys Bus", -2.5, -0.04, ["Tape", "Chorus", ""]),
        (3, "Hall Return", -5.8, 0.0, ["Reverb", "Solid EQ", ""]),
    ];
    for (idx, name, vol, pan, fx_names) in specs {
        if let Some(ch) = console.channels.get_mut(idx) {
            ch.visible = true;
            ch.name = name.into();
            ch.volume_db = vol;
            ch.pan = pan;
            ch.inserts.clear();
            for (slot_i, fx) in fx_names.iter().enumerate() {
                if fx.is_empty() {
                    continue;
                }
                ch.inserts.push(Default::default());
                if let Some(slot) = ch.inserts.last_mut() {
                    slot.slot = slot_i as u8;
                    slot.name = (*fx).into();
                    slot.empty = false;
                }
            }
            // Trailing vacant slot so the "+ Insert" row renders.
            let next_slot = ch.inserts.len() as u8;
            ch.inserts.push(Default::default());
            if let Some(slot) = ch.inserts.last_mut() {
                slot.slot = next_slot;
                slot.empty = true;
            }
        }
    }
    console.master.name = "Master".into();
    console.master.volume_db = -0.5;
    console.master.inserts.clear();
    for (slot_i, fx) in ["Solid EQ", "Compressor", "Limiter"].iter().enumerate() {
        console.master.inserts.push(Default::default());
        if let Some(slot) = console.master.inserts.last_mut() {
            slot.slot = slot_i as u8;
            slot.name = (*fx).into();
            slot.empty = false;
        }
    }
    let next_master = console.master.inserts.len() as u8;
    console.master.inserts.push(Default::default());
    if let Some(slot) = console.master.inserts.last_mut() {
        slot.slot = next_master;
        slot.empty = true;
    }
    app.console = console;
}

fn scan_or_mock_libraries() -> Vec<Library> {
    if let Some(root) = libraries_dir()
        && root.is_dir()
    {
        let scanned = scan_real_libraries(&root);
        if !scanned.is_empty() {
            return scanned;
        }
    }
    mock_libraries()
}

fn scan_real_libraries(root: &Path) -> Vec<Library> {
    let mut browser = Browser::open(None, None);
    browser.add_root(root.to_path_buf());
    let start = Instant::now();
    while start.elapsed() < SCAN_TIMEOUT {
        let _ = browser.poll();
        if !browser.scanning() && !browser.catalog.libraries.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = browser.poll();
    browser.cancel();

    browser
        .catalog
        .libraries
        .iter()
        .map(|l| {
            let fmt_name = format!("{:?}", l.format);
            let format = map_library_format(fmt_name.as_str());
            let prot_dbg = format!("{:?}", l.protection);
            let protection = if prot_dbg.starts_with("Protected") {
                Protection::Protected {
                    system: "PACE / iLok".into(),
                    detail: "Encrypted bank requires vendor license".into(),
                }
            } else {
                Protection::Open
            };
            let presets: Vec<String> = l
                .presets
                .iter()
                .take(48)
                .map(|p| {
                    let rel = p.strip_prefix(&l.dir).unwrap_or(p).with_extension("");
                    rel.to_string_lossy().into_owned()
                })
                .collect();
            Library {
                name: l.name.clone(),
                format,
                protection,
                presets,
                starred: l.name.contains("Dolce") || l.name.contains("Areia"),
                offline: l.offline.clone(),
                ..Library::default()
            }
        })
        .collect()
}

fn map_library_format(debug_name: &str) -> Format {
    match debug_name {
        "Kontra" | "Native" => Format::Kontra,
        "Sfz" => Format::Sfz,
        "Sf2" => Format::Sf2,
        "DecentSampler" => Format::DecentSampler,
        "Hydrogen" => Format::Hydrogen,
        "Samples" => Format::Samples,
        "Kontakt" => Format::Kontakt,
        "Uvi" => Format::Uvi,
        "Toontrack" => Format::Toontrack,
        "Ample" => Format::Ample,
        _ => Format::Kontakt,
    }
}

fn mock_libraries() -> Vec<Library> {
    vec![
        Library {
            name: "Audio Imperia Dolce".into(),
            format: Format::Kontakt,
            presets: vec![
                "06 Ensemble Patches/Dolce - 01 Ensemble - Sustained".into(),
                "06 Ensemble Patches/Dolce - 02 Ensemble - Sustained Con Sordino".into(),
                "06 Ensemble Patches/Dolce - 04 Ensemble - Spiccato".into(),
                "06 Ensemble Patches/Dolce - 07 Ensemble - Pizzicato".into(),
                "01 7 1st Violins/1st Violins - Legato".into(),
                "04 3 Celli/Celli - Sustained".into(),
            ],
            starred: true,
            favorites: vec![0, 1],
            ..Library::default()
        },
        Library {
            name: "Afflatus Chapter II Brass".into(),
            format: Format::Kontakt,
            presets: vec![
                "1. Ensembles/2 Horns Legato".into(),
                "1. Ensembles/2 Horns Marcato".into(),
                "1. Ensembles/Bass Trombone Cimbasso Tuba KS".into(),
            ],
            starred: true,
            ..Library::default()
        },
        Library {
            name: "Una Corda Library".into(),
            format: Format::Kontakt,
            presets: vec![
                "Instruments/Una Corda Felt".into(),
                "Instruments/Una Corda Cotton".into(),
                "Instruments/Una Corda Pure".into(),
            ],
            ..Library::default()
        },
        Library {
            name: "Augmented Orchestra".into(),
            format: Format::Uvi,
            presets: vec![
                "Strings/Hybrid Swell".into(),
                "Brass/Warm Analog Choir".into(),
                "Keys/Glass Marimba".into(),
            ],
            ..Library::default()
        },
        Library {
            name: "VWinds — Flutes".into(),
            format: Format::Uvi,
            protection: Protection::Protected {
                system: "PACE / iLok".into(),
                detail: "Encrypted UFS bank".into(),
            },
            ..Library::default()
        },
        Library {
            name: "Superior Drummer 3".into(),
            format: Format::Toontrack,
            presets: vec![
                "Core Library/Clean Studio Kit".into(),
                "Core Library/Tight Indie Room".into(),
            ],
            ..Library::default()
        },
        Library {
            name: "VCSL Orchestral (SFZ)".into(),
            format: Format::Kontakt,
            presets: vec![
                "Strings/Violin Section".into(),
                "Woodwinds/Concert Flute".into(),
                "Percussion/Concert Timpani".into(),
            ],
            ..Library::default()
        },
        Library {
            name: "Ample Guitar M".into(),
            format: Format::Kontakt,
            presets: vec![
                "Acoustic/Martin D-41 Pick".into(),
                "Acoustic/Fingerstyle".into(),
            ],
            ..Library::default()
        },
        Library {
            name: "KONTRA Studio Grand".into(),
            format: Format::Kontakt,
            presets: vec!["Concert/Warm Hall".into(), "Intimate/Close Felt".into()],
            starred: true,
            ..Library::default()
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_peaks_have_musical_dynamic_range() {
        let peaks = synthetic_waveform_peaks(256, 0.0);
        assert_eq!(peaks.len(), 256);
        let min = peaks.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
        let max = peaks.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max - min > 0.4,
            "peaks should have real envelope variation: min={min}, max={max}"
        );
    }

    #[test]
    fn verify_non_blank_rejects_uniform_and_accepts_gradient() {
        let uniform = vec![24u8; 64 * 64 * 4];
        assert!(verify_non_blank(&uniform, Path::new("blank.png")).is_err());

        let mut gradient = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64u8 {
            for x in 0..64u8 {
                gradient.extend_from_slice(&[x.saturating_mul(4), y.saturating_mul(4), 120, 255]);
            }
        }
        let distinct = verify_non_blank(&gradient, Path::new("grad.png"));
        assert!(distinct.is_ok());
    }

    #[test]
    fn map_library_format_maps_all_known_formats() {
        let cases = [
            ("Kontra", Format::Kontra),
            ("Native", Format::Kontra),
            ("Sfz", Format::Sfz),
            ("Sf2", Format::Sf2),
            ("DecentSampler", Format::DecentSampler),
            ("Hydrogen", Format::Hydrogen),
            ("Samples", Format::Samples),
            ("Kontakt", Format::Kontakt),
            ("Uvi", Format::Uvi),
            ("Toontrack", Format::Toontrack),
            ("Ample", Format::Ample),
        ];
        for (name, expected) in cases {
            assert_eq!(map_library_format(name), expected, "format {name}");
        }
    }

    #[test]
    fn render_gallery_produces_eight_distinct_non_blank_pngs()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir =
            std::env::temp_dir().join(format!("ui-shots-gallery-test-{}", std::process::id()));
        let opts = GalleryOptions {
            width: 1280,
            height: 820,
            scale: 1.0,
        };
        let res = render_gallery(&dir, opts);
        let summaries = match res {
            Ok(s) => s,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        assert_eq!(summaries.len(), 8);
        let expected_files = [
            "01-browser-rack.png",
            "02-editor-signal-flow.png",
            "03-editor-mapping-wave.png",
            "04-editor-modulation.png",
            "05-console-mixer.png",
            "06-editor-fx-buses.png",
            "07-editor-macros.png",
            "08-editor-scripts.png",
        ];
        let mut digests = std::collections::HashSet::new();
        for (s, expected) in summaries.iter().zip(expected_files) {
            assert_eq!(
                s.file.file_name().and_then(|f| f.to_str()),
                Some(expected),
                "unexpected gallery filename"
            );
            assert!(s.file.exists(), "missing {}", s.file.display());
            assert_eq!(s.pixel_width, 1280);
            assert_eq!(s.pixel_height, 820);
            assert!(s.distinct_colors >= 8);
            let bytes = std::fs::read(&s.file)?;
            assert!(
                bytes.len() > 2_000,
                "PNG suspiciously tiny: {}",
                s.file.display()
            );
            digests.insert(bytes);
        }
        assert_eq!(
            digests.len(),
            8,
            "all 8 gallery shots must be visually distinct"
        );
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn demo_strings_group_filter_uses_musical_cutoff() {
        let inst = demo_strings_ir();
        let fx = inst.groups[0].inserts[0]
            .as_ref()
            .expect("group 0 insert 0 is Filter");
        match &fx.kind {
            ir::EffectKind::Filter(f) => {
                assert!(
                    (f.hz - 4_200.0).abs() < 1e-3,
                    "02-editor-signal-flow demo Filter cutoff must be 4.2 kHz, got {} Hz",
                    f.hz
                );
            }
            other => panic!("expected Filter in group 0 insert 0, got {other:?}"),
        }
    }
}
