//! Loads an instrument, plays one note and writes what the engine renders to
//! a WAV file, for listening and A/B against other samplers. Prints load time,
//! gaps and the script actions the engine does not answer yet.
//! `cargo run --release -p kontra-host --example render -- <file> <key> <out.wav>`
//! `<file>` is a Kontakt instrument, or a UVI program as `bank.ufs/Name.uvip`.

#![allow(clippy::disallowed_types)]

use std::path::PathBuf;
use std::sync::Arc;

use kontra_engine::{Engine, Event, HostNote, HostPattern, Plan, Prepared, SampleTime, Timed};
use kontra_stream::{Store, StoreConfig};

const RATE: u32 = 48_000;

// Measure scheduling delays separately from work on the calling thread.
#[cfg(unix)]
#[allow(unsafe_code)]
fn thread_ns() -> Option<u64> {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: t is writable for the duration of this call.
    if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) } != 0 {
        return None;
    }
    Some(u64::try_from(t.tv_sec).ok()? * 1_000_000_000 + u64::try_from(t.tv_nsec).ok()?)
}

#[cfg(not(unix))]
fn thread_ns() -> Option<u64> {
    None
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if let Ok(workers) = std::env::var("KONTRA_RENDER_WORKERS") {
        let count = workers.parse::<usize>()?;
        let pool = Engine::new_rt_pool_handle_with_workers(count);
        if Engine::rt_pool_workers(&*pool) != count {
            return Err("requested worker count unavailable".into());
        }
        println!("render workers: {count}");
        return Engine::with_rt_pool(&*pool, render);
    }
    render()
}

