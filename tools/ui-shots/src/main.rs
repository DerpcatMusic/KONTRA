//! Draws each instrument's Original view headless, the way the editor will,
//! and says what it cost: first frame, settled, paint, idle, RAM. Saves the
//! settled page as `<out>/<name>-<slot>.png`, and the face before any control
//! moves as `<out>/<name>-<slot>-initial.png`. `UI_SHOTS_SCALE` sets the zoom,
//! `UI_SHOTS_LOOK=kontra` the KONTRA look.
//! With `--app` and instruments, each page is also drawn inside an open part
//! of the rack as `<out>/<name>-<slot>-app.png`.
//! With `--app <out-dir>` and no instruments, renders the full-app MORF 2
//! gallery (Browser+Rack, Editor Signal Flow, Map & Wave, Modulation, Console Mixer):
//! `cargo run --release -p ui-shots -- --app <out-dir> [--scale 1|2] [--width 1280] [--height 820]`
//! `cargo run --release -p ui-shots -- [--press <control>] [--app] <out dir> <instrument>...`

mod gallery;

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kontra_engine::Engine;
use kontra_host::ui::lua::Page as _;
use kontra_host::ui::{Library, Live};
use kontra_stream::{Store, StoreConfig};
use kontra_ui::{Pictures, view};
use kontra_ui_model::{Kind, PageRef, Presentation, WidgetRef};
use morf::prelude::{Input, Size, Ui};

#[derive(Debug, PartialEq)]
struct CliArgs {
    press: Option<String>,
    app: bool,
    scale_override: Option<f64>,
    gallery: gallery::GalleryOptions,
    out: PathBuf,
    instruments: Vec<PathBuf>,
}

