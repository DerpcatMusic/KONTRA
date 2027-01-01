//! An instrument bus: what it carries mixed, then its rack, fader, sends,
//! balance and meter. The audio graph runs it as an
//! [`ir::GraphNodeKind::InstrumentBus`] node.

use std::any::Any;
use std::ops::Range;
use std::sync::Arc;

use kontra_behaviour::pool as rt_pool;
use kontra_effects::matrix::balance;
use kontra_effects::processors::{OversamplingDelays, Responses};
use kontra_effects::summed::{sounds, summed};
use kontra_effects::{MAX_SPAN, Response};
use kontra_ir as ir;
use kontra_plan as plan;

use crate::chain::Chain;
use crate::graph::GraphRuntime;
use crate::group_racks;
use crate::rack::{Live, Rack};
use crate::voice_rack::{self, Unit};

/// Moving one or more buses to another stem: the graph their plan lowers to,
/// built off the audio thread ([`Reroute::new`] / [`Reroute::new_many`]). Each
/// moving bus's fader takes it down together, the graph swaps in once at
/// silence between blocks, any `bus_outputs` overrides clear atomically at
/// swap time, and the faders bring the buses back up without stepping.
pub struct Reroute {
    buses: Box<[usize]>,
    graph: GraphRuntime,
    /// Frames left until the swap.
    left: u32,
    swapped: bool,
}

/// How long a moving bus fades before its graph swaps: eight time constants
/// of the 3.7 ms bus fader, so less than -60 dB of it is left.
const ROUTE_FADE_S: f64 = 0.03;

impl Reroute {
    /// Plan bus indices faded and swapped by this reroute.
    #[must_use]
    pub fn buses(&self) -> &[usize] {
        &self.buses
    }

    /// Builds the lowered graph for `plan` at `rate` so plan bus `bus` can
    /// move to its new stem off the audio thread. Not real-time.
    #[must_use]
    pub fn new(plan: &plan::Plan, rate: u32, bus: usize) -> Box<Self> {
        Self::new_many(plan, rate, &[bus])
    }

    /// Builds one lowered graph for `plan` at `rate` moving all `buses`
    /// atomically in a single fade-and-swap. Not real-time.
    #[must_use]
    pub fn new_many(plan: &plan::Plan, rate: u32, buses: &[usize]) -> Box<Self> {
        let mut sorted: Vec<usize> = buses.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let span = MAX_SPAN as usize;
        Box::new(Self {
            buses: sorted.into_boxed_slice(),
            graph: GraphRuntime::lowered(plan, rate, span, &plan.impulses),
            left: 0,
            swapped: false,
        })
    }

    /// Starts the route in `next`, keeping any superseded fading buses muted
    /// and pending-clear on `BusState` so they never pop back onto their old
    /// stem before the new graph swaps in (works for any bus count).
    /// Allocates nothing.
    pub fn take(
        slot: &mut Option<Box<Self>>,
        next: &mut Option<Box<Self>>,
        buses: &mut [BusState],
        rate: u32,
    ) {
        std::mem::swap(slot, next);
        let left = (ROUTE_FADE_S * f64::from(rate)) as u32;
        if let Some(r) = slot.as_deref_mut() {
            r.left = left;
            for &bi in r.buses.iter() {
                if let Some(b) = buses.get_mut(bi) {
                    if b.reroute_saved_mute.is_none() {
                        b.reroute_saved_mute = Some(b.muted);
                    }
                    b.muted = true;
                    b.reroute_pending_clear = true;
                }
            }
        }
    }

    /// Counts moving buses' fade down by `len` frames. Allocates nothing.
    pub fn step(slot: &mut Option<Box<Self>>, len: usize) {
        if let Some(r) = slot.as_deref_mut()
            && !r.swapped
        {
            r.left = r
                .left
                .saturating_sub(u32::try_from(len).unwrap_or(u32::MAX));
        }
    }

    /// At the end of a block whose fade is over, the new graph takes over,
    /// `bus_outputs` overrides for moved (and superseded) buses clear
    /// atomically at swap time, and each bus's own mute comes back. Only
    /// between blocks: the host sizes a block's stems from
    /// `Engine::output_count` before it renders. Allocates nothing.
    pub fn finish(
        slot: &mut Option<Box<Self>>,
        graph: &mut GraphRuntime,
        buses: &mut [BusState],
        bus_outputs: &mut [Option<u8>],
    ) {
        let Some(r) = slot.as_deref_mut() else {
            return;
        };
        if r.swapped || r.left > 0 {
            return;
        }
        std::mem::swap(graph, &mut r.graph);
        r.swapped = true;
        for (bi, b) in buses.iter_mut().enumerate() {
            if b.reroute_pending_clear {
                b.reroute_pending_clear = false;
                if let Some(ov) = bus_outputs.get_mut(bi) {
                    *ov = None;
                }
            }
            if let Some(muted) = b.reroute_saved_mute.take() {
                b.muted = muted;
            }
        }
    }

    /// Whether bus `bus` is fading to another stem: its mute is held for the
    /// route and set after it.
    pub fn held_mute(buses: &mut [BusState], bus: usize) -> Option<&mut bool> {
        buses.get_mut(bus)?.reroute_saved_mute.as_mut()
    }
}

/// A bus: what it carries mixed, then its rack, fader and balance.
pub struct BusState {
    pub gain: f32,
    /// Mixer mute multiplier (`true` drives the fader smoothly to `0.0`
    /// without touching `gain` or purging voices via `enabled`).
    pub muted: bool,
    pub enabled: bool,
    /// Collapse `0.5 * (L + R)` to mono pre-rack / pre-fader / pre-balance.
    pub mono: bool,
    /// Original mute held while a reroute (or superseded reroute) fades out.
    pub reroute_saved_mute: Option<bool>,
    /// Clear `bus_outputs[bi]` atomically on the next graph swap.
    pub reroute_pending_clear: bool,
    /// Its rack, on what it carries.
    pub rack: Rack,
    /// -1..=1 balance after the rack.
    pub pan: f32,
    /// Pan and volume changes glide as measured natively: each channel's
    /// balance gain at most 1 per 50 ms, the volume a one-pole of 3.7 ms.
    /// An effect's bypass switches at once.
    pub balance: kontra_dsp::core::Fader,
    pub fader: kontra_dsp::core::Fader,
    /// Later buses it feeds, and their levels.
    pub sends: Box<[ir::BusSend]>,
    /// Per-send smoothed levels (`None` snaps to the initial effective level on first use).
    send_levels: Box<[Option<f32>]>,
    send_smooth: f32,
    pub to_main: bool,
    pub mix: Box<[[f32; 2]]>,
    /// A send's scale at each frame of the span, where an oscillator moves it.
    pub scales: Box<[f32]>,
    /// Its output's left and right peaks since they were last taken.
    pub peak: [f32; 2],
    /// The gain and pan its faders last aimed at, and the frames they have
    /// held since; past `settle` frames both faders rest.
    aim: [f32; 2],
    still: u32,
    settle: u32,
    /// Latency-compensation delay for parallel bus racks; zero when none is
    /// needed.
    compensate: StereoDelay,
    /// Latency target every parallel bus is aligned to.
    latency_target: usize,
    delays: Option<OversamplingDelays>,
    /// Set by parallel bus pre-processing so [`run`] skips repeating mono sum
    /// and `bus.rack` processing while still keeping `bus.rack.slots` intact
    /// for live `rack_latency` compensation.
    pub rack_preprocessed: bool,
    /// Set whenever [`run`] leaves non-zero audio in `mix` (or a send writes
    /// into this bus's `mix`), so the engine always clears `mix` before the
    /// next span even after all voices stop and `rack.is_asleep()` is true.
    mix_dirty: bool,
    /// True if any later bus reads this bus's mix as an external sidechain key.
    pub has_sidechain_reader: bool,
}

/// Replaces any non-finite (`NaN` / `±Inf`) stereo sample with `0.0` in-place.
/// Single-pass, branch-light, zero allocations, and performs no writes when the
/// buffer is already finite.
#[inline]
pub fn sanitize_stereo(buf: &mut [[f32; 2]]) {
    for frame in buf.iter_mut() {
        if !frame[0].is_finite() {
            frame[0] = 0.0;
        }
        if !frame[1].is_finite() {
            frame[1] = 0.0;
        }
    }
}

/// Case-insensitive path comparison treating `\` and `/` as equivalent (zero allocs).
fn eq_ir_path_ci(a: &str, b: &str) -> bool {
    let norm = |c: u8| {
        if c == b'\\' {
            b'/'
        } else {
            c.to_ascii_lowercase()
        }
    };
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| norm(x) == norm(y))
}

/// Strips leading `./` or `/` and a trailing file extension without allocating.
fn strip_ir_ext(name: &str) -> &str {
    let s = name.trim();
    let s = s
        .strip_prefix("./")
        .or_else(|| s.strip_prefix(".\\"))
        .unwrap_or(s)
        .trim_start_matches(['/', '\\']);
    match s.rsplit_once('.') {
        Some((head, ext)) if !ext.contains(['/', '\\']) => head,
        _ => s,
    }
}