fn render() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let path: PathBuf = args
        .next()
        .ok_or("usage: render <file> <key> <out.wav>")?
        .into();
    let key: u8 = args
        .next()
        .and_then(|k| k.to_str()?.parse().ok())
        .unwrap_or(60);
    let out: PathBuf = args.next().unwrap_or_else(|| "render.wav".into()).into();
    // Optional: the mod wheel moves to this value one second in.
    let wheel: Option<u8> = args.next().and_then(|a| a.to_str()?.parse().ok());

    // KONTRA_SCRIPT_DUMP=<dir> writes each script's source, data and saved values there.
    if let Some(dir) = std::env::var_os("KONTRA_SCRIPT_DUMP") {
        for (n, s) in kontra_host::instrument::read(&path)?
            .scripts
            .iter()
            .enumerate()
        {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{n}.ksp")),
                &s.source,
            )?;
            for (name, bytes) in &s.data {
                std::fs::write(
                    // A UVI module's name is a path in its bank.
                    std::path::Path::new(&dir).join(format!("{n}-{}.nka", name.replace('/', "_"))),
                    bytes,
                )?;
            }
            // Its saved persistent values, one per line.
            std::fs::write(
                std::path::Path::new(&dir).join(format!("{n}-saved.txt")),
                s.saved.join("\n"),
            )?;
            let data: Vec<_> = s.data.iter().map(|(name, b)| (name, b.len())).collect();
            println!("  script {n} data files: {data:?}");
        }
    }
    // KONTRA_SAMPLES=<part of a name>: those samples' peaks, decoded directly.
    if let Ok(part) = std::env::var("KONTRA_SAMPLES") {
        let ir = kontra_host::instrument::read(&path)?;
        for s in ir
            .samples
            .iter()
            .filter(|s| s.name.contains(&part))
            .take(12)
        {
            let Ok((source, fmt)) = kontra_stream::open(s) else {
                println!("  {}: does not open", s.name);
                continue;
            };
            let mut bytes = vec![0u8; s.frames as usize * fmt.bytes_per_frame()];
            let read = source.read(0, &mut bytes);
            let width = fmt.encoding.bytes();
            let peak = bytes.chunks_exact(width).fold(0f32, |p, b| {
                let x = match b {
                    [a, b] => f32::from(i16::from_le_bytes([*a, *b])) / 32768.0,
                    [a, b, c] => (i32::from_le_bytes([0, *a, *b, *c]) >> 8) as f32 / 8_388_608.0,
                    [a, b, c, d] => f32::from_le_bytes([*a, *b, *c, *d]),
                    _ => 0.0,
                };
                p.max(x.abs())
            });
            println!(
                "  {} {:?} {} frames: peak {peak:.4} {read:?}",
                s.name, fmt, s.frames
            );
        }
    }
    let t = std::time::Instant::now();
    let mut config = StoreConfig::DEFAULT;
    // Offline diagnostic reference for distinguishing cache pressure from DSP.
    if let Ok(mib) = std::env::var("KONTRA_CACHE_MIB") {
        config.cache_bytes = mib.parse::<usize>()?.clamp(1, 1024) << 20;
    }
    let mut store = Store::new(config)?;
    let mut ir = kontra_host::instrument::read(&path)?;
    // KONTRA_SCRIPT_SOURCE=<dir>: script n's source is replaced by <dir>/n.ksp
    // when that file exists (edit a dump, add messages, render again).
    if let Some(dir) = std::env::var_os("KONTRA_SCRIPT_SOURCE") {
        for (n, s) in ir.scripts.iter_mut().enumerate() {
            if let Ok(source) =
                std::fs::read_to_string(std::path::Path::new(&dir).join(format!("{n}.ksp")))
            {
                s.source = source;
            }
        }
        // <dir>/append.ksp plays as one more script slot (a probe the oracle runs too).
        if let Ok(source) = std::fs::read_to_string(std::path::Path::new(&dir).join("append.ksp")) {
            ir.scripts.push(kontra_engine::ir::Script {
                name: "append".into(),
                slot: ir.scripts.len(),
                dialect: kontra_engine::ir::Dialect::Ksp,
                source,
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            });
        }
    }
    let scripts = ir.scripts.clone();
    let loaded = kontra_host::instrument::build(ir, RATE, &mut store);
    let pages = loaded.pages.clone();
    println!(
        "{}: {} zones, loaded in {:?}",
        loaded.name,
        loaded.plan.zones.len(),
        t.elapsed()
    );
    println!(
        "  memory: {}, pinned samples {} MB",
        memory(),
        store.pinned_bytes() / 1_000_000
    );
    if !loaded.plan.switches.is_empty() {
        println!(
            "  switches {:?}, default {:?}",
            loaded.plan.switches, loaded.plan.default_keyswitch
        );
    }
    for d in &loaded.diagnostics {
        println!("  {:?} {}: {}", d.impact, d.feature, d.detail);
    }
    // The zones that could answer this key at the played velocity (101), and what they wait on.
    let candidates: Vec<_> = loaded
        .plan
        .zones
        .iter()
        .filter(|z| z.keys.contains(&key) && z.velocities.contains(&101))
        .collect();
    println!("  key {key}: {} zones", candidates.len());
    let mut kinds = std::collections::BTreeMap::new();
    for z in &candidates {
        let mods: Vec<_> = loaded
            .plan
            .groups
            .get(z.group as usize)
            .map(|g| g.mods.iter().map(|m| format!("{:?}", m.route)).collect())
            .unwrap_or_default();
        let what = format!(
            "{:?} {:?} gain {:.2} mods {mods:?}",
            z.trigger, z.start, z.gain
        );
        *kinds.entry(what).or_insert(0) += 1;
    }
    for (what, n) in kinds.iter().take(8) {
        println!("    {n}× {what}");
    }
    // KONTRA_FX=1 prints the effect racks that reach the voices.
    if std::env::var_os("KONTRA_FX").is_some() {
        let plan = &loaded.plan;
        println!("instrument inserts {:?}", plan.inserts);
        println!("sends {:?}", plan.sends);
        let own = plan
            .slot_shapes
            .shapes
            .iter()
            .filter(|s| !s.laws.is_empty())
            .count();
        println!(
            "slot laws {}, shapes {} ({own} with laws) for {} slots",
            plan.slot_laws.len(),
            plan.slot_shapes.shapes.len(),
            plan.slot_shapes.slots.len()
        );
        for (n, b) in plan.buses.iter().enumerate() {
            println!("bus {n} {b:?}");
        }
        for (n, i) in plan.impulses.iter().enumerate() {
            let frames = i.as_ref().map(|r| r.left.len());
            println!("impulse {n}: {frames:?} frames");
        }
        let mut seen = Vec::new();
        for (n, g) in plan.groups.iter().enumerate() {
            if !g.inserts.is_empty() && !seen.contains(&&g.inserts) {
                seen.push(&g.inserts);
                println!("group {n} inserts {:?}", g.inserts);
            }
        }
    }
    // KONTRA_MODS=1 prints each distinct group modulation.
    if std::env::var_os("KONTRA_MODS").is_some() {
        let mut seen = Vec::new();
        for m in loaded.plan.groups.iter().flat_map(|g| &g.mods) {
            if !seen.contains(&m.route) {
                seen.push(m.route);
                println!("mod {:?}", m.route);
            }
        }
        let mut timed = Vec::new();
        for g in &loaded.plan.groups {
            let line = format!("{:?} {:?} {:?}", g.envelopes, g.lfos, g.envelope);
            if !timed.contains(&line) && (!g.envelopes.is_empty() || !g.lfos.is_empty()) {
                println!("timed {line} amp {:?}", g.envelope);
                timed.push(line);
            }
        }
    }
    // KONTRA_GLIDES=1 prints each group's glide and voice groups.
    if std::env::var_os("KONTRA_GLIDES").is_some() {
        for (n, g) in loaded.plan.groups.iter().enumerate() {
            if let Some(glide) = g.glide {
                println!("group {n} {:?} glide {glide:?}", g.name);
            }
        }
        for (n, vg) in loaded.plan.voice_groups.iter().enumerate() {
            println!("voice group {n} {vg:?}");
        }
    }
    if let Ok(zone) = std::env::var("KONTRA_ZONE") {
        let plan = &loaded.plan;
        let z = zone.parse::<usize>().ok().and_then(|z| plan.zones.get(z));
        if let Some((z, g)) = z.and_then(|z| Some((z, plan.groups.get(z.group as usize)?))) {
            println!(
                "  zone {zone}: keys {:?} root {} keytrack {} tune {} group {} {:?} bus {} {:?} envelope {:?}",
                z.keys,
                z.root,
                z.keytrack,
                z.tune,
                z.group,
                g.name,
                g.bus,
                plan.buses.get(g.bus),
                g.envelope
            );
            for m in &g.mods {
                println!("    mod {m:?}");
            }
            for (n, b) in g.blends.iter().enumerate() {
                println!("    blend {n} {b:?}");
            }
            for (n, s) in g.shapers.iter().enumerate() {
                println!(
                    "    shaper {n} {:?} len {} mid {:?} end {:?}",
                    s.source,
                    s.table.len(),
                    s.table.get(s.table.len() / 2),
                    s.table.last()
                );
            }
        }
    }
    let stream = store.client();
    if let Some(z) = std::env::var("KONTRA_ZONE")
        .ok()
        .and_then(|z| loaded.plan.zones.get(z.parse::<usize>().ok()?))
    {
        let r = &z.region;
        let mut frames = vec![[0f32; 2]; 48_000];
        let read = r.sample.read(&stream, r.start, &mut frames);
        stream.settle(std::time::Duration::from_secs(5));
        let read = (read, r.sample.read(&stream, r.start, &mut frames));
        let peak = frames.iter().flatten().fold(0f32, |p, s| p.max(s.abs()));
        println!(
            "  region {}..{} of {} frames, loop {:?}: first second peak {peak:.4}, {read:?}",
            r.start,
            r.end,
            r.sample.frames(),
            r.loops
        );
    }
    // KONTRA_ONLY_GLIDE=1 plays only the groups that glide (a clean pitch track).
    let mut plan = loaded.plan;
    if std::env::var_os("KONTRA_ONLY_GLIDE").is_some() {
        for g in &mut plan.groups {
            g.purged |= g.glide.is_none();
        }
    }
    let plan = Arc::new(plan);
    let mut engine = Engine::new(Arc::clone(&plan), store.client(), RATE);
    if let Some(p) = kontra_prepare::tables(engine.plan(), &stream) {
        engine.swap_plan(&mut Arc::new(p), &[]);
    }
    println!("init: unanswered {:?}", engine.unhandled_actions());
    if std::env::var_os("KONTRA_MODS").is_some() {
        let mut seen = Vec::new();
        for m in engine.mods().filter(|m| !m.bypass) {
            let line = format!("{} {:?}", m.name, m.route);
            if !seen.contains(&line) {
                println!("live mod {line}");
                seen.push(line);
            }
        }
    }
    // The program as its scripts leave it, without playing it.
    if std::env::var_os("KONTRA_INIT_ONLY").is_some() {
        return Ok(());
    }
    let (filtered, cutoffs) = engine.voice_filters();
    if filtered > 0 {
        println!("voice filters: {filtered} groups {cutoffs:?}");
    }
    let (chains, chained) = engine.eq_chains();
    if chains > 0 {
        println!("eq: {chains} chains over {chained} zones");
    }
    let purged: Vec<usize> = engine.purged().collect();
    if !purged.is_empty() {
        let zones = (plan.zones.iter())
            .filter(|z| purged.contains(&(z.group as usize)))
            .count();
        println!(
            "purged: {} groups, {zones} of {} zones",
            purged.len(),
            plan.zones.len()
        );
    }
    // A quarter second after load before the first note, as a player gives
    // a program: a script may wait while it loads (UVI `onLoad`).
    let frames: usize = match std::env::var("KONTRA_BLOCK").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("512") => 512,
        Ok("256") => 256,
        Ok("128") => 128,
        Ok("64") => 64,
        Ok("32") => 32,
        _ => return Err("KONTRA_BLOCK must be 32, 64, 128, 256 or 512".into()),
    };
    let mut silent = vec![[0.0f32; 2]; frames];
    for _ in 0..RATE as usize / 4 / frames {
        engine.process(&mut silent, &[]);
        install_requests(&mut engine, &plan, &stream);
    }
    // KONTRA_CONTROL=name=value,...: each script control (a KSP one named
    // without its type prefix, a UVI widget or macro by its name) moves there
    // in turn and its callbacks run, as a user's edit would; its effect loads
    // install over a quarter second. "name=value@1.5" moves it 1.5 s into
    // the render instead, at the start of that block.
    let mut timed_controls = Vec::new();
    for entry in std::env::var("KONTRA_CONTROL")
        .iter()
        .flat_map(|s| s.split(','))
    {
        let Some((name, rest)) = entry.split_once('=') else {
            continue;
        };
        let (value, at) = rest.split_once('@').unwrap_or((rest, "0"));
        let (Some((slot, id, value)), Ok(at)) =
            (control(&plan, &scripts, name, value), at.parse::<f32>())
        else {
            println!("control {name}: no such control or value {rest}");
            continue;
        };
        if at > 0.0 {
            timed_controls.push(((at * RATE as f32) as usize / frames, slot, id, value));
            continue;
        }
        println!("control {name} (script {slot}, id {id}) := {value}");
        engine.set_control(slot, id, value);
        for _ in 0..RATE as usize / 4 / frames {
            engine.process(&mut silent, &[]);
            install_requests(&mut engine, &plan, &stream);
        }
    }
    // KONTRA_WIDGET=name=value,...: a Lua script's own widget moves there,
    // as the editor moves it, and its `changed` runs.
    for pair in std::env::var("KONTRA_WIDGET")
        .iter()
        .flat_map(|s| s.split(','))
    {
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        let Ok(value) = value.parse::<f64>() else {
            continue;
        };
        let found = pages.iter().enumerate().find_map(|(slot, page)| {
            let n = page.as_ref()?.widgets.iter().position(|w| w.name == name)?;
            Some((u8::try_from(slot).ok()?, u32::try_from(n).ok()?))
        });
        let Some((slot, n)) = found else {
            println!("widget {name}: no such widget");
            continue;
        };
        println!("widget {name} (script {slot}, number {n}) := {value}");
        engine.set_widget(slot, n, value, None);
        for _ in 0..RATE as usize / 4 / frames {
            engine.process(&mut silent, &[]);
            install_requests(&mut engine, &plan, &stream);
        }
    }
    let before: std::collections::HashMap<_, _> = engine.action_calls().into_iter().collect();

    let host = HostNote {
        port: 0,
        channel: 0,
        key,
        id: -1,
        clap: true,
    };
    // By default the oracle's note: velocity 100 held 1.5 s (librender2.py: 1440 ticks at
    // 480 PPQ and 120 bpm), so a comparison never sets its release against a held note.
    // KONTRA_VELOCITY (1..=127) and KONTRA_HOLD (seconds) override it.
    let env = |name: &str| std::env::var(name).ok()?.parse::<f32>().ok();
    let velocity = env("KONTRA_VELOCITY").unwrap_or(100.0) / 127.0;
    let hold_s = env("KONTRA_HOLD").unwrap_or(1.5);
    let hold = (hold_s * RATE as f32) as usize / frames;
    let on = Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: host,
            velocity: velocity.into(),
            tune: 0.0,
        },
    };
    let pattern = HostPattern {
        port: 0,
        channel: 0,
        key: i32::from(key),
        id: -1,
        clap: true,
    };
    let off = Timed {
        at: SampleTime(0),
        body: Event::NoteOff(pattern),
    };
    let live = std::env::var_os("KONTRA_LIVE").is_some();
    // KONTRA_WATCH=102,104: the controllers the block lines print (110, 111).
    let watched: Vec<usize> = std::env::var("KONTRA_WATCH")
        .unwrap_or_else(|_| "110,111".into())
        .split(',')
        .filter_map(|c| c.trim().parse().ok())
        .collect();
    let mut audio = Vec::new();
    let mut block = vec![[0.0f32; 2]; frames];
    // Time inside `Engine::process` alone (not disk waits): the render's CPU.
    let mut busy = std::time::Duration::ZERO;
    // The slowest block and its index: the Peak readout's worst case.
    let mut slowest = (std::time::Duration::ZERO, 0);
    // KONTRA_BEND=0: pitch bend (its high 7 bits) sent with the wheel at 1 s.
    let bend = std::env::var("KONTRA_BEND")
        .ok()
        .and_then(|b| b.parse::<u32>().ok());
    let cc: Vec<_> = (wheel.map(|v| 0x20B0_0100 | u32::from(v)).into_iter())
        .chain(bend.map(|b| 0x20E0_0000 | (b & 127)))
        .map(|word| Timed {
            at: SampleTime(0),
            body: Event::Ump([word, 0]),
        })
        .collect();
    // KONTRA_CC="11=127,1=100": controllers sent with the note-on;
    // "7:64@1.5" (or "7=64@1.5") sends one 1.5 s into the render, on its frame;
    // "pb:16383@1" is a 14-bit pitch bend.
    let mut rides: Vec<(usize, Event)> = std::env::var("KONTRA_CC")
        .unwrap_or_default()
        .split(',')
        .filter_map(|entry| {
            let (cc, rest) = entry.split_once(['=', ':'])?;
            let (v, at) = rest.split_once('@').unwrap_or((rest, "0"));
            let v: u32 = v.trim().parse().ok()?;
            let at: f32 = at.trim().parse().ok()?;
            let word = match cc.trim() {
                "pb" => 0x20E0_0000 | (v & 127) << 8 | (v >> 7 & 127),
                cc => 0x20B0_0000 | (cc.parse::<u32>().ok()? & 127) << 8 | (v & 127),
            };
            Some(((at * RATE as f32) as usize, Event::Ump([word, 0])))
        })
        .collect();
    // KONTRA_REPEATS=62:16:70:45: after the note, 16 notes on key 62, one
    // every 70 ms from 0.1 s, each 45 ms long (a fast repeat).
    if let Some([k, count, period, len]) = std::env::var("KONTRA_REPEATS").ok().and_then(|r| {
        let v: Vec<u32> = r.split(':').filter_map(|x| x.parse().ok()).collect();
        <[u32; 4]>::try_from(v).ok()
    }) {
        let frames = |ms: u32| ms as usize * RATE as usize / 1000;
        for i in 0..count {
            let at = frames(100 + i * period);
            let note = HostNote {
                key: k as u8,
                ..host
            };
            rides.push((
                at,
                Event::NoteOn {
                    note,
                    velocity: velocity.into(),
                    tune: 0.0,
                },
            ));
            let off = HostPattern {
                key: k as i32,
                ..pattern
            };
            rides.push((at + frames(len), Event::NoteOff(off)));
        }
        rides.sort_by_key(|r| r.0);
    }
    // KONTRA_PHRASE=60:0:1.2,67:1:1.2: notes beside the main one, each
    // key:start:length in seconds; overlapping ones play legato.
    for note in std::env::var("KONTRA_PHRASE")
        .unwrap_or_default()
        .split(',')
    {
        let v: Vec<&str> = note.split(':').collect();
        let (Some(k), Some(at), Some(len)) = (
            v.first().and_then(|k| k.parse::<u8>().ok()),
            v.get(1).and_then(|a| a.parse::<f32>().ok()),
            v.get(2).and_then(|l| l.parse::<f32>().ok()),
        ) else {
            continue;
        };
        let frame = |s: f32| (s * RATE as f32) as usize;
        let on = Event::NoteOn {
            note: HostNote { key: k, ..host },
            velocity: velocity.into(),
            tune: 0.0,
        };
        let off = Event::NoteOff(HostPattern {
            key: i32::from(k),
            ..pattern
        });
        rides.extend([(frame(at).max(1), on), (frame(at + len), off)]);
    }
    // KONTRA_SCORE=key:start_frame:length_frames,... replaces the primary
    // note for exact-rate benchmarks. An empty score measures idle callbacks.
    let score = std::env::var("KONTRA_SCORE").ok();
    if let Some(notes) = &score {
        for entry in notes.split(',').filter(|s| !s.is_empty()) {
            let (key, times) = entry.split_once(':').ok_or("missing score times")?;
            let (at, len) = times.split_once(':').ok_or("missing score duration")?;
            let (key, at, len) = (
                key.parse::<u8>()?,
                at.parse::<usize>()?,
                len.parse::<usize>()?,
            );
            if key > 127 || len == 0 {
                return Err("invalid score note".into());
            }
            rides.push((
                at,
                Event::NoteOn {
                    note: HostNote { key, ..host },
                    velocity: velocity.into(),
                    tune: 0.0,
                },
            ));
            rides.push((
                at.checked_add(len).ok_or("score overflow")?,
                Event::NoteOff(HostPattern {
                    key: i32::from(key),
                    ..pattern
                }),
            ));
        }
    }
    rides.sort_by_key(|r| r.0);
    let mut first: Vec<Timed<Event>> = (rides.iter().filter(|r| r.0 == 0))
        .map(|&(_, body)| Timed {
            at: SampleTime(0),
            body,
        })
        .collect();
    first.push(on);
    // KONTRA_CHORDS=1: instead of the one note, 64 steps of 4-note chords
    // 128 ms apart across the keyboard, each held two steps (contracts C2/C8;
    // with KONTRA_LIVE=1 and a cold page cache, late pages show as missing).
    let cc_off: Vec<_> = cc.iter().copied().chain([off]).collect();
    let chords = std::env::var_os("KONTRA_CHORDS").is_some();
    let chord_blocks = 6144 / frames;
    let hold = if chords { 66 * chord_blocks } else { hold };
    let keys = |step: usize| (0..4).map(move |i| 36 + ((step * 7 + i * 5) % 60) as u8);
    // KONTRA_TAIL: seconds rendered after the key-up (2); the voices left
    // at the end are printed with their state.
    let tail = env("KONTRA_TAIL").unwrap_or(2.0);
    let tail_blocks = (tail * RATE as f32 / frames as f32) as usize;
    // Include the last note-off's block, without diluting the active score
    // with release/idle time. For an empty score, measure the requested hold.
    let (hold, tail_blocks) = if score.is_some() {
        (rides.last().map_or(hold, |r| r.0 / frames + 1), 0)
    } else {
        (hold, tail_blocks)
    };
    // KONTRA_PROFILE=1 records each callback including note-on and release.
    let profile = std::env::var_os("KONTRA_PROFILE").is_some();
    // Per-voice clocks distort the deadline measurement at high polyphony.
    let stages = profile && std::env::var("KONTRA_PROFILE").as_deref() != Ok("callbacks");
    engine.set_stage_timing(stages);
    let detail = profile && std::env::var_os("KONTRA_DETAIL").is_some();
    engine.dispatch_ns = detail.then_some([0; 5]);
    let mut details = Vec::with_capacity(if detail { hold + tail_blocks } else { 0 });
    if detail {
        let _ = kontra_lua::probe::take();
        let _ = kontra_stream::Sample::take_misses();
    }
    let mut callbacks = Vec::with_capacity(if profile { hold + tail_blocks } else { 0 });
    for n in 0..(hold + tail_blocks) {
        let step = n / chord_blocks;
        let chord: Vec<Timed<Event>> = if chords && n.is_multiple_of(chord_blocks) && step < 66 {
            let offs = (step.checked_sub(2).into_iter().flat_map(keys)).map(|k| {
                Event::NoteOff(HostPattern {
                    key: i32::from(k),
                    ..pattern
                })
            });
            let ons = keys(step)
                .take(if step < 64 { 4 } else { 0 })
                .map(|key| Event::NoteOn {
                    note: HostNote { key, ..host },
                    velocity: velocity.into(),
                    tune: 0.0,
                });
            (offs.chain(ons))
                .map(|body| Timed {
                    at: SampleTime(0),
                    body,
                })
                .collect()
        } else {
            Vec::new()
        };
        let input: &[Timed<Event>] = match n {
            _ if chords => &chord,
            _ if score.is_some() => &[],
            0 => &first,
            // A one-second hold lands on the controllers' block: send both.
            n if n == RATE as usize / frames && n == hold => cc_off.as_slice(),
            n if n == RATE as usize / frames => cc.as_slice(),
            n if n == hold => std::slice::from_ref(&off),
            _ => &[],
        };
        let now = engine.now().0;
        let ridden: Vec<Timed<Event>> = (rides.iter())
            .filter(|r| (score.is_some() || r.0 > 0) && r.0 / frames == n)
            .map(|&(frame, body)| Timed {
                at: SampleTime(now + (frame % frames) as u64),
                body,
            })
            .chain(input.iter().copied())
            .collect();
        let input = ridden.as_slice();
        // A bounce waits for the disk; KONTRA_LIVE=1 plays in real time
        // without waiting, as a host would, so late pages show as missing frames.
        let started = std::time::Instant::now();
        if !live {
            stream.settle(std::time::Duration::from_secs(5));
        }
        for &(_, slot, id, value) in timed_controls.iter().filter(|c| c.0 == n) {
            engine.set_control(slot, id, value);
        }
        let processing = std::time::Instant::now();
        let cpu_start = profile.then(thread_ns).flatten();
        engine.process(&mut block, input);
        let cpu = cpu_start.and_then(|start| thread_ns()?.checked_sub(start));
        let elapsed = processing.elapsed();
        busy += elapsed;
        slowest = slowest.max((elapsed, n));
        if let Some(times) = engine.dispatch_ns {
            details.push((
                times,
                kontra_lua::probe::take(),
                kontra_stream::Sample::take_misses(),
            ));
        }
        if profile {
            callbacks.push((
                elapsed,
                n,
                input.len(),
                engine.active_voices(),
                engine.last_stage_ns(),
                cpu,
            ));
        }
        if timed_controls.iter().any(|c| c.0 + 1 == n) {
            let us = elapsed.as_secs_f64() * 1e6;
            println!("  block {n} after a control's edits: {us:.1} µs");
        }
        install_requests(&mut engine, &plan, &stream);
        // KONTRA_TRACE_VOICES=1: every voice in the first 15 blocks:
        // zone, group, envelope stage and level, gain and last peak.
        if n < 15 && std::env::var_os("KONTRA_TRACE_VOICES").is_some() {
            let t = (n + 1) as f64 * frames as f64 / f64::from(RATE);
            for v in engine.inspect_voices() {
                let group = plan.zones.get(v.zone).map(|z| z.group);
                println!(
                    "trace\t{t:.4}\t{}\t{group:?}\t{}\t{:.4}\t{:?}\t{v:?}",
                    v.zone, v.envelope_stage, v.envelope_level, v.gain
                );
            }
        }
        // KONTRA_POSITIONS=1: each voice's source position after every block
        // (`pos  seconds  zone  frames`); the slope is its pitch, for sounds
        // too noisy to pitch-track.
        if std::env::var_os("KONTRA_POSITIONS").is_some() {
            let t = (n + 1) as f64 * frames as f64 / f64::from(RATE);
            for (zone, at, _) in engine.voices() {
                println!("pos\t{t:.5}\t{zone}\t{at:.3}");
            }
        }
        if n == 0 || n == 3 * RATE as usize / frames {
            let during: Vec<_> = engine
                .action_calls()
                .into_iter()
                .filter_map(|(a, c)| {
                    let d = c - before.get(&a).copied().unwrap_or(0);
                    (d > 0).then_some((a, d))
                })
                .collect();
            println!("  calls by block {n}: {during:?}");
        }
        if n == 1 || n == RATE as usize / frames + 1 || n == 2 * RATE as usize / frames + 20 {
            println!(
                "  block {n}: {} voices, {} playing, controllers {:?}",
                engine.active_voices(),
                engine.playing_voices(),
                watched
                    .iter()
                    .map(|&cc| (cc, engine.controller(cc)))
                    .collect::<Vec<_>>()
            );
            for (zone, at, gain) in engine.voices() {
                println!("    zone {zone} at {at:.0} gain {gain:?}");
            }
            let (filtered, cutoffs) = engine.voice_filters();
            if filtered > 0 {
                println!("    voice filter cutoffs {cutoffs:?}");
            }
        }
        if live {
            let period = std::time::Duration::from_secs_f64(frames as f64 / f64::from(RATE));
            std::thread::sleep(period.saturating_sub(started.elapsed()));
        }
        audio.extend_from_slice(&block);
    }
    for v in engine.inspect_voices() {
        println!("  left: {v:?}");
    }
    let peak = audio.iter().flatten().fold(0f32, |p, s| p.max(s.abs()));
    let rms = |from: usize, to: usize| {
        let s = audio.get(from..to).unwrap_or_default();
        (s.iter().flatten().map(|x| x * x).sum::<f32>() / (2 * s.len().max(1)) as f32).sqrt()
    };
    // The last half second held, and 0.1..0.6 s after the key-up.
    let (r, up) = (RATE as usize, hold * frames);
    let at = |frame: usize| frame as f32 / RATE as f32;
    let (held, gone) = (up.saturating_sub(r / 2), up + r / 10);
    println!(
        "rms 0.5-1 s {:.4}, {:.1}-{:.1} s {:.4}, after release {:.1}-{:.1} s {:.4}",
        rms(r / 2, r),
        at(held),
        at(up),
        rms(held, up),
        at(gone),
        at(gone + r / 2),
        rms(gone, gone + r / 2)
    );
    println!("peak {peak:.3}, {:?}", engine.stats());
    if detail {
        println!("stream {:?}", stream.stats());
        println!(
            "detail block vm_us zones_us limits_us slot_us rack_us lua_us gc_us absent requested raced decode"
        );
        for (index, (times, lua, [absent, requested, raced, decode])) in details.iter().enumerate()
        {
            let [vm, zones, limits, slot, rack] = times.map(|ns| ns as f64 / 1000.0);
            let lua_us = lua.run_ns as f64 / 1000.0;
            let gc_us = lua.gc_ns as f64 / 1000.0;
            println!(
                "detail {index} {vm:.2} {zones:.2} {limits:.2} {slot:.2} {rack:.2} {lua_us:.2} {gc_us:.2} {absent} {requested} {raced} {decode}"
            );
        }
    }
    if !callbacks.is_empty() {
        let deadline = block.len() as f64 / f64::from(RATE);
        let misses = callbacks
            .iter()
            .filter(|c| c.0.as_secs_f64() > deadline)
            .count();
        for &(_, index, _, _, _, cpu) in &callbacks {
            if let Some(ns) = cpu {
                println!("thread_ns {index} {ns}");
            }
        }
        let labels = if stages {
            " script_us mod_us voice_us voice_fx_us group_us bus_us"
        } else {
            ""
        };
        println!("callback_us block events voices{labels}");
        for &(time, index, events, voices, ns, _) in &callbacks {
            let us = time.as_secs_f64() * 1e6;
            if !stages {
                println!("{us:.2} {index} {events} {voices}");
                continue;
            }
            let [script, modulation, voice, fx, group, bus] = ns.map(|ns| ns as f64 / 1000.0);
            println!(
                "{us:.2} {index} {events} {voices} {script:.2} {modulation:.2} {voice:.2} {fx:.2} {group:.2} {bus:.2}"
            );
        }
        callbacks.sort_unstable_by_key(|c| c.0);
        let percentile = |p: usize| {
            callbacks
                .get((callbacks.len() * p).div_ceil(100) - 1)
                .map_or(0.0, |c| c.0.as_secs_f64() * 1e6)
        };
        println!(
            "callbacks {} p50 {:.1} us p95 {:.1} us p99 {:.1} us over budget {misses}",
            callbacks.len(),
            percentile(50usize),
            percentile(95),
            percentile(99)
        );
    }
    let seconds = audio.len() as f64 / f64::from(RATE);
    println!(
        "render cpu {:.1} ms for {seconds:.1} s of audio: rtf {:.5}",
        busy.as_secs_f64() * 1e3,
        busy.as_secs_f64() / seconds.max(1e-9)
    );
    println!(
        "slowest block {}: {:.1} µs",
        slowest.1,
        slowest.0.as_secs_f64() * 1e6
    );
    println!("stream: {:?}", stream.stats());
    println!("all actions: {:?}", engine.unhandled_actions());
    println!("last message: {}", engine.last_message());
    println!("calls: {:?}", engine.action_calls());
    let faults = engine.script_faults();
    println!("script faults: {faults:?}");
    println!(
        "faulted scripts: {}",
        faults
            .iter()
            .filter(|f| **f != kontra_engine::Faults::default())
            .count()
    );
    println!(
        "script arena spills: {}, memory after render: {}",
        kontra_lua::alloc::spills(),
        memory()
    );
    write_wav(&out, &audio)?;
    println!("wrote {}", out.display());
    Ok(())
}