fn parse_args<I>(iter: I) -> Result<CliArgs, Box<dyn std::error::Error>>
where
    I: IntoIterator<Item = OsString>,
{
    let mut press = None;
    let mut app = false;
    let mut scale_override = None;
    let mut opts = gallery::GalleryOptions::default();
    let mut positional: Vec<OsString> = Vec::new();
    let mut it = iter.into_iter();
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--press") => {
                let name = it.next().ok_or("--press requires a control name")?;
                press = Some(name.to_string_lossy().into_owned());
            }
            Some("--app") => {
                app = true;
            }
            Some("--scale") => {
                let raw = it.next().ok_or("--scale requires a number (1 or 2)")?;
                let val: f32 = raw
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("invalid --scale `{}`: {e}", raw.to_string_lossy()))?;
                if !(val.is_finite() && val > 0.0) {
                    return Err("--scale must be positive".into());
                }
                opts.scale = val;
                scale_override = Some(f64::from(val));
            }
            Some("--width") => {
                let raw = it.next().ok_or("--width requires a pixel width")?;
                let val: u16 = raw
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("invalid --width `{}`: {e}", raw.to_string_lossy()))?;
                if val < 320 {
                    return Err("--width must be at least 320".into());
                }
                opts.width = val;
            }
            Some("--height") => {
                let raw = it.next().ok_or("--height requires a pixel height")?;
                let val: u16 = raw
                    .to_string_lossy()
                    .parse()
                    .map_err(|e| format!("invalid --height `{}`: {e}", raw.to_string_lossy()))?;
                if val < 240 {
                    return Err("--height must be at least 240".into());
                }
                opts.height = val;
            }
            _ => positional.push(arg),
        }
    }
    let mut pos = positional.into_iter();
    let out = PathBuf::from(pos.next().ok_or(
        "usage: ui-shots --app <out-dir> [--scale 1|2] [--width 1280] [--height 820] | ui-shots [--press <control>] [--app] <out-dir> <instrument>...",
    )?);
    let instruments: Vec<PathBuf> = pos.map(PathBuf::from).collect();
    Ok(CliArgs {
        press,
        app,
        scale_override,
        gallery: opts,
        out,
        instruments,
    })
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let cli = parse_args(std::env::args_os().skip(1))?;
    if cli.app && cli.instruments.is_empty() {
        let summaries = gallery::render_gallery(&cli.out, cli.gallery)?;
        eprintln!(
            "ui-shots --app: wrote {} screenshots to {}",
            summaries.len(),
            cli.out.display()
        );
        for s in &summaries {
            eprintln!(
                "  {} ({}x{}, {}+ colors)",
                s.file.display(),
                s.pixel_width,
                s.pixel_height,
                s.distinct_colors
            );
        }
        return Ok(());
    }
    let press = cli.press;
    let app = cli.app.then_some(());
    let shot_scale = cli.scale_override.unwrap_or_else(scale);
    let out = cli.out;
    std::fs::create_dir_all(&out)?;
    let total_instruments = cli.instruments.len();
    let mut written_pngs = 0usize;
    for path in cli.instruments {
        let t = Instant::now();
        let mut store = Store::new(StoreConfig::DEFAULT)?;
        let loaded = kontra_host::instrument::load(&path, 48_000, &mut store)?;
        let mut engine = Engine::new(Arc::new(loaded.plan), store.client(), 48_000);
        let load = t.elapsed();
        let mut block = vec![[0f32; 2]; 512];
        let mut instrument_shots = 0usize;
        for (slot, page) in loaded.pages.iter().enumerate() {
            if let Some(page) = page {
                instrument_shots += lua_page(
                    &out,
                    &path,
                    &loaded.name,
                    page,
                    slot as u8,
                    &mut engine,
                    app.is_some(),
                    shot_scale,
                )?;
            }
        }
        for (slot, face) in loaded.faces.iter().enumerate() {
            let Some(face) = face else { continue };
            let slot = slot as u8;
            let t = Instant::now();
            let library = RefCell::new(Library::open(&path));
            let meta = |p: &str| library.borrow_mut().meta(p);
            let mut live = Live::new(face, slot, &engine, &meta)?;
            let all = 0..live.tree.widgets.len();
            kontra_ui::layout::resolve(&mut live.tree, all);
            // What a settled editor shows: listeners run in the first blocks.
            for _ in 0..10 {
                engine.process(&mut block, &[]);
                let changed = live.refresh(face, slot, &engine, &meta);
                kontra_ui::layout::resolve(&mut live.tree, changed.widgets.iter().map(|w| w.0));
            }
            let tree_ms = t.elapsed();
            let Some(p) = live.tree.pages.first() else {
                continue;
            };
            let scale = shot_scale;
            let (w, h) = (
                (p.size.width * scale).ceil() as u16,
                (p.shown_height() * scale).ceil() as u16,
            );
            let start = Instant::now();
            // The worker opens the library itself: the first frame waits on nothing.
            let (reader, library) = (path.clone(), std::sync::Mutex::new(None));
            let mut pictures = Pictures::new(Box::new(move |p: &str| {
                let mut library = library.lock().ok()?;
                library
                    .get_or_insert_with(|| Library::open(&reader))
                    .read(p)
            }));
            let mut ui = kontra_ui::ui();
            let frame = |ui: &mut Ui, pictures: &mut Pictures, live: &Live| {
                let (el, built) = view::page_as(
                    ui,
                    0,
                    &live.tree,
                    PageRef(0),
                    pictures,
                    (scale, &[]),
                    look(),
                );
                ui.frame(
                    el,
                    Some(Size::new(f32::from(w), f32::from(h))),
                    Input::default(),
                    1. / 60.,
                )
                .map(|_| built)
                .map_err(|e| format!("{e:?}"))
            };
            frame(&mut ui, &mut pictures, &live)?;
            let first = (start.elapsed(), pictures.pending());
            while pictures.pending() > 0 {
                if pictures.poll() {
                    frame(&mut ui, &mut pictures, &live)?;
                } else {
                    std::thread::sleep(Duration::from_micros(500));
                }
            }
            frame(&mut ui, &mut pictures, &live)?;
            let settled = start.elapsed();
            // An idle editor tick: the engine runs, the view asks what
            // changed and frames only when something did.
            let (mut idle, mut idle_built, mut idle_frames) = (Vec::new(), 0, 0);
            for _ in 0..60 {
                engine.process(&mut block, &[]);
                let t = Instant::now();
                let changed = live.refresh(face, slot, &engine, &meta);
                if pictures.poll() || !changed.is_empty() {
                    kontra_ui::layout::resolve(&mut live.tree, changed.widgets.iter().map(|w| w.0));
                    idle_built += frame(&mut ui, &mut pictures, &live)?;
                    idle_frames += 1;
                }
                idle.push(t.elapsed());
            }
            idle.sort();
            // The face as it loads, for the rack shot: the timing moves below
            // change what a library shows (ANALOG's knob shows its value).
            let untouched = live.tree.clone();
            // The face before anything moves: what the oracle's screenshot shows.
            let stem = loaded.name.replace(['/', ' '], "_");
            if shot(
                &untouched,
                &path,
                &out.join(format!("{stem}-{slot}-initial.png")),
                scale,
            )? {
                instrument_shots += 1;
            }
            controls(
                &untouched,
                &out.join(format!("{stem}-{slot}-controls.jsonl")),
            )?;
            // One shown knob moved: the widgets that frame builds.
            let knob = live.tree.widgets.iter().enumerate().find_map(|(n, w)| {
                let knob = matches!(w.kind, Kind::Knob { .. } | Kind::Slider { .. });
                (knob && live.tree.visible(WidgetRef(n)))
                    .then_some(w.source_id)
                    .flatten()
            });
            let mut moved = None;
            if let Some(id) = knob {
                engine.set_control(slot, id, 1);
                engine.process(&mut block, &[]);
                let changed = live.refresh(face, slot, &engine, &meta);
                kontra_ui::layout::resolve(&mut live.tree, changed.widgets.iter().map(|w| w.0));
                let mut built = frame(&mut ui, &mut pictures, &live)?;
                while pictures.pending() > 0 {
                    pictures.poll();
                    std::thread::sleep(Duration::from_micros(500));
                }
                built += frame(&mut ui, &mut pictures, &live)?;
                moved = Some(built);
            }
            let pressed = press
                .as_deref()
                .and_then(|p| live.tree.widgets.iter().find(|w| w.name == p)?.source_id);
            if let Some(id) = pressed {
                engine.set_control(slot, id, 1);
                for _ in 0..10 {
                    engine.process(&mut block, &[]);
                    let changed = live.refresh(face, slot, &engine, &meta);
                    kontra_ui::layout::resolve(&mut live.tree, changed.widgets.iter().map(|w| w.0));
                }
                frame(&mut ui, &mut pictures, &live)?;
                while pictures.pending() > 0 {
                    pictures.poll();
                    std::thread::sleep(Duration::from_micros(500));
                }
                frame(&mut ui, &mut pictures, &live)?;
            } else if let Some(target) = press.as_deref() {
                eprintln!(
                    "ui-shots: --press control {target:?} not found in {:?} slot {slot}",
                    loaded.name
                );
            }
            // The sustain pedal down, then up: what a controller callback
            // lights (Una Corda's pedal light), and what that repaints.
            let mut pedal = [0; 2];
            for (built, v) in pedal.iter_mut().zip([127, 0]) {
                let cc = kontra_engine::Timed {
                    at: kontra_engine::SampleTime(0),
                    body: kontra_engine::Event::midi1(0xB0, 64, v),
                };
                engine.process(&mut block, &[cc]);
                for _ in 0..50 {
                    engine.process(&mut block, &[]);
                    let changed = live.refresh(face, slot, &engine, &meta);
                    if pictures.poll() || !changed.is_empty() {
                        kontra_ui::layout::resolve(
                            &mut live.tree,
                            changed.widgets.iter().map(|w| w.0),
                        );
                        *built += frame(&mut ui, &mut pictures, &live)?;
                    }
                }
                while pictures.pending() > 0 {
                    pictures.poll();
                    std::thread::sleep(Duration::from_micros(500));
                }
                *built += frame(&mut ui, &mut pictures, &live)?;
            }
            let t = Instant::now();
            let rgba = paint(&ui, w, h)?;
            let paint_ms = t.elapsed();
            let file = out.join(format!(
                "{}-{slot}.png",
                loaded.name.replace(['/', ' '], "_")
            ));
            save(&file, w, h, &rgba)?;
            instrument_shots += 1;
            let drawn = (0..live.tree.widgets.len())
                .filter(|&n| live.tree.visible(kontra_ui_model::WidgetRef(n)))
                .count();
            let knob_built = moved.map_or("null".into(), |m: usize| m.to_string());
            println!(
                "{{\"name\":{:?},\"slot\":{slot},\"widgets\":{},\"shown\":{drawn},\"pictures\":{},\"load_ms\":{:.0},\"tree_ms\":{:.1},\"first_frame_ms\":{:.2},\"first_pending\":{},\"settled_ms\":{:.1},\"paint_ms\":{:.1},\"idle_us\":{},\"idle_built\":{idle_built},\"idle_frames\":{idle_frames},\"knob_built\":{knob_built},\"pedal_built\":{pedal:?},\"images_mb\":{:.1},\"rss_mb\":{},\"peak_rss_mb\":{},\"shot\":{:?}}}",
                loaded.name,
                live.tree.widgets.len(),
                live.tree.assets.len(),
                ms(load),
                ms(tree_ms),
                ms(first.0),
                first.1,
                ms(settled),
                ms(paint_ms),
                idle.get(idle.len() / 2).map_or(0, Duration::as_micros),
                pictures.bytes() as f64 / 1e6,
                status("VmRSS:"),
                status("VmHWM:"),
                file,
            );
            if app.is_some() {
                let name = loaded.name.replace(['/', ' '], "_");
                let file = out.join(format!("{name}-{slot}-app.png"));
                let tree = if press.is_some() {
                    live.tree.clone()
                } else {
                    untouched
                };
                in_rack(&loaded.name, tree, pictures, &file)?;
                instrument_shots += 1;
            }
        }
        // Direct faces without KSP/Lua scripts (Toontrack/SD3, Ample Sound,
        // DecentSampler, SFZ, UVI macro pages, DrumKit).
        if instrument_shots == 0 {
            instrument_shots +=
                direct_face(&out, &path, &loaded.name, load, app.is_some(), shot_scale)?;
        }
        written_pngs += instrument_shots;
        // The slot the editor opens on: its choice between the pages above.
        let shown = kontra_host::view::View::of(&loaded.faces, &loaded.pages, &engine, Some(&path));
        if let Some(view) = shown {
            println!(
                "{{\"name\":{:?},\"editor_slot\":{}}}",
                loaded.name, view.slot
            );
        }
    }
    if written_pngs == 0 {
        return Err(format!(
            "ui-shots: wrote 0 PNG images for {total_instruments} instrument(s) into {} — no KSP, Lua, or direct face was available",
            out.display()
        )
        .into());
    }
    Ok(())
}

