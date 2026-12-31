//! Offline performance and between-block engine observations.
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use kontra_engine::{Engine, Prepared, SampleTime, Timed};
use kontra_stream::{Store, StoreConfig};
use serde_json::{Value, json};

use super::{RATE, scenario};

const BLOCK: usize = 128;
const MAX_BLOCK: usize = 4096;
const TAIL_SECONDS: u64 = 20;

pub fn run(path: &Path, scenario_name: &str, oracle: bool) -> Result<(Value, String)> {
    let events = if scenario_name == "user" {
        scenario::user()
    } else {
        scenario::file(Path::new(scenario_name))?
    };
    let (initial, summary) = run_events(path, scenario_name, events, oracle, false)?;
    let result = initial.get("result").context("missing play result")?;
    if scenario_name != "user"
        || result.get("render_complete").and_then(Value::as_bool) != Some(true)
        || result.get("peak_voices").and_then(Value::as_u64) != Some(0)
        || result.pointer("/metrics/rms").and_then(Value::as_f64) != Some(0.0)
    {
        return Ok((initial, summary));
    }
    let keys: Vec<u8> =
        serde_json::from_value(result.get("playable_keys").cloned().unwrap_or_default())?;
    if keys.is_empty() {
        return Ok((initial, summary));
    }
    let (mut retry, text) = run_events(path, "mapped", scenario::mapped(&keys), oracle, false)?;
    if let Some(fields) = retry.get_mut("result").and_then(Value::as_object_mut) {
        fields.insert("initial_attempt".into(), initial);
    }
    Ok((
        retry,
        format!("{summary}  No voices or signal. Retrying mapped keys.\n{text}"),
    ))
}

pub fn segment(path: &Path, part: u64, oracle: bool) -> Result<(Value, String)> {
    let names = [
        "legato slow",
        "legato fast",
        "chord slow",
        "chord fast",
        "repeat slow",
        "repeat fast",
    ];
    let name = names
        .get(usize::try_from(part)?)
        .context("invalid segment")?;
    run_events(path, name, scenario::user_segment(part), oracle, true)
}