/// Returns the suffix following the last `ir_samples/` path segment (zero allocs).
fn after_ir_samples(rel: &str) -> Option<&str> {
    const NEEDLE: &[u8] = b"ir_samples/";
    let bytes = rel.as_bytes();
    if bytes.len() < NEEDLE.len() {
        return None;
    }
    let norm = |c: u8| {
        if c == b'\\' {
            b'/'
        } else {
            c.to_ascii_lowercase()
        }
    };
    for start in (0..=bytes.len() - NEEDLE.len()).rev() {
        let boundary_ok = start == 0 || matches!(bytes.get(start - 1), Some(b'/' | b'\\'));
        if boundary_ok
            && bytes
                .get(start..start + NEEDLE.len())
                .is_some_and(|w| w.iter().zip(NEEDLE).all(|(&a, &b)| norm(a) == b))
        {
            return rel.get(start + NEEDLE.len()..);
        }
    }
    None
}

/// Finds `name` in `responses` without allocating or touching disk, preferring
/// exact subpath, `ir_samples/` suffix, and `sample.file` matches over bare stem.
#[must_use]
pub fn find_plan_response(responses: &[(String, ir::Sample)], name: &str) -> Option<usize> {
    let rel = strip_ir_ext(name);
    if let Some(pos) = responses.iter().position(|(n, _)| eq_ir_path_ci(n, rel)) {
        return Some(pos);
    }
    if let Some(after) = after_ir_samples(rel)
        && let Some(pos) = responses.iter().position(|(n, _)| eq_ir_path_ci(n, after))
    {
        return Some(pos);
    }
    let trimmed = name.trim();
    if trimmed.contains(['/', '\\'])
        && let Some(pos) = responses
            .iter()
            .position(|(_, s)| s.file.to_str().is_some_and(|f| eq_ir_path_ci(f, trimmed)))
    {
        return Some(pos);
    }
    let bare = kontra_effects::stem(name);
    responses
        .iter()
        .position(|(n, _)| n.eq_ignore_ascii_case(bare))
}