/// Renders a direct-face instrument (`View::direct` — Toontrack/SD3, Ample Sound,
/// DecentSampler, SFZ, UVI macro page, or DrumKit) through `Rack::load`,
/// returning the number of PNG files written.
fn direct_face(
    out: &std::path::Path,
    path: &std::path::Path,
    fallback_name: &str,
    load_elapsed: Duration,
    app: bool,
    scale: f64,
) -> Result<usize, Box<dyn std::error::Error>> {
    let store = Store::new(StoreConfig::DEFAULT)?;
    let (mut rack, _audio) = kontra_host::rack::Rack::new(48_000, store, 512);
    rack.load(0, path)?;
    let Some(part) = rack.parts().first().and_then(Option::as_ref) else {
        return Ok(0);
    };
    let Some(direct_view) = part.view.as_ref() else {
        return Ok(0);
    };
    let mut tree = direct_view.tree().clone();
    let all = 0..tree.widgets.len();
    kontra_ui::layout::resolve(&mut tree, all);
    let name = if part.name.is_empty() {
        fallback_name
    } else {
        part.name.as_str()
    };
    let stem = name.replace(['/', ' '], "_");
    let file = out.join(format!("{stem}-direct.png"));
    let mut written = 0usize;
    if shot(&tree, path, &file, scale)? {
        written += 1;
    }
    controls(&tree, &out.join(format!("{stem}-direct-controls.jsonl")))?;
    let shown = (0..tree.widgets.len())
        .filter(|&n| tree.visible(WidgetRef(n)))
        .count();
    println!(
        "{{\"name\":{name:?},\"direct\":true,\"widgets\":{},\"shown\":{shown},\"pictures\":{},\"load_ms\":{:.0},\"shot\":{file:?}}}",
        tree.widgets.len(),
        tree.assets.len(),
        ms(load_elapsed),
    );
    if app {
        let (reader, library) = (path.to_path_buf(), std::sync::Mutex::new(None));
        let pictures = Pictures::new(Box::new(move |p: &str| {
            let mut library = library.lock().ok()?;
            library
                .get_or_insert_with(|| Library::open(&reader))
                .read(p)
        }));
        let app_file = out.join(format!("{stem}-direct-app.png"));
        in_rack(name, tree, pictures, &app_file)?;
        written += 1;
    }
    Ok(written)
}