fn run_events(
    path: &Path,
    scenario_name: &str,
    events: Vec<scenario::Input>,
    oracle: bool,
    first_onset: bool,
) -> Result<(Value, String)> {
    let end = events.last().map_or(0, |e| e.frame);
    ensure!(end <= u64::from(RATE) * 3600, "scenario exceeds one hour");
    let last_off = scenario_tail_anchor(&events)?;
    let stop = end.max(last_off + TAIL_SECONDS * u64::from(RATE));
    let load_start = std::time::Instant::now();
    let mut ir = kontra_host::instrument::read(path)
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    // KONTRA_SCRIPT_SOURCE=<dir>: script n's source is <dir>/n.ksp when that file exists
    // (the oracle capture loads the same files, so both sides run the same edited script).
    // A file past the last script plays in the next empty slot (a probe).
    if let Some(dir) = std::env::var_os("KONTRA_SCRIPT_SOURCE") {
        for n in 0..5 {
            let Ok(source) = std::fs::read_to_string(Path::new(&dir).join(format!("{n}.ksp")))
            else {
                continue;
            };
            match ir.scripts.get_mut(n) {
                Some(script) => script.source = source,
                None => ir.scripts.push(kontra_engine::ir::Script {
                    name: format!("probe {n}"),
                    slot: n,
                    dialect: kontra_engine::ir::Dialect::Ksp,
                    source,
                    saved: Vec::new(),
                    data: Vec::new(),
                    links: Vec::new(),
                    container: None,
                    player: false,
                    midi_channel: None,
                }),
            }
        }
    }
    let samples: Vec<_> = ir.samples.iter().map(|s| s.name.clone()).collect();
    let group_samples: Vec<Vec<usize>> = ir
        .groups
        .iter()
        .map(|g| g.zones.iter().map(|z| z.sample).collect())
        .collect();
    // KSP sources and optional `.nckp` performance views by slot, so fault PCs
    // compile identically to the host and name variables/arrays accurately.
    let sources: Vec<Option<KspSource>> = (ir.scripts.iter())
        .map(|s| {
            (s.dialect == kontra_engine::ir::Dialect::Ksp).then(|| KspSource {
                source: s.source.clone(),
                view: kontra_host::perf_view::find(&s.data).map(|(_, v)| v),
                player: s.player,
                container: s.container.clone(),
            })
        })
        .collect();
    let mut store = Store::new(StoreConfig::DEFAULT).context("creating sample store")?;
    let loaded = kontra_host::instrument::build(ir, RATE, &mut store);
    // Each script slot's symbol names in id order, as the engine compiled
    // them: a traced action's argument `SYMBOL_BASE + n` is name n.
    let script_symbols = loaded.symbols.clone();
    let diagnostics: Vec<_> = loaded
        .diagnostics
        .iter()
        .map(|d| json!({"impact":format!("{:?}",d.impact), "feature":d.feature, "kind":format!("{:?}", d.kind()), "detail":d.detail}))
        .collect();
    let plan = Arc::new(loaded.plan);
    let zone_samples: Vec<_> = plan
        .zones
        .iter()
        .map(|z| {
            usize::try_from(z.group)
                .ok()
                .and_then(|g| group_samples.get(g))
                .and_then(|g| g.get(usize::from(z.member)))
                .and_then(|id| samples.get(*id))
                .cloned()
        })
        .collect();
    let stream = store.client();
    // KONTRA_INSPECT_LEAN=1: no trace, no per-block JSON: only the audio
    // thread's own work, for timing and profiles.
    let lean = std::env::var_os("KONTRA_INSPECT_LEAN").is_some();
    let mut engine = if lean {
        Engine::new(Arc::clone(&plan), stream.clone(), RATE)
    } else {
        Engine::new_traced(Arc::clone(&plan), stream.clone(), RATE, 262144)
    };
    // Lean timing runs as the host does: no waiting for sample data inside a block.
    engine.set_render_mode(if lean {
        kontra_engine::RenderMode::Live
    } else {
        kontra_engine::RenderMode::Offline
    });
    // As the host does: the zones `on init` moved into a wavetable group play
    // their tables (Conflux picks its table by moving a bank zone in).
    if let Some(tabled) = kontra_prepare::tables(engine.plan(), &stream) {
        engine.swap_plan(&mut Arc::new(tabled), &[]);
    }
    let mut at = 0u64;
    let mut next = 0usize;
    let mut next_tail = last_off;
    let mut trace = Vec::new();
    let mut stage_events: Vec<Value> = engine
        .trace_events()
        .iter()
        .map(|event| super::trace_output::event(event, &plan, &zone_samples, RATE))
        .collect();
    engine.clear_trace();
    let mut route_events = Vec::new();
    let mut missing_blocks = Vec::new();
    let mut settle_timeouts = 0u64;
    let mut peak = 0f32;
    let mut jump = 0f32;
    let mut clipped = 0u64;
    let mut prior = [0f32; 2];
    // KONTRA_INSPECT_BLOCK=N: the host's block size, frames (default 128).
    let block = std::env::var("KONTRA_INSPECT_BLOCK")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map_or(BLOCK, |n| n.clamp(1, MAX_BLOCK));
    let mut audio = vec![[0f32; 2]; block];
    // Each block's time in `Engine::process`, ns, with where it was.
    let mut block_times: Vec<(u64, u64, usize, [u64; 3])> = Vec::new();
    // Monotonic start/end (ns) of each block with input, for `perf record -k CLOCK_MONOTONIC`.
    let mut event_blocks: Vec<[u64; 2]> = Vec::new();
    let mut rendered = Vec::new();
    // Per block: wall ns, minor and major page faults (KONTRA_INSPECT_DUMP).
    let mut extras: Vec<(u64, i64, i64, u64, kontra_lua::probe::Probe)> = Vec::new();
    let (mut peak_voices, mut voice_blocks) = (0usize, 0u64);
    let mut process_time = Duration::ZERO;
    // KONTRA_INSPECT_TIMES=FILE: one line per block, "<cpu ns> <active voices>".
    let times_path = std::env::var_os("KONTRA_INSPECT_TIMES");
    let mut times = String::new();
    let load_ms = load_start.elapsed().as_secs_f64() * 1e3;
    while at < stop {
        let frames = usize::try_from((stop - at).min(block as u64))?;
        let until = at + frames as u64;
        let mut timed = Vec::new();
        let mut cc_in_block = false;
        while let Some(e) = events.get(next).filter(|e| e.frame < until) {
            cc_in_block |= e.description.get("type").and_then(Value::as_str) == Some("cc");
            timed.push(Timed {
                at: SampleTime(e.frame),
                body: e.event,
            });
            next += 1;
        }
        wake_unpurged(&mut engine, &mut store);
        if !stream.settle(Duration::from_secs(5)) {
            settle_timeouts += 1;
        }
        let before = engine.stats().missing_frames;
        let stream_before = stream.stats();
        let script_before = engine.stats();
        let mono_start = monotonic_ns();
        let faults_before = thread_faults();
        let _ = kontra_lua::probe::take();
        let timer = (std::time::Instant::now(), on_cpu());
        if let Some(buf) = audio.get_mut(..frames) {
            engine.process(buf, &timed);
        }
        let spent = timer.0.elapsed();
        process_time += spent;
        let faults_after = thread_faults();
        extras.push((
            u64::try_from(spent.as_nanos()).unwrap_or(u64::MAX),
            faults_after.0 - faults_before.0,
            faults_after.1 - faults_before.1,
            mono_start,
            kontra_lua::probe::take(),
        ));
        peak_voices = peak_voices.max(engine.active_voices());
        voice_blocks += u64::from(engine.active_voices() > 0);
        // Time on the CPU when the kernel reports it: a block the machine
        // preempted is not a spike of ours.
        let cpu = on_cpu()
            .zip(timer.1)
            .map(|(end, start)| end.saturating_sub(start));
        if !timed.is_empty() {
            event_blocks.push([mono_start, monotonic_ns()]);
        }
        let cpu = cpu.unwrap_or_else(|| u64::try_from(spent.as_nanos()).unwrap_or(u64::MAX));
        if times_path.is_some() {
            use std::fmt::Write as _;
            let _ = writeln!(times, "{cpu} {}", engine.active_voices());
        }
        block_times.push((cpu, at, timed.len(), {
            let now = engine.stats();
            [
                now.script_starts - script_before.script_starts,
                now.script_resumes - script_before.script_resumes,
                now.script_turns - script_before.script_turns,
            ]
        }));
        stage_events.extend(
            engine
                .trace_events()
                .iter()
                .map(|event| super::trace_output::event(event, &plan, &zone_samples, RATE)),
        );
        route_events.extend(
            engine
                .trace_route_values()
                .map(|v| super::trace_output::route(&v, &plan, &zone_samples)),
        );
        engine.clear_trace();
        let missed = engine.stats().missing_frames.saturating_sub(before);
        if missed > 0 {
            missing_blocks.push(json!({"start_frame":at, "missing_frames":missed,
                "events":format!("{timed:?}"), "stream_before":format!("{stream_before:?}"),
                "stream_after":format!("{:?}",stream.stats()),
                "voices":engine.inspect_voices().filter(|v| v.missing_frames > 0).map(|v| json!({"zone":v.zone,"sample":zone_samples.get(v.zone),"position":v.position,"missing_frames":v.missing_frames})).collect::<Vec<_>>() }));
        }
        let mut requests = Vec::new();
        engine.drain_requests(|r| requests.push(r));
        for request in requests {
            engine.install(Prepared::new(request, Some(&plan), RATE));
        }
        if let Some(buf) = audio.get(..frames) {
            rendered.extend_from_slice(buf);
            for frame in buf {
                for (sample, previous) in frame.iter().zip(&mut prior) {
                    peak = peak.max(sample.abs());
                    jump = jump.max((sample - *previous).abs());
                    clipped += u64::from(sample.abs() > 1.0);
                    *previous = *sample;
                }
            }
        }
        at = until;
        if !lean && (cc_in_block || (at >= next_tail && at >= last_off)) {
            let voices: Vec<_> = engine
                .inspect_voices()
                .map(|v| {
                    json!({
                        "zone":v.zone, "sample":zone_samples.get(v.zone), "position":v.position,
                        "released":v.released, "gain_before_sample_and_fx":v.gain, "last_render_peak_before_group_fx":v.last_peak,
                        "source_frames_per_output_frame":v.step, "envelope_stage":v.envelope_stage,
                    })
                })
                .collect();
            let routes: Vec<_> = engine.inspect_eq_routes().iter().map(|r| json!({
                "voice_slot":r.voice_slot, "zone":r.zone, "name":r.name, "insert":r.insert, "band":r.band,
                "routed_source":r.source, "contribution_db":r.contribution_db, "band_gain_db":r.band_gain_db,
            })).collect();
            let all_routes: Vec<_> = engine
                .inspect_routes()
                .iter()
                .map(|r| {
                    json!({
                        "voice_slot":r.voice_slot, "zone":r.zone, "name":r.name, "route":super::routes::route(r.route),
                        "current_source":r.source, "current_routed_source":r.routed,
                    })
                })
                .collect();
            let bus_routes: Vec<_> = engine
                .inspect_bus_routes()
                .map(|r| {
                    json!({"bus":r.bus,
                "route":super::routes::route(r.route), "last_applied_amount":r.amount})
                })
                .collect();
            let voice_effect_targets: Vec<_> = engine.inspect_voice_effects().iter().map(|v| json!({
                "voice_slot":v.voice_slot, "zone":v.zone, "insert":v.insert, "target":format!("{:?}",v.target),
            })).collect();
            let shared_effects: Vec<_> = engine.inspect_shared_effects().iter().map(|v| json!({
                "scope":v.scope, "owner":v.owner, "slot":v.slot, "effect":format!("{:?}",v.effect),
            })).collect();
            trace.push(json!({"frame":at, "cc1":engine.controller(1), "cc11":engine.controller(11), "voices":voices, "eq_routes":routes, "all_routes":all_routes, "bus_routes":bus_routes, "voice_effect_targets":voice_effect_targets, "shared_effects":shared_effects}));
            if at >= next_tail && at >= last_off {
                next_tail += u64::from(RATE);
            }
        }
    }
    let left: Vec<_> = engine
        .inspect_voices()
        .map(|v| {
            json!({"zone":v.zone,
        "sample":zone_samples.get(v.zone), "position":v.position, "released":v.released,
        "gain_before_sample_and_fx":v.gain, "last_render_peak_before_group_fx":v.last_peak,
        "source_frames_per_output_frame":v.step, "envelope_stage":v.envelope_stage})
        })
        .collect();
    // Five milliseconds around each controller event, using the second
    // difference as a reproducible high-frequency burst measure.
    let window = usize::try_from(RATE / 200).unwrap_or(0);
    let bursts: Vec<_> = events.iter().filter(|e| e.description.get("type").and_then(Value::as_str) == Some("cc"))
        .filter_map(|e| {
            let frame = usize::try_from(e.frame).ok()?;
            let end = frame.saturating_add(window).min(rendered.len());
            let samples = rendered.get(frame.saturating_sub(window)..end)?;
            let energy: f64 = samples.windows(3).map(|w| {
                let [a, b, c] = w else { return 0.0 };
                a.iter().zip(b).zip(c).map(|((&x, &y), &z)| {
                    let d = f64::from(z - 2.0 * y + x);
                    d * d
                }).sum::<f64>()
            }).sum();
            Some(json!({"frame": e.frame, "event": e.description, "hf_second_difference_energy": energy}))
        }).collect();
    // Stable FNV-1a of the exact little-endian stereo f32 sample bits.
    let mut fingerprint = 0xcbf29ce484222325u64;
    for sample in rendered.iter().flatten() {
        for byte in sample.to_bits().to_le_bytes() {
            fingerprint = (fingerprint ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
    }
    let fingerprint = format!("{fingerprint:016x}");
    if let Some(file) = &times_path {
        std::fs::write(file, &times).context("writing KONTRA_INSPECT_TIMES")?;
    }
    let script_faults = faults(&engine.script_faults(), &sources);
    let preferred = loaded.preferred_container.as_deref();
    let ui = ui_build(path, &loaded.faces, &loaded.pages, &engine, preferred);
    let shown = ui_shown(path, &loaded.faces, &loaded.pages, &engine, preferred);
    let loudest_remaining = engine
        .inspect_voices()
        .map(|v| v.last_peak)
        .fold(0.0_f32, f32::max);
    let burst_peak = bursts
        .iter()
        .filter_map(|b| b.get("hf_second_difference_energy")?.as_f64())
        .fold(0.0_f64, f64::max);
    let octave_bands = super::bands::octave_levels(&rendered, RATE);
    let rms = (rendered
        .iter()
        .map(|[l, r]| f64::from(l * l + r * r) / 2.0)
        .sum::<f64>()
        / rendered.len().max(1) as f64)
        .sqrt();
    // While a note is held: from the first note-on to the last note-off, so a
    // quiet pad is not averaged away by the silent tail.
    let first_on = (events.iter())
        .filter(|e| e.description.get("type").and_then(Value::as_str) == Some("note_on"))
        .map(|e| e.frame)
        .min()
        .unwrap_or(0);
    let held = usize::try_from(first_on).unwrap_or(usize::MAX)
        ..usize::try_from(last_off).unwrap_or(usize::MAX);
    let note_rms = rendered.get(held).map(|held| {
        (held
            .iter()
            .map(|[l, r]| f64::from(l * l + r * r) / 2.0)
            .sum::<f64>()
            / held.len().max(1) as f64)
            .sqrt()
    });
    let octave_time: Vec<_> = rendered
        .chunks(RATE as usize)
        .enumerate()
        .map(|(n, audio)| {
            json!({
                "start_frame": n * RATE as usize, "frames": audio.len(),
                "bands":super::bands::octave_levels(audio, RATE),
            })
        })
        .collect();
    if let Some(path) = std::env::var_os("KONTRA_INSPECT_DUMP") {
        let text: String = block_times
            .iter()
            .zip(&extras)
            .map(|(t, e)| {
                format!(
                    "{} {} {} {} {} {} {} {} {} {} {}\n",
                    t.1,
                    t.0,
                    e.0,
                    e.1,
                    e.2,
                    e.3,
                    e.4.runs,
                    e.4.run_ns,
                    e.4.allocs,
                    e.4.gc_steps,
                    e.4.gc_ns
                )
            })
            .collect();
        std::fs::write(path, text)?;
    }
    let timing = block_timing(&block_times, block);
    // Load window: the first second. Play: everything after it.
    let (load_times, play_times): (Vec<_>, Vec<_>) = block_times
        .iter()
        .copied()
        .partition(|t| t.1 < u64::from(RATE));
    let (load_timing, play_timing) = (
        block_timing(&load_times, block),
        block_timing(&play_times, block),
    );
    let stats = engine.stats();
    let wait_timeouts = engine.offline_wait_timeouts() + settle_timeouts;
    let stream_stats = stream.stats();
    let dropped = engine.trace_dropped();
    let complete = dropped == 0
        && stats.missing_frames == 0
        && wait_timeouts == 0
        && stream_stats.read_errors == 0
        && stream_stats.requests_refused == 0;
    // KONTRA_INSPECT_WAV=<file>: also write what v3 rendered, for offline A/B.
    if let Some(out) = std::env::var_os("KONTRA_INSPECT_WAV") {
        super::oracle::wav(Path::new(&out), &rendered)?;
    }
    let reference = if oracle {
        if complete {
            Some(
                match super::oracle::run(path, &events, &rendered, first_onset) {
                    Ok(value) => value,
                    Err(error) => json!({"status":"error", "reason":format!("{error:#}")}),
                },
            )
        } else {
            Some(
                json!({"status":"error", "reason":"v3 render incomplete; oracle comparison skipped"}),
            )
        }
    } else {
        None
    };
    let mut summary = format!(
        "{}: scenario {scenario_name}, {} input events\n  peak {peak:.6}, clipped samples {clipped}, max sample jump {jump:.6}\n  {} voices active {:.3} s after last note-off (per-voice last-render peak before group FX in JSON)\n  loudest remaining voice peak {loudest_remaining:.8}; EQ route snapshots: {}; max CC-window HF energy {burst_peak:.8}\n  missing sample frames: {}; offline wait timeouts: {wait_timeouts}; render complete: {complete}; audio FNV-1a: {fingerprint}\n",
        loaded.name,
        events.len(),
        left.len(),
        (stop - last_off) as f64 / f64::from(RATE),
        trace.len(),
        stats.missing_frames
    );
    summary.push_str(&super::routes::summary(&route_events));
    summary.push_str(&format!(
        "  block timing ({} frames, budget {:.0} us): p50 {:.0} us, p99 {:.0} us, max {:.0} us\n",
        block,
        timing
            .get("budget_us")
            .and_then(Value::as_f64)
            .unwrap_or(0.0),
        timing.get("p50_us").and_then(Value::as_f64).unwrap_or(0.0),
        timing.get("p99_us").and_then(Value::as_f64).unwrap_or(0.0),
        timing.get("max_us").and_then(Value::as_f64).unwrap_or(0.0)
    ));
    if let Some(reference) = &reference {
        let status = reference
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("error");
        let detail = reference
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("");
        let difference = reference
            .get("comparison")
            .and_then(|r| r.get("level_diff_db"))
            .and_then(Value::as_f64);
        let peak_difference = reference
            .get("comparison")
            .and_then(|r| r.get("peak_diff_db"))
            .and_then(Value::as_f64);
        let native_jump = reference
            .get("native_metrics")
            .and_then(|r| r.get("max_sample_jump"))
            .and_then(Value::as_f64);
        let db =
            |v: Option<f64>| v.map_or_else(|| "unavailable".to_owned(), |x| format!("{x:+.2} dB"));
        let jump = native_jump.map_or_else(|| "unavailable".to_owned(), |x| format!("{x:.6}"));
        summary.push_str(&format!(
            "  oracle: {status}; native minus v3 RMS {}, peak {}; native max jump {jump} {detail}\n",
            db(difference), db(peak_difference)
        ));
    }
    let unanswered_pars = engine.unanswered_pars();
    let unanswered_par_names: Vec<Value> = unanswered_pars
        .iter()
        .take(40)
        .map(|(addr, n)| {
            let name = resolve_par_name(addr[0], &script_symbols);
            json!([name, &addr[1..], n])
        })
        .collect();
    let mut out = json!({"schema_version":1,"command":"play","instrument":path,"engine":"v3",
        "result":{"scenario":scenario_name,"rate":RATE,"events":events.iter().map(|e|json!({"frame":e.frame,"event":e.description})).collect::<Vec<_>>(),
        "trace":trace,"stage_events":stage_events,"script_symbols":script_symbols,"symbol_base":kontra_ksp::SYMBOL_BASE,"route_events":route_events,"route_event_semantics":"values evaluated during CC or note-on processing before smoothing, combining and clamping; dependency flags are structural","trace_events_dropped":dropped,"remaining_voices":left,"metrics":{"peak":peak,"rms":rms,"clipped_samples":clipped,"max_sample_jump":jump,"cc_hf_bursts":bursts,"octave_bands":octave_bands,"octave_time":octave_time},
        "oracle":reference,"diagnostics":diagnostics,"engine_stats":format!("{stats:?}"), "process_ms":process_time.as_secs_f64() * 1e3, "load_ms":load_ms, "script_faults":script_faults, "unhandled_actions":engine.unhandled_actions().iter().map(|(a, n)| json!([format!("{a:?}"), n])).collect::<Vec<_>>(), "unanswered_pars":unanswered_pars.iter().take(40).map(|(p, n)| json!([p, n])).collect::<Vec<_>>(), "action_calls":engine.action_calls().iter().take(12).map(|(a, n)| json!([format!("{a:?}"), n])).collect::<Vec<_>>(), "peak_voices":peak_voices, "blocks_with_voices":voice_blocks, "block_timing":timing, "load_timing":load_timing, "play_timing":play_timing, "event_blocks_mono_ns":event_blocks, "audio_s":stop as f64 / f64::from(RATE), "stream_stats":format!("{stream_stats:?}"), "missing_blocks":missing_blocks, "settle_timeouts":wait_timeouts, "render_complete":complete,"audio_fnv1a64":fingerprint,"unavailable":["instantaneous per-route smoothed values", "controller dependencies hidden inside arbitrary script state"]}});
    if let Some(result) = out.get_mut("result").and_then(Value::as_object_mut) {
        result.insert(
            "unanswered_par_names".into(),
            Value::from(unanswered_par_names),
        );
    }
    // The keys the scripts mark playable ($NI_KEY_TYPE_DEFAULT = 1); when they
    // mark none (UVI, most Kontakt), the keys the zones map.
    let mut playable: Vec<usize> = (engine.keys().iter().enumerate())
        .filter(|(_, k)| k.kind == 1)
        .map(|(n, _)| n)
        .collect();
    if playable.is_empty() {
        playable = mapped_keys(engine.plan().zones.iter().map(|z| z.keys.clone()));
    }
    if let Some(result) = out.get_mut("result").and_then(Value::as_object_mut) {
        result.insert("ui_build".into(), json!(ui));
        result.insert("ui_shown".into(), shown);
        result.insert("playable_keys".into(), json!(playable));
        result.insert("note_rms".into(), json!(note_rms));
    }
    Ok((out, summary))
}

/// Resolves a numeric KSP symbol ID from `engine.unanswered_pars()` back to its
/// `$ENGINE_PAR_*` name using the loaded script symbol tables.
fn resolve_par_name(par_id: i32, script_symbols: &[Box<[Box<str>]>]) -> String {
    if let Some(idx) = par_id
        .checked_sub(kontra_ksp::SYMBOL_BASE)
        .and_then(|d| usize::try_from(d).ok())
    {
        for table in script_symbols {
            if let Some(name) = table.get(idx)
                && name.to_ascii_uppercase().starts_with("$ENGINE_PAR_")
            {
                return name.to_string();
            }
        }
        for table in script_symbols {
            if let Some(name) = table.get(idx) {
                return name.to_string();
            }
        }
    }
    par_id.to_string()
}

/// What the page the editor opens on draws: its script slot, whether it has
/// a wallpaper, whether it uses any picture, and how many controls show
/// (visible, not a panel). A page can build and still draw nothing (Airy
/// Soul opened on its folded Chords player's lone menu); null when the
/// instrument has no page.
fn ui_shown(
    path: &Path,
    faces: &[Option<kontra_host::ui::Face>],
    pages: &[Option<kontra_lua::Ui>],
    engine: &Engine,
    preferred: Option<&str>,
) -> Value {
    let shown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        kontra_host::view::View::of_with_diagnostics_preferring(
            faces,
            pages,
            engine,
            Some(path),
            preferred,
        )
        .0
    }));
    let Ok(Some(view)) = shown else {
        return Value::Null;
    };
    let tree = view.tree();
    let drawn = (tree.widgets.iter().enumerate())
        .filter(|(_, w)| !matches!(w.kind, kontra_ui_model::Kind::Panel))
        .filter(|&(n, _)| tree.visible(kontra_ui_model::WidgetRef(n)))
        .count();
    let wallpaper = has_wallpaper(tree);
    json!({"slot": view.slot, "wallpaper": wallpaper, "pictures": !tree.assets.is_empty(), "drawn": drawn})
}