/// Resolves a disk IR path (absolute or relative to the script's known folders),
/// normalizing Windows separators on Unix.
#[must_use]
pub fn resolve_ir_path(raw: &str, folders: &[Option<&str>]) -> Option<std::path::PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = std::path::Path::new(trimmed);
    if direct.is_file() {
        return Some(direct.to_path_buf());
    }
    let norm = trimmed.replace('\\', "/");
    if norm != trimmed {
        let p = std::path::Path::new(&norm);
        if p.is_file() {
            return Some(p.to_path_buf());
        }
    }
    if std::path::Path::new(&norm).is_absolute() {
        return None;
    }
    let rel = norm.trim_start_matches("./");
    for base_str in folders.iter().flatten().map(|s| s.trim()) {
        if base_str.is_empty() {
            continue;
        }
        let base_dir = std::path::PathBuf::from(base_str.replace('\\', "/"));
        for candidate in [base_dir.join(rel), base_dir.join("ir_samples").join(rel)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Resolves `name` against `responses` (zero-alloc) or `script`'s disk folders;
/// returns `Ok(index)` when indexed in `responses` or `Err(Some(path))` for an external disk file.
pub fn locate_ir_sample(
    responses: &[(String, ir::Sample)],
    name: &str,
    script: Option<&plan::ScriptPlan>,
) -> Result<usize, Option<std::path::PathBuf>> {
    if let Some(found) = find_plan_response(responses, name) {
        return Ok(found);
    }
    let folders = script.map_or([None; 4], |s| {
        [
            s.rc_folder.as_ref().map(|t| t.as_str()),
            s.source_folder.as_ref().map(|t| t.as_str()),
            s.library_folder.as_ref().map(|t| t.as_str()),
            s.factory_folder.as_ref().map(|t| t.as_str()),
        ]
    });
    let Some(path) = resolve_ir_path(name, &folders) else {
        return Err(None);
    };
    if let Some(found) = responses.iter().position(|(_, s)| s.file == path) {
        return Ok(found);
    }
    Err(Some(path))
}

/// Updates dirty-bus markers for every bus whose mix was written (delay tail,
/// sends, or awake rack) and returns `true` iff every bus is asleep and clean.
pub fn mark_active_buses(
    buses: &mut [BusState],
    has_group_inputs: bool,
    bus_dirty_len: &mut [usize],
    dirty_buses: &mut Vec<usize>,
    len: usize,
) -> bool {
    let mark = |bi: usize, dl: &mut [usize], db: &mut Vec<usize>| {
        if let Some(slot) = dl.get_mut(bi) {
            if *slot == 0 && db.len() < db.capacity() {
                db.push(bi);
            }
            if len > *slot {
                *slot = len;
            }
        }
    };
    let mut all_asleep = true;
    for (bi, bus) in buses.iter_mut().enumerate() {
        let (dirty, asleep) = (bus.take_mix_dirty(), bus.is_asleep());
        all_asleep &= asleep && !dirty;
        if dirty || !asleep {
            mark(bi, bus_dirty_len, dirty_buses);
        }
        if !has_group_inputs
            && (dirty || !asleep || bus_dirty_len.get(bi).copied().unwrap_or(0) > 0)
        {
            for s in bus.sends.iter().filter(|s| s.bus > bi) {
                mark(s.bus, bus_dirty_len, dirty_buses);
            }
        }
    }
    all_asleep
}

/// Looks up `(key, law)` in `loaded`, decoding via `decode` on miss and reserving headroom.
pub fn cache_response(
    loaded: &mut Vec<(String, ir::Impulse, Response)>,
    key: &str,
    law: ir::Impulse,
    reserve: usize,
    decode: impl FnOnce() -> Option<Response>,
) -> Option<usize> {
    if let Some(j) = loaded
        .iter()
        .position(|(n, l, _)| n.eq_ignore_ascii_case(key) && *l == law)
    {
        return Some(j);
    }
    loaded.push((key.to_lowercase(), law, decode()?));
    loaded.reserve(reserve);
    Some(loaded.len() - 1)
}

/// Swaps a freshly built convolver (and optional aux lane) into `rack[idx]`.
pub fn install_convolver(
    rack: &mut Rack,
    idx: usize,
    effect: ir::Effect,
    response: &Response,
    with_aux: bool,
) {
    let dsp = kontra_effects::processors::convolver(response);
    let _ = rack.install(idx, Some(effect.clone()), dsp);
    if with_aux && let Some(aux) = rack.aux.as_deref_mut() {
        let _ = aux.install(
            idx,
            Some(effect),
            kontra_effects::processors::convolver(response),
        );
    }
}

/// Replaces non-finite samples across every active stem slice.
#[inline]
pub fn sanitize_stems(stems: &mut [&mut [[f32; 2]]]) {
    for stem in stems.iter_mut() {
        sanitize_stereo(stem);
    }
}

/// A stereo bus delay built on the shared `DelayLine` primitive, with a
/// runtime-adjustable integer delay up to its preallocated capacity.
struct StereoDelay {
    left: kontra_dsp::core::DelayLine,
    right: kontra_dsp::core::DelayLine,
    delay: usize,
    max: usize,
    /// Remaining frames until the delay line is guaranteed silent.
    tail: usize,
}

impl StereoDelay {
    fn new(max_frames: usize) -> Self {
        let left = kontra_dsp::core::DelayLine::new(max_frames);
        let right = kontra_dsp::core::DelayLine::new(max_frames);
        Self {
            left,
            right,
            delay: 0,
            max: max_frames,
            tail: 0,
        }
    }

    fn set_delay(&mut self, frames: usize) {
        self.delay = frames.min(self.max);
        self.left.set_len(self.delay);
        self.right.set_len(self.delay);
    }

    #[inline]
    fn is_asleep(&self) -> bool {
        self.tail == 0
    }

    #[inline]
    fn process(&mut self, io: &mut [[f32; 2]]) {
        if self.max == 0 {
            return;
        }
        let has_input = io.iter().any(|&[l, r]| l != 0.0 || r != 0.0);
        if !has_input && self.tail == 0 {
            return;
        }
        if self.delay == 0 {
            for frame in io.iter() {
                self.left.push(frame[0]);
                self.right.push(frame[1]);
            }
            self.tail = if has_input {
                self.max
            } else {
                self.tail.saturating_sub(io.len())
            };
            return;
        }
        for frame in io.iter_mut() {
            let out = [self.left.read_len(), self.right.read_len()];
            self.left.push(frame[0]);
            self.right.push(frame[1]);
            *frame = out;
        }
        self.tail = if has_input {
            self.max
        } else {
            self.tail.saturating_sub(io.len())
        };
    }
}

/// Whole-frame processing latency of a bus's active insert rack.
fn rack_latency(inserts: &[Option<ir::Effect>], delays: OversamplingDelays) -> usize {
    inserts
        .iter()
        .flatten()
        .filter(|e| !e.bypass && e.output != 0.0)
        .map(|e| delays.latency(&e.kind) as usize)
        .sum()
}

/// Largest latency the rack can have while live bypasses or parameter edits
/// toggle its slots on and off.
fn rack_max_latency(inserts: &[Option<ir::Effect>], delays: OversamplingDelays) -> usize {
    inserts
        .iter()
        .flatten()
        .map(|e| delays.latency(&e.kind) as usize)
        .sum()
}

/// Longer than either fader takes to land (the 3.7 ms volume one-pole
/// reaches its fixed point, the balance moves at most 1 per 50 ms).
const SETTLE_S: f32 = 0.25;

/// Sample-rate-invariant linear ramp rate for `BusSend` levels (2.5 ms full-scale:
/// click-free on live `BusSend` edits while settling within 120 frames @ 48 kHz).
const BUS_SEND_RAMP_S: f32 = 0.0025;

fn bus_send_smooth_coef(rate: u32) -> f32 {
    1.0 / (BUS_SEND_RAMP_S * rate.max(1) as f32).max(1.0)
}

/// Mixes `src` into `dst` with a per-sample smoothed send level (zero clicks on
/// `LiveEdit::BusSend` or non-LFO modulated send changes).
#[inline]
fn mix_bus_send_smoothed(
    dst: &mut [[f32; 2]],
    src: &[[f32; 2]],
    state: Option<&mut Option<f32>>,
    target: f32,
    alpha: f32,
    pl: f32,
    pr: f32,
) {
    let Some(slot) = state else {
        let (gl, gr) = (target * pl, target * pr);
        for (o, m) in dst.iter_mut().zip(src.iter()) {
            o[0] += m[0] * gl;
            o[1] += m[1] * gr;
        }
        return;
    };
    let level = match slot {
        Some(cur) => cur,
        None => {
            *slot = Some(target);
            let (gl, gr) = (target * pl, target * pr);
            for (o, m) in dst.iter_mut().zip(src.iter()) {
                o[0] += m[0] * gl;
                o[1] += m[1] * gr;
            }
            return;
        }
    };
    if (*level - target).abs() <= 1e-6 {
        *level = target;
        let (gl, gr) = (target * pl, target * pr);
        for (o, m) in dst.iter_mut().zip(src.iter()) {
            o[0] += m[0] * gl;
            o[1] += m[1] * gr;
        }
        return;
    }
    let mut cur = *level;
    for (o, m) in dst.iter_mut().zip(src.iter()) {
        let delta = target - cur;
        cur += delta.clamp(-alpha, alpha);
        o[0] += m[0] * cur * pl;
        o[1] += m[1] * cur * pr;
    }
    if (cur - target).abs() <= 1e-6 {
        cur = target;
    }
    *level = cur;
}

/// Bus gain threshold at or below -119.9 dB (`<= 1.01e-6`), matching UVI's
/// -120 dB muted bus floor so output-isolated silent buses skip inert FX work.
const SILENT_BUS_GAIN: f32 = 1.01e-6;

impl BusState {
    /// Every bus of `plan`, each starting muted when the plan silences it
    /// ([`plan::Plan::silenced_buses`]).
    #[must_use]
    pub fn all(plan: &plan::Plan, rate: u32) -> Vec<Self> {
        let delays = OversamplingDelays::measure(rate);
        let max = plan
            .buses
            .iter()
            .map(|b| rack_max_latency(&b.inserts, delays))
            .max()
            .unwrap_or(0);
        let mut sc_readers = vec![false; plan.buses.len()];
        for b in &plan.buses {
            for e in b.inserts.iter().flatten() {
                let sc = match &e.kind {
                    ir::EffectKind::Compressor(c) => c.sidechain_bus,
                    ir::EffectKind::Gate(g) => g.sidechain_bus,
                    ir::EffectKind::MultibandComp(m) => m.sidechain_bus,
                    ir::EffectKind::Transient(t) => t.sidechain_bus,
                    _ => None,
                };
                if let Some(src) = sc.map(usize::from)
                    && let Some(flag) = sc_readers.get_mut(src)
                {
                    *flag = true;
                }
            }
        }
        plan.buses
            .iter()
            .zip(plan.silenced_buses())
            .enumerate()
            .map(|(bi, (b, muted))| {
                let mut state = Self {
                    muted,
                    has_sidechain_reader: sc_readers.get(bi).copied().unwrap_or(false),
                    ..Self::new_with_delay(b, rate, (max > 0).then_some(delays), max)
                };
                state.rack.set_phase_stagger(bi);
                state
            })
            .collect()
    }

    #[must_use]
    pub fn new(b: &plan::Bus, rate: u32) -> Self {
        Self::new_with_delay(b, rate, None, 0)
    }

    fn new_with_delay(
        b: &plan::Bus,
        rate: u32,
        delays: Option<OversamplingDelays>,
        target: usize,
    ) -> Self {
        let mut compensate = StereoDelay::new(target);
        if let Some(d) = delays {
            compensate.set_delay(target.saturating_sub(rack_latency(&b.inserts, d)));
        }
        Self {
            gain: b.gain,
            muted: false,
            enabled: b.enabled,
            mono: b.mono,
            reroute_saved_mute: None,
            reroute_pending_clear: false,
            rack: Rack::routed(
                &b.inserts,
                rate,
                kontra_effects::processors::Responses(&[], &[]),
                &b.mods,
                &b.blends,
            )
            .with_lfos(&b.lfos),
            pan: b.pan,
            balance: kontra_dsp::core::Fader::new(rate, 0.0, 50.0),
            fader: kontra_dsp::core::Fader::new(rate, 3.7, 0.0),
            send_levels: vec![None; b.sends.len()].into(),
            send_smooth: bus_send_smooth_coef(rate),
            sends: b.sends.clone().into(),
            to_main: b.to_main,
            mix: vec![[0.0; 2]; MAX_SPAN as usize].into(),
            scales: vec![1.0; MAX_SPAN as usize].into(),
            peak: [0.0; 2],
            aim: [b.gain, b.pan],
            still: 0,
            settle: (SETTLE_S * rate as f32) as u32,
            compensate,
            latency_target: target,
            delays,
            rack_preprocessed: false,
            mix_dirty: false,
            has_sidechain_reader: false,
        }
    }

    /// True when this bus's output fader is settled at or below -120 dB (`<= 1.01e-6`)
    /// and nothing taps audio before the fader (pre-FX sends, pre-fader sends,
    /// rack aux sends, or downstream bus sidechains).
    #[must_use]
    #[inline]
    pub fn is_output_silenced(&self) -> bool {
        let effective_gain = if self.muted { 0.0 } else { self.gain };
        self.fader.is_silent_at(effective_gain, SILENT_BUS_GAIN)
            && !self.has_sidechain_reader
            && !self.sends.iter().any(|s| s.pre_fx || !s.post_fader)
            && !self.rack.has_sends()
    }

    /// True when both the bus insert rack and its parallel-latency compensation
    /// delay have drained to silence.
    #[must_use]
    pub fn is_asleep(&self) -> bool {
        self.rack.is_asleep() && self.compensate.is_asleep()
    }

    /// Takes and clears the dirty flag set whenever [`run`] wrote non-silent
    /// audio into `mix` (including from latency-compensation tail or bus sends).
    pub fn take_mix_dirty(&mut self) -> bool {
        std::mem::take(&mut self.mix_dirty)
    }

    /// Whether this span of `len` frames leaves the bus as it is: its mix
    /// (after the rack) is silent and its faders rest, so the fader, sends,
    /// balance and meter would change neither a sample nor their state.
    /// The meter here is only the peak since the last take (a silent span
    /// leaves it as it is); its fall is the editor's, fed by those takes,
    /// so an idle bus's meter keeps falling.
    pub fn idle(&mut self, len: usize) -> bool {
        let mix = self.mix.get(..len).unwrap_or_default();
        let effective_gain = if self.muted { 0.0 } else { self.gain };
        let aim = [effective_gain, self.pan];
        if aim != self.aim
            || self
                .send_levels
                .iter()
                .zip(self.sends.iter())
                .enumerate()
                .any(|(n, (&cur, s))| {
                    cur.is_some_and(|c| (c - s.level * self.rack.send_scale(n)).abs() > 1e-6)
                })
        {
            (self.aim, self.still) = (aim, 0);
        }
        let resting = self.still >= self.settle;
        let frames = u32::try_from(len).unwrap_or(u32::MAX);
        self.still = self.still.saturating_add(frames);
        resting && mix.iter().all(|m| *m == [0.0; 2])
    }
}

/// Runs bus `at` of `buses` over the first `len` frames of its mix: its
/// rack (writing the instrument's send `taps`), then, unless it idles,
/// pre-fader sends, the fader's glide, post-fader sends, the balance and the
/// meter. A send reaches only a later bus (an earlier one would hear it a
/// span late: none). Allocates nothing.
pub fn run(
    buses: &mut [BusState],
    at: usize,
    live: &Live,
    taps: &mut [Box<[[f32; 2]]>],
    rate: u32,
    len: usize,
) {
    let Some((earlier, rest)) = buses.split_at_mut_checked(at) else {
        return;
    };
    let Some((bus, later)) = rest.split_first_mut() else {
        return;
    };
    let preprocessed = std::mem::take(&mut bus.rack_preprocessed);
    let mut skipped_asleep_rack = false;
    let mut followed = false;
    if !preprocessed && bus.is_asleep() {
        // Apply live bypass/send updates before inspecting `has_sends()`,
        // `has_external_sidechain()`, and active rack latency.
        bus.rack.follow(live);
        followed = true;
        let mix_silent = bus
            .mix
            .get(..len)
            .is_none_or(|m| m.iter().all(|f| *f == [0.0; 2]));
        if mix_silent && !bus.rack.has_external_sidechain() {
            if let Some(delays) = bus.delays {
                let active = rack_latency(&bus.rack.slots, delays);
                bus.compensate
                    .set_delay(bus.latency_target.saturating_sub(active));
            }
            bus.rack.tick_asleep(len);
            if bus.idle(len) {
                return;
            }
            skipped_asleep_rack = true;
        } else if bus.is_output_silenced() {
            if let Some(delays) = bus.delays {
                let active = rack_latency(&bus.rack.slots, delays);
                bus.compensate
                    .set_delay(bus.latency_target.saturating_sub(active));
            }
            if let Some(mix) = bus.mix.get_mut(..len) {
                mix.fill([0.0; 2]);
            }
            let effective_gain = if bus.muted { 0.0 } else { bus.gain };
            bus.fader.settle_silent(effective_gain);
            bus.rack.tick_asleep(len);
            let _ = bus.idle(len);
            return;
        }
    }
    if !skipped_asleep_rack {
        if !preprocessed
            && bus.mono
            && let Some(mix) = bus.mix.get_mut(..len)
        {
            for s in mix.iter_mut() {
                let m = 0.5 * (s[0] + s[1]);
                *s = [m, m];
            }
        }
        let mut scales = std::mem::take(&mut bus.scales);
        let has_pre_fx = bus.sends.iter().any(|s| s.pre_fx);
        if has_pre_fx {
            if !followed {
                bus.rack.follow(live);
                followed = true;
            }
            if let Some(mix) = bus.mix.get(..len)
                && !mix.iter().all(|m| *m == [0.0; 2])
            {
                for (n, send) in bus.sends.iter().enumerate().filter(|(_, s)| s.pre_fx) {
                    let Some(to) = send.bus.checked_sub(at + 1).and_then(|k| later.get_mut(k))
                    else {
                        continue;
                    };
                    to.mix_dirty = true;
                    let [[pl, _], [_, pr]] = balance(send.pan);
                    if bus.rack.send_moves(n) {
                        let sc = scales.get_mut(..len).unwrap_or_default();
                        bus.rack.send_scales(live, n, 1.0 / rate as f32, sc);
                        for ((o, m), g) in to.mix.iter_mut().zip(mix.iter()).zip(sc.iter()) {
                            let level = send.level * g;
                            o[0] += m[0] * level * pl;
                            o[1] += m[1] * level * pr;
                        }
                        if let (Some(slot), Some(&last)) = (bus.send_levels.get_mut(n), sc.last()) {
                            *slot = Some(send.level * last);
                        }
                    } else {
                        let target = send.level * bus.rack.send_scale(n);
                        mix_bus_send_smoothed(
                            to.mix.get_mut(..len).unwrap_or_default(),
                            mix,
                            bus.send_levels.get_mut(n),
                            target,
                            bus.send_smooth,
                            pl,
                            pr,
                        );
                    }
                }
            }
        }
        bus.scales = scales;
        if let Some(mix) = bus.mix.get_mut(..len) {
            if !followed && !preprocessed {
                bus.rack.follow(live);
            }
            if let Some(delays) = bus.delays {
                // Live bypass / output edits change the active rack delay; keep
                // the bus aligned to the same global target without reallocating.
                let active = rack_latency(&bus.rack.slots, delays);
                bus.compensate
                    .set_delay(bus.latency_target.saturating_sub(active));
            }
            if !preprocessed {
                bus.rack
                    .process_with_sidechain_buses(mix, earlier, taps, live.tempo);
            }
            // Sanitize before latency compensation so non-finite FX output cannot
            // poison `StereoDelay`'s ring buffer across subsequent blocks.
            sanitize_stereo(mix);
            bus.compensate.process(mix);
            sanitize_stereo(mix);
        }
        if bus.idle(len) {
            return;
        }
    }
    bus.mix_dirty = true;
    let Some(mix) = bus.mix.get_mut(..len) else {
        return;
    };
    for post in [false, true] {
        if post {
            let effective_gain = if bus.muted { 0.0 } else { bus.gain };
            bus.fader.process(mix, effective_gain, [1.0; 2]);
        }
        let sends = bus.sends.iter().enumerate();
        for (n, send) in sends.filter(|(_, s)| !s.pre_fx && s.post_fader == post) {
            let Some(to) = send.bus.checked_sub(at + 1).and_then(|k| later.get_mut(k)) else {
                continue;
            };
            to.mix_dirty = true;
            let [[pl, _], [_, pr]] = balance(send.pan);
            if bus.rack.send_moves(n) {
                // An oscillator moves the level every frame, so the result
                // does not depend on where blocks split.
                let scales = bus.scales.get_mut(..len).unwrap_or_default();
                bus.rack.send_scales(live, n, 1.0 / rate as f32, scales);
                for ((o, m), g) in to.mix.iter_mut().zip(mix.iter()).zip(scales.iter()) {
                    let level = send.level * g;
                    o[0] += m[0] * level * pl;
                    o[1] += m[1] * level * pr;
                }
                if let (Some(slot), Some(&last)) = (bus.send_levels.get_mut(n), scales.last()) {
                    *slot = Some(send.level * last);
                }
                continue;
            }
            let target = send.level * bus.rack.send_scale(n);
            mix_bus_send_smoothed(
                to.mix.get_mut(..len).unwrap_or_default(),
                mix,
                bus.send_levels.get_mut(n),
                target,
                bus.send_smooth,
                pl,
                pr,
            );
        }
    }
    let [[l, _], [_, r]] = balance(bus.pan);
    bus.balance.process(mix, 1.0, [l, r]);
    sanitize_stereo(mix);
    for m in mix.iter() {
        bus.peak = [bus.peak[0].max(m[0].abs()), bus.peak[1].max(m[1].abs())];
    }
}

const PRIVATE_CHAINS: usize = 4096;
const FX_REQUESTS_CAP: usize = 32;

pub struct BuiltChains {
    pub group_split: Box<[Option<usize>]>,
    pub chains: Vec<Chain>,
    pub group_chain: Box<[Option<u16>]>,
    pub group_private: Box<[Option<u16>]>,
    pub group_moved: Box<[bool]>,
    /// CSR offsets (`len == groups.len() + 1`) into `group_owned_chains` for O(1) `follow_groups`.
    pub group_owned_off: Box<[u32]>,
    /// Chain indices owned by each group (`c.owner() == Some(g)`).
    pub group_owned_chains: Box<[u16]>,
    /// Pre-allocated list of moved groups (capacity `groups.len()`, zero RT allocs).
    pub moved_groups: Vec<usize>,
    /// Pre-allocated list of awake/active chain indices (capacity `chains.len()`, zero RT allocs).
    pub awake_chains: Vec<usize>,
    /// Per-chain membership flag for `awake_chains`.
    pub chain_awake: Box<[bool]>,
}

#[must_use]
pub fn build_chains_for(
    groups: &[plan::Group],
    voice_units: &[Arc<[Unit]>],
    impulses: &[Option<Response>],
    bus_count: usize,
    has_graph: bool,
    rate: u32,
) -> BuiltChains {
    build_chains_for_with_redirects(
        groups,
        voice_units,
        impulses,
        bus_count,
        has_graph,
        false,
        rate,
    )
}

#[must_use]
pub fn build_chains_for_with_redirects(
    groups: &[plan::Group],
    voice_units: &[Arc<[Unit]>],
    impulses: &[Option<Response>],
    bus_count: usize,
    has_graph: bool,
    allow_own_twins: bool,
    rate: u32,
) -> BuiltChains {
    let group_split: Box<[Option<usize>]> = groups
        .iter()
        .zip(voice_units)
        .map(|(g, u)| group_racks::split(g, u))
        .collect();
    let shared: Vec<Vec<(u8, ir::Effect)>> = groups
        .iter()
        .zip(voice_units)
        .zip(&group_split)
        .map(|((g, units), split)| {
            g.inserts
                .iter()
                .enumerate()
                .take(split.unwrap_or(usize::MAX))
                .filter(|&(n, _)| !units.iter().any(|u| usize::from(u.insert) == n))
                .filter_map(|(n, e)| Some((u8::try_from(n).ok()?, e.clone()?)))
                .filter(|(_, e)| summed(e))
                .collect()
        })
        .collect();
    let make_group_rack = |g: usize| {
        let from = group_split.get(g).copied().flatten()?;
        Some((
            g,
            Rack::new(&group_racks::slots(groups.get(g)?, from), rate, impulses),
        ))
    };
    let mut chains: Vec<Chain> = Vec::new();
    let group_chain: Box<[Option<u16>]> = (0..groups.len())
        .map(|g| {
            let sections = shared.get(g)?.clone();
            let split = group_split.get(g).copied().flatten();
            if !sections.iter().any(|(_, e)| sounds(e)) && split.is_none() {
                return None;
            }
            if let Some(direct) = groups.get(g).and_then(|g| g.direct_out) {
                let mut chain = Chain::new(usize::MAX, sections, make_group_rack(g), rate);
                chain.graph_group = Some(g);
                chain.direct_out = Some(direct);
                chains.push(chain);
                return u16::try_from(chains.len() - 1).ok();
            }
            if has_graph {
                let mut chain = Chain::new(usize::MAX, sections, make_group_rack(g), rate);
                (chain.graph_group, chain.to_graph_group) = (Some(g), true);
                chains.push(chain);
                return u16::try_from(chains.len() - 1).ok();
            }
            let (bus, own) = (groups.get(g).map_or(0, |g| g.bus), split.map(|_| g));
            let at = chains
                .iter()
                .position(|c| c.bus == bus && c.sections == sections && c.owner() == own)
                .unwrap_or_else(|| {
                    chains.push(Chain::new(bus, sections, make_group_rack(g), rate));
                    chains.len() - 1
                });
            u16::try_from(at).ok()
        })
        .collect();
    for n in 0..chains.len() {
        let Some((sections, own, graph_group, direct_out)) = chains
            .get(n)
            .map(|c| (c.sections.clone(), c.owner(), c.graph_group, c.direct_out))
        else {
            continue;
        };
        // Exclusive per-group chains (`own.is_some()`) are retargeted in place via
        // `retarget_group_chain` rather than eagerly cloning `bus_count` twin Racks,
        // unless a script actually uses per-note `redirect_output` across buses.
        if direct_out.is_some() || (own.is_some() && !allow_own_twins) {
            continue;
        }
        for bus in 0..bus_count {
            if !chains.iter().any(|c| {
                c.bus == bus && c.sections == sections && c.owner() == own && c.direct_out.is_none()
            }) {
                let mut twin =
                    Chain::new(bus, sections.clone(), own.and_then(make_group_rack), rate);
                twin.graph_group = graph_group;
                chains.push(twin);
            }
        }
    }
    let mut left = PRIVATE_CHAINS;
    let group_private: Box<[Option<u16>]> = (0..groups.len())
        .map(|g| {
            if has_graph || group_split.get(g).copied().flatten().is_some() {
                return None;
            }
            let sections = shared.get(g).filter(|s| !s.is_empty())?;
            left = left.checked_sub(1)?;
            let mut chain = Chain::new(
                groups.get(g).map_or(0, |g| g.bus),
                sections.clone(),
                None,
                rate,
            );
            chain.private = true;
            chains.push(chain);
            u16::try_from(chains.len() - 1).ok()
        })
        .collect();
    let mut counts = vec![0u32; groups.len()];
    for chain in &chains {
        if let Some(g) = chain.owner()
            && let Some(c) = counts.get_mut(g)
        {
            *c += 1;
        }
    }
    let mut group_owned_off = Vec::with_capacity(groups.len() + 1);
    let mut total = 0u32;
    for &c in &counts {
        group_owned_off.push(total);
        total += c;
    }
    group_owned_off.push(total);
    let mut group_owned_chains = vec![0u16; total as usize];
    let mut cursor = group_owned_off.clone();
    for (ci, chain) in chains.iter().enumerate() {
        if let Some(g) = chain.owner()
            && let Some(pos) = cursor.get_mut(g)
            && let Ok(ci16) = u16::try_from(ci)
        {
            if let Some(dst) = group_owned_chains.get_mut(*pos as usize) {
                *dst = ci16;
            }
            *pos += 1;
        }
    }
    let chain_count = chains.len();
    BuiltChains {
        group_split,
        chains,
        group_chain,
        group_private,
        group_moved: vec![false; groups.len()].into(),
        group_owned_off: group_owned_off.into(),
        group_owned_chains: group_owned_chains.into(),
        moved_groups: Vec::with_capacity(groups.len()),
        awake_chains: Vec::with_capacity(chain_count),
        chain_awake: vec![false; chain_count].into(),
    }
}

pub struct PreparedGroupRacks {
    pub mutated: Vec<(usize, Vec<Option<ir::Effect>>)>,
    pub voice_units: Box<[Arc<[Unit]>]>,
    pub built: BuiltChains,
    pub voice_racks: Vec<Vec<Unit>>,
    pub voice_comb_lines: Vec<Vec<[f32; 2]>>,
    pub most_units: usize,
    pub comb_frames: usize,
}

impl PreparedGroupRacks {
    #[must_use]
    pub fn build_from(
        groups: &[plan::Group],
        plan: &plan::Plan,
        rate: u32,
        mutated: Vec<(usize, Vec<Option<ir::Effect>>)>,
    ) -> Self {
        let rate = rate.max(1);
        let voice_units: Box<[Arc<[Unit]>]> = groups
            .iter()
            .map(|g| voice_rack::template(g, rate))
            .collect();
        let has_graph = plan.graph.as_ref().is_some_and(|g| {
            g.nodes
                .iter()
                .any(|n| matches!(n.kind, ir::GraphNodeKind::GroupInput { .. }))
        });
        let guarded = group_racks::groups_with_zone_pan_guard(groups, &plan.zones);
        let built = build_chains_for_with_redirects(
            &guarded,
            &voice_units,
            &plan.impulses,
            plan.buses.len(),
            has_graph,
            plan.redirects_output(),
            rate,
        );
        let most_units = voice_units.iter().map(|u| u.len()).max().unwrap_or(0);
        let comb_frames = voice_units
            .iter()
            .map(|u| voice_rack::combs(u))
            .max()
            .unwrap_or(0)
            * voice_rack::comb_line(rate);
        let pool = 2 * plan.voices + 1;
        Self {
            mutated,
            voice_units,
            built,
            voice_racks: (0..if most_units > 0 { pool } else { 0 })
                .map(|_| Vec::with_capacity(most_units))
                .collect(),
            voice_comb_lines: (0..if comb_frames > 0 { pool } else { 0 })
                .map(|_| vec![[0.0; 2]; comb_frames])
                .collect(),
            most_units,
            comb_frames,
        }
    }
}

/// One pre-allocated stereo send-tap scratch buffer (`MAX_SPAN` frames).
pub type TapBuffer = Box<[[f32; 2]]>;

/// Off-thread pre-built rack replacements swapped into the live engine with zero RT allocs.
#[derive(Default)]
pub struct PreparedRacks {
    pub program: Option<Rack>,
    pub sends: Option<Box<[Rack]>>,
    pub taps: Option<Box<[TapBuffer]>>,
    pub main: Option<Rack>,
    pub buses: Vec<(usize, Rack)>,
    pub groups: Option<PreparedGroupRacks>,
    pub knobs: Option<Vec<(ir::RackAt, u8, kontra_behaviour::Positions)>>,
    pub dirty_knobs: Vec<ir::RackAt>,
    pub route: Option<Box<Reroute>>,
}

impl PreparedRacks {
    /// Only a change in execution sites needs new racks. The editor calls this
    /// off the audio thread, before publishing the edited group.
    #[must_use]
    pub fn for_group_edit(
        old: &plan::Group,
        plan: &plan::Plan,
        index: usize,
        rate: u32,
    ) -> Option<Self> {
        let new = plan.groups.get(index)?;
        if new.inserts.is_empty() {
            return None;
        }
        let before = voice_rack::template(old, rate);
        let after = voice_rack::template(new, rate);
        if before
            .iter()
            .map(|u| u.insert)
            .eq(after.iter().map(|u| u.insert))
            && group_racks::split(old, &before) == group_racks::split(new, &after)
        {
            return None;
        }
        // A route edit replaces neither the slot definitions nor the script knobs.
        Some(Self {
            groups: Some(PreparedGroupRacks::build_from(
                &plan.groups,
                plan,
                rate,
                Vec::new(),
            )),
            ..Self::default()
        })
    }

    /// Builds replacement racks and chains from `plan` at `rate` for dirty targets. Not real-time.
    #[must_use]
    pub fn build(
        plan: &plan::Plan,
        rate: u32,
        program: bool,
        dirty_buses: &[usize],
        dirty_groups: &[usize],
    ) -> Self {
        let (rate, impulses) = (rate.max(1), Responses(&plan.impulses, &[]));
        let mut dirty_knobs = Vec::new();
        let prog_rack = program.then(|| {
            dirty_knobs.push(ir::RackAt::Inserts);
            Rack::new(&plan.inserts, rate, &plan.impulses)
        });
        let mut bus_racks = Vec::new();
        for &b in dirty_buses {
            if !bus_racks.iter().any(|(idx, _)| *idx == b)
                && let Some(bus) = plan.buses.get(b)
            {
                match b.checked_sub(1).map(u8::try_from) {
                    None => dirty_knobs.push(ir::RackAt::MainBus),
                    Some(Ok(s)) => dirty_knobs.push(ir::RackAt::Bus(s)),
                    Some(Err(_)) => {}
                }
                bus_racks.push((
                    b,
                    Rack::routed(&bus.inserts, rate, impulses, &bus.mods, &bus.blends)
                        .with_lfos(&bus.lfos),
                ));
            }
        }
        let mut mutated = Vec::new();
        for &g in dirty_groups {
            if !mutated.iter().any(|(idx, _)| *idx == g)
                && let Some(group) = plan.groups.get(g)
            {
                if let Ok(gid) = u32::try_from(g) {
                    dirty_knobs.push(ir::RackAt::Group(gid));
                }
                mutated.push((g, group.inserts.clone()));
            }
        }
        let groups = (!mutated.is_empty())
            .then(|| PreparedGroupRacks::build_from(&plan.groups, plan, rate, mutated));
        let mut knobs = Vec::with_capacity(plan.slot_models.len() + FX_REQUESTS_CAP);
        knobs.extend(
            plan.slot_models
                .iter()
                .map(|(at, s, m)| (*at, *s, kontra_behaviour::positions(m))),
        );
        Self {
            program: prog_rack,
            sends: None,
            taps: None,
            main: None,
            buses: bus_racks,
            groups,
            knobs: Some(knobs),
            dirty_knobs,
            route: None,
        }
    }

    /// Rebuilds the instrument send-FX rack array and matching tap buffers off the audio thread.
    #[must_use]
    pub fn with_sends(mut self, plan: &plan::Plan, rate: u32) -> Self {
        let rate = rate.max(1);
        let impulses = Responses(&plan.impulses, &[]);
        let mut sends: Box<[Rack]> = plan
            .sends
            .iter()
            .map(|slot| Rack::new(std::slice::from_ref(slot), rate, &plan.impulses))
            .collect();
        for send in sends.iter_mut().take(4) {
            send.ensure_aux_lane(rate, impulses);
        }
        let taps: Box<[TapBuffer]> = (0..sends.len())
            .map(|_| vec![[0.0; 2]; MAX_SPAN as usize].into_boxed_slice())
            .collect();
        if !self.dirty_knobs.contains(&ir::RackAt::Sends) {
            self.dirty_knobs.push(ir::RackAt::Sends);
        }
        self.sends = Some(sends);
        self.taps = Some(taps);
        self
    }

    /// Rebuilds the instrument master/main FX rack off the audio thread.
    #[must_use]
    pub fn with_main(mut self, plan: &plan::Plan, rate: u32) -> Self {
        let rate = rate.max(1);
        if !self.dirty_knobs.contains(&ir::RackAt::Main) {
            self.dirty_knobs.push(ir::RackAt::Main);
        }
        self.main = Some(Rack::new(&plan.main, rate, &plan.impulses));
        self
    }

    #[must_use]
    pub fn route(mut self, plan: &plan::Plan, rate: u32, bus: usize) -> Self {
        self.route = Some(Reroute::new(plan, rate, bus));
        self
    }

    #[must_use]
    pub fn route_many(mut self, plan: &plan::Plan, rate: u32, buses: &[usize]) -> Self {
        if !buses.is_empty() {
            self.route = Some(Reroute::new_many(plan, rate, buses));
        }
        self
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.program.is_none()
            && self.sends.is_none()
            && self.main.is_none()
            && self.buses.is_empty()
            && self.groups.is_none()
            && self.route.is_none()
    }
}

#[must_use]
pub fn independent_active_bus_mask(buses: &[BusState], len: usize) -> u64 {
    let limit = buses.len().min(64);
    let mut receives_send_mask = 0u64;
    for (bi, bus) in buses.iter().enumerate().take(limit) {
        for s in &bus.sends {
            if s.bus > bi && s.bus < limit {
                receives_send_mask |= 1u64 << s.bus;
            }
        }
    }
    let mut eligible_mask = 0u64;
    for (bi, bus) in buses.iter().enumerate().take(limit) {
        if (receives_send_mask & (1u64 << bi)) != 0
            || !bus.rack.active()
            || bus.sends.iter().any(|s| s.pre_fx)
        {
            continue;
        }
        let has_audio = bus
            .mix
            .get(..len)
            .is_some_and(|m| m.iter().any(|&f| f != [0.0; 2]));
        if (!has_audio && bus.rack.is_asleep())
            || (bus.is_asleep() && bus.is_output_silenced())
            || !rack_is_parallel_safe(&bus.rack)
        {
            continue;
        }
        eligible_mask |= 1u64 << bi;
    }
    if (eligible_mask.count_ones() as usize) >= rt_pool::BUS_PARALLEL_THRESHOLD {
        eligible_mask
    } else {
        0
    }
}

fn rack_is_parallel_safe(rack: &Rack) -> bool {
    for slot in &rack.slots {
        let Some(effect) = slot.as_ref().filter(|e| !e.bypass) else {
            continue;
        };
        match &effect.kind {
            ir::EffectKind::Sends(_) => return false,
            ir::EffectKind::Compressor(c) if c.sidechain_bus.is_some() => return false,
            ir::EffectKind::Gate(g) if g.sidechain_bus.is_some() => return false,
            ir::EffectKind::MultibandComp(m) if m.sidechain_bus.is_some() => return false,
            ir::EffectKind::Transient(t) if t.sidechain_bus.is_some() => return false,
            _ => {}
        }
    }
    true
}

#[must_use]
pub fn rt_pool_workers(handle: &(dyn Any + Send + Sync)) -> usize {
    handle
        .downcast_ref::<rt_pool::RtPool>()
        .map_or(0, rt_pool::RtPool::workers)
}

pub fn with_rt_pool<R>(handle: &(dyn Any + Send + Sync), f: impl FnOnce() -> R) -> R {
    if let Some(p) = handle.downcast_ref::<rt_pool::RtPool>() {
        rt_pool::with_pool(p, f)
    } else {
        f()
    }
}

pub fn rt_pool_parallel_for<F: Fn(usize) + Sync>(
    handle: &(dyn Any + Send + Sync),
    num_tasks: usize,
    min_tasks: usize,
    f: F,
) {
    if let Some(p) = handle.downcast_ref::<rt_pool::RtPool>() {
        p.parallel_for(num_tasks, min_tasks, f);
    } else {
        for idx in 0..num_tasks {
            f(idx);
        }
    }
}

pub fn rt_pool_parallel_for_mut<T: Send, F: Fn(usize, &mut T) + Sync>(
    handle: &(dyn Any + Send + Sync),
    items: &mut [T],
    min_items: usize,
    f: F,
) {
    if let Some(p) = handle.downcast_ref::<rt_pool::RtPool>() {
        p.parallel_for_mut(items, min_items, f);
    } else {
        for (idx, item) in items.iter_mut().enumerate() {
            f(idx, item);
        }
    }
}

pub fn rt_pool_parallel_for_mask_mut<T: Send, F: Fn(usize, &mut T) + Sync>(
    handle: &(dyn Any + Send + Sync),
    items: &mut [T],
    mask: u64,
    min_items: usize,
    f: F,
) {
    if let Some(p) = handle.downcast_ref::<rt_pool::RtPool>() {
        p.parallel_for_mask_mut(items, mask, min_items, f);
    } else {
        let mut bits = mask;
        while bits != 0 {
            let idx = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if let Some(item) = items.get_mut(idx) {
                f(idx, item);
            }
        }
    }
}

pub fn rt_pool_parallel_for_mask_mut_zip<A: Send, B: Send, F: Fn(usize, &mut A, &mut B) + Sync>(
    handle: &(dyn Any + Send + Sync),
    a: &mut [A],
    b: &mut [B],
    mask: u64,
    min_items: usize,
    f: F,
) {
    if let Some(p) = handle.downcast_ref::<rt_pool::RtPool>() {
        p.parallel_for_mask_mut_zip(a, b, mask, min_items, f);
    } else {
        let mut bits = mask;
        while bits != 0 {
            let idx = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if let (Some(ia), Some(ib)) = (a.get_mut(idx), b.get_mut(idx)) {
                f(idx, ia, ib);
            }
        }
    }
}

pub fn rt_pool_parallel_voice_chunks<F: Fn(usize, Range<usize>) + Sync>(
    handle: &(dyn Any + Send + Sync),
    count: usize,
    min_per_worker: usize,
    f: F,
) -> usize {
    if let Some(p) = handle.downcast_ref::<rt_pool::RtPool>() {
        rt_pool::parallel_voice_chunks(p, count, min_per_worker, f)
    } else if count == 0 {
        0
    } else {
        f(0, 0..count);
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bus_idles_only_on_silence_once_its_faders_rest() {
        let plan = plan::Plan::new(Vec::new(), 1);
        let rate = 48_000;
        let mut bus = BusState::new(plan.buses.first().expect("one bus"), rate);
        let len = MAX_SPAN as usize;
        let rest = (SETTLE_S * rate as f32) as usize / len + 1;
        assert!(
            (0..rest).all(|_| !bus.idle(len)),
            "idles before the faders land"
        );
        assert!(bus.idle(len));
        bus.mix.fill([0.5; 2]);
        assert!(!bus.idle(len), "sound passes");
        bus.mix.fill([0.0; 2]);
        bus.gain = 0.5;
        assert!(!bus.idle(len), "a moved fader glides first");
    }

    #[test]
    fn bus_send_level_change_smooths_without_step_click_c12() {
        let mut plan = plan::Plan::new(Vec::new(), 1);
        let second = plan.buses[0].clone();
        plan.buses.push(second);
        plan.buses[0].sends.push(ir::BusSend {
            bus: 1,
            level: 0.0,
            pan: 0.0,
            pre_fx: false,
            post_fader: true,
        });
        let rate = 48_000;
        let mut buses = BusState::all(&plan, rate);
        let behaviour = kontra_behaviour::Behaviour::new(&plan);
        let live = Live {
            behaviour: &behaviour,
            scripts: &[],
            now: kontra_time::SampleTime(0),
            seconds: 0.0,
            tempo: 120.0,
        };
        let len = MAX_SPAN as usize;
        // Settle fader at 1.0 while send level is 0.0.
        for _ in 0..40 {
            buses[0].mix[..len].fill([0.8, 0.8]);
            buses[1].mix[..len].fill([0.0, 0.0]);
            run(&mut buses, 0, &live, &mut [], rate, len);
        }
        assert!(buses[1].mix[len - 1][0].abs() < 1e-5);

        // Jump BusSend level 0.0 -> 1.0 mid-tone: must glide smoothly, not step to 0.8!
        buses[0].sends[0].level = 1.0;
        let mut collected = Vec::new();
        for _ in 0..25 {
            buses[0].mix[..len].fill([0.8, 0.8]);
            buses[1].mix[..len].fill([0.0, 0.0]);
            run(&mut buses, 0, &live, &mut [], rate, len);
            collected.extend_from_slice(&buses[1].mix[..len]);
        }
        let max_step = collected
            .windows(2)
            .map(|w| (w[1][0] - w[0][0]).abs())
            .fold(0.0f32, f32::max);
        assert!(
            collected[0][0] < 0.05,
            "BusSend stepped on frame 0: {}",
            collected[0][0]
        );
        assert!(
            max_step < 0.02,
            "BusSend level change clicked: max_step={max_step}"
        );
        assert!(
            (*collected.last().unwrap())[0] > 0.75,
            "BusSend must converge to target level: {}",
            collected.last().unwrap()[0]
        );
    }
    #[test]
    fn a_parallel_bus_with_an_oversampled_shaper_is_delay_aligned() {
        let rate = 48_000;
        let shaper = ir::Effect {
            kind: ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(0.5),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let mut plan = plan::Plan::new(Vec::new(), 2);
        let second = plan.buses[0].clone();
        plan.buses.push(second);
        plan.buses[0].inserts = Vec::new();
        plan.buses[1].inserts = vec![Some(shaper)];
        let delays = OversamplingDelays::measure(rate);
        let latency = rack_latency(&plan.buses[1].inserts, delays);
        assert!(latency >= 2, "the oversampler has its group delay");
        let mut buses = BusState::all(&plan, rate);
        assert_eq!(buses[0].compensate.delay, latency);
        assert_eq!(buses[1].compensate.delay, 0);
        // The bypassed/active slots can toggle; all buses keep capacity for the target.
        assert_eq!(buses[0].latency_target, latency);
        assert_eq!(buses[1].latency_target, latency);
        let behaviour = kontra_behaviour::Behaviour::new(&plan);
        let live = Live {
            behaviour: &behaviour,
            scripts: &[],
            now: kontra_time::SampleTime(0),
            seconds: 0.0,
            tempo: 120.0,
        };
        for (bypass, output, expected) in
            [(true, 1.0, latency), (false, 0.0, latency), (false, 1.0, 0)]
        {
            let slot = buses[1].rack.slots[0].as_mut().unwrap();
            slot.bypass = bypass;
            slot.output = output;
            run(&mut buses, 1, &live, &mut [], rate, 16);
            assert_eq!(buses[1].compensate.delay, expected);
        }

        // A short disabled Strip (MIX 0: its Out section is zero) does not
        // add wet latency to the dry buses it sits on.
        let mut silent = ir::Shaper {
            pre_lowpass_hz: None,
            curve: ir::DriveCurve::Soft(0.5),
            lowpass_hz: None,
            highpass_hz: None,
            sections: ir::Sections::NONE,
        };
        silent.sections = ir::Sections::new(
            &[],
            [
                Some((
                    ir::Stage::Out,
                    ir::Section {
                        hz: 1000.0,
                        num: [0.0; 3],
                        den: [1.0, 1.0, 0.0],
                    },
                )),
                None,
                None,
            ],
        );
        let strip = ir::Effect {
            kind: ir::EffectKind::Strip(ir::Strip {
                compressor: ir::Compressor {
                    threshold_db: -26.5,
                    ratio: 1.0,
                    knee_db: 19.0,
                    attack_ms: 1.0,
                    release_ms: 100.0,
                    makeup_db: 0.0,
                    makeup_slope: 0.0,
                    link: true,
                    link_mode: ir::CompLinkMode::StereoMax,
                    mix: 1.0,
                    detector: ir::Detector::Input,
                    sidechain_hz: None,
                    sidechain_bus: None,
                },
                shaper: silent,
            }),
            bypass: false,
            output: 1.0,
            dry: 1.0,
        };
        assert_eq!(rack_latency(&[Some(strip)], delays), 0);
    }

    #[test]
    fn prepared_racks_with_sends_and_main_builds_sends_taps_and_main() {
        let rate = 48_000;
        let mut plan = plan::Plan::new(Vec::new(), 4);
        let gain_fx = ir::Effect {
            kind: ir::EffectKind::Gain(0.5),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        plan.sends = vec![Some(gain_fx.clone()), None, Some(gain_fx.clone())];
        plan.main = vec![Some(gain_fx)];
        let racks = PreparedRacks::build(&plan, rate, false, &[], &[])
            .with_sends(&plan, rate)
            .with_main(&plan, rate);
        assert!(!racks.is_empty());
        assert_eq!(racks.sends.as_ref().map(|s| s.len()), Some(3));
        assert_eq!(racks.taps.as_ref().map(|t| t.len()), Some(3));
        assert!(racks.main.as_ref().is_some_and(|m| m.slots.len() == 1));
        assert!(racks.dirty_knobs.contains(&ir::RackAt::Sends));
        assert!(racks.dirty_knobs.contains(&ir::RackAt::Main));
    }

    #[test]
    fn transient_sidechain_bus_routes_earlier_bus_key() {
        let rate = 48_000;
        let len = MAX_SPAN as usize;
        let transient_fx = ir::Effect {
            kind: ir::EffectKind::Transient(ir::Transient {
                attack: 120.0,
                sustain: 0.0,
                gain_db: 0.0,
                clip: false,
                sidechain_bus: Some(0),
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let make_bus = |name: &str, inserts: Vec<Option<ir::Effect>>| plan::Bus {
            name: name.into(),
            gain: 1.0,
            pan: 0.0,
            inserts,
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            enabled: true,
            mono: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        };
        let bus_key = make_bus("Key", Vec::new());
        let bus_main = make_bus("Main", vec![Some(transient_fx)]);
        let main_state = BusState::new(&bus_main, rate);
        assert!(
            !rack_is_parallel_safe(&main_state.rack),
            "bus with Transient sidechain_bus must serialize after its key bus"
        );

        let run_case = |key_active: bool| -> f32 {
            let mut buses = [
                BusState::new(&bus_key, rate),
                BusState::new(&bus_main, rate),
            ];
            let mut peak = 0.0f32;
            let mut taps: [Box<[[f32; 2]]>; 0] = [];
            for block in 0..32 {
                for i in 0..len {
                    let t = block * len + i;
                    let main_s = 0.2 * ((t as f32 * 0.13).sin());
                    let key_s = if key_active && (512..1536).contains(&t) {
                        let env = 0.85 * (1.0 - (t - 512) as f32 / 1024.0);
                        env * ((t as f32 * 0.25).sin())
                    } else {
                        0.0
                    };
                    buses[0].mix[i] = [key_s, key_s];
                    buses[1].mix[i] = [main_s, main_s];
                }
                let (earlier, rest) = buses.split_at_mut(1);
                rest[0].rack.process_with_sidechain_buses(
                    &mut rest[0].mix[..len],
                    earlier,
                    &mut taps,
                    120.0,
                );
                if (8..20).contains(&block) {
                    for &[l, _] in &rest[0].mix[..len] {
                        peak = peak.max(l.abs());
                    }
                }
            }
            peak
        };

        let quiet_key_peak = run_case(false);
        let burst_key_peak = run_case(true);
        assert!(
            burst_key_peak > quiet_key_peak * 1.4,
            "Transient sidechain_bus=Some(0) must modulate bus 1 from bus 0: quiet={quiet_key_peak}, burst={burst_key_peak}"
        );
    }

    #[test]
    fn parallel_preprocessed_oversampled_bus_preserves_latency_compensation() {
        let rate = 48_000;
        let delays = OversamplingDelays::measure(rate);
        let shaper = ir::Effect {
            kind: ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(0.5),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        };
        let latency = delays.latency(&shaper.kind) as usize;
        assert!(latency > 0, "oversampled shaper must have non-zero latency");

        let make_bus = |name: &str, inserts: Vec<Option<ir::Effect>>| plan::Bus {
            name: name.into(),
            gain: 1.0,
            pan: 0.0,
            inserts,
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            enabled: true,
            mono: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        };
        let mut plan = plan::Plan::new(Vec::new(), 4);
        plan.buses = vec![
            make_bus("Dry", Vec::new()),
            make_bus("Shaper", vec![Some(shaper)]),
        ];
        let behaviour = kontra_behaviour::Behaviour::new(&plan);
        let live = Live {
            behaviour: &behaviour,
            scripts: &[],
            now: kontra_time::SampleTime(0),
            seconds: 0.0,
            tempo: 120.0,
        };

        let mut seq_buses = BusState::all(&plan, rate);
        let mut par_buses = BusState::all(&plan, rate);
        let len = 32usize;
        for buses in [&mut seq_buses, &mut par_buses] {
            buses[0].mix[0] = [0.5, -0.5];
            buses[1].mix[0] = [0.5, -0.5];
        }

        // Sequential baseline
        run(&mut seq_buses, 0, &live, &mut [], rate, len);
        run(&mut seq_buses, 1, &live, &mut [], rate, len);

        // Parallel worker pre-processing of bus 1 (`rack_preprocessed = true`)
        {
            let bus1 = &mut par_buses[1];
            bus1.rack.follow(&live);
            bus1.rack.process(&mut bus1.mix[..len], &mut [], live.tempo);
            bus1.rack_preprocessed = true;
        }
        run(&mut par_buses, 0, &live, &mut [], rate, len);
        run(&mut par_buses, 1, &live, &mut [], rate, len);

        // Regression check for board#410: preprocessed oversampled bus must keep
        // `compensate.delay == 0` (NOT `latency`), and dry bus must keep `latency`.
        assert_eq!(par_buses[0].compensate.delay, latency);
        assert_eq!(par_buses[1].compensate.delay, 0);
        assert!(!par_buses[1].rack_preprocessed);
        assert_eq!(&par_buses[0].mix[..len], &seq_buses[0].mix[..len]);
        assert_eq!(&par_buses[1].mix[..len], &seq_buses[1].mix[..len]);

        // Phase alignment check: peak arrival index on dry bus (delayed by `latency`)
        // matches the oversampled shaper bus's group-delay peak within 1 sample.
        let peak_idx = |buf: &[[f32; 2]]| {
            buf.iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a[0].abs().total_cmp(&b[0].abs()))
                .map(|(i, _)| i)
                .unwrap_or(0)
        };
        let dry_peak = peak_idx(&par_buses[0].mix[..len]);
        let wet_peak = peak_idx(&par_buses[1].mix[..len]);
        assert_eq!(dry_peak, latency);
        assert!(
            dry_peak.abs_diff(wet_peak) <= 1,
            "dry_peak={dry_peak} vs wet_peak={wet_peak} (expected aligned at latency={latency})"
        );
    }

    #[test]
    fn kt22_bus_phase_invert_and_lr_swap_audio_proof() {
        let rate = 48_000;
        let len = 16usize;
        let make_bus_with_invert = |phase: bool, swap: bool| {
            // Matches Kontakt translator KT-22 layout: 8 script-addressable slots
            // followed by the post-rack Invert stage at slot 8.
            let mut inserts: Vec<Option<ir::Effect>> = vec![None; 8];
            inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Invert { phase, swap },
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
            plan::Bus {
                name: "KT22".into(),
                gain: 1.0,
                pan: 0.0,
                inserts,
                sends: Vec::new(),
                to_main: true,
                output: 0,
                muted: false,
                solo: false,
                solo_safe: false,
                enabled: true,
                mono: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            }
        };

        let input: Vec<[f32; 2]> = (0..len)
            .map(|i| [0.25 + 0.03 * i as f32, -0.4 + 0.02 * i as f32])
            .collect();

        let run_mode = |phase: bool, swap: bool| -> Vec<[f32; 2]> {
            let mut plan = plan::Plan::new(Vec::new(), 4);
            plan.buses = vec![make_bus_with_invert(phase, swap)];
            let behaviour = kontra_behaviour::Behaviour::new(&plan);
            let live = Live {
                behaviour: &behaviour,
                scripts: &[],
                now: kontra_time::SampleTime(0),
                seconds: 0.0,
                tempo: 120.0,
            };
            let mut buses = BusState::all(&plan, rate);
            // Settle fader/balance before measuring exact polarity and channel swap.
            for _ in 0..8 {
                buses[0].mix[..len].fill([0.0; 2]);
                run(&mut buses, 0, &live, &mut [], rate, len);
            }
            buses[0].mix[..len].copy_from_slice(&input);
            run(&mut buses, 0, &live, &mut [], rate, len);
            buses[0].mix[..len].to_vec()
        };

        let inv = run_mode(true, false);
        let swp = run_mode(false, true);
        let both = run_mode(true, true);

        for i in 0..len {
            let [l, r] = input[i];
            assert!(
                (inv[i][0] - (-l)).abs() < 1e-6 && (inv[i][1] - (-r)).abs() < 1e-6,
                "phase invert mismatch at {i}: got {:?}, want [{}, {}]",
                inv[i],
                -l,
                -r
            );
            assert!(
                (swp[i][0] - r).abs() < 1e-6 && (swp[i][1] - l).abs() < 1e-6,
                "L/R swap mismatch at {i}: got {:?}, want [{r}, {l}]",
                swp[i]
            );
            assert!(
                (both[i][0] - (-r)).abs() < 1e-6 && (both[i][1] - (-l)).abs() < 1e-6,
                "phase+swap mismatch at {i}: got {:?}, want [{}, {}]",
                both[i],
                -r,
                -l
            );
        }
    }

    #[test]
    fn sanitize_stereo_zeroes_non_finite_and_preserves_finite() {
        let mut buf = [
            [0.25, -0.5],
            [f32::NAN, 0.75],
            [f32::INFINITY, f32::NEG_INFINITY],
            [-0.125, f32::NAN],
        ];
        sanitize_stereo(&mut buf);
        assert_eq!(buf[0], [0.25, -0.5]);
        assert_eq!(buf[1], [0.0, 0.75]);
        assert_eq!(buf[2], [0.0, 0.0]);
        assert_eq!(buf[3], [-0.125, 0.0]);
    }

    #[test]
    fn bus_delay_tail_marks_mix_dirty_and_sleeps_after_drain() {
        let rate = 48_000u32;
        let len = 32usize;
        let mut plan = plan::Plan::new(Vec::new(), 8);
        let second = plan.buses[0].clone();
        plan.buses.push(second);
        plan.buses[0].gain = 2.0; // +6 dB
        plan.buses[0].inserts = Vec::new();
        plan.buses[1].inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Shaper(ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(0.5),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];

        let mut buses = BusState::all(&plan, rate);
        assert!(
            buses[0].latency_target > 0,
            "parallel oversampled shaper must create non-zero latency target"
        );
        let behaviour = kontra_behaviour::Behaviour::new(&plan);
        let live = Live {
            behaviour: &behaviour,
            scripts: &[],
            now: kontra_time::SampleTime(0),
            seconds: 0.0,
            tempo: 120.0,
        };
        // Feed a single impulse into bus 0, then clear mix before every subsequent block.
        buses[0].mix[0] = [0.25, 0.25];
        run(&mut buses, 0, &live, &mut [], rate, len);
        assert!(
            !buses[0].is_asleep(),
            "delay line must remain awake until its latency tail drains"
        );
        let _ = buses[0].take_mix_dirty();

        let mut saw_tail_dirty = false;
        for _ in 0..8 {
            buses[0].mix[..len].fill([0.0; 2]);
            run(&mut buses, 0, &live, &mut [], rate, len);
            if buses[0].take_mix_dirty() {
                saw_tail_dirty = true;
            }
            for &[l, r] in &buses[0].mix[..len] {
                assert!(l.is_finite() && r.is_finite());
            }
        }
        assert!(
            saw_tail_dirty,
            "delay tail output must set mix_dirty so the engine clears mix before next span"
        );
        assert!(
            buses[0].is_asleep(),
            "delay line must return to sleep once silent frames exceed max delay"
        );
    }

    #[test]
    fn exclusive_group_racks_do_not_clone_bus_twins() {
        let mut groups = Vec::with_capacity(200);
        for g in 0..200 {
            let mut grp = plan::Group::standard();
            grp.bus = g % 17;
            grp.amp_split = 0;
            grp.inserts = vec![Some(ir::Effect {
                kind: ir::EffectKind::Limiter(ir::Limiter {
                    release_ms: 50.0,
                    ceiling_db: -1.0,
                    ..ir::Limiter::PEAK
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            groups.push(grp);
        }
        let voice_units: Vec<Arc<[Unit]>> = groups
            .iter()
            .map(|g| voice_rack::template(g, 48_000))
            .collect();
        let built = build_chains_for(&groups, &voice_units, &[], 17, false, 48_000);
        assert_eq!(
            built.chains.len(),
            200,
            "200 groups x 17 buses must allocate 200 exclusive chains, not 3400 twins (got {})",
            built.chains.len()
        );
        assert_eq!(built.group_owned_off.len(), 201);
        assert_eq!(built.group_owned_chains.len(), 200);
        assert_eq!(built.awake_chains.capacity(), 200);
        assert!(built.awake_chains.is_empty());
    }

    #[test]
    fn exclusive_group_chains_build_bus_twins_when_redirect_output_is_enabled() {
        let mut grp = plan::Group::standard();
        grp.bus = 0;
        grp.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Limiter(ir::Limiter {
                ceiling_db: -1.0,
                ..ir::Limiter::PEAK
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let groups = vec![grp];
        let voice_units: Vec<Arc<[Unit]>> = groups
            .iter()
            .map(|g| voice_rack::template(g, 48_000))
            .collect();
        let built =
            build_chains_for_with_redirects(&groups, &voice_units, &[], 4, false, true, 48_000);
        assert_eq!(built.chains.len(), 4);
        let base = usize::from(built.group_chain[0].unwrap());
        for target_bus in 0..4 {
            let found = crate::chain::on_bus(&built.chains, base, target_bus);
            assert!(
                found.is_some(),
                "per-note redirect to bus {target_bus} must retain exclusive group wet insert rack"
            );
            let idx = found.unwrap();
            assert!(built.chains[idx].group.is_some());
            assert_eq!(built.chains[idx].bus, target_bus);
        }
    }

    #[test]
    fn silenced_bus_skips_asleep_convolver_and_ramps_smoothly_on_unmute() {
        let rate = 48_000;
        let ir = Response {
            left: vec![1.0; 256],
            right: vec![1.0; 256],
        };
        let bus_plan = plan::Bus {
            name: "MutedConv".into(),
            gain: 1e-6, // -120 dB (UVI muted bus floor)
            pan: 0.0,
            inserts: vec![Some(ir::Effect {
                kind: ir::EffectKind::Convolution { impulse: 0 },
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })],
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            enabled: true,
            mono: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        };
        let mut plan = plan::Plan::new(Vec::new(), 4);
        plan.buses = vec![bus_plan];
        let mut buses = BusState::all(&plan, rate);
        buses[0].rack.rebuild(rate, Responses(&[Some(ir)], &[]));
        assert!(buses[0].is_asleep());
        assert!(buses[0].is_output_silenced());

        let behaviour = kontra_behaviour::Behaviour::new(&plan);
        let live = Live {
            behaviour: &behaviour,
            scripts: &[],
            now: kontra_time::SampleTime(0),
            seconds: 0.0,
            tempo: 120.0,
        };
        buses[0].mix[..64].fill([0.5, -0.5]);
        run(&mut buses, 0, &live, &mut [], rate, 64);

        // Convolver must stay asleep and output must be zeroed.
        assert!(buses[0].is_asleep(), "muted -120 dB bus woke convolver");
        assert!(buses[0].mix[..64].iter().all(|&f| f == [0.0; 2]));

        // Now unmute to 1.0: fader must glide smoothly from ~0.0 rather than stepping to 0.5.
        buses[0].gain = 1.0;
        buses[0].mix[..64].fill([0.5, 0.5]);
        run(&mut buses, 0, &live, &mut [], rate, 64);
        assert!(!buses[0].is_asleep());
        assert!(
            buses[0].mix[0][0] < 0.05,
            "expected smooth ramp from silence on unmute, got {}",
            buses[0].mix[0][0]
        );
        assert!(
            buses[0].mix[63][0] > buses[0].mix[0][0],
            "expected monotonically rising gain on unmute"
        );
    }
}