/// The page inside an open part of the editor, 1180×900, saved to `file`
/// once its pictures are in.
fn in_rack(
    name: &str,
    tree: kontra_ui_model::Interface,
    pictures: Pictures,
    file: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use kontra_ui::app::{self, App, Face, Part, PartTab};
    let mut app = App {
        parts: vec![Part {
            name: name.to_owned(),
            library: name.to_owned(),
            channel: 1,
            output: 1,
            keys: vec![(21, 108)],
            face: Some(Face {
                tree,
                pictures,
                gesture: kontra_ui::input::Gesture::default(),
                meters: Default::default(),
            }),
            open: true,
            tab: PartTab::Interface,
            ..Part::default()
        }],
        width: 1180.,
        ..App::default()
    };
    let (w, h) = (1180u16, 900u16);
    let mut ui = kontra_ui::ui();
    let frame = |ui: &mut Ui, app: &mut App| -> Result<bool, Box<dyn std::error::Error>> {
        let r = app::view(ui, app);
        let f = ui
            .frame(
                r.el,
                Some(Size::new(f32::from(w), f32::from(h))),
                Input::default(),
                1. / 60.,
            )
            .map_err(|e| format!("{e:?}"))?;
        Ok(f.animating)
    };
    let pending = |app: &mut App| {
        app.parts
            .first_mut()
            .and_then(|p| p.face.as_mut())
            .map_or(0, |f| {
                f.pictures.poll();
                f.pictures.pending()
            })
    };
    for _ in 0..600 {
        let moving = frame(&mut ui, &mut app)?;
        if !moving && pending(&mut app) == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    frame(&mut ui, &mut app)?;
    save(file, w, h, &paint(&ui, w, h)?)
}

/// A Lua script's page as the engine left it, `<name>-<slot>.png`; then its
/// first shown knob (or `UI_SHOTS_KNOB`) turned to the top,
/// `<name>-<slot>-knob.png`.
#[allow(clippy::too_many_arguments)]
fn lua_page(
    out: &std::path::Path,
    path: &std::path::Path,
    name: &str,
    page: &kontra_lua::Ui,
    slot: u8,
    engine: &mut Engine,
    app: bool,
    scale: f64,
) -> Result<usize, Box<dyn std::error::Error>> {
    use kontra_host::ui::lua;
    let mut written = 0usize;
    let library = RefCell::new(Library::open(path));
    let meta = |p: &str| library.borrow_mut().meta(p);
    let settle = |engine: &mut Engine| {
        let mut block = vec![[0f32; 2]; 512];
        for _ in 0..10 {
            engine.process(&mut block, &[]);
        }
        // A control callback can reposition a layer without changing its
        // text or value. Read the settled geometry before resolving layout.
        let now = engine
            .vm(slot)
            .and_then(kontra_engine::Vm::own_page)
            .and_then(|p| p.downcast::<kontra_lua::Ui>().ok());
        let mut tree = lua::tree(now.as_deref().unwrap_or(page), &meta);
        let mut text = kontra_engine::Text::EMPTY;
        for n in 0..tree.widgets.len() {
            if let Some(look) = engine.widget(slot, n as u32) {
                let words = engine.widget_text(slot, n as u32, &mut text);
                lua::apply(&mut tree, n, look, words.then(|| text.as_str()));
            }
        }
        let count = tree.widgets.len();
        kontra_ui::layout::resolve(&mut tree, 0..count);
        tree
    };
    let mut tree = settle(engine);
    let untouched = tree.clone();
    let stem = name.replace(['/', ' '], "_");
    if shot(
        &untouched,
        path,
        &out.join(format!("{stem}-{slot}-initial.png")),
        scale,
    )? {
        written += 1;
    }
    controls(
        &untouched,
        &out.join(format!("{stem}-{slot}-controls.jsonl")),
    )?;
    // `UI_SHOTS_KNOB=<name>` picks the knob; else the first shown one.
    let wanted = std::env::var("UI_SHOTS_KNOB").ok();
    // A shown knob or slider: its number, name and top.
    let knobs: Vec<(usize, String, f64)> = (tree.widgets.iter().enumerate())
        .filter(|&(n, _)| tree.visible(WidgetRef(n)))
        .filter_map(|(n, w)| match w.kind {
            Kind::Knob { range, .. } | Kind::Slider { range, .. } => {
                Some((n, w.name.clone(), range.max))
            }
            _ => None,
        })
        .collect();
    let names: Vec<&str> = knobs.iter().map(|k| k.1.as_str()).collect();
    eprintln!("{name}: shown knobs {names:?}");
    let knob = (knobs.iter()).find(|k| wanted.as_deref().is_none_or(|w| k.1 == w));
    let mut moved = String::from("null");
    if let Some((n, knob, top)) = knob {
        engine.set_widget(slot, *n as u32, *top, None);
        tree = settle(engine);
        let now = tree.widgets.get(*n).and_then(|w| w.value.clone());
        moved = format!("{{\"knob\":{knob:?},\"to\":{top},\"now\":{now:?}}}");
        if shot(
            &tree,
            path,
            &out.join(format!("{stem}-{slot}-knob.png")),
            scale,
        )? {
            written += 1;
        }
    }
    let shown = (0..tree.widgets.len())
        .filter(|&n| tree.visible(WidgetRef(n)))
        .count();
    println!(
        "{{\"name\":{name:?},\"slot\":{slot},\"lua\":true,\"widgets\":{},\"shown\":{shown},\"pictures\":{},\"moved\":{moved}}}",
        tree.widgets.len(),
        tree.assets.len(),
    );
    if app {
        let (reader, library) = (path.to_path_buf(), std::sync::Mutex::new(None));
        let pictures = Pictures::new(Box::new(move |p: &str| {
            let mut library = library.lock().ok()?;
            library
                .get_or_insert_with(|| Library::open(&reader))
                .read(p)
        }));
        let file = out.join(format!("{stem}-{slot}-app.png"));
        in_rack(name, untouched, pictures, &file)?;
        written += 1;
    }
    Ok(written)
}

/// Draws page 0 of `tree` once its pictures are in, and saves it.
/// Returns `true` when a PNG file was written, or `false` if `tree` has no pages.
fn shot(
    tree: &kontra_ui_model::Interface,
    path: &std::path::Path,
    file: &std::path::Path,
    scale: f64,
) -> Result<bool, Box<dyn std::error::Error>> {
    let Some(p) = tree.pages.first() else {
        return Ok(false);
    };
    let (w, h) = (
        (p.size.width * scale).ceil() as u16,
        (p.shown_height() * scale).ceil() as u16,
    );
    let (reader, library) = (path.to_path_buf(), std::sync::Mutex::new(None));
    let mut pictures = Pictures::new(Box::new(move |p: &str| {
        let mut library = library.lock().ok()?;
        library
            .get_or_insert_with(|| Library::open(&reader))
            .read(p)
    }));
    let mut ui = kontra_ui::ui();
    let frame = |ui: &mut Ui, pictures: &mut Pictures| {
        let (el, _) = view::page_as(ui, 0, tree, PageRef(0), pictures, (scale, &[]), look());
        ui.frame(
            el,
            Some(Size::new(f32::from(w), f32::from(h))),
            Input::default(),
            1. / 60.,
        )
        .map(|_| ())
        .map_err(|e| format!("{e:?}"))
    };
    // A frame can ask for more pictures (stock art, then the fonts it
    // shows): frame again until nothing is pending.
    frame(&mut ui, &mut pictures)?;
    while pictures.pending() > 0 {
        while pictures.pending() > 0 {
            if !pictures.poll() {
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        frame(&mut ui, &mut pictures)?;
    }
    save(file, w, h, &paint(&ui, w, h)?)?;
    Ok(true)
}

/// The page size, then every shown control a player can move, one JSON line
/// each: its widget
/// number, name, kind and page rectangle in points, for the real-window
/// sweep (`tools/kontra-window/sweep.py`).
fn controls(
    tree: &kontra_ui_model::Interface,
    file: &std::path::Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use std::fmt::Write as _;
    let mut lines = String::new();
    if let Some(p) = tree.pages.first() {
        writeln!(lines, "{{\"page\":[{},{}]}}", p.size.width, p.size.height)?;
    }
    for (n, w) in tree.widgets.iter().enumerate() {
        // A range with one value (Pacific's `ui_value_edit $x(-180,-180,1)`)
        // cannot move in Kontakt either: not a control to sweep.
        let kind = match w.kind {
            Kind::Knob { range, .. }
            | Kind::Slider { range, .. }
            | Kind::ValueEdit { range, .. }
                if range.min.total_cmp(&range.max).is_eq() =>
            {
                continue;
            }
            Kind::Knob { .. } => "knob",
            Kind::Slider { .. } => "slider",
            Kind::Button { .. } => "button",
            Kind::Switch => "switch",
            Kind::Menu { .. } => "menu",
            Kind::ValueEdit { .. } => "value_edit",
            Kind::Table { .. } => "table",
            Kind::Xy { .. } => "xy",
            _ => continue,
        };
        if !tree.visible(WidgetRef(n)) || !w.enabled {
            continue;
        }
        let r = tree.page_rect(WidgetRef(n));
        writeln!(
            lines,
            "{{\"widget\":{n},\"name\":{:?},\"kind\":\"{kind}\",\"rect\":[{},{},{},{}]}}",
            w.name, r.x, r.y, r.width, r.height
        )?;
    }
    std::fs::write(file, lines)?;
    Ok(())
}

/// `UI_SHOTS_SCALE=<f>` draws pages at that zoom (1.5 matches the oracle's
/// 150% Kontakt screenshots); 1 otherwise.
/// `UI_SHOTS_LOOK=kontra` draws the KONTRA look; anything else, Original.
fn look() -> Presentation {
    match std::env::var("UI_SHOTS_LOOK").as_deref() {
        Ok("kontra") => Presentation::Kontra,
        _ => Presentation::Original,
    }
}

fn scale() -> f64 {
    std::env::var("UI_SHOTS_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|s: &f64| *s > 0.)
        .unwrap_or(1.)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.
}

/// A `/proc/self/status` size line, in MB.
fn status(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let line = s.lines().find(|l| l.starts_with(key))?.to_owned();
            line.split_whitespace().nth(1)?.parse::<u64>().ok()
        })
        .map_or(0, |kb| kb / 1024)
}

fn paint(ui: &Ui, w: u16, h: u16) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut px = morf::Pixmap::new(w.into(), h.into());
    morf::SoftwareRenderer::new(w.into(), h.into()).render_scene(ui.scene(), &mut px);
    Ok(px.data().to_vec())
}

fn save(
    file: &std::path::Path,
    w: u16,
    h: u16,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    gallery::save_png(file, w.into(), h.into(), rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_full_app_gallery_mode_and_options() {
        let cli = parse_args(os(&[
            "--app",
            "/tmp/shots",
            "--scale",
            "2",
            "--width",
            "1440",
            "--height",
            "900",
        ]));
        assert!(cli.is_ok(), "{cli:?}");
        if let Ok(cli) = cli {
            assert!(cli.app);
            assert!(cli.instruments.is_empty());
            assert_eq!(cli.out, PathBuf::from("/tmp/shots"));
            assert_eq!(cli.gallery.width, 1440);
            assert_eq!(cli.gallery.height, 900);
            assert!((cli.gallery.scale - 2.0).abs() < 1e-6);
        }
    }

    #[test]
    fn preserves_existing_instrument_face_cli_mode() {
        let cli = parse_args(os(&[
            "--press",
            "btn_env",
            "--app",
            "--scale",
            "2",
            "/tmp/out",
            "/libs/Dolce.nki",
        ]));
        assert!(cli.is_ok(), "{cli:?}");
        if let Ok(cli) = cli {
            assert!(cli.app);
            assert_eq!(cli.press.as_deref(), Some("btn_env"));
            assert_eq!(cli.scale_override, Some(2.0));
            assert_eq!(cli.out, PathBuf::from("/tmp/out"));
            assert_eq!(cli.instruments, vec![PathBuf::from("/libs/Dolce.nki")]);
        }
    }
}