/// The MIDI keys any of `zones` maps, ascending.
fn mapped_keys(zones: impl Iterator<Item = std::ops::RangeInclusive<u8>>) -> Vec<usize> {
    let mut mapped: Vec<usize> = zones
        .flat_map(|keys| keys.map(usize::from))
        .filter(|&k| k < 128)
        .collect();
    mapped.sort_unstable();
    mapped.dedup();
    mapped
}

/// Whether the first page draws a backdrop: its own wallpaper, or a visible
/// picture covering at least half of it each way (UVI scripts such as
/// Augmented Orchestra paint theirs on a page-sized panel).
fn has_wallpaper(tree: &kontra_ui_model::Interface) -> bool {
    use kontra_ui_model::{AssetKind, Kind, PageRef, WidgetRef};
    let Some(p) = tree.pages.first() else {
        return false;
    };
    p.background.image.is_some()
        || tree.widgets.iter().enumerate().any(|(n, w)| {
            w.page == PageRef(0)
                && matches!(w.kind, Kind::Panel | Kind::Image)
                && tree.visible(WidgetRef(n))
                && w.rect.width >= p.size.width / 2.
                && w.rect.height >= p.size.height / 2.
                && w.images.iter().any(|i| {
                    tree.assets
                        .get(i.asset.0)
                        .is_some_and(|a| matches!(&a.kind, AssetKind::Image(m) if m.size.is_some()))
                })
        })
}