/// Resident and peak memory from `/proc/self/status`.
fn memory() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .filter(|l| l.starts_with("VmRSS") || l.starts_with("VmHWM"))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join(", ")
}

fn write_wav(path: &std::path::Path, frames: &[[f32; 2]]) -> std::io::Result<()> {
    let data = (frames.len() * 8) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend(b"RIFF");
    b.extend((36 + data).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(3u16.to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(RATE.to_le_bytes());
    b.extend((RATE * 8).to_le_bytes());
    b.extend(8u16.to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend(b"data");
    b.extend(data.to_le_bytes());
    for s in frames.iter().flatten() {
        b.extend(s.to_le_bytes());
    }
    std::fs::write(path, b)
}

/// Script control `name` and `value` as `Engine::set_control` takes them:
/// a UVI script's by its name among its controls (the last of that name, a
/// widget before a macro), its value an `f64`; a KSP one's UI id is the first
/// one plus its variable's index (persist.rs), its value an integer.
fn control(
    plan: &Plan,
    scripts: &[kontra_engine::ir::Script],
    name: &str,
    value: &str,
) -> Option<(u8, i32, i64)> {
    plan.scripts
        .iter()
        .zip(scripts)
        .enumerate()
        .find_map(|(n, (script, ir))| {
            let slot = u8::try_from(n).ok()?;
            if let Some(foreign) = script.executable.as_foreign() {
                let id = foreign.controls().iter().rposition(|c| c == name)?;
                let value = value.parse::<f64>().ok()?.to_bits() as i64;
                return Some((slot, i32::try_from(id).ok()?, value));
            }
            // As the host compiles it: a performance view's controls take
            // their UI ids in the view's order.
            let view = kontra_host::perf_view::find(&ir.data).map(|(_, v)| v);
            let view: Vec<(&str, kontra_ksp::ControlKind, &[i32])> =
                (view.iter().flat_map(|v| &v.controls))
                    .map(|c| (c.name.as_str(), c.kind, c.params.as_slice()))
                    .collect();
            let compiled = kontra_ksp::compile_with_view(&ir.source, &[], &view).ok()?;
            let bare = |v: &str| v.trim_start_matches(['$', '%', '~', '?', '@', '!']) == name;
            let at = compiled.variables.iter().position(|v| bare(&v.name))?;
            let id = kontra_ksp::FIRST_UI_ID + i32::try_from(at).ok()?;
            Some((slot, id, value.parse().ok()?))
        })
}

/// Builds and installs the effects and responses scripts asked for, between
/// blocks, as the host's rack does off the audio thread.
fn install_requests(engine: &mut Engine, plan: &Plan, client: &kontra_stream::StreamClient) {
    let mut asked = Vec::new();
    engine.drain_requests(|r| asked.push(r));
    for r in asked {
        if std::env::var_os("KONTRA_FX").is_some() {
            let kind = r.effect.as_ref().map(|e| &e.kind);
            println!(
                "installs {:?} slot {} type {:?}: {kind:?}",
                r.at, r.slot, r.ty
            );
        }
        engine.install(Prepared::new(r, Some(plan), RATE));
    }
    // Zone edits (`set_zone_par`), applied together as the host does.
    let mut edits = Vec::new();
    engine.drain_zone_edits(|e| {
        edits.push(e);
        true
    });
    if !edits.is_empty() {
        let started = std::time::Instant::now();
        let mut plan = Plan::clone(engine.plan());
        let done: Vec<_> = (edits.iter()).map(|e| (*e, e.apply(&mut plan))).collect();
        let plan = kontra_prepare::tables(&plan, client).unwrap_or(plan);
        let built = started.elapsed();
        // The old plan comes back in `plan`; the host frees it off audio.
        let mut plan = Arc::new(plan);
        let swapping = std::time::Instant::now();
        engine.swap_plan(&mut plan, &done);
        let swap = swapping.elapsed();
        drop(plan);
        println!(
            "zone swap: {} edits, plan and tables built in {:.2} ms off audio, swap {:.1} µs",
            edits.len(),
            built.as_secs_f64() * 1e3,
            swap.as_secs_f64() * 1e6
        );
    }
}