/// Each script slot's UI as the scenario left it: a build error (a panic too)
/// or the unsupported source features by name, with no authored values.
fn ui_build(
    path: &Path,
    faces: &[Option<kontra_host::ui::Face>],
    pages: &[Option<kontra_lua::Ui>],
    engine: &Engine,
    preferred: Option<&str>,
) -> Vec<Value> {
    let library = std::cell::RefCell::new(super::library(path, preferred));
    let meta = |name: &str| library.borrow_mut().meta(name);
    let features = |tree: &kontra_ui_model::Interface| {
        let mut n = std::collections::BTreeMap::<&str, usize>::new();
        for u in &tree.unsupported {
            *n.entry(u.feature.as_str()).or_default() += 1;
        }
        json!({"widgets": tree.widgets.len(), "unsupported": n})
    };
    let one = |slot: usize, face: &Option<kontra_host::ui::Face>, page: &Option<kontra_lua::Ui>| {
        Some(match (face, page) {
            (Some(face), _) => {
                match kontra_host::ui::interface(face, u8::try_from(slot).ok()?, engine, &meta) {
                    Ok(tree) => features(&tree),
                    Err(e) => json!({"error": e.to_string()}),
                }
            }
            (None, Some(page)) => features(&kontra_host::ui::lua::tree(page, &meta)),
            (None, None) => return None,
        })
    };
    (faces.iter().zip(pages).enumerate())
        .filter_map(|(slot, (face, page))| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(slot, face, page)))
                .unwrap_or_else(|_| Some(json!({"error": "panic"})))
                .map(|mut v| {
                    if let Some(fields) = v.as_object_mut() {
                        fields.insert("slot".into(), json!(slot));
                    }
                    v
                })
        })
        .collect()
}

/// Max, p50 and p99 of the per-block process time, and the five slowest blocks.
fn block_timing(times: &[(u64, u64, usize, [u64; 3])], block: usize) -> Value {
    let mut sorted: Vec<u64> = times.iter().map(|t| t.0).collect();
    sorted.sort_unstable();
    let at = |q: f64| {
        let i = ((sorted.len() as f64 * q).ceil() as usize).saturating_sub(1);
        sorted.get(i).copied().unwrap_or(0) as f64 / 1e3
    };
    let mut worst: Vec<_> = times.to_vec();
    worst.sort_unstable_by_key(|t| std::cmp::Reverse(t.0));
    let top: Vec<_> = worst
        .iter()
        .take(5)
        .map(|(ns, frame, events, [starts, resumes, turns])| {
            json!({"us":*ns as f64 / 1e3, "frame":frame, "events":events,
                "script_starts":starts, "script_resumes":resumes, "script_loop_turns":turns})
        })
        .collect();
    let budget = block as f64 / f64::from(RATE) * 1e6;
    json!({"block_frames":block, "budget_us":budget, "blocks":times.len(),
        "mean_us":sorted.iter().sum::<u64>() as f64 / sorted.len().max(1) as f64 / 1e3, "p50_us":at(0.5), "p99_us":at(0.99), "max_us":at(1.0), "top":top})
}

/// This thread's CPU time so far, ns (`CLOCK_THREAD_CPUTIME_ID`).
#[cfg(unix)]
#[allow(unsafe_code)]
fn on_cpu() -> Option<u64> {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec the call fills in.
    let ok = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) } == 0;
    ok.then(|| {
        u64::try_from(t.tv_sec).unwrap_or(0) * 1_000_000_000 + u64::try_from(t.tv_nsec).unwrap_or(0)
    })
}

/// Not measured off Unix.
#[cfg(not(unix))]
fn on_cpu() -> Option<u64> {
    None
}

/// `CLOCK_MONOTONIC`, ns: the clock `perf record -k CLOCK_MONOTONIC` stamps samples with.
#[cfg(unix)]
#[allow(unsafe_code)]
fn monotonic_ns() -> u64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec the call fills in.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    u64::try_from(t.tv_sec).unwrap_or(0) * 1_000_000_000 + u64::try_from(t.tv_nsec).unwrap_or(0)
}

/// Not measured off Unix.
#[cfg(not(unix))]
fn monotonic_ns() -> u64 {
    0
}

/// This thread's (minor, major) page faults so far.
#[cfg(unix)]
#[allow(unsafe_code)]
fn thread_faults() -> (i64, i64) {
    // SAFETY: an all-zero rusage is a valid value the call overwrites.
    let mut r: libc::rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `r` is a valid rusage the call fills in.
    unsafe { libc::getrusage(libc::RUSAGE_THREAD, &mut r) };
    (r.ru_minflt, r.ru_majflt)
}

/// Not measured off Unix.
#[cfg(not(unix))]
fn thread_faults() -> (i64, i64) {
    (0, 0)
}

/// Frame from which the render tail is measured: the last `note_off` when
/// present, otherwise the last event frame (for pure-CC or one-shot scenarios).
fn scenario_tail_anchor(events: &[scenario::Input]) -> Result<u64> {
    let last_event = events
        .iter()
        .map(|e| e.frame)
        .max()
        .context("scenario has no events")?;
    let last_off = events
        .iter()
        .filter(|e| e.description.get("type").and_then(Value::as_str) == Some("note_off"))
        .map(|e| e.frame)
        .max();
    Ok(last_off.unwrap_or(last_event))
}

struct KspSource {
    source: String,
    view: Option<kontra_host::perf_view::View>,
    player: bool,
    container: Option<std::path::PathBuf>,
}

fn cell_name(script: &kontra_ksp::Script, cell: u32, text: bool) -> Option<String> {
    script.variables.iter().find_map(|v| {
        let (b, len, t) = match v.cells {
            kontra_ksp::Cells::Int { base, len } | kontra_ksp::Cells::Real { base, len } => {
                (base, len, false)
            }
            kontra_ksp::Cells::Text { base, len } => (base, len, true),
            _ => return None,
        };
        (t == text && (b..b + len.max(1)).contains(&cell)).then(|| format!("{}[{len}]", v.name))
    })
}

fn poly_name(script: &kontra_ksp::Script, idx: u16) -> Option<String> {
    script.variables.iter().find_map(|v| match v.cells {
        kontra_ksp::Cells::Poly(p) if p == idx => Some(v.name.to_string()),
        _ => None,
    })
}

/// Resolves a fused VM operand (`Src::Cell(n)` / `Src::Poly(n)`) to its KSP variable name.
fn format_src(script: &kontra_ksp::Script, src: &impl std::fmt::Debug) -> String {
    let raw = format!("{src:?}");
    if let Some(cell) = raw
        .strip_prefix("Cell(")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse::<u32>().ok())
    {
        return cell_name(script, cell, false).unwrap_or(raw);
    }
    if let Some(poly) = raw
        .strip_prefix("Poly(")
        .and_then(|s| s.strip_suffix(')'))
        .and_then(|s| s.parse::<u16>().ok())
    {
        return poly_name(script, poly).unwrap_or(raw);
    }
    raw
}

/// Formats one VM instruction with KSP variable and array names resolved across
/// both plain and fused ops.
fn format_op(script: &kontra_ksp::Script, op: &kontra_engine::Op) -> String {
    use kontra_engine::Op;
    let arr = |base: u32, text: bool| {
        cell_name(script, base, text).unwrap_or_else(|| format!("Cell({base})"))
    };
    match op {
        Op::Load(n) => cell_name(script, *n, false).unwrap_or_else(|| format!("{op:?}")),
        Op::Store(n) => cell_name(script, *n, false)
            .map_or_else(|| format!("{op:?}"), |v| format!("Store({v})")),
        Op::LoadAt { base, .. } => {
            cell_name(script, *base, false).map_or_else(|| format!("{op:?}"), |n| format!("{n}[]"))
        }
        Op::StoreAt { base, .. } => cell_name(script, *base, false)
            .map_or_else(|| format!("{op:?}"), |n| format!("StoreAt({n}[])")),
        Op::LoadPoly(n) => poly_name(script, *n).unwrap_or_else(|| format!("{op:?}")),
        Op::StorePoly(n) => {
            poly_name(script, *n).map_or_else(|| format!("{op:?}"), |v| format!("StorePoly({v})"))
        }
        Op::StorePolyDefault(n) => poly_name(script, *n)
            .map_or_else(|| format!("{op:?}"), |v| format!("StorePolyDefault({v})")),
        Op::TLoad(n) => cell_name(script, *n, true).unwrap_or_else(|| format!("{op:?}")),
        Op::TStore(n) => cell_name(script, *n, true)
            .map_or_else(|| format!("{op:?}"), |v| format!("TStore({v})")),
        Op::TLoadAt { base, .. } => {
            cell_name(script, *base, true).map_or_else(|| format!("{op:?}"), |n| format!("{n}[]"))
        }
        Op::TStoreAt { base, .. } => cell_name(script, *base, true)
            .map_or_else(|| format!("{op:?}"), |n| format!("TStoreAt({n}[])")),
        Op::BinTop { bin, b } => format!("BinTop({bin:?}, {})", format_src(script, b)),
        Op::Bin { bin, a, b } => format!(
            "Bin({bin:?}, {}, {})",
            format_src(script, a),
            format_src(script, b)
        ),
        Op::BinTo { bin, a, b, to } => format!(
            "BinTo({bin:?}, {}, {} -> {})",
            format_src(script, a),
            format_src(script, b),
            format_src(script, to)
        ),
        Op::Branch { cmp, a, b, to } => format!(
            "Branch({cmp:?}, {}, {} -> {to})",
            format_src(script, a),
            format_src(script, b)
        ),
        Op::BranchTop { cmp, b, to } => {
            format!("BranchTop({cmp:?}, {} -> {to})", format_src(script, b))
        }
        Op::LoadAtCell { base, i, .. } => format!(
            "LoadAtCell({}[{}])",
            arr(*base, false),
            cell_name(script, *i, false).unwrap_or_else(|| format!("Cell({i})"))
        ),
        Op::LoadAtBin {
            base, bin, a, b, ..
        } => format!(
            "LoadAtBin({}[], {bin:?}, {}, {})",
            arr(*base, false),
            format_src(script, a),
            format_src(script, b)
        ),
        Op::LoadAtTop { base, bin, b, .. } => format!(
            "LoadAtTop({}[], {bin:?}, {})",
            arr(*base, false),
            format_src(script, b)
        ),
        Op::BinStore { bin, to } => format!("BinStore({bin:?} -> {})", format_src(script, to)),
        Op::NextTurn { x, by, top, .. } => {
            format!("NextTurn({}, {by:+} -> {top})", format_src(script, x))
        }
        Op::CmpTop { cmp, b } => format!("CmpTop({cmp:?}, {})", format_src(script, b)),
        Op::CmpTopAnd { cmp, b } => format!("CmpTopAnd({cmp:?}, {})", format_src(script, b)),
        Op::AndTopJump { b, to } => format!("AndTopJump({} -> {to})", format_src(script, b)),
        Op::StoreAtSrc { base, v, .. } => {
            format!(
                "StoreAtSrc({}[], {})",
                arr(*base, false),
                format_src(script, v)
            )
        }
        _ => format!("{op:?}"),
    }
}

/// Disassembles the window leading up to and including `pc`, marking the
/// faulting instruction with `=>`.
fn disassemble_at_pc(script: &kontra_ksp::Script, pc: u32) -> Option<String> {
    let ops: Vec<String> = (pc.saturating_sub(8)..=pc)
        .filter_map(|p| {
            let op = script.program.code.get(p as usize)?;
            let formatted = format_op(script, op);
            Some(if p == pc {
                format!("=> {formatted}")
            } else {
                formatted
            })
        })
        .collect();
    (!ops.is_empty()).then(|| ops.join(" "))
}

fn has_faults(f: &kontra_engine::Faults) -> bool {
    f.divide_by_zero
        + f.out_of_range
        + f.stack_overflow
        + f.loop_limits
        + f.no_coroutine
        + f.bad_code
        > 0
}

/// Each script's runtime faults; the first out-of-range array and divide-by-zero
/// instruction window with variable names resolved.
fn faults(all: &[kontra_engine::Faults], sources: &[Option<KspSource>]) -> Vec<Value> {
    if !all.iter().any(has_faults) {
        return Vec::new();
    }
    let mut conditions = Vec::<String>::new();
    let mut origin: Option<(bool, Option<&std::path::Path>)> = None;
    let compiled: Vec<Option<kontra_ksp::Script>> = sources
        .iter()
        .map(|slot| {
            let s = slot.as_ref()?;
            let scope = (s.player, s.container.as_deref());
            if origin.as_ref() != Some(&scope) {
                conditions.clear();
                origin = Some(scope);
            }
            let set: Vec<&str> = conditions.iter().map(String::as_str).collect();
            let view: Vec<_> = s
                .view
                .iter()
                .flat_map(|v| &v.controls)
                .map(|c| (c.name.as_str(), c.kind, c.params.as_slice()))
                .collect();
            let script = kontra_ksp::compile_with_view(&s.source, &set, &view).ok()?;
            conditions.clone_from(&script.conditions);
            Some(script)
        })
        .collect();
    let array =
        |slot: usize, base: u32, text: bool| cell_name(compiled.get(slot)?.as_ref()?, base, text);
    let window = |slot: usize, pc: u32| -> Option<String> {
        let script = compiled.get(slot)?.as_ref()?;
        disassemble_at_pc(script, pc)
    };
    (all.iter().enumerate())
        .filter(|(_, f)| has_faults(f))
        .map(|(slot, f)| {
            let first = f.first_out_of_range.map(
                |(base, text, index)| json!({"array": array(slot, base, text), "index": index,
                    "pc": f.first_out_of_range_pc, "access": f.first_out_of_range_pc.and_then(|pc| window(slot, pc))}),
            );
            json!({"slot": slot, "out_of_range": f.out_of_range, "first_out_of_range": first,
                "divide_by_zero": f.divide_by_zero, "first_divide_by_zero": f.first_divide_by_zero, "last_error": f.last_error.as_str(),
                "divisor": f.first_divide_by_zero.and_then(|pc| window(slot, pc)),
                "stack_overflow": f.stack_overflow, "loop_limits": f.loop_limits,
                "no_coroutine": f.no_coroutine, "bad_code": f.bad_code, "texts_cut": f.texts_cut})
        })
        .collect()
}

/// As the host does between blocks: loads the purged groups scripts asked
/// for (Conflux unpurges its selected sample layer as a snapshot restores)
/// and completes each request.
fn wake_unpurged(engine: &mut Engine, store: &mut Store) {
    let mut asked = Vec::new();
    engine.drain_unpurges(|u| {
        asked.push(u);
        true
    });
    for u in asked {
        let plan = Arc::clone(engine.plan());
        let samples = (plan.dormant.iter().filter(|d| d.group == u.group))
            .flat_map(|d| d.samples.iter().map(|s| s.file.as_path()));
        let files = kontra_stream::Files::new(samples);
        if let Some((grown, _, _)) = kontra_prepare::wake(&plan, u.group, store, &|s| files.open(s))
        {
            engine.swap_plan(&mut Arc::new(grown), &[]);
            if let Some(heads) = store.take_heads() {
                heads.load(4);
            }
        }
        engine.unpurged(u, true);
    }
}

#[cfg(test)]
mod tests {
    use super::{has_wallpaper, mapped_keys};
    use kontra_ui_model as ui;

    #[test]
    fn playable_keys_fall_back_to_exactly_the_keys_the_zones_map() {
        let zones = [36..=47u8, 60..=60, 44..=50, 120..=255];
        let keys = mapped_keys(zones.iter().cloned());
        for k in 0..128usize {
            let mapped = zones.iter().any(|z| z.contains(&(k as u8)));
            assert_eq!(keys.contains(&k), mapped, "key {k}");
        }
        assert!(keys.windows(2).all(|w| w[0] < w[1]));
    }

    /// A page with pictures but no `background.image` has a backdrop only
    /// when a visible picture covers at least half the page each way.
    #[test]
    fn a_page_sized_picture_panel_is_the_wallpaper_and_a_small_one_is_not() {
        let size = ui::Size {
            width: 720.,
            height: 480.,
        };
        let tree = |w: f64, h: f64, hidden: bool| {
            let mut t = ui::Interface::default();
            t.pages.push(ui::Page {
                size,
                ..Default::default()
            });
            t.assets.push(ui::Asset {
                path: "bg.png".into(),
                kind: ui::AssetKind::Image(ui::ImageMeta {
                    size: Some(size),
                    ..Default::default()
                }),
            });
            let rect = ui::Rect {
                x: 0.,
                y: 0.,
                width: w,
                height: h,
            };
            let mut panel = ui::Widget::new("bg", ui::PageRef(0), rect, ui::Kind::Panel);
            panel
                .images
                .push(ui::ImageUse::new(ui::AssetRef(0), ui::Role::Background));
            panel.hidden = hidden;
            t.widgets.push(panel);
            t
        };
        let (w, h) = (size.width, size.height);
        assert!(has_wallpaper(&tree(w, h, false)));
        assert!(has_wallpaper(&tree(w / 2., h / 2., false)));
        assert!(!has_wallpaper(&tree(w / 2. - 1., h, false)));
        assert!(!has_wallpaper(&tree(w, h / 2. - 1., false)));
        assert!(!has_wallpaper(&tree(w, h, true)));
    }

    #[test]
    fn scenario_tail_anchor_supports_pure_cc_and_note_off_scenarios() {
        use super::{scenario, scenario_tail_anchor};
        use kontra_engine::{Event, HostPattern};
        use serde_json::json;

        // Pure-CC scenario (e.g. SFZ `on_locc64` pedal triggers): falls back to last event frame.
        let pure_cc = vec![
            scenario::Input {
                frame: 0,
                event: Event::midi1(0xB0, 64, 127),
                description: json!({"type": "cc", "cc": 64, "value": 127}),
            },
            scenario::Input {
                frame: 24_000,
                event: Event::midi1(0xB0, 64, 0),
                description: json!({"type": "cc", "cc": 64, "value": 0}),
            },
        ];
        assert_eq!(scenario_tail_anchor(&pure_cc).ok(), Some(24_000));

        // Note scenario with note_off followed by trailing CC: anchors at last note_off.
        let with_note_off = vec![
            scenario::Input {
                frame: 12_000,
                event: Event::NoteOff(HostPattern {
                    port: 0,
                    channel: 0,
                    key: 60,
                    id: -1,
                    clap: true,
                }),
                description: json!({"type": "note_off", "key": 60, "velocity": 100}),
            },
            scenario::Input {
                frame: 48_000,
                event: Event::midi1(0xB0, 1, 64),
                description: json!({"type": "cc", "cc": 1, "value": 64}),
            },
        ];
        assert_eq!(scenario_tail_anchor(&with_note_off).ok(), Some(12_000));

        // Empty scenario still fails cleanly.
        assert!(scenario_tail_anchor(&[]).is_err());
    }

    #[test]
    fn faults_marks_pc_op_and_resolves_fused_src_cells_and_perf_view() {
        use super::{KspSource, faults};
        use kontra_engine::{Faults, Op};
        use kontra_host::perf_view::{View, ViewControl};

        // Mirrors the board#42 expression where `BinTop { bin: Mul, b: Cell(n) }`
        // precedes `IDiv`, plus a `.nckp` performance view control variable and
        // a fused `LoadAtBin` array expression.
        let source = r#"
on init
  load_performance_view("test")
  declare %lut[4] := (0, 1, 2, 3)
  declare $idx := 1
  declare $ve_splits := 2
  declare $result
  $result := 100 / (128 / $ve_splits * $pv_switch)
  $result := 100 / %lut[$idx + $ve_splits]
end on
"#;
        let view = View {
            controls: vec![ViewControl {
                name: "$pv_switch".into(),
                kind: kontra_ksp::ControlKind::Switch,
                params: Vec::new(),
                ints: Vec::new(),
                texts: Vec::new(),
                parent: None,
                menu: Vec::new(),
            }],
            ..View::default()
        };
        let compiled = kontra_ksp::compile_with_view(
            source,
            &[],
            &[("$pv_switch", kontra_ksp::ControlKind::Switch, &[])],
        );
        assert!(compiled.is_ok(), "test KSP script should compile");
        let Ok(script) = compiled else {
            return;
        };
        let idiv_pcs: Vec<u32> = script
            .program
            .code
            .iter()
            .enumerate()
            .filter_map(|(i, op)| matches!(op, Op::IDiv).then(|| u32::try_from(i).ok())?)
            .collect();
        // Expect 3 IDivs: `128 / $ve_splits`, `100 / (...)`, and `100 / %lut[...]`.
        assert!(
            idiv_pcs.len() >= 3,
            "expected at least 3 IDiv ops, got {idiv_pcs:?}"
        );

        let check_pc = |pc: u32| -> String {
            let f = Faults {
                divide_by_zero: 1,
                first_divide_by_zero: Some(pc),
                ..Faults::default()
            };
            let report = faults(
                &[f],
                &[Some(KspSource {
                    source: source.into(),
                    view: Some(view.clone()),
                    player: false,
                    container: None,
                })],
            );
            report
                .first()
                .and_then(|v| v.get("divisor"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned()
        };

        // Second IDiv: outer division after fused `BinTop(Mul, $pv_switch[1])`.
        let outer_div = idiv_pcs.get(1).copied().map(check_pc).unwrap_or_default();
        assert!(
            outer_div.ends_with("=> IDiv"),
            "expected faulting instruction marked with `=> IDiv`, got: {outer_div}"
        );
        assert!(
            outer_div.contains("$pv_switch"),
            "expected fused Src::Cell variable `$pv_switch` resolved via perf view, got: {outer_div}"
        );
        assert!(
            !outer_div.contains("Cell("),
            "expected no raw Cell(...) left unresolved, got: {outer_div}"
        );

        // Third IDiv: division by fused `LoadAtBin(%lut[4][], Add, $idx[1], $ve_splits[1])`.
        let lut_div = idiv_pcs.get(2).copied().map(check_pc).unwrap_or_default();
        assert!(
            lut_div.ends_with("=> IDiv"),
            "expected faulting instruction marked with `=> IDiv`, got: {lut_div}"
        );
        assert!(
            lut_div.contains("%lut") && lut_div.contains("$idx") && lut_div.contains("$ve_splits"),
            "expected LoadAtBin array & Src::Cell operands resolved, got: {lut_div}"
        );
        assert!(
            !lut_div.contains("Cell("),
            "expected no raw Cell(...) left unresolved, got: {lut_div}"
        );
    }
}
