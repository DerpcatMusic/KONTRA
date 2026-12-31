//! The rack's audio side: renders every part into its output pair, from
//! the commands the control side sends.

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use kontra_engine::{
    EffectRack, Engine, EnginePar, MultiBridge, Play, RenderMode, SampleTime, Text, Timed, ir,
};
use kontra_protocol::mixer::{ChannelMode, ChannelRoute, ConsoleTarget};
use kontra_protocol::{
    MAX_PARTS, Meters, PERF_STAGES, PerfCollector, PerfStage, Ring, Slowest, Stats,
};

use super::hold::{Held, Hold};
use super::{
    CcRoute, Channels, Command, Control, Event, HostPattern, MACROS, MAX_CC_ROUTES, MacroTarget,
    Mix, OUTPUTS,
};
use crate::persist::Capture;

struct Playing {
    engine: Box<Engine>,
    mix: Mix,
    /// Current smoothed stereo part gains (prevents mute/pan/volume clicks).
    cur_l: f32,
    cur_r: f32,
    /// Frames past block start to release held notes/pedal after channel/hold/stop change.
    release: Option<u32>,
    held: Held,
    generation: u64,
    last_ui_seq: u64,
    last_script_fp: u64,
    last_ui_fp: u64,
    last_telemetry_fp: u64,
    ui_epoch: u64,
    persist_epoch: u64,
    telemetry_epoch: u64,
    audible: bool,
    /// Set by async plan/zone replies (`Command::Zones`) so the post-process
    /// script state (e.g. Lua `onSave()`) is guaranteed to trigger persistence capture.
    persist_after_process: bool,
    /// Pending [`Command::Recall`] fading this part smoothly to silence.
    recalling: Option<PendingRecall>,
}

struct RouteBlock<'a> {
    input: &'a [(u32, Event)],
    played: &'a [(Option<usize>, Event)],
    panic: bool,
    midi_ports: Option<&'a [u8; 64]>,
}

impl Playing {
    fn new(
        engine: Box<Engine>,
        mix: Mix,
        generation: u64,
        last_script_fp: u64,
        epoch: u64,
    ) -> Self {
        let last_ui_fp = ui_state_fingerprint(&engine);
        let last_telemetry_fp = telemetry_fingerprint(&engine);
        let (cur_l, cur_r) = if mix.silent {
            (0.0, 0.0)
        } else {
            pan_gains(mix.gain, mix.pan)
        };
        Self {
            engine,
            mix,
            cur_l,
            cur_r,
            release: None,
            held: Held::new(Hold::default()),
            generation,
            last_ui_seq: 0,
            last_script_fp,
            last_ui_fp,
            last_telemetry_fp,
            ui_epoch: epoch,
            persist_epoch: epoch,
            telemetry_epoch: epoch,
            audible: false,
            persist_after_process: false,
            recalling: None,
        }
    }

    /// Append this part's full input, returning its last bank program change.
    /// The rack reserves space for the host block plus all local events.
    fn route_events(
        &mut self,
        part_idx: usize,
        events: &mut Vec<Timed<Event>>,
        block: &RouteBlock<'_>,
        has_bank: bool,
    ) -> Option<u8> {
        let now = self.engine.now();
        if block.panic {
            self.held.clear();
            events.extend(PANIC.map(|body| Timed { at: now, body }));
            let held = SampleTime(now.0 + u64::from(self.held.hold.max()));
            if held > now {
                events.extend(PANIC.map(|body| Timed { at: held, body }));
            }
        }
        if let Some(after) = self.release.take() {
            self.held.clear();
            let at = SampleTime(now.0 + u64::from(after));
            events.extend(release().map(|body| Timed { at, body }));
        }
        if self.recalling.is_some() {
            return None;
        }
        let channel = self.mix.channel;
        let mut program = None;
        let filtered = block
            .input
            .iter()
            .copied()
            .filter(|(_, e)| listens_mapped(channel, e, block.midi_ports))
            .inspect(|(_, e)| {
                if has_bank && let Some(pc) = midi_program_change(e) {
                    program = Some(pc);
                }
            });
        let played = block
            .played
            .iter()
            .enumerate()
            .filter(|(_, (target, _))| target.is_none_or(|t| t == part_idx))
            .map(|(i, &(_, body))| (i as u32, body));
        events.extend(played.chain(filtered).map(|(at, body)| Timed {
            at: SampleTime(self.held.due(now.0 + u64::from(at), &body)),
            body,
        }));
        program
    }
}

struct PendingRecall {
    recalling: Box<super::command::Recalling>,
    left: u32,
    total: u32,
}

/// An outgoing engine (from `Command::Install` or `Command::Remove` / `Rack::restore`)
/// fading smoothly to zero in the rack-level pre-allocated pool with its own frozen
/// stereo gains, output pair, and multi-stem count.
struct FadingOut {
    engine: Box<Engine>,
    cur_l: f32,
    cur_r: f32,
    output: u8,
    stems: usize,
    left: u32,
    total: u32,
}

/// Pre-allocated per-part scratch buffers for lock-free, zero-alloc multi-part parallel rendering.
struct PartScratch {
    scratch: Box<[[f32; 2]]>,
    event_range: (usize, usize),
    had_events: bool,
    eng_ns: u64,
    tail_ns: u64,
}

impl PartScratch {
    fn new(block: usize) -> Self {
        Self {
            scratch: vec![[0.0; 2]; block].into_boxed_slice(),
            event_range: (0, 0),
            had_events: false,
            eng_ns: 0,
            tail_ns: 0,
        }
    }
}

/// Pre-allocated rack-level fading-engine pool capacity (zero RT allocation).
const FADING_POOL: usize = 16;
/// Normal fade-out duration for replaced or removed engines (20 ms).
const FADE: f64 = 0.02;
/// Accelerated fade-out duration applied to the quietest slot under pool pressure (2.5 ms).
const EMERGENCY_FADE: f64 = 0.0025;
/// Sample-rate-invariant mixer smoothing time constant (~6 ms) for Mute/Solo/Pan/Vol/Master.
const MIX_SMOOTH_S: f64 = 0.006;
const RETIRES: usize = 1;
const CAPTURE_CELLS: usize = 128;
const PLAYED: usize = 64;
const RELEASE_EVENTS: usize = 18;
const LOCAL_EVENTS: usize = 2 * PANIC.len() + RELEASE_EVENTS;
const PANIC: [Event; 2] = [Event::Choke(wildcard(true)), Event::Choke(wildcard(false))];

/// Allocates stereo scratch/output buffers sized for `block` frames.
#[allow(
    clippy::type_complexity,
    reason = "a tuple key or result used in one place"
)]
fn alloc_buffers(
    block: usize,
) -> (
    Vec<Box<[[f32; 2]]>>,
    Box<[[f32; 2]]>,
    Vec<Box<[[f32; 2]]>>,
    Box<[[f32; 2]]>,
) {
    let pair = || vec![[0.0; 2]; block].into_boxed_slice();
    (
        (0..OUTPUTS).map(|_| pair()).collect(),
        pair(),
        (0..OUTPUTS).map(|_| pair()).collect(),
        pair(),
    )
}

/// Fixed capacity of the pre-allocated audio-side overflow buffer for
/// heap-owning return payloads when an audio->control ring is momentarily full.
/// Prevents any `Box<Engine>` / `Box<Capture>` / `Box<EffectRack>` / `Arc`
/// drop from running on the audio thread.
const PENDING_RETURNS_CAP: usize = 64;

/// A heap-owning return payload deferred off the audio-thread drop path until
/// its audio->control ring has room.
enum PendingReturn {
    Retired(Box<Engine>),
    Captured(Box<Capture>),
    Recalled(Box<super::command::Recalling>),
    Filed(usize, u64, Box<kontra_engine::files::FileReply>),
    ZonesDone(Box<super::requests::ZoneSwap>),
    Units(Box<Option<kontra_engine::Prepared>>),
    Sounds(Box<Option<(usize, ir::Effect)>>),
    Typed(Box<Text>),
    Looks(Box<crate::view::LookFrame>),
    EditFrames(Box<kontra_engine::edit::EditFrame>),
    RetiredGroups(Box<super::command::GroupSwap>),
    RetiredScripts(Box<super::command::ScriptSwap>),
    RetiredRacks(Box<EffectRack>),
}

/// Attempts to send `item` into its corresponding return ring without blocking
/// or dropping on failure.
fn try_send_pending(channels: &Channels, item: PendingReturn) -> Result<(), PendingReturn> {
    match item {
        PendingReturn::Retired(v) => channels.retired.send(v).map_err(PendingReturn::Retired),
        PendingReturn::Captured(v) => channels.captured.send(v).map_err(PendingReturn::Captured),
        PendingReturn::Recalled(v) => channels.recalled.send(v).map_err(PendingReturn::Recalled),
        PendingReturn::Filed(p, g, v) => channels
            .filed
            .send((p, g, v))
            .map_err(|(p, g, v)| PendingReturn::Filed(p, g, v)),
        PendingReturn::ZonesDone(v) => channels
            .zones
            .done
            .send(v)
            .map_err(PendingReturn::ZonesDone),
        PendingReturn::Units(v) => channels.units.send(v).map_err(PendingReturn::Units),
        PendingReturn::Sounds(v) => channels.sounds.send(v).map_err(PendingReturn::Sounds),
        PendingReturn::Typed(v) => channels.typed.send(v).map_err(PendingReturn::Typed),
        PendingReturn::Looks(v) => channels.looks.send(v).map_err(PendingReturn::Looks),
        PendingReturn::EditFrames(v) => channels
            .edit_frames
            .send(v)
            .map_err(PendingReturn::EditFrames),
        PendingReturn::RetiredGroups(v) => channels
            .retired_groups
            .send(v)
            .map_err(PendingReturn::RetiredGroups),
        PendingReturn::RetiredScripts(v) => channels
            .retired_scripts
            .send(v)
            .map_err(PendingReturn::RetiredScripts),
        PendingReturn::RetiredRacks(v) => channels
            .retired_racks
            .send(v)
            .map_err(PendingReturn::RetiredRacks),
    }
}

/// Sends a heap-owning return payload into its audio->control ring, or stashes
/// it in the pre-allocated `pending_returns` overflow buffer so the audio thread
/// never drops `Box<Engine>`, `Plan`, `EffectRack`, or `Arc` handles on overflow.
fn send_pending_split(
    channels: &Channels,
    pending_returns: &mut [Option<PendingReturn>],
    pending_return_count: &mut usize,
    dropped: &mut u64,
    item: PendingReturn,
) {
    match try_send_pending(channels, item) {
        Ok(()) => channels.wake_tick.store(true, Ordering::Release),
        Err(overflow) => {
            if let Some(slot) = pending_returns.iter_mut().find(|s| s.is_none()) {
                *slot = Some(overflow);
                *pending_return_count += 1;
                channels.wake_tick.store(true, Ordering::Release);
            } else {
                *dropped += 1;
                drop(overflow);
            }
        }
    }
}

/// Sends a `Copy` scalar value (guaranteed no heap drop) into a return ring,
/// waking control on success or counting a drop.
#[inline]
fn send_return_copy<T: Copy>(ring: &Ring<T>, wake: &AtomicBool, dropped: &mut u64, value: T) {
    if ring.send(value).is_err() {
        *dropped += 1;
    } else {
        wake.store(true, Ordering::Release);
    }
}

/// Scales `buf` by a linear fade ramp starting at `start_left / total`.
#[inline]
fn fade_buf(buf: &mut [[f32; 2]], start_left: u32, total: f32) -> u32 {
    if start_left == 0 {
        buf.fill([0.0; 2]);
        return 0;
    }
    let inv_total = 1.0 / total;
    let mut left = start_left;
    let active = (left as usize).min(buf.len());
    if let Some(head) = buf.get_mut(..active) {
        let (chunks, rem) = head.as_chunks_mut::<4>();
        for c in chunks {
            let base = left;
            let g0 = (base as f32).algebraic_mul(inv_total);
            let g1 = ((base - 1) as f32).algebraic_mul(inv_total);
            let g2 = ((base - 2) as f32).algebraic_mul(inv_total);
            let g3 = ((base - 3) as f32).algebraic_mul(inv_total);
            c[0][0] = c[0][0].algebraic_mul(g0);
            c[0][1] = c[0][1].algebraic_mul(g0);
            c[1][0] = c[1][0].algebraic_mul(g1);
            c[1][1] = c[1][1].algebraic_mul(g1);
            c[2][0] = c[2][0].algebraic_mul(g2);
            c[2][1] = c[2][1].algebraic_mul(g2);
            c[3][0] = c[3][0].algebraic_mul(g3);
            c[3][1] = c[3][1].algebraic_mul(g3);
            left -= 4;
        }
        for s in rem {
            let g = (left as f32).algebraic_mul(inv_total);
            left -= 1;
            s[0] = s[0].algebraic_mul(g);
            s[1] = s[1].algebraic_mul(g);
        }
    }
    if let Some(tail) = buf.get_mut(active..) {
        tail.fill([0.0; 2]);
    }
    left
}

/// Per-sample one-pole smoothing coefficient for [`MIX_SMOOTH_S`] at `rate` Hz.
#[inline]
fn mix_smooth_coef(rate: f64) -> f32 {
    let tau = MIX_SMOOTH_S * rate.max(1.0);
    if tau > 1.0 {
        (1.0 - (-1.0 / tau).exp()) as f32
    } else {
        1.0
    }
}

/// Advances a one-pole smoother across `frames` samples (bit-exact with per-sample mixing).
#[inline]
fn advance_smooth(mut cur: f32, tgt: f32, alpha: f32, frames: usize) -> f32 {
    if (cur - tgt).abs() <= 1e-6 {
        return tgt;
    }
    for _ in 0..frames {
        cur += (tgt - cur) * alpha;
    }
    if (cur - tgt).abs() <= 1e-6 { tgt } else { cur }
}

/// Accumulates a fading outgoing engine's rendered stem `src` into `out` at its
/// frozen stereo gains `(cur_l, cur_r)`, smoothed master `(m0 -> tgt_m)`, and
/// linear fade envelope `(start_left.. -> 0) / total`.
#[inline]
fn mix_fading_out(
    out: &mut [[f32; 2]],
    src: &[[f32; 2]],
    (cur_l, cur_r): (f32, f32),
    (m0, tgt_m): (f32, f32),
    alpha: f32,
    start_left: u32,
    total: f32,
) {
    if start_left == 0 || (cur_l == 0.0 && cur_r == 0.0) {
        return;
    }
    let n = out.len().min(src.len()).min(start_left as usize);
    let inv_total = 1.0 / total.max(1.0);
    let step_l = cur_l * inv_total;
    let step_r = cur_r * inv_total;
    let mut rem = start_left;
    let master_settled = (m0 - tgt_m).abs() <= 1e-6;
    let mut m = if master_settled { tgt_m } else { m0 };
    for (o, s) in out.iter_mut().take(n).zip(src.iter()) {
        if !master_settled {
            m += (tgt_m - m) * alpha;
        }
        let f = rem as f32;
        rem -= 1;
        o[0] = o[0].algebraic_add(s[0].algebraic_mul(f.algebraic_mul(step_l)).algebraic_mul(m));
        o[1] = o[1].algebraic_add(s[1].algebraic_mul(f.algebraic_mul(step_r)).algebraic_mul(m));
    }
}

/// Peak absolute sample across stereo `buf`.
#[inline]
fn buf_peak(buf: &[[f32; 2]], mut peak: f32) -> f32 {
    let mut acc = [peak; 8];
    let (chunks, rem) = buf.as_flattened().as_chunks::<8>();
    for c in chunks {
        for (a, &x) in acc.iter_mut().zip(c.iter()) {
            *a = a.max(x.abs());
        }
    }
    for a in acc {
        peak = peak.max(a);
    }
    for &x in rem {
        peak = peak.max(x.abs());
    }
    peak
}

/// Updates stereo `[left, right]` peak across `buf`.
#[inline]
fn stereo_peak(buf: &[[f32; 2]], peak: &mut [f32; 2]) {
    let mut pk_l = [peak[0]; 4];
    let mut pk_r = [peak[1]; 4];
    let (chunks, rem) = buf.as_chunks::<4>();
    for c in chunks {
        for ((pl, pr), s) in pk_l.iter_mut().zip(pk_r.iter_mut()).zip(c.iter()) {
            *pl = pl.max(s[0].abs());
            *pr = pr.max(s[1].abs());
        }
    }
    let mut l = peak[0];
    let mut r = peak[1];
    for (pl, pr) in pk_l.into_iter().zip(pk_r) {
        l = l.max(pl);
        r = r.max(pr);
    }
    for s in rem {
        l = l.max(s[0].abs());
        r = r.max(s[1].abs());
    }
    *peak = [l, r];
}

/// Smoothly glides stereo part gains and master across `out` using a fixed-time
/// sample-rate-invariant one-pole smoother (~6 ms), invariant to block size and
/// 1-sample automation chunk splits. Returns the final `(l, r)` gain values.
#[inline]
fn mix_into_ramped(
    out: &mut [[f32; 2]],
    src: &[[f32; 2]],
    (l0, l1): (f32, f32),
    (r0, r1): (f32, f32),
    (m0, m1): (f32, f32),
    alpha: f32,
    peak: &mut [f32; 2],
) -> (f32, f32) {
    let n = out.len().min(src.len());
    if n == 0 {
        return (l0, r0);
    }
    let (mut l, mut r, mut m) = (l0, r0, m0);
    let (mut max_l, mut max_r) = (peak[0], peak[1]);
    for (o, s) in out.iter_mut().take(n).zip(src.iter()) {
        l += (l1 - l) * alpha;
        r += (r1 - r) * alpha;
        m += (m1 - m) * alpha;
        let a = s[0].algebraic_mul(l);
        let b = s[1].algebraic_mul(r);
        max_l = max_l.max(a.abs());
        max_r = max_r.max(b.abs());
        o[0] = o[0].algebraic_add(a.algebraic_mul(m));
        o[1] = o[1].algebraic_add(b.algebraic_mul(m));
    }
    *peak = [max_l, max_r];
    let end_l = if (l - l1).abs() <= 1e-6 { l1 } else { l };
    let end_r = if (r - r1).abs() <= 1e-6 { r1 } else { r };
    (end_l, end_r)
}

/// Accumulates panned `src` into `out` scaled by `master`, updating stereo `peak`.
#[inline]
fn mix_into(
    out: &mut [[f32; 2]],
    src: &[[f32; 2]],
    l: f32,
    r: f32,
    master: f32,
    peak: &mut [f32; 2],
) {
    let n = out.len().min(src.len());
    let (Some(out), Some(src)) = (out.get_mut(..n), src.get(..n)) else {
        return;
    };
    let mut pk_l = [peak[0]; 4];
    let mut pk_r = [peak[1]; 4];
    let (o_chunks, o_rem) = out.as_chunks_mut::<4>();
    let (s_chunks, s_rem) = src.as_chunks::<4>();
    if master == 1.0 {
        for (oc, sc) in o_chunks.iter_mut().zip(s_chunks.iter()) {
            for (((o, s), pl), pr) in oc
                .iter_mut()
                .zip(sc.iter())
                .zip(pk_l.iter_mut())
                .zip(pk_r.iter_mut())
            {
                let a = s[0].algebraic_mul(l);
                let b = s[1].algebraic_mul(r);
                *pl = pl.max(a.abs());
                *pr = pr.max(b.abs());
                o[0] = o[0].algebraic_add(a);
                o[1] = o[1].algebraic_add(b);
            }
        }
        let (mut max_l, mut max_r) = (peak[0], peak[1]);
        for (pl, pr) in pk_l.into_iter().zip(pk_r) {
            max_l = max_l.max(pl);
            max_r = max_r.max(pr);
        }
        for (o, s) in o_rem.iter_mut().zip(s_rem.iter()) {
            let a = s[0].algebraic_mul(l);
            let b = s[1].algebraic_mul(r);
            max_l = max_l.max(a.abs());
            max_r = max_r.max(b.abs());
            o[0] = o[0].algebraic_add(a);
            o[1] = o[1].algebraic_add(b);
        }
        *peak = [max_l, max_r];
    } else {
        for (oc, sc) in o_chunks.iter_mut().zip(s_chunks.iter()) {
            for (((o, s), pl), pr) in oc
                .iter_mut()
                .zip(sc.iter())
                .zip(pk_l.iter_mut())
                .zip(pk_r.iter_mut())
            {
                let a = s[0].algebraic_mul(l);
                let b = s[1].algebraic_mul(r);
                *pl = pl.max(a.abs());
                *pr = pr.max(b.abs());
                o[0] = o[0].algebraic_add(a.algebraic_mul(master));
                o[1] = o[1].algebraic_add(b.algebraic_mul(master));
            }
        }
        let (mut max_l, mut max_r) = (peak[0], peak[1]);
        for (pl, pr) in pk_l.into_iter().zip(pk_r) {
            max_l = max_l.max(pl);
            max_r = max_r.max(pr);
        }
        for (o, s) in o_rem.iter_mut().zip(s_rem.iter()) {
            let a = s[0].algebraic_mul(l);
            let b = s[1].algebraic_mul(r);
            max_l = max_l.max(a.abs());
            max_r = max_r.max(b.abs());
            o[0] = o[0].algebraic_add(a.algebraic_mul(master));
            o[1] = o[1].algebraic_add(b.algebraic_mul(master));
        }
        *peak = [max_l, max_r];
    }
}

/// Rack-scoped [`MultiBridge`] connecting `.nkm` multi-script `*_m` commands
/// directly to real [`RackAudio`] parts, buses, auxes, and master volume (zero-alloc).
struct RackMultiBridge<'a> {
    parts: &'a mut [Option<Playing>],
    master: &'a mut f32,
}

impl RackMultiBridge<'_> {
    fn part_mut(&mut self, target: i32) -> Option<&mut Playing> {
        let idx = usize::try_from(target).unwrap_or(0);
        if self.parts.get(idx).and_then(Option::as_ref).is_some() {
            return self.parts.get_mut(idx).and_then(Option::as_mut);
        }
        self.parts.first_mut().and_then(Option::as_mut)
    }
}

impl MultiBridge for RackMultiBridge<'_> {
    fn set_engine_par_m(
        &mut self,
        script: Option<&kontra_engine::ScriptPlan>,
        par: EnginePar,
        value: i32,
        slot: i32,
        generic: i32,
        target: i32,
    ) -> bool {
        // Master output strip volume (`target < 0, slot < 0, generic < 0`) controls RackAudio::master.
        if target < 0 && slot < 0 && generic < 0 && par == EnginePar::Volume {
            let norm = f64::from(value.clamp(0, 1_000_000)) / ir::common::UNITY_VOLUME;
            *self.master = (norm * norm * norm) as f32;
            return true;
        }
        let target_is_part = usize::try_from(target)
            .ok()
            .and_then(|i| self.parts.get(i))
            .is_some_and(Option::is_some);
        let Some(part) = self.part_mut(target) else {
            return false;
        };
        if slot < 0 && generic < 0 {
            return part
                .engine
                .set_resolved_engine_par_with(script, par, value, -1, -1, -1);
        }
        let bus_gen = if target >= 0 && (!target_is_part || generic == 0) {
            1024 + target
        } else {
            generic
        };
        part.engine
            .set_resolved_engine_par_with(script, par, value, -1, slot, bus_gen)
            || part
                .engine
                .set_resolved_engine_par_with(script, par, value, -1, slot, generic)
    }

    fn get_engine_par_m(
        &mut self,
        script: Option<&kontra_engine::ScriptPlan>,
        par: EnginePar,
        slot: i32,
        generic: i32,
        target: i32,
    ) -> Option<i32> {
        if target < 0 && slot < 0 && generic < 0 && par == EnginePar::Volume {
            let raw = (ir::common::UNITY_VOLUME * f64::from((*self.master).max(0.0)).cbrt())
                .round()
                .clamp(0.0, 1e6) as i32;
            return Some(raw);
        }
        let target_is_part = usize::try_from(target)
            .ok()
            .and_then(|i| self.parts.get(i))
            .is_some_and(Option::is_some);
        let part = self.part_mut(target)?;
        if slot < 0 && generic < 0 {
            return part
                .engine
                .get_resolved_engine_par_with(script, par, -1, -1, -1);
        }
        let bus_gen = if target >= 0 && (!target_is_part || generic == 0) {
            1024 + target
        } else {
            generic
        };
        part.engine
            .get_resolved_engine_par_with(script, par, -1, slot, bus_gen)
            .or_else(|| {
                part.engine
                    .get_resolved_engine_par_with(script, par, -1, slot, generic)
            })
    }

    fn get_engine_par_disp_m(
        &mut self,
        script: Option<&kontra_engine::ScriptPlan>,
        par: EnginePar,
        slot: i32,
        generic: i32,
        target: i32,
        out: &mut Text,
    ) -> bool {
        if target < 0 && slot < 0 && generic < 0 && par == EnginePar::Volume {
            let gain = f64::from((*self.master).max(0.0));
            if gain > 0.0 {
                out.push_fmt(format_args!("{:.1} dB", 20.0 * gain.log10()));
            } else {
                out.push_fmt(format_args!("-oo dB"));
            }
            return true;
        }
        let target_is_part = usize::try_from(target)
            .ok()
            .and_then(|i| self.parts.get(i))
            .is_some_and(Option::is_some);
        let Some(part) = self.part_mut(target) else {
            return false;
        };
        if slot < 0 && generic < 0 {
            return part
                .engine
                .format_resolved_engine_par_with(script, par, -1, -1, -1, out);
        }
        let bus_gen = if target >= 0 && (!target_is_part || generic == 0) {
            1024 + target
        } else {
            generic
        };
        part.engine
            .format_resolved_engine_par_with(script, par, -1, slot, bus_gen, out)
            || part
                .engine
                .format_resolved_engine_par_with(script, par, -1, slot, generic, out)
    }
}

/// Audio-thread state for one rack-level stereo mixer channel (`Ch 1`..`Ch 16`).
struct ConsoleChannelDsp {
    gain: f32,
    pan: f32,
    silent: bool,
    route: ChannelRoute,
    mode: ChannelMode,
    cur_l: f32,
    cur_r: f32,
    fx: Option<Box<EffectRack>>,
}

impl ConsoleChannelDsp {
    fn new(index: usize) -> Self {
        Self {
            gain: 1.0,
            pan: 0.0,
            silent: false,
            route: if index == 0 {
                ChannelRoute::Master
            } else {
                ChannelRoute::Direct
            },
            mode: ChannelMode::Stereo,
            cur_l: 1.0,
            cur_r: 1.0,
            fx: None,
        }
    }
}

/// The audio side: renders every part into its output pair.
pub struct RackAudio {
    channels: Arc<Channels>,
    stream: kontra_stream::StreamClient,
    parts: Vec<Option<Playing>>,
    /// Pre-allocated rack-level fading pool for replaced (`Install`) and removed
    /// (`Remove` / `Rack::restore`) engines (zero RT allocations).
    fading: [Option<FadingOut>; FADING_POOL],
    outputs: Vec<Box<[[f32; 2]]>>,
    scratch: Box<[[f32; 2]]>,
    stem_scratch: Vec<Box<[[f32; 2]]>>,
    tail: Box<[[f32; 2]]>,
    fade: u32,
    emergency_fade: u32,
    mix_smooth: f32,
    events: Vec<Timed<Event>>,
    multi: Option<Box<Engine>>,
    routed: Vec<(u32, Event)>,
    master: f32,
    cur_master: f32,
    tempo: Option<f32>,
    rate: f64,
    transport: Option<(Play, f64, (u8, u8))>,
    panic: bool,
    played: Vec<(Option<usize>, Event)>,
    meters: Meters,
    dropped: u64,
    busy_ns: u64,
    span_ns: u64,
    capturing: Box<[Option<Box<Capture>>]>,
    capture_turn: usize,
    mode: RenderMode,
    macros: Box<[Option<MacroTarget>]>,
    /// Pre-allocated RT-safe MIDI CC Learn routes (`len == MAX_CC_ROUTES`).
    cc_routes: Box<[Option<CcRoute>]>,
    /// Count of active entries in `cc_routes` for O(1) fast-path skip.
    active_cc_routes: usize,
    /// Per-output-pair linear gain trims from a loaded `.nkm` output configuration.
    output_gains: [f32; OUTPUTS],
    /// Optional 64-entry MIDI port/channel remap table (`0..64 -> 0..64`) from a loaded `.nkm`.
    midi_ports: Option<[u8; 64]>,
    ui_scripts_ns: u64,
    stalled: Vec<Command>,
    stalled_next: Vec<Command>,
    next_epoch: u64,
    perf: PerfCollector,
    /// Bitmask of output pairs written in the previous block that need clearing.
    dirty_outputs: u16,
    /// Number of frames written in the previous block for each dirty output pair.
    dirty_frames: [usize; OUTPUTS],
    /// Owned RT worker pool shut down cleanly on [`RackAudio`] drop.
    rt_pool: Box<dyn Any + Send + Sync>,
    /// Pre-allocated per-part stereo scratch buffers for multi-part parallel rendering.
    part_scratch: Vec<PartScratch>,
    /// Rack-level stereo mixer channels (`Ch 1`..`Ch 16`) with live insert FX racks.
    console_channels: [ConsoleChannelDsp; OUTPUTS],
    /// Master bus insert FX rack (runs pre-master-fader on `master_buf`).
    master_fx: Option<Box<EffectRack>>,
    /// Pre-allocated Master bus summation buffer (`len == scratch.len()`).
    master_buf: Box<[[f32; 2]]>,
    /// Bitmask of host-active stereo output pairs (`bit i` = `st.(i+1)` active).
    /// Direct channels whose bit is 0 fold cleanly into Master.
    active_outputs_mask: u16,
    /// Pre-allocated overflow buffer holding heap-owning return payloads whose
    /// audio->control ring was momentarily full, so they are flushed on a later
    /// block instead of being dropped on the audio thread.
    pending_returns: Box<[Option<PendingReturn>]>,
    /// Number of occupied slots in `pending_returns` (O(1) empty fast-path).
    pending_return_count: usize,
}

const _: () = assert!(
    OUTPUTS <= 16,
    "dirty_outputs bitmask requires OUTPUTS <= 16"
);

impl RackAudio {
    /// Maximum host inputs per block, before local keys and transport releases.
    pub const INPUT_EVENTS: usize = 4096;

    /// Preallocate temporary space for releases arriving after a full block.
    #[must_use]
    pub fn input_buffer() -> Vec<(u32, Event)> {
        Vec::with_capacity(2 * Self::INPUT_EVENTS)
    }

    /// Collect into an [`Self::input_buffer`], preserving sample order. On
    /// overflow keep releases ahead of ordinary events in priority only.
    /// One stable compaction bounds work even for a block full of releases.
    #[must_use]
    pub fn collect_input(
        input: &mut Vec<(u32, Event)>,
        emit: impl FnOnce(&mut dyn FnMut(u32, Event)),
    ) -> u64 {
        input.clear();
        let mut total = 0u64;
        let mut exhausted = false;
        emit(&mut |at, event| {
            total += 1;
            if input.len() < Self::INPUT_EVENTS || is_release(&event) {
                if input.len() < input.capacity() {
                    input.push((at, event));
                } else {
                    exhausted = true;
                }
            }
        });
        if input.len() > Self::INPUT_EVENTS {
            let releases = input.iter().filter(|(_, e)| is_release(e)).count();
            exhausted |= releases > Self::INPUT_EVENTS;
            let mut ordinary = Self::INPUT_EVENTS.saturating_sub(releases);
            input.retain(|(_, e)| {
                if is_release(e) {
                    true
                } else if ordinary > 0 {
                    ordinary -= 1;
                    true
                } else {
                    false
                }
            });
        }
        if exhausted {
            // Even the releases alone cannot fit. Cancel this block's
            // attacks, lift pedals and end every outstanding note.
            input.clear();
            // Wildcard chokes reach every part. Pedal state is per cable
            // and channel, so clear it across all four input ports too.
            input.extend(PANIC.map(|e| (0, e)));
            for channel in 0..64u32 {
                for pedal in [64, 66] {
                    let word = 0x20b0_0000
                        | ((channel >> 4) << 24)
                        | ((channel & 15) << 16)
                        | (pedal << 8);
                    input.push((0, Event::Ump([word, 0])));
                }
            }
            return total;
        }
        total - input.len() as u64
    }

    pub(super) fn new(
        channels: Arc<Channels>,
        stream: kontra_stream::StreamClient,
        rate: u32,
        max_block: usize,
    ) -> Self {
        let block = max_block.max(1);
        let (outputs, scratch, stem_scratch, tail) = alloc_buffers(block);
        let rate_f = f64::from(rate.max(1));
        Self {
            channels,
            stream,
            parts: (0..MAX_PARTS).map(|_| None).collect(),
            fading: std::array::from_fn(|_| None),
            outputs,
            scratch,
            stem_scratch,
            tail,
            fade: (FADE * rate_f).max(1.0) as u32,
            emergency_fade: (EMERGENCY_FADE * rate_f).max(1.0) as u32,
            mix_smooth: mix_smooth_coef(rate_f),
            events: Vec::with_capacity(Self::INPUT_EVENTS + PLAYED + LOCAL_EVENTS),
            multi: None,
            routed: Self::input_buffer(),
            master: 1.0,
            cur_master: 1.0,
            tempo: None,
            rate: rate_f,
            transport: None,
            panic: false,
            played: Vec::with_capacity(PLAYED),
            meters: Meters::default(),
            dropped: 0,
            busy_ns: 0,
            span_ns: 0,
            capturing: (0..MAX_PARTS).map(|_| None).collect(),
            capture_turn: 0,
            mode: RenderMode::Live,
            macros: vec![None; MACROS].into_boxed_slice(),
            cc_routes: vec![None; MAX_CC_ROUTES].into_boxed_slice(),
            active_cc_routes: 0,
            output_gains: [1.0; OUTPUTS],
            midi_ports: None,
            ui_scripts_ns: 0,
            stalled: Vec::with_capacity(256),
            stalled_next: Vec::with_capacity(256),
            next_epoch: 1,
            perf: PerfCollector::new(),
            dirty_outputs: 0,
            dirty_frames: [0; OUTPUTS],
            rt_pool: Engine::new_rt_pool_handle(),
            part_scratch: (0..MAX_PARTS).map(|_| PartScratch::new(block)).collect(),
            console_channels: std::array::from_fn(ConsoleChannelDsp::new),
            master_fx: None,
            master_buf: vec![[0.0; 2]; block].into_boxed_slice(),
            active_outputs_mask: u16::MAX,
            pending_returns: (0..PENDING_RETURNS_CAP)
                .map(|_| None)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
            pending_return_count: 0,
        }
    }

    /// Sends a heap-owning return payload to control, or parks it in the
    /// pre-allocated `pending_returns` buffer so the audio thread never drops
    /// `Box<Engine>`, `Plan`, `EffectRack`, or `Arc` handles on ring overflow.
    fn send_pending(&mut self, item: PendingReturn) {
        send_pending_split(
            &self.channels,
            &mut self.pending_returns,
            &mut self.pending_return_count,
            &mut self.dropped,
            item,
        );
    }

    /// Flushes any deferred return payloads back into their audio->control rings
    /// (O(1) when empty, zero allocations).
    fn flush_pending_returns(&mut self) {
        if self.pending_return_count == 0 {
            return;
        }
        let mut sent_any = false;
        for slot in &mut self.pending_returns {
            let Some(item) = slot.take() else {
                continue;
            };
            match try_send_pending(&self.channels, item) {
                Ok(()) => {
                    self.pending_return_count = self.pending_return_count.saturating_sub(1);
                    sent_any = true;
                }
                Err(still_full) => {
                    *slot = Some(still_full);
                }
            }
        }
        if sent_any || self.pending_return_count > 0 {
            self.channels.wake_tick.store(true, Ordering::Release);
        }
    }

    /// Sets the bitmask of stereo output pairs currently active in the host
    /// (`bit i` = `st.(i+1)` active). Channels targeting an inactive pair fold
    /// cleanly into Master before Master FX and Master gain.
    pub fn set_active_outputs(&mut self, mask: u16) {
        self.active_outputs_mask = mask | 1;
    }

    /// True while any rack mixer channel FX or Master FX has an active audio tail.
    #[must_use]
    pub fn has_ringing_fx(&self) -> bool {
        self.master_fx.as_ref().is_some_and(|r| !r.is_asleep())
            || self
                .console_channels
                .iter()
                .any(|c| c.fx.as_ref().is_some_and(|r| !r.is_asleep()))
    }

    /// Consumes the sticky audio→control wake flag (non-blocking, RT-safe).
    #[must_use]
    pub fn take_wake(&self) -> bool {
        self.channels.wake_tick.swap(false, Ordering::AcqRel)
    }

    /// Enables or disables opt-in audio-thread stage timing and click scanning.
    pub fn set_perf_profiling(&self, enabled: bool) {
        self.channels
            .perf_profiling
            .store(enabled, Ordering::Relaxed);
    }

    /// Whether opt-in audio-thread performance profiling is currently enabled.
    #[must_use]
    pub fn perf_profiling(&self) -> bool {
        self.channels.perf_profiling.load(Ordering::Relaxed)
    }

    /// Active voices across all parts (plus fading outgoing engines), RT-safe.
    #[must_use]
    pub fn active_voices(&self) -> usize {
        let live: usize = self
            .parts
            .iter()
            .flatten()
            .map(|p| p.engine.active_voices())
            .sum();
        let fading: usize = self
            .fading
            .iter()
            .flatten()
            .filter(|f| f.left > 0)
            .map(|f| f.engine.active_voices().max(1))
            .sum();
        live + fading
    }

    fn alloc_epoch(&mut self) -> u64 {
        let e = self.next_epoch;
        self.next_epoch = self.next_epoch.wrapping_add(1).max(1);
        e
    }

    fn publish_epochs(&self, part: usize, epoch: u64) {
        for table in [&self.channels.ui_epochs, &self.channels.persist_epochs] {
            if let Some(cell) = table.get(part) {
                cell.store(epoch, Ordering::Release);
            }
        }
    }

    fn mark_part_dirty(&mut self, part: usize) {
        let epoch = self.alloc_epoch();
        let mut telemetry_changed = false;
        if let Some(Some(p)) = self.parts.get_mut(part) {
            (p.ui_epoch, p.persist_epoch) = (epoch, epoch);
            p.last_script_fp = script_fingerprint(&p.engine);
            p.last_ui_fp = ui_state_fingerprint(&p.engine);
            let tel_fp = telemetry_fingerprint(&p.engine);
            if tel_fp != p.last_telemetry_fp {
                p.last_telemetry_fp = tel_fp;
                p.telemetry_epoch = epoch;
                telemetry_changed = true;
            }
        }
        self.publish_epochs(part, epoch);
        if telemetry_changed && let Some(cell) = self.channels.telemetry_epochs.get(part) {
            cell.store(epoch, Ordering::Release);
        }
        self.channels.wake_tick.store(true, Ordering::Release);
    }

    #[inline]
    fn live_part_mut(&mut self, part: usize, generation: u64) -> Option<&mut Playing> {
        self.parts
            .get_mut(part)
            .and_then(Option::as_mut)
            .filter(|p| p.generation == generation)
    }

    /// Runs a generation-checked UI mutation, optionally timing script work and marking dirty.
    fn run_ui_cmd(
        &mut self,
        part: usize,
        generation: u64,
        ui_seq: Option<u64>,
        timed: bool,
        f: impl FnOnce(&mut Playing),
    ) {
        let t = (timed && self.perf_profiling()).then(std::time::Instant::now);
        let ran = if let Some(p) = self.live_part_mut(part, generation) {
            f(p);
            if let Some(seq) = ui_seq {
                p.last_ui_seq = p.last_ui_seq.max(seq);
            }
            true
        } else {
            false
        };
        if let Some(t) = t {
            self.ui_scripts_ns += ns_since(t);
        }
        if ran {
            self.mark_part_dirty(part);
        }
    }

    /// Ends the current notes on the next render, keeping the loaded parts.
    pub fn panic(&mut self) {
        self.panic = true;
        self.played.clear();
    }

    fn push_played(&mut self, target: Option<usize>, event: Event) {
        if self.played.len() < self.played.capacity() {
            self.played.push((target, event));
        } else if is_release(&event) {
            if let Some(i) = self.played.iter().rposition(|(_, e)| !is_release(e)) {
                self.played.remove(i);
                self.played.push((target, event));
                self.dropped += 1;
            } else {
                self.dropped += self.played.len() as u64 + 1;
                self.panic();
                self.played.extend(release().map(|e| (None, e)));
            }
        } else {
            self.dropped += 1;
        }
    }

    /// Switches live vs offline render mode on all active and fading engines.
    pub fn set_render_mode(&mut self, mode: RenderMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        for p in self.parts.iter_mut().flatten() {
            p.engine.set_render_mode(mode);
        }
        for f in self.fading.iter_mut().flatten() {
            f.engine.set_render_mode(mode);
        }
    }

    /// The host moved macro `n` to `normalized` (0..1); returns false if unmapped.
    pub fn move_macro(&mut self, n: usize, normalized: f64) -> bool {
        self.apply_commands();
        let Some(Some(t)) = self.macros.get(n).copied() else {
            return false;
        };
        self.apply_macro_target(t, normalized)
    }

    fn apply_macro_target(&mut self, t: MacroTarget, normalized: f64) -> bool {
        let profiling = self.perf_profiling();
        let Some(p) = self.live_part_mut(t.part, t.generation) else {
            return false;
        };
        let start = profiling.then(std::time::Instant::now);
        let plain = t.plain(normalized);
        match t.control {
            Control::Integer(id) => {
                p.engine.set_click(t.slot, id, [false; 3], 0);
                p.engine.set_control(t.slot, id, plain.round() as i64);
            }
            Control::Real(id) => {
                p.engine.set_click(t.slot, id, [false; 3], 0);
                p.engine.set_control(t.slot, id, plain.to_bits() as i64);
            }
            Control::RealCell(id, cell) => {
                p.engine.set_click(t.slot, id, [false; 3], u32::from(cell));
                p.engine.set_control(t.slot, id, plain.to_bits() as i64);
            }
            Control::Widget(n) => p.engine.set_widget(t.slot, n, plain, None),
            Control::WidgetCell(n, cell) => {
                p.engine.set_widget(t.slot, n, plain, Some(u32::from(cell)));
            }
        }
        if let Some(start) = start {
            self.ui_scripts_ns += ns_since(start);
        }
        self.mark_part_dirty(t.part);
        true
    }

    fn handle_midi_cc(&mut self, input: &[(u32, Event)]) {
        let armed = self.channels.cc_learn_armed.load(Ordering::Relaxed);
        if !armed && self.active_cc_routes == 0 {
            return;
        }
        for &(_, e) in input {
            let Some((ch, cc, val)) = midi_control_change(&e) else {
                continue;
            };
            if self.channels.cc_learn_armed.load(Ordering::Relaxed)
                && self.channels.cc_learn_armed.swap(false, Ordering::AcqRel)
            {
                send_return_copy(
                    &self.channels.cc_learned,
                    &self.channels.wake_tick,
                    &mut self.dropped,
                    (cc, ch),
                );
            }
            if self.active_cc_routes == 0 {
                continue;
            }
            let normalized = f64::from(val) / 127.0;
            let midi_ports = self.midi_ports;
            for idx in 0..self.cc_routes.len() {
                let Some(route) = self.cc_routes.get(idx).copied().flatten() else {
                    continue;
                };
                if route.cc != cc {
                    continue;
                }
                if let Some(filter_ch) = route.channel
                    && filter_ch != ch
                {
                    continue;
                }
                if route.channel.is_none()
                    && let Some(Some(p)) = self.parts.get(route.target.part)
                    && !listens_mapped(p.mix.channel, &e, midi_ports.as_ref())
                {
                    continue;
                }
                let _ = self.apply_macro_target(route.target, normalized);
            }
        }
    }

    /// Waits until pending sample pages are read (offline bounce only).
    pub fn settle(&self) {
        self.stream.settle(std::time::Duration::from_secs(5));
    }

    /// Updates host transport for the next block, releasing held notes on stop.
    pub fn set_transport(&mut self, playing: bool, quarters: f64, signature: (u8, u8)) {
        let play = if playing {
            Play::Running
        } else {
            Play::Stopped
        };
        if !playing && self.transport.is_some_and(|(p, ..)| p == Play::Running) {
            for p in self.parts.iter_mut().flatten() {
                p.release = p.release.max(Some(p.held.hold.max()));
            }
        }
        self.transport = Some((play, quarters, signature));
    }

    /// Updates host tempo in BPM for current and future parts.
    pub fn set_tempo(&mut self, bpm: f32) {
        if bpm.is_finite() && bpm > 0.0 {
            self.tempo = Some(bpm);
        }
    }

    #[must_use]
    pub fn max_block(&self) -> usize {
        self.scratch.len()
    }

    /// Grows audio scratch/output buffers on main-thread activation (never on RT thread).
    pub fn resize_max_block(&mut self, max_block: usize) {
        let block = max_block.max(1);
        if block > self.scratch.len() {
            (self.outputs, self.scratch, self.stem_scratch, self.tail) = alloc_buffers(block);
            self.part_scratch = (0..MAX_PARTS).map(|_| PartScratch::new(block)).collect();
            self.master_buf = vec![[0.0; 2]; block].into_boxed_slice();
            self.dirty_outputs = 0;
            self.dirty_frames = [0; OUTPUTS];
        }
    }

    /// Number of background RT worker threads owned by this rack (`0` = inline serial).
    #[must_use]
    pub fn rt_workers(&self) -> usize {
        Engine::rt_pool_workers(&*self.rt_pool)
    }

    /// Reconfigures the owned RT worker pool thread count off the audio thread.
    pub fn set_rt_workers(&mut self, workers: usize) {
        self.rt_pool = Engine::new_rt_pool_handle_with_workers(workers);
    }

    /// Output pair `n` as the last [`RackAudio::process`] left it.
    #[must_use]
    pub fn output(&self, n: usize, frames: usize) -> &[[f32; 2]] {
        self.outputs
            .get(n)
            .and_then(|o| o.get(..frames))
            .unwrap_or_default()
    }

    /// Renders `frames` (at most [`RackAudio::max_block`]) into the outputs.
    pub fn process(&mut self, frames: usize, input: &[(u32, Event)]) {
        Engine::with_denormal_guard(|| self.process_inner(frames, input));
    }

    fn process_inner(&mut self, frames: usize, input: &[(u32, Event)]) {
        let profiling = self.perf_profiling();
        // Always take one outer block timer (~35 ns on Linux vDSO, 0 syscalls,
        // 0 allocs) so the header CPU/Peak meters always report real audio load
        // while the 12+ per-stage timers and click scanner remain gated behind
        // `profiling`.
        let start = std::time::Instant::now();
        let mut stage_ns = [0u64; PERF_STAGES];
        let add_stage = |ns: &mut [u64; PERF_STAGES], st: PerfStage, dt: u64| {
            if let Some(slot) = ns.get_mut(st.index()) {
                *slot = slot.saturating_add(dt);
            }
        };
        let frames = frames.min(self.scratch.len());
        self.ui_scripts_ns = 0;
        self.flush_pending_returns();
        self.apply_commands();
        self.read_captures(frames);
        let commands = if profiling {
            let cmd_total = ns_since(start);
            add_stage(&mut stage_ns, PerfStage::ScriptEvents, cmd_total);
            cmd_total.saturating_sub(self.ui_scripts_ns)
        } else {
            0
        };
        let t_clear = profiling.then(std::time::Instant::now);
        let mut to_clear = self.dirty_outputs;
        while to_clear != 0 {
            let idx = to_clear.trailing_zeros() as usize;
            to_clear &= to_clear - 1;
            let prev = self.dirty_frames.get_mut(idx).map_or(0, std::mem::take);
            let clear_len = frames.max(prev);
            if let Some(out) = self.outputs.get_mut(idx) {
                let n = clear_len.min(out.len());
                if let Some(o) = out.get_mut(..n) {
                    o.fill([0.0; 2]);
                }
            }
        }
        let mut written_outputs: u16 = 0;
        if profiling {
            add_stage(
                &mut stage_ns,
                PerfStage::HostMixOutput,
                ns_since_opt(t_clear),
            );
        }
        let mut stats = Stats::default();
        let mut routed = std::mem::take(&mut self.routed);
        let t_multi = profiling.then(std::time::Instant::now);
        let input = match self.multi.as_deref_mut() {
            Some(multi) => {
                let mut bridge = RackMultiBridge {
                    parts: &mut self.parts,
                    master: &mut self.master,
                };
                self.dropped += Self::collect_input(&mut routed, |push| {
                    for &(at, event) in input {
                        multi.midi_in_with_bridge(event, &mut |e| push(at, e), &mut bridge);
                    }
                });
                if let Some(scratch) = self.scratch.get_mut(..frames) {
                    multi.process_with_bridge(scratch, &[], &mut bridge);
                }
                routed.as_slice()
            }
            None if input.len() > Self::INPUT_EVENTS => {
                self.dropped += Self::collect_input(&mut routed, |push| {
                    for &(at, event) in input {
                        push(at, event);
                    }
                });
                routed.as_slice()
            }
            None => input,
        };
        if profiling && self.multi.is_some() {
            add_stage(
                &mut stage_ns,
                PerfStage::ScriptEvents,
                ns_since_opt(t_multi),
            );
        }
        self.handle_midi_cc(input);
        let mut parallel_mask = 0u64;
        if Engine::rt_pool_workers(&*self.rt_pool) > 0 {
            for (n, slot) in self.parts.iter().enumerate().take(MAX_PARTS) {
                if let Some(p) = slot
                    && p.engine.output_count().min(OUTPUTS) <= 1
                {
                    parallel_mask |= 1u64 << n;
                }
            }
            // Parallel parts share a single event arena. When the worst
            // case does not fit, render serially and reuse it for each part.
            let parts = parallel_mask.count_ones() as usize;
            let per_part = input.len() + self.played.len() + LOCAL_EVENTS;
            if parts < Engine::RT_PART_PARALLEL_THRESHOLD
                || parts * per_part > self.events.capacity()
            {
                parallel_mask = 0;
            }
        }
        if parallel_mask != 0 {
            self.events.clear();
            for (n, slot) in self.parts.iter_mut().enumerate().take(MAX_PARTS) {
                if (parallel_mask & (1u64 << n)) == 0 {
                    continue;
                }
                let Some(p) = slot else {
                    continue;
                };
                let t_mod = profiling.then(std::time::Instant::now);
                let ev_start = self.events.len();
                let now = p.engine.now();
                let has_bank = self
                    .channels
                    .has_bank
                    .get(n)
                    .is_some_and(|b| b.load(Ordering::Relaxed));
                let route = RouteBlock {
                    input,
                    played: &self.played,
                    panic: self.panic,
                    midi_ports: self.midi_ports.as_ref(),
                };
                if let Some(prog) = p.route_events(n, &mut self.events, &route, has_bank) {
                    send_return_copy(
                        &self.channels.program_changes,
                        &self.channels.wake_tick,
                        &mut self.dropped,
                        (n, prog),
                    );
                }
                let ev_end = self.events.len();
                if let Some(bpm) = self.tempo {
                    p.engine.set_tempo(bpm);
                }
                if let Some((play, quarters, signature)) = self.transport {
                    let late = self.tempo.map_or(0.0, |bpm| {
                        f64::from(p.held.hold.max()) / self.rate * f64::from(bpm) / 60.0
                    });
                    let play = p.held.heard(play, now.0, frames as u64);
                    p.engine.set_transport(play, quarters - late, signature);
                }
                p.engine.set_stage_timing(profiling);
                if let Some(ps) = self.part_scratch.get_mut(n) {
                    ps.event_range = (ev_start, ev_end);
                    ps.had_events = ev_end > ev_start;
                    ps.eng_ns = 0;
                    ps.tail_ns = 0;
                }
                if profiling {
                    add_stage(&mut stage_ns, PerfStage::ModControl, ns_since_opt(t_mod));
                }
            }
            let events_slice = self.events.as_slice();
            Engine::rt_pool_parallel_for_mask_mut_zip(
                &*self.rt_pool,
                &mut self.parts,
                &mut self.part_scratch,
                parallel_mask,
                Engine::RT_PART_PARALLEL_THRESHOLD,
                |_n, slot, ps| {
                    let Some(p) = slot else {
                        return;
                    };
                    let Some(scratch) = ps.scratch.get_mut(..frames) else {
                        return;
                    };
                    let evs = events_slice
                        .get(ps.event_range.0..ps.event_range.1)
                        .unwrap_or_default();
                    let t_eng = profiling.then(std::time::Instant::now);
                    p.engine.process(scratch, evs);
                    ps.eng_ns = ns_since_opt(t_eng);
                    let t_out_fx = profiling.then(std::time::Instant::now);
                    if let Some(pending) = p.recalling.as_mut() {
                        let (total, start_left) = (pending.total.max(1) as f32, pending.left);
                        pending.left = fade_buf(scratch, start_left, total);
                    }
                    p.audible = buf_peak(scratch, 0.0) > 1e-6;
                    ps.tail_ns = ns_since_opt(t_out_fx);
                },
            );
        }
        let master_start = self.cur_master;
        let master_tgt = self.master;
        for (n, slot) in self.parts.iter_mut().enumerate() {
            let Some(p) = slot else {
                continue;
            };
            let was_parallel = n < MAX_PARTS && (parallel_mask & (1u64 << n)) != 0;
            let (stems, multi_stem, eng_ns, tail_ns, had_events) = if was_parallel {
                let ps = self.part_scratch.get(n);
                (
                    1,
                    false,
                    ps.map_or(0, |s| s.eng_ns),
                    ps.map_or(0, |s| s.tail_ns),
                    ps.is_some_and(|s| s.had_events),
                )
            } else {
                let t_mod = profiling.then(std::time::Instant::now);
                let now = p.engine.now();
                self.events.clear();
                let has_bank = self
                    .channels
                    .has_bank
                    .get(n)
                    .is_some_and(|b| b.load(Ordering::Relaxed));
                let route = RouteBlock {
                    input,
                    played: &self.played,
                    panic: self.panic,
                    midi_ports: self.midi_ports.as_ref(),
                };
                if let Some(prog) = p.route_events(n, &mut self.events, &route, has_bank) {
                    send_return_copy(
                        &self.channels.program_changes,
                        &self.channels.wake_tick,
                        &mut self.dropped,
                        (n, prog),
                    );
                }
                if let Some(bpm) = self.tempo {
                    p.engine.set_tempo(bpm);
                }
                if let Some((play, quarters, signature)) = self.transport {
                    let late = self.tempo.map_or(0.0, |bpm| {
                        f64::from(p.held.hold.max()) / self.rate * f64::from(bpm) / 60.0
                    });
                    let play = p.held.heard(play, now.0, frames as u64);
                    p.engine.set_transport(play, quarters - late, signature);
                }
                if profiling {
                    add_stage(&mut stage_ns, PerfStage::ModControl, ns_since_opt(t_mod));
                }
                let t_eng = profiling.then(std::time::Instant::now);
                let stems = if p.engine.has_scripts() {
                    p.engine.selectable_outputs()
                } else {
                    p.engine.output_count()
                }
                .min(OUTPUTS);
                p.engine.set_stage_timing(profiling);
                let multi_stem = stems > 1;
                if multi_stem {
                    let mut stem_slices: [&mut [[f32; 2]]; OUTPUTS] =
                        std::array::from_fn(|_| &mut [][..]);
                    for (dst, buf) in stem_slices
                        .iter_mut()
                        .zip(self.stem_scratch.iter_mut().take(stems))
                    {
                        if let Some(slice) = buf.get_mut(..frames) {
                            *dst = slice;
                        }
                    }
                    if let Some(active) = stem_slices.get_mut(..stems) {
                        Engine::with_rt_pool(&*self.rt_pool, || {
                            p.engine.process_multi(active, &self.events);
                        });
                    }
                } else if let Some(scratch) = self.scratch.get_mut(..frames) {
                    Engine::with_rt_pool(&*self.rt_pool, || {
                        p.engine.process(scratch, &self.events);
                    });
                } else {
                    continue;
                }
                let eng_ns = ns_since_opt(t_eng);
                let t_out_fx = profiling.then(std::time::Instant::now);
                if let Some(pending) = p.recalling.as_mut() {
                    let (total, start_left) = (pending.total.max(1) as f32, pending.left);
                    if multi_stem {
                        for stem_buf in self.stem_scratch.iter_mut().take(stems) {
                            if let Some(buf) = stem_buf.get_mut(..frames) {
                                fade_buf(buf, start_left, total);
                            }
                        }
                        pending.left = start_left.saturating_sub(frames as u32);
                    } else if let Some(buf) = self.scratch.get_mut(..frames) {
                        pending.left = fade_buf(buf, start_left, total);
                    }
                }
                let mut rendered_peak = 0.0f32;
                if multi_stem {
                    for buf in self
                        .stem_scratch
                        .iter()
                        .take(stems)
                        .filter_map(|b| b.get(..frames))
                    {
                        rendered_peak = buf_peak(buf, rendered_peak);
                    }
                } else if let Some(buf) = self.scratch.get(..frames) {
                    rendered_peak = buf_peak(buf, rendered_peak);
                }
                p.audible = rendered_peak > 1e-6;
                (
                    stems,
                    multi_stem,
                    eng_ns,
                    ns_since_opt(t_out_fx),
                    !self.events.is_empty(),
                )
            };
            if profiling {
                let es = p.engine.last_stage_ns();
                let es_sum: u64 = es.iter().copied().sum();
                if es_sum > 0 {
                    add_stage(&mut stage_ns, PerfStage::ScriptEvents, es[0]);
                    add_stage(&mut stage_ns, PerfStage::ModControl, es[1]);
                    add_stage(&mut stage_ns, PerfStage::VoiceRender, es[2]);
                    add_stage(&mut stage_ns, PerfStage::VoiceFxFilters, es[3]);
                    add_stage(&mut stage_ns, PerfStage::GroupsChains, es[4]);
                    add_stage(&mut stage_ns, PerfStage::BusMasterFx, es[5]);
                } else {
                    add_stage(&mut stage_ns, PerfStage::VoiceRender, eng_ns);
                }
                add_stage(&mut stage_ns, PerfStage::HostMixOutput, tail_ns);
            }
            let t_drain = profiling.then(std::time::Instant::now);
            let (generation, mut wake) = (p.generation, false);
            p.engine.drain_requests(|r| {
                if self.channels.requests.send((n, generation, r)).is_err() {
                    self.dropped += 1;
                } else {
                    wake = true;
                }
            });
            macro_rules! drain_ok {
                ($method:ident, $ring:expr) => {
                    let ring = &$ring;
                    p.engine.$method(|item| {
                        let ok = ring.send((n, generation, item)).is_ok();
                        wake |= ok;
                        ok
                    });
                };
            }
            drain_ok!(drain_zone_edits, self.channels.zones.edits);
            drain_ok!(drain_purges, self.channels.zones.purges);
            drain_ok!(drain_unpurges, self.channels.unpurges);
            drain_ok!(drain_files, self.channels.files);
            let fp = script_fingerprint(&p.engine);
            let script_ran = fp != p.last_script_fp;
            if script_ran {
                p.last_script_fp = fp;
                let tel_fp = telemetry_fingerprint(&p.engine);
                if tel_fp != p.last_telemetry_fp {
                    p.last_telemetry_fp = tel_fp;
                    let epoch = self.next_epoch;
                    self.next_epoch = self.next_epoch.wrapping_add(1).max(1);
                    p.telemetry_epoch = epoch;
                    if let Some(cell) = self.channels.telemetry_epochs.get(n) {
                        cell.store(epoch, Ordering::Release);
                    }
                    p.ui_epoch = epoch;
                    if let Some(cell) = self.channels.ui_epochs.get(n) {
                        cell.store(epoch, Ordering::Release);
                    }
                    wake = true;
                }
            }
            let ui_visible = self.channels.interfaces_shown.load(Ordering::Relaxed);
            let edit_open = self.channels.edit_open.load(Ordering::Relaxed);
            let force_persist = std::mem::take(&mut p.persist_after_process);
            if had_events || force_persist {
                // Skip `ui_state_fingerprint` on MIDI event blocks; only wake/bump
                // `ui_epochs` when UI or Edit tab is open, and only bump `persist_epochs`
                // when a script callback actually executed or an async zone reply landed.
                if script_ran || force_persist || ui_visible || edit_open {
                    let epoch = self.next_epoch;
                    self.next_epoch = self.next_epoch.wrapping_add(1).max(1);
                    if ui_visible || edit_open {
                        p.ui_epoch = epoch;
                        if let Some(cell) = self.channels.ui_epochs.get(n) {
                            cell.store(epoch, Ordering::Release);
                        }
                        wake = true;
                    }
                    if script_ran || force_persist {
                        p.persist_epoch = epoch;
                        if let Some(cell) = self.channels.persist_epochs.get(n) {
                            cell.store(epoch, Ordering::Release);
                        }
                        wake = true;
                    }
                }
            } else if script_ran {
                let ui_fp = ui_state_fingerprint(&p.engine);
                if ui_fp != p.last_ui_fp {
                    p.last_ui_fp = ui_fp;
                    let epoch = self.next_epoch;
                    self.next_epoch = self.next_epoch.wrapping_add(1).max(1);
                    (p.ui_epoch, p.persist_epoch) = (epoch, epoch);
                    for table in [&self.channels.ui_epochs, &self.channels.persist_epochs] {
                        if let Some(cell) = table.get(n) {
                            cell.store(epoch, Ordering::Release);
                        }
                    }
                    wake = true;
                }
            }
            if wake {
                self.channels.wake_tick.store(true, Ordering::Release);
            }
            if profiling {
                add_stage(
                    &mut stage_ns,
                    PerfStage::ScriptEvents,
                    ns_since_opt(t_drain),
                );
            }
            let t_mix = profiling.then(std::time::Instant::now);
            let s = p.engine.stats();
            stats.voices += u32::try_from(p.engine.active_voices()).unwrap_or(u32::MAX);
            stats.voices_stolen += s.voices_stolen;
            stats.voices_cut += s.voices_cut;
            stats.notes_refused += s.notes_refused;
            stats.events_refused += s.events_refused;
            stats.missing_frames += s.missing_frames;
            if let Some(mask) = self.meters.active_notes.get_mut(n) {
                *mask = p.held.active_mask();
            }
            if let Some(cc4) = self.meters.cc4.get_mut(n) {
                *cc4 = p.engine.controller(4).unwrap_or(0);
            }
            if let Some(buses) = self.meters.buses.get_mut(n) {
                for (b, peak) in buses.iter_mut().enumerate() {
                    let [l, r] = p.engine.take_bus_peak(b);
                    if !p.mix.silent {
                        *peak = [peak[0].max(l), peak[1].max(r)];
                    }
                }
            }
            let Some(peak) = self.meters.parts.get_mut(n) else {
                continue;
            };
            let (tgt_l, tgt_r) = if p.mix.silent {
                (0.0, 0.0)
            } else {
                pan_gains(p.mix.gain, p.mix.pan)
            };
            let (l0, r0) = (p.cur_l, p.cur_r);
            let alpha = self.mix_smooth;
            let settled = (l0 - tgt_l).abs() <= 1e-6 && (r0 - tgt_r).abs() <= 1e-6;
            let active_gain = l0 != 0.0 || r0 != 0.0 || tgt_l != 0.0 || tgt_r != 0.0;
            let mut end_lr = None;
            if active_gain {
                let base_out = usize::from(p.mix.output);
                let single_src = if was_parallel {
                    self.part_scratch
                        .get(n)
                        .and_then(|ps| ps.scratch.get(..frames))
                } else {
                    self.scratch.get(..frames)
                };
                if multi_stem {
                    for (idx, stem_buf) in self.stem_scratch.iter().take(stems).enumerate() {
                        let out_idx = base_out + idx;
                        if let (Some(out), Some(src)) = (
                            self.outputs
                                .get_mut(out_idx)
                                .and_then(|o| o.get_mut(..frames)),
                            stem_buf.get(..frames),
                        ) {
                            if settled {
                                mix_into(out, src, tgt_l, tgt_r, 1.0, peak);
                                end_lr = Some((tgt_l, tgt_r));
                            } else {
                                end_lr = Some(mix_into_ramped(
                                    out,
                                    src,
                                    (l0, tgt_l),
                                    (r0, tgt_r),
                                    (1.0, 1.0),
                                    alpha,
                                    peak,
                                ));
                            }
                            if out_idx < OUTPUTS {
                                written_outputs |= 1u16 << out_idx;
                            }
                        }
                    }
                } else if let (Some(out), Some(src)) = (
                    self.outputs
                        .get_mut(base_out)
                        .and_then(|o| o.get_mut(..frames)),
                    single_src,
                ) {
                    if settled {
                        mix_into(out, src, tgt_l, tgt_r, 1.0, peak);
                        end_lr = Some((tgt_l, tgt_r));
                    } else {
                        end_lr = Some(mix_into_ramped(
                            out,
                            src,
                            (l0, tgt_l),
                            (r0, tgt_r),
                            (1.0, 1.0),
                            alpha,
                            peak,
                        ));
                    }
                    if base_out < OUTPUTS {
                        written_outputs |= 1u16 << base_out;
                    }
                }
            }
            (p.cur_l, p.cur_r) = end_lr.unwrap_or_else(|| {
                (
                    advance_smooth(l0, tgt_l, alpha, frames),
                    advance_smooth(r0, tgt_r, alpha, frames),
                )
            });
            if profiling {
                add_stage(&mut stage_ns, PerfStage::HostMixOutput, ns_since_opt(t_mix));
            }
            if p.recalling.as_ref().is_some_and(|r| r.left == 0)
                && !self.channels.recalled.is_full()
                && self.channels.retired.room() >= RETIRES
                && let Some(mut finished) = slot.take()
                && let Some(mut pending) = finished.recalling.take()
            {
                pending.recalling.engine = Some(finished.engine);
                send_pending_split(
                    &self.channels,
                    &mut self.pending_returns,
                    &mut self.pending_return_count,
                    &mut self.dropped,
                    PendingReturn::Recalled(pending.recalling),
                );
            }
        }
        // Render rack-level fading outgoing engines (from both `Command::Install`
        // and `Command::Remove` / `Rack::restore`) across all their frozen stems
        // at their frozen `(cur_l, cur_r)` gains and output pairs.
        let t_fade_pool = profiling.then(std::time::Instant::now);
        let alpha = self.mix_smooth;
        for f_slot in &mut self.fading {
            let Some(f) = f_slot.as_mut() else { continue };
            if f.left == 0 {
                if let Some(done) = f_slot.take() {
                    match self.channels.retired.send(done.engine) {
                        Ok(()) => self.channels.wake_tick.store(true, Ordering::Release),
                        Err(engine) => {
                            *f_slot = Some(FadingOut { engine, ..done });
                        }
                    }
                }
                continue;
            }
            let stems = f.stems.clamp(1, OUTPUTS);
            let start_left = f.left;
            let total = f.total.max(1) as f32;
            let base_out = usize::from(f.output);
            if stems > 1 {
                let mut stem_slices: [&mut [[f32; 2]]; OUTPUTS] =
                    std::array::from_fn(|_| &mut [][..]);
                for (dst, buf) in stem_slices
                    .iter_mut()
                    .zip(self.stem_scratch.iter_mut().take(stems))
                {
                    if let Some(slice) = buf.get_mut(..frames) {
                        *dst = slice;
                    }
                }
                if let Some(active) = stem_slices.get_mut(..stems) {
                    f.engine.process_multi(active, &[]);
                }
                for (idx, stem_buf) in self.stem_scratch.iter().take(stems).enumerate() {
                    let out_idx = base_out + idx;
                    if let (Some(out), Some(src)) = (
                        self.outputs
                            .get_mut(out_idx)
                            .and_then(|o| o.get_mut(..frames)),
                        stem_buf.get(..frames),
                    ) {
                        mix_fading_out(
                            out,
                            src,
                            (f.cur_l, f.cur_r),
                            (1.0, 1.0),
                            alpha,
                            start_left,
                            total,
                        );
                        if out_idx < OUTPUTS {
                            written_outputs |= 1u16 << out_idx;
                        }
                    }
                }
            } else if let Some(tail) = self.tail.get_mut(..frames) {
                f.engine.process(tail, &[]);
                if let Some(out) = self
                    .outputs
                    .get_mut(base_out)
                    .and_then(|o| o.get_mut(..frames))
                {
                    mix_fading_out(
                        out,
                        tail,
                        (f.cur_l, f.cur_r),
                        (1.0, 1.0),
                        alpha,
                        start_left,
                        total,
                    );
                    if base_out < OUTPUTS {
                        written_outputs |= 1u16 << base_out;
                    }
                }
            }
            f.left = start_left.saturating_sub(frames as u32);
            if f.left == 0
                && let Some(done) = f_slot.take()
            {
                match self.channels.retired.send(done.engine) {
                    Ok(()) => self.channels.wake_tick.store(true, Ordering::Release),
                    Err(engine) => {
                        *f_slot = Some(FadingOut { engine, ..done });
                    }
                }
            }
        }
        if profiling {
            add_stage(
                &mut stage_ns,
                PerfStage::VoiceFxFilters,
                ns_since_opt(t_fade_pool),
            );
        }
        self.routed = routed;
        self.panic = false;
        self.played.clear();
        if let (Some((Play::Running, quarters, _)), Some(bpm)) = (&mut self.transport, self.tempo) {
            *quarters += frames as f64 / self.rate * f64::from(bpm) / 60.0;
        }
        let t_master = profiling.then(std::time::Instant::now);
        let tempo_bpm = self.tempo.unwrap_or(120.0);
        let mut master_written = false;
        let mut final_outputs: u16 = 0;
        let master_settled = (master_start - master_tgt).abs() <= 1e-6;
        let master_unity = master_settled && (master_tgt - 1.0).abs() <= 1e-6;
        for idx in 0..OUTPUTS {
            let has_in = (written_outputs & (1u16 << idx)) != 0;
            let Some(ch) = self.console_channels.get_mut(idx) else {
                continue;
            };
            let fx_awake = ch.fx.as_ref().is_some_and(|r| !r.is_asleep());
            let ext_gain = self.output_gains.get(idx).copied().unwrap_or(1.0);
            let (tgt_l, tgt_r) = if ch.silent {
                (0.0, 0.0)
            } else {
                pan_gains(ch.gain * ext_gain, ch.pan)
            };
            if !has_in && !fx_awake {
                ch.cur_l = advance_smooth(ch.cur_l, tgt_l, alpha, frames);
                ch.cur_r = advance_smooth(ch.cur_r, tgt_r, alpha, frames);
                continue;
            }
            let Some(buf) = self.outputs.get_mut(idx).and_then(|o| o.get_mut(..frames)) else {
                continue;
            };
            if !has_in {
                buf.fill([0.0; 2]);
            }
            if ch.mode == ChannelMode::Mono {
                for s in buf.iter_mut() {
                    let m = 0.5 * (s[0] + s[1]);
                    *s = [m, m];
                }
            }
            if let Some(rack) = ch.fx.as_mut() {
                rack.process_chunked(buf, tempo_bpm);
            }
            let (l0, r0) = (ch.cur_l, ch.cur_r);
            let ch_settled = (l0 - tgt_l).abs() <= 1e-6 && (r0 - tgt_r).abs() <= 1e-6;
            if ch_settled {
                if (tgt_l - 1.0).abs() > 1e-6 || (tgt_r - 1.0).abs() > 1e-6 {
                    for s in buf.iter_mut() {
                        s[0] *= tgt_l;
                        s[1] *= tgt_r;
                    }
                }
                ch.cur_l = tgt_l;
                ch.cur_r = tgt_r;
            } else {
                let mut gl = l0;
                let mut gr = r0;
                for s in buf.iter_mut() {
                    gl += (tgt_l - gl) * alpha;
                    gr += (tgt_r - gr) * alpha;
                    s[0] *= gl;
                    s[1] *= gr;
                }
                ch.cur_l = if (gl - tgt_l).abs() <= 1e-6 {
                    tgt_l
                } else {
                    gl
                };
                ch.cur_r = if (gr - tgt_r).abs() <= 1e-6 {
                    tgt_r
                } else {
                    gr
                };
            }
            if let Some(ch_peak) = self.meters.channels.get_mut(idx) {
                stereo_peak(buf, ch_peak);
            }
            let to_master = idx == 0
                || ch.route == ChannelRoute::Master
                || (self.active_outputs_mask & (1u16 << idx)) == 0;
            if to_master {
                if let Some(mbuf) = self.master_buf.get_mut(..frames) {
                    if !master_written {
                        mbuf.copy_from_slice(buf);
                        master_written = true;
                    } else {
                        for (dst, src) in mbuf.iter_mut().zip(buf.iter()) {
                            dst[0] += src[0];
                            dst[1] += src[1];
                        }
                    }
                }
                if idx > 0 {
                    buf.fill([0.0; 2]);
                }
            } else {
                // Direct DAW outputs bypass Master fader and Master peak meter.
                final_outputs |= 1u16 << idx;
            }
        }
        let master_fx_awake = self.master_fx.as_ref().is_some_and(|r| !r.is_asleep());
        if master_written || master_fx_awake {
            if let Some(mbuf) = self.master_buf.get_mut(..frames) {
                if !master_written {
                    mbuf.fill([0.0; 2]);
                }
                if let Some(rack) = self.master_fx.as_mut() {
                    rack.process_chunked(mbuf, tempo_bpm);
                }
                if !master_unity {
                    if master_settled {
                        for s in mbuf.iter_mut() {
                            s[0] *= master_tgt;
                            s[1] *= master_tgt;
                        }
                    } else {
                        let mut mg = master_start;
                        for s in mbuf.iter_mut() {
                            mg += (master_tgt - mg) * alpha;
                            s[0] *= mg;
                            s[1] *= mg;
                        }
                    }
                }
                if let Some(out0) = self.outputs.first_mut().and_then(|o| o.get_mut(..frames)) {
                    out0.copy_from_slice(mbuf);
                    stereo_peak(out0, &mut self.meters.master);
                }
            }
            final_outputs |= 1u16;
        } else if (written_outputs & 1) != 0
            && let Some(out0) = self.outputs.first_mut().and_then(|o| o.get_mut(..frames))
        {
            out0.fill([0.0; 2]);
        }
        self.cur_master = advance_smooth(master_start, master_tgt, self.mix_smooth, frames);
        self.dirty_outputs = final_outputs;
        let mut mark = final_outputs;
        while mark != 0 {
            let idx = mark.trailing_zeros() as usize;
            mark &= mark - 1;
            if let Some(slot) = self.dirty_frames.get_mut(idx) {
                *slot = frames;
            }
        }
        if profiling && let Some(master) = self.outputs.first().and_then(|o| o.get(..frames)) {
            self.perf.scan_clicks(master);
        }
        if profiling {
            add_stage(
                &mut stage_ns,
                PerfStage::HostMixOutput,
                ns_since_opt(t_master),
            );
        }
        stats.dropped = self.dropped;
        let busy = ns_since(start);
        self.busy_ns = self.busy_ns.saturating_add(busy);
        self.span_ns += (frames as f64 * 1e9 / self.rate) as u64;
        (stats.busy_ns, stats.span_ns) = (self.busy_ns, self.span_ns);
        stats.slowest = Slowest {
            ns: busy,
            frames: u32::try_from(frames).unwrap_or(u32::MAX),
        };
        stats.slowest_commands_ns = commands;
        if profiling {
            self.perf
                .record_block(stage_ns, busy, frames, self.rate, stats.voices);
        }
        stats.perf = *self.perf.snapshot();
        for (i, peak) in self.meters.parts.iter().enumerate() {
            if let Some(flag) = self.channels.part_audible.get(i) {
                let active = peak[0] > 1e-6
                    || peak[1] > 1e-6
                    || self.meters.active_notes.get(i).is_some_and(|&m| m != 0);
                flag.store(active, Ordering::Relaxed);
            }
        }
        self.channels.meters.publish(&self.meters);
        self.channels.stats.publish(&stats);
        self.meters.clear();
    }

    /// Returns the part index if `cmd` mutates a part's state and must stay
    /// ordered behind earlier stalled mutations on that part.
    fn mutated_part(cmd: &Command) -> Option<usize> {
        match *cmd {
            Command::Install { part, .. }
            | Command::Zones { part, .. }
            | Command::Unpurged { part, .. }
            | Command::Effect { part, .. }
            | Command::Remove { part, .. }
            | Command::Mix { part, .. }
            | Command::Hold { part, .. }
            | Command::File { part, .. }
            | Command::Control { part, .. }
            | Command::ControlText { part, .. }
            | Command::DropItem { part, .. }
            | Command::ControlDrop { part, .. }
            | Command::Widget { part, .. }
            | Command::Sound { part, .. }
            | Command::SetParam { part, .. }
            | Command::SetMacro { part, .. }
            | Command::SlotEdit { part, .. }
            | Command::BusMute { part, .. }
            | Command::BusMono { part, .. }
            | Command::NoteLength { part, .. }
            | Command::LiveEdit { part, .. } => Some(part),
            Command::SwapGroup(ref s) => Some(s.part),
            Command::SwapScript(ref s) => Some(s.part),
            Command::Recall(ref r) => Some(r.part),
            Command::Multi(_)
            | Command::Macro { .. }
            | Command::Master(_)
            | Command::Tempo(_)
            | Command::Panic
            | Command::Play(_)
            | Command::PlayPart(_, _)
            | Command::Capture(_)
            | Command::Look(_)
            | Command::ReadEdit(_)
            | Command::OutputGains(_)
            | Command::MidiPorts(_)
            | Command::CcRoute { .. }
            | Command::ClearCcRoutes
            | Command::ConsoleMix { .. }
            | Command::ConsoleFxSwap { .. }
            | Command::ConsoleFxBypass { .. }
            | Command::ConsoleFxParam { .. }
            | Command::ActiveOutputs(_) => None,
        }
    }

    /// Bitmask bit for commands mutating a console channel (`bit idx`) or Master (`bit OUTPUTS`).
    fn console_bit(cmd: &Command) -> Option<u32> {
        match *cmd {
            Command::ConsoleMix { channel, .. } => Some(1u32 << usize::from(channel).min(OUTPUTS)),
            Command::ConsoleFxSwap { target, .. }
            | Command::ConsoleFxBypass { target, .. }
            | Command::ConsoleFxParam { target, .. } => Some(match target {
                ConsoleTarget::Channel(idx) => 1u32 << usize::from(idx).min(OUTPUTS),
                ConsoleTarget::Master => 1u32 << OUTPUTS,
            }),
            _ => None,
        }
    }

    /// Per-command room check: only requires space in the return ring(s) `cmd` writes to.
    fn can_execute(
        &self,
        cmd: &Command,
        blocked: &[bool; MAX_PARTS],
        console_blocked: u32,
    ) -> bool {
        if let Some(part) = Self::mutated_part(cmd)
            && blocked.get(part).copied().unwrap_or(false)
        {
            return false;
        }
        if let Some(bit) = Self::console_bit(cmd)
            && (console_blocked & bit) != 0
        {
            return false;
        }
        let ch = &self.channels;
        let pending_room = self.pending_return_count + 2 <= self.pending_returns.len();
        match cmd {
            Command::Install { .. } => {
                pending_room && ch.retired.room() >= 1 && !ch.recalled.is_full()
            }
            Command::Remove { .. } | Command::Recall(_) => {
                pending_room && ch.retired.room() >= RETIRES && !ch.recalled.is_full()
            }
            Command::Multi(_) => pending_room && !ch.retired.is_full(),
            Command::Zones { .. } => pending_room && !ch.zones.done.is_full(),
            Command::Effect { .. } => pending_room && !ch.units.is_full(),
            Command::File { .. } => pending_room && !ch.filed.is_full(),
            Command::Capture(c) => {
                self.capturing.get(c.part).is_none_or(Option::is_none)
                    || (pending_room && !ch.captured.is_full())
            }
            Command::Look(_) => pending_room && !ch.looks.is_full(),
            Command::ReadEdit(_) => pending_room && !ch.edit_frames.is_full(),
            Command::SwapGroup(_) => pending_room && !ch.retired_groups.is_full(),
            Command::SwapScript(_) => pending_room && !ch.retired_scripts.is_full(),
            Command::ConsoleFxSwap { .. } => pending_room && !ch.retired_racks.is_full(),
            Command::Sound { .. } => pending_room && !ch.sounds.is_full(),
            Command::ControlText { .. } | Command::DropItem { .. } => {
                pending_room && !ch.typed.is_full()
            }
            Command::Control { .. }
            | Command::ControlDrop { .. }
            | Command::Widget { .. }
            | Command::SetParam { .. }
            | Command::SetMacro { .. }
            | Command::SlotEdit { .. }
            | Command::BusMute { .. }
            | Command::BusMono { .. }
            | Command::NoteLength { .. }
            | Command::LiveEdit { .. }
            | Command::Mix { .. }
            | Command::Hold { .. }
            | Command::Master(_)
            | Command::Tempo(_)
            | Command::Panic
            | Command::Play(_)
            | Command::PlayPart(_, _)
            | Command::Macro { .. }
            | Command::Unpurged { .. }
            | Command::OutputGains(_)
            | Command::MidiPorts(_)
            | Command::CcRoute { .. }
            | Command::ClearCcRoutes
            | Command::ConsoleMix { .. }
            | Command::ConsoleFxBypass { .. }
            | Command::ConsoleFxParam { .. }
            | Command::ActiveOutputs(_) => true,
        }
    }

    fn dispatch_or_defer(
        &mut self,
        command: Command,
        blocked: &mut [bool; MAX_PARTS],
        console_blocked: &mut u32,
        next: &mut Vec<Command>,
    ) {
        if self.can_execute(&command, blocked, *console_blocked) {
            self.execute_command(command);
        } else {
            if let Some(part) = Self::mutated_part(&command)
                && let Some(b) = blocked.get_mut(part)
            {
                *b = true;
            }
            if let Some(bit) = Self::console_bit(&command) {
                *console_blocked |= bit;
            }
            next.push(command);
        }
    }

    fn apply_commands(&mut self) {
        let mut blocked = [false; MAX_PARTS];
        let mut console_blocked = 0u32;
        let mut prev = std::mem::take(&mut self.stalled);
        let mut next = std::mem::take(&mut self.stalled_next);
        next.clear();
        for command in prev.drain(..) {
            self.dispatch_or_defer(command, &mut blocked, &mut console_blocked, &mut next);
        }
        while next.len() < next.capacity() {
            let Some(command) = self.channels.commands.recv() else {
                break;
            };
            self.dispatch_or_defer(command, &mut blocked, &mut console_blocked, &mut next);
        }
        (self.stalled, self.stalled_next) = (next, prev);
    }

    fn execute_command(&mut self, command: Command) {
        match command {
            Command::Install {
                part,
                mut engine,
                mix,
                generation,
            } => {
                let fp = script_fingerprint(&engine);
                let epoch = self.alloc_epoch();
                if part < self.parts.len() {
                    if let Some(bpm) = self.tempo {
                        engine.set_tempo(bpm);
                    }
                    let old = self.parts.get_mut(part).and_then(Option::take);
                    engine.set_render_mode(self.mode);
                    if let Some(slot) = self.parts.get_mut(part) {
                        *slot = Some(Playing::new(engine, mix, generation, fp, epoch));
                    }
                    self.publish_epochs(part, epoch);
                    if let Some(mut old) = old {
                        let superseded_recall = old.recalling.take();
                        let scale = superseded_recall
                            .as_ref()
                            .map_or(1.0, |r| r.left as f32 / r.total.max(1) as f32);
                        self.enqueue_fading(old, scale);
                        if let Some(pending) = superseded_recall {
                            self.send_pending(PendingReturn::Recalled(pending.recalling));
                        }
                    }
                } else {
                    self.retire(Some(Playing::new(engine, mix, generation, fp, epoch)));
                }
            }
            Command::Zones {
                part,
                generation,
                mut swap,
            } => {
                if let Some(p) = self.live_part_mut(part, generation) {
                    if let Some((purge, took)) = swap.purge {
                        p.engine.complete_purge(&mut swap.plan, purge, took);
                    } else if let Some(zone_index) = &mut swap.zone_index {
                        p.engine
                            .swap_plan_with_index(&mut swap.plan, zone_index, &swap.edits);
                    } else {
                        p.engine.swap_plan(&mut swap.plan, &swap.edits);
                    }
                    if let Some(racks) = &mut swap.racks {
                        p.engine.swap_racks(racks);
                    }
                    p.persist_after_process = true;
                }
                self.send_pending(PendingReturn::ZonesDone(swap));
            }
            Command::Unpurged {
                part,
                generation,
                unpurge,
                took,
            } => {
                if let Some(p) = self.live_part_mut(part, generation) {
                    p.engine.unpurged(unpurge, took);
                }
            }
            Command::Effect {
                part,
                generation,
                mut unit,
            } => {
                if let Some(p) = self.live_part_mut(part, generation)
                    && let Some(new) = unit.take()
                {
                    *unit = Some(p.engine.install(new));
                }
                self.send_pending(PendingReturn::Units(unit));
            }
            Command::Recall(mut recalling) => {
                let (part, generation, fade) = (recalling.part, recalling.generation, self.fade);
                if let Some(p) = self.live_part_mut(part, generation) {
                    if let Some(mut prev) = p.recalling.take() {
                        let old = std::mem::replace(&mut prev.recalling, recalling);
                        p.recalling = Some(prev);
                        self.send_pending(PendingReturn::Recalled(old));
                    } else if (!p.mix.silent || p.cur_l != 0.0 || p.cur_r != 0.0)
                        && (p.audible || p.engine.active_voices() > 0)
                    {
                        p.recalling = Some(PendingRecall {
                            recalling,
                            left: fade,
                            total: fade,
                        });
                    } else {
                        if let Some(p) = self.parts.get_mut(part).and_then(Option::take) {
                            recalling.engine = Some(p.engine);
                        }
                        self.send_pending(PendingReturn::Recalled(recalling));
                    }
                } else {
                    self.send_pending(PendingReturn::Recalled(recalling));
                }
            }
            Command::File {
                part,
                generation,
                mut reply,
            } => {
                if let Some(p) = self.live_part_mut(part, generation) {
                    p.engine.file_done(&mut reply);
                    self.mark_part_dirty(part);
                }
                self.send_pending(PendingReturn::Filed(part, generation, reply));
            }
            Command::Remove { part, generation } => {
                if let Some(mut old) = self
                    .parts
                    .get_mut(part)
                    .filter(|slot| slot.as_ref().is_some_and(|p| p.generation == generation))
                    .and_then(Option::take)
                {
                    let superseded_recall = old.recalling.take();
                    let scale = superseded_recall
                        .as_ref()
                        .map_or(1.0, |r| r.left as f32 / r.total.max(1) as f32);
                    self.enqueue_fading(old, scale);
                    if let Some(pending) = superseded_recall {
                        self.send_pending(PendingReturn::Recalled(pending.recalling));
                    }
                }
            }
            Command::Multi(engine) => {
                if let Some(old) = std::mem::replace(&mut self.multi, engine) {
                    self.send_pending(PendingReturn::Retired(old));
                }
            }
            Command::Mix {
                part,
                generation,
                mix,
            } => {
                if let Some(p) = self.live_part_mut(part, generation) {
                    if p.mix.channel != mix.channel {
                        p.release = p.release.max(Some(p.held.hold.max()));
                    }
                    p.mix = mix;
                }
            }
            Command::Hold {
                part,
                generation,
                hold,
            } => {
                if let Some(p) = self.live_part_mut(part, generation)
                    && p.held.hold != hold
                {
                    let longest = p.held.hold.max().max(hold.max());
                    p.release = p.release.max(Some(longest));
                    p.held.hold = hold;
                }
            }
            Command::Macro { n, target } => {
                if let Some(slot) = self.macros.get_mut(n) {
                    *slot = target;
                }
            }
            Command::Master(gain) => self.master = gain,
            Command::OutputGains(gains) => {
                for (dst, g) in self.output_gains.iter_mut().zip(gains) {
                    *dst = if g.is_finite() {
                        g.clamp(0.0, 16.0)
                    } else {
                        1.0
                    };
                }
            }
            Command::MidiPorts(map) => self.midi_ports = map,
            Command::CcRoute { idx, route } => {
                if let Some(slot) = self.cc_routes.get_mut(idx) {
                    let was = slot.is_some();
                    let now = route.is_some();
                    *slot = route;
                    match (was, now) {
                        (false, true) => self.active_cc_routes += 1,
                        (true, false) => {
                            self.active_cc_routes = self.active_cc_routes.saturating_sub(1)
                        }
                        _ => {}
                    }
                }
            }
            Command::ClearCcRoutes => {
                self.cc_routes.fill(None);
                self.active_cc_routes = 0;
            }
            Command::ConsoleMix {
                channel,
                gain,
                pan,
                silent,
                route,
                mode,
            } => {
                if let Some(ch) = self.console_channels.get_mut(usize::from(channel)) {
                    ch.gain = if gain.is_finite() {
                        gain.clamp(0.0, 16.0)
                    } else {
                        1.0
                    };
                    ch.pan = if pan.is_finite() {
                        pan.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                    ch.silent = silent;
                    ch.route = if channel == 0 {
                        ChannelRoute::Master
                    } else {
                        route
                    };
                    ch.mode = mode;
                }
            }
            Command::ConsoleFxSwap { target, rack } => {
                let slot = match target {
                    ConsoleTarget::Channel(idx) => self
                        .console_channels
                        .get_mut(usize::from(idx))
                        .map(|c| &mut c.fx),
                    ConsoleTarget::Master => Some(&mut self.master_fx),
                };
                if let Some(slot) = slot {
                    if let Some(old) = std::mem::replace(slot, rack) {
                        self.send_pending(PendingReturn::RetiredRacks(old));
                    }
                } else if let Some(unused) = rack {
                    self.send_pending(PendingReturn::RetiredRacks(unused));
                }
            }
            Command::ConsoleFxBypass {
                target,
                slot,
                bypassed,
            } => {
                let fx = match target {
                    ConsoleTarget::Channel(idx) => self
                        .console_channels
                        .get_mut(usize::from(idx))
                        .and_then(|c| c.fx.as_mut()),
                    ConsoleTarget::Master => self.master_fx.as_mut(),
                };
                if let Some(rack) = fx {
                    rack.set_slot_bypass(usize::from(slot), bypassed);
                }
            }
            Command::ConsoleFxParam {
                target,
                slot,
                param,
                norm,
            } => {
                let fx = match target {
                    ConsoleTarget::Channel(idx) => self
                        .console_channels
                        .get_mut(usize::from(idx))
                        .and_then(|c| c.fx.as_mut()),
                    ConsoleTarget::Master => self.master_fx.as_mut(),
                };
                if let Some(rack) = fx {
                    rack.set_slot_param(usize::from(slot), param, norm);
                }
            }
            Command::ActiveOutputs(mask) => {
                self.set_active_outputs(mask);
            }
            Command::Tempo(bpm) => self.set_tempo(bpm),
            Command::Panic => self.panic(),
            Command::Play(event) => {
                self.push_played(None, event);
            }
            Command::PlayPart(part, event) => {
                self.push_played(Some(part), event);
            }
            Command::Capture(c) => match self.capturing.get_mut(c.part) {
                Some(slot @ None) => *slot = Some(c),
                _ => self.send_pending(PendingReturn::Captured(c)),
            },
            Command::Look(mut frame) => {
                let mut overflowed = false;
                let part = frame.part;
                match self.parts.get(part) {
                    Some(Some(p)) if p.generation == frame.generation => {
                        frame.applied_seq = p.last_ui_seq;
                        frame.ui_epoch = p.ui_epoch;
                        frame.telemetry_epoch = p.telemetry_epoch;
                        frame.fill(&p.engine);
                        overflowed = !frame.is_whole();
                    }
                    _ => frame.unfilled(),
                }
                if overflowed {
                    // Don't let `Rack::tick` advance `ui_epoch_seen` for an
                    // overflowed frame; bump `ui_epochs` so the grown frame is
                    // retried immediately even when idle scripts stop churning.
                    frame.ui_epoch = 0;
                    let epoch = self.alloc_epoch();
                    if let Some(Some(p)) = self.parts.get_mut(part) {
                        p.ui_epoch = epoch;
                    }
                    if let Some(cell) = self.channels.ui_epochs.get(part) {
                        cell.store(epoch, Ordering::Release);
                    }
                }
                self.send_pending(PendingReturn::Looks(frame));
            }
            Command::Sound {
                part,
                generation,
                group,
                envelope,
                mut insert,
            } => {
                let edit = insert.take();
                if let Some(p) = self.live_part_mut(part, generation) {
                    p.engine.set_group_sound(group, envelope, edit);
                }
                self.send_pending(PendingReturn::Sounds(insert));
            }
            Command::Control {
                part,
                generation,
                ui_seq,
                slot,
                id,
                cell,
                value,
                keys,
                mouse,
                ..
            } => self.run_ui_cmd(part, generation, Some(ui_seq), true, |p| {
                let held = [keys.shift, keys.alt, keys.ctrl || keys.cmd];
                p.engine.set_click(slot, id, held, cell);
                p.engine.set_control_mouse(slot, id, value, mouse);
            }),
            Command::ControlText {
                part,
                generation,
                ui_seq,
                slot,
                id,
                cell,
                text,
            } => {
                self.run_ui_cmd(part, generation, Some(ui_seq), true, |p| match cell {
                    Some(cell) => {
                        if let Some(vm) = p.engine.vm_mut(slot) {
                            vm.set_text(cell as usize, *text);
                        }
                        p.engine.set_click(slot, id, [false; 3], 0);
                        p.engine.set_control(slot, id, 0);
                    }
                    None => {
                        if let Ok(n) = u32::try_from(id)
                            && p.engine.set_widget_text(slot, n, text.as_str())
                        {
                        } else {
                            p.engine.set_picked(slot, id, *text);
                            p.engine.set_click(slot, id, [false; 3], 0);
                            p.engine.set_control(slot, id, 0);
                        }
                    }
                });
                self.send_pending(PendingReturn::Typed(text));
            }
            Command::DropItem {
                part,
                generation,
                kind,
                first,
                text,
            } => {
                if let Some(p) = self.live_part_mut(part, generation) {
                    p.engine.drop_item(first, kind, *text);
                }
                self.send_pending(PendingReturn::Typed(text));
            }
            Command::ControlDrop {
                part,
                generation,
                slot,
                id,
                drop,
                over,
            } => self.run_ui_cmd(part, generation, None, true, |p| {
                p.engine.set_click(slot, id, [false; 3], 0);
                p.engine.drop_event(slot, drop, over);
                p.engine.set_control(slot, id, 0);
            }),
            Command::Widget {
                part,
                generation,
                ui_seq,
                slot,
                n,
                value,
                cell,
                mouse,
                ..
            } => self.run_ui_cmd(part, generation, Some(ui_seq), true, |p| {
                p.engine.set_widget_mouse(slot, n, value, cell, mouse);
            }),
            Command::SetParam {
                part,
                generation,
                ui_seq,
                scope,
                addr,
                value,
            } => self.run_ui_cmd(part, generation, Some(ui_seq), false, |p| {
                p.engine.set_param(scope, addr, value);
            }),
            Command::SetMacro {
                part,
                generation,
                ui_seq,
                macro_id,
                value,
            } => self.run_ui_cmd(part, generation, Some(ui_seq), false, |p| {
                p.engine.set_macro(macro_id, value);
            }),
            Command::BusMute {
                part,
                generation,
                ui_seq,
                bus,
                muted,
            } => self.run_ui_cmd(part, generation, Some(ui_seq), false, |p| {
                p.engine.set_bus_muted(bus, muted);
            }),
            Command::BusMono {
                part,
                generation,
                ui_seq,
                bus,
                mono,
            } => self.run_ui_cmd(part, generation, Some(ui_seq), false, |p| {
                p.engine.set_bus_mono(bus, mono);
            }),
            Command::SlotEdit {
                part,
                generation,
                ui_seq,
                at,
                slot,
                edit,
            } => self.run_ui_cmd(part, generation, Some(ui_seq), false, |p| {
                edit_slot(&mut p.engine, at, slot, edit);
            }),
            Command::NoteLength {
                part,
                generation,
                on,
            } => {
                if let Some(p) = self.live_part_mut(part, generation) {
                    p.engine.set_note_length(on);
                }
            }
            Command::LiveEdit {
                part,
                generation,
                edit,
            } => self.run_ui_cmd(part, generation, None, false, |p| {
                p.engine.apply_live_edit(edit);
            }),
            Command::ReadEdit(mut frame) => {
                if let Some(p) = self.live_part_mut(frame.part, frame.generation) {
                    frame.ui_epoch = p.ui_epoch;
                    p.engine.fill_edit_frame(&mut frame);
                }
                self.send_pending(PendingReturn::EditFrames(frame));
            }
            Command::SwapGroup(mut swap) => {
                let (part, generation, group) = (swap.part, swap.generation, swap.group);
                let mut changed = false;
                if let Some(p) = self.live_part_mut(part, generation) {
                    changed = p.engine.swap_group(group, &mut swap.replacement);
                }
                if changed {
                    self.mark_part_dirty(part);
                }
                self.send_pending(PendingReturn::RetiredGroups(swap));
            }
            Command::SwapScript(mut swap) => {
                let (part, generation, slot) = (swap.part, swap.generation, swap.slot);
                let mut changed = false;
                if let Some(p) = self.live_part_mut(part, generation) {
                    changed = p.engine.swap_script(slot, &mut swap.plan, &mut swap.vm);
                }
                if changed {
                    self.mark_part_dirty(part);
                }
                self.send_pending(PendingReturn::RetiredScripts(swap));
            }
        }
    }

    /// Reads active captures up to `frames * CAPTURE_CELLS` cells per block.
    fn read_captures(&mut self, frames: usize) {
        let mut budget = frames.max(64).saturating_mul(CAPTURE_CELLS);
        let (first, parts) = (self.capture_turn, self.capturing.len());
        self.capture_turn = (first + 1) % parts.max(1);
        for n in (first..parts).chain(0..first) {
            let Some(slot) = self.capturing.get_mut(n) else {
                continue;
            };
            let Some(c) = slot else { continue };
            let done = match self.parts.get_mut(n) {
                Some(Some(p)) if p.generation == c.generation => {
                    if c.is_at_start() {
                        c.persist_epoch = p.persist_epoch;
                    }
                    c.read(&mut p.engine, &mut budget)
                }
                _ => true,
            };
            if done && let Some(c) = slot.take() {
                match self.channels.captured.send(c) {
                    Ok(()) => self.channels.wake_tick.store(true, Ordering::Release),
                    Err(c) => *slot = Some(c),
                }
            }
            if budget == 0 {
                break;
            }
        }
    }

    /// Moves a replaced or removed engine into the pre-allocated rack-level
    /// fading pool so all its stems fade out smoothly at its frozen stereo gains.
    fn enqueue_fading(&mut self, old: Playing, extra_scale: f32) {
        self.flush_pending_returns();
        let scale = extra_scale.clamp(0.0, 1.0);
        let (cur_l, cur_r) = (old.cur_l * scale, old.cur_r * scale);
        if (cur_l == 0.0 && cur_r == 0.0) || (!old.audible && old.engine.active_voices() == 0) {
            // Check silent early-return *before* flushing completed `fading` slots so
            // `can_execute`'s `retired.room() >= 1` guarantee is never consumed first.
            match self.channels.retired.send(old.engine) {
                Ok(()) => self.channels.wake_tick.store(true, Ordering::Release),
                Err(engine) => {
                    if let Some(empty) = self.fading.iter_mut().find(|s| s.is_none()) {
                        *empty = Some(FadingOut {
                            engine,
                            cur_l: 0.0,
                            cur_r: 0.0,
                            output: old.mix.output,
                            stems: 1,
                            left: 0,
                            total: 1,
                        });
                    } else {
                        self.send_pending(PendingReturn::Retired(engine));
                    }
                }
            }
            return;
        }
        // Flush already-completed fading slots only while keeping >= 1 slot spare.
        for f_slot in &mut self.fading {
            if self.channels.retired.room() <= 1 {
                break;
            }
            if f_slot.as_ref().is_some_and(|f| f.left == 0)
                && let Some(done) = f_slot.take()
            {
                match self.channels.retired.send(done.engine) {
                    Ok(()) => self.channels.wake_tick.store(true, Ordering::Release),
                    Err(engine) => *f_slot = Some(FadingOut { engine, ..done }),
                }
            }
        }
        let stems = old.engine.output_count().clamp(1, OUTPUTS);
        let mut engine = old.engine;
        engine.reset();
        let entry = FadingOut {
            engine,
            cur_l,
            cur_r,
            output: old.mix.output,
            stems,
            left: self.fade,
            total: self.fade.max(1),
        };
        let used = self.fading.iter().filter(|s| s.is_some()).count();
        // Under rapid-switch pressure, smoothly accelerate the quietest/oldest
        // active tail so slots clear before hard-eviction is ever needed.
        if used >= FADING_POOL.saturating_sub(4) {
            let mut best_idx = None;
            let mut best_score = f32::INFINITY;
            for (idx, slot) in self.fading.iter().enumerate() {
                if let Some(f) = slot
                    && f.left > self.emergency_fade
                {
                    let frac = f.left as f32 / f.total.max(1) as f32;
                    let score = frac * f.cur_l.abs().max(f.cur_r.abs());
                    if score < best_score {
                        best_score = score;
                        best_idx = Some(idx);
                    }
                }
            }
            if let Some(idx) = best_idx
                && let Some(f) = self.fading.get_mut(idx).and_then(Option::as_mut)
            {
                let frac = f.left as f32 / f.total.max(1) as f32;
                f.cur_l *= frac;
                f.cur_r *= frac;
                f.left = self.emergency_fade;
                f.total = self.emergency_fade.max(1);
            }
        }
        if let Some(free) = self.fading.iter_mut().find(|s| s.is_none()) {
            *free = Some(entry);
            return;
        }
        // Pool completely full (16+ simultaneous switches): evict quietest/shortest tail.
        let mut victim_idx = 0usize;
        let mut victim_score = f32::INFINITY;
        for (idx, slot) in self.fading.iter().enumerate() {
            if let Some(f) = slot {
                let frac = f.left as f32 / f.total.max(1) as f32;
                let score = frac * f.cur_l.abs().max(f.cur_r.abs());
                if score < victim_score {
                    victim_score = score;
                    victim_idx = idx;
                }
            }
        }
        if let Some(slot) = self.fading.get_mut(victim_idx)
            && let Some(evicted) = slot.replace(entry)
        {
            self.send_pending(PendingReturn::Retired(evicted.engine));
        }
    }

    fn retire(&mut self, old: Option<Playing>) {
        if let Some(mut p) = old {
            if let Some(pending) = p.recalling.take() {
                self.send_pending(PendingReturn::Recalled(pending.recalling));
            }
            self.send_pending(PendingReturn::Retired(p.engine));
        }
    }
}

/// Fast, allocation-free fingerprint of an engine's script execution counters.
fn script_fingerprint(engine: &Engine) -> u64 {
    let s = engine.stats();
    let mut h = s
        .script_starts
        .wrapping_add(s.script_start_failures.wrapping_mul(17))
        .wrapping_add(s.script_resumes.wrapping_mul(31))
        .wrapping_add(s.script_turns.wrapping_mul(131))
        .wrapping_add(s.messages.wrapping_mul(1009))
        .wrapping_add(s.actions_unhandled.wrapping_mul(4099))
        .wrapping_add(engine.runtime_gaps().par_calls.wrapping_mul(16_381))
        ^ (u64::from(engine.komplete_ui_generation()) << 32)
        ^ u64::from(engine.native_ui_generation());
    for slot in 0..8u8 {
        if let Some(vm) = engine.vm(slot) {
            h = h.wrapping_mul(1_099_511_628_211) ^ u64::from(vm.runs());
        }
    }
    h
}

/// Fast, allocation-free fingerprint of live runtime diagnostic telemetry
/// (VM faults, unhandled script actions, and unanswered/held-only parameter calls).
///
/// Runs only when [`script_fingerprint`] moved and never scans UI controls or
/// action tables, so runtime evidence stays fresh even when interfaces are hidden.
fn telemetry_fingerprint(engine: &Engine) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    #[inline]
    fn mix(h: &mut u64, v: u64) {
        *h ^= v;
        *h = h.wrapping_mul(FNV_PRIME);
    }
    #[inline]
    fn mix_bytes(h: &mut u64, bytes: &[u8]) {
        mix(h, bytes.len() as u64);
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(FNV_PRIME);
        }
    }

    let mut h = FNV_OFFSET;
    mix(&mut h, engine.stats().actions_unhandled);
    mix(&mut h, engine.runtime_gaps().par_calls);
    for s in 0..engine.plan().scripts.len() {
        let Ok(slot) = u8::try_from(s) else { break };
        if let Some(vm) = engine.vm(slot) {
            let faults = vm.faults();
            mix(&mut h, faults.bad_code);
            mix(&mut h, faults.out_of_range);
            mix(&mut h, faults.divide_by_zero);
            mix(&mut h, faults.loop_limits);
            mix(&mut h, faults.stack_overflow);
            mix(&mut h, faults.no_coroutine);
            mix(&mut h, faults.texts_cut);
            mix_bytes(&mut h, faults.last_error.as_str().as_bytes());
        }
    }
    h
}

/// Allocation-free, RT-safe FNV-1a fingerprint of observable KSP/script UI state.
///
/// Called only on blocks where [`script_fingerprint`] actually moved or an event
/// arrived, so no-op `on listener` timer ticks that do not mutate any control,
/// table cell, page property, keybed state, or message produce zero `ui_epochs` /
/// `persist_epochs` churn and zero background `Tick` wakes.
fn ui_state_fingerprint(engine: &Engine) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
    #[inline]
    fn mix(h: &mut u64, v: u64) {
        *h ^= v;
        *h = h.wrapping_mul(FNV_PRIME);
    }
    #[inline]
    fn mix_bytes(h: &mut u64, bytes: &[u8]) {
        mix(h, bytes.len() as u64);
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(FNV_PRIME);
        }
    }

    let mut h = FNV_OFFSET;
    mix(&mut h, engine.stats().messages);
    mix(&mut h, engine.stats().actions_unhandled);
    mix(&mut h, engine.runtime_gaps().par_calls);
    mix_bytes(&mut h, engine.last_message().as_bytes());
    mix(&mut h, u64::from(engine.komplete_ui_generation()));
    mix(&mut h, u64::from(engine.native_ui_generation()));
    mix(&mut h, u64::from(engine.key_pressed_support()));
    mix(&mut h, engine.key_ranges().len() as u64);
    for k in engine.keys() {
        mix(&mut h, k.color as u64);
        mix(&mut h, k.kind as u64);
        mix(&mut h, u64::from(k.pressed));
        mix_bytes(&mut h, k.name.as_str().as_bytes());
    }
    let plan = engine.plan();
    for (s, script) in plan.scripts.iter().enumerate() {
        let Ok(slot) = u8::try_from(s) else { break };
        if let Some(page) = engine.page(slot) {
            mix(&mut h, page.skin_offset as u64);
            mix(&mut h, page.color.map_or(u64::MAX, |c| c as u64));
            mix(&mut h, page.height_rows.map_or(u64::MAX, |v| v as u64));
            mix(&mut h, page.height_px.map_or(u64::MAX, |v| v as u64));
            mix(&mut h, page.width_px.map_or(u64::MAX, |v| v as u64));
            mix(&mut h, u64::from(page.performance));
            mix(&mut h, page.wallpaper_frame as u64);
            mix(&mut h, page.icon_hide as u64);
            mix_bytes(&mut h, page.title.as_str().as_bytes());
            mix_bytes(&mut h, page.wallpaper.as_str().as_bytes());
            mix_bytes(&mut h, page.icon.as_str().as_bytes());
        }
        let vm = engine.vm(slot);
        if let Some(vm) = vm {
            let (rev, geom_rev, page_rev) = vm.ui_revisions();
            mix(&mut h, rev);
            mix(&mut h, geom_rev);
            mix(&mut h, page_rev);
            let faults = vm.faults();
            mix(&mut h, faults.bad_code);
            mix(&mut h, faults.out_of_range);
            mix(&mut h, faults.divide_by_zero);
            mix(&mut h, faults.loop_limits);
            mix(&mut h, faults.stack_overflow);
            mix(&mut h, faults.no_coroutine);
            mix(&mut h, faults.texts_cut);
            mix_bytes(&mut h, faults.last_error.as_str().as_bytes());
        }
        let controls = &script.controls;
        for n in 0..controls.cells.len() {
            let id = controls.first.wrapping_add(n as i32);
            if let Some(look) = engine.control_look(slot, id) {
                mix(&mut h, u64::from(look.generation));
                mix(&mut h, look.value.map_or(u64::MAX, |v| v as u64));
            }
            if let (Some(vm), Some(base)) = (vm, controls.cells.get(n).copied().flatten()) {
                let steps = controls.steps.get(n).copied().unwrap_or(0) as usize;
                let entries = controls.entries.get(n).copied().unwrap_or(0) as usize;
                let len = steps.max(entries);
                if len > 1
                    && let Some(slice) = vm.cells(base as usize..base as usize + len)
                {
                    for &cell in slice {
                        mix(&mut h, cell as u64);
                    }
                }
                if let Some(t) = vm.text(base as usize) {
                    mix_bytes(&mut h, t.as_str().as_bytes());
                }
            }
        }
    }
    h
}

const fn wildcard(clap: bool) -> HostPattern {
    HostPattern {
        port: -1,
        channel: -1,
        key: -1,
        id: -1,
        clap,
    }
}

fn release() -> [Event; RELEASE_EVENTS] {
    std::array::from_fn(|n| match u8::try_from(n) {
        Ok(ch @ 0..=15) => Event::midi1(0xB0 | ch, 64, 0),
        _ => Event::NoteOff(wildcard(n == 16)),
    })
}

fn ns_since(t: std::time::Instant) -> u64 {
    u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

#[inline]
fn ns_since_opt(t: Option<std::time::Instant>) -> u64 {
    t.map_or(0, ns_since)
}

fn pan_gains(gain: f32, pan: f32) -> (f32, f32) {
    let pan = pan.clamp(-1.0, 1.0);
    (gain * (1.0 - pan).min(1.0), gain * (1.0 + pan).min(1.0))
}

fn listens(channel: u8, e: &Event) -> bool {
    match (channel, e.channel()) {
        // An Omni part listens to every channel on port A. REAPER's CLAP
        // host copies a track's MIDI to every advertised note port (A-D);
        // treating Omni as all ports played one note four times there.
        (0, _) => e.port().unwrap_or(0) == 0,
        (_, None) => true,
        (_, Some(c)) if e.port().is_none() => (channel - 1) % 16 == c,
        _ => e.port_channel().is_some_and(|c| c + 1 == channel),
    }
}

fn listens_mapped(channel: u8, e: &Event, midi_ports: Option<&[u8; 64]>) -> bool {
    let Some(map) = midi_ports else {
        return listens(channel, e);
    };
    match (channel, e.channel()) {
        (0, _) => e.port().unwrap_or(0) == 0,
        (_, None) => true,
        (_, Some(c)) if e.port().is_none() => {
            let mapped = map.get(usize::from(c)).copied().unwrap_or(c);
            (channel - 1) % 16 == mapped % 16
        }
        _ => e.port_channel().is_some_and(|pc| {
            let mapped = map.get(usize::from(pc)).copied().unwrap_or(pc);
            mapped + 1 == channel
        }),
    }
}

fn midi_program_change(e: &Event) -> Option<u8> {
    let Event::Ump([w0, w1]) = *e else {
        return None;
    };
    match w0 >> 28 {
        2 if ((w0 >> 20) & 0xF) == 0xC => Some(((w0 >> 8) & 0x7F) as u8),
        4 if ((w0 >> 20) & 0xF) == 0xC => Some(((w1 >> 24) & 0x7F) as u8),
        _ => None,
    }
}

fn is_release(event: &Event) -> bool {
    match event {
        Event::NoteOff(_) | Event::NoteOffVelocity(..) | Event::Choke(_) => true,
        Event::Ump([word, _]) => {
            let [_, status, _, velocity] = word.to_be_bytes();
            matches!(
                (word >> 28, status >> 4, velocity),
                (2 | 4, 8, _) | (2, 9, 0)
            ) || matches!(
                midi_control_change(event),
                Some((_, 120 | 121 | 123..=127, _) | (_, 64 | 66, 0..=63))
            )
        }
        _ => false,
    }
}

/// Extracts `(channel, cc_number, cc_value_7bit)` from a MIDI 1.0 or MIDI 2.0 CC UMP.
fn midi_control_change(e: &Event) -> Option<(u8, u8, u8)> {
    let Event::Ump([w0, w1]) = *e else {
        return None;
    };
    match w0 >> 28 {
        2 if ((w0 >> 20) & 0xF) == 0xB => {
            let ch = ((w0 >> 16) & 0xF) as u8;
            let cc = ((w0 >> 8) & 0x7F) as u8;
            let val = (w0 & 0x7F) as u8;
            Some((ch, cc, val))
        }
        4 if ((w0 >> 20) & 0xF) == 0xB => {
            let ch = ((w0 >> 16) & 0xF) as u8;
            let cc = ((w0 >> 8) & 0x7F) as u8;
            let val = ((w1 >> 25) & 0x7F) as u8;
            Some((ch, cc, val))
        }
        _ => None,
    }
}

/// Applies a mixer's slot edit in place: bypass, or one send level of a
/// send-levels slot. Allocates nothing; an empty or absent slot is left.
fn edit_slot(
    engine: &mut Engine,
    at: ir::RackAt,
    slot: u8,
    edit: kontra_protocol::mixer::SlotEdit,
) {
    use kontra_protocol::mixer::SlotEdit;
    let Some(Some(effect)) = engine
        .rack_slot(at, slot)
        .and_then(|(rack, n)| rack.slots.get_mut(n))
    else {
        return;
    };
    match (edit, &mut effect.kind) {
        (SlotEdit::Bypass(on), _) => effect.bypass = on,
        (SlotEdit::Send { send, level }, ir::EffectKind::Sends(levels)) => {
            if let Some(l) = levels.get_mut(usize::from(send)) {
                *l = level.max(0.0);
            }
        }
        (SlotEdit::Send { .. }, _) => {}
        (SlotEdit::Param { param, norm }, _) => {
            let _ = kontra_engine::edit::apply_effect_param_norm(effect, param, norm);
        }
    }
}

#[cfg(test)]
mod perf_gate_tests {
    use crate::rack::Rack;

    #[test]
    fn saturated_input_keeps_release_order_and_handles_release_only_overflow() {
        use super::{Event, RackAudio, wildcard};
        let mut input = RackAudio::input_buffer();
        let protected = [
            (1, Event::NoteOffVelocity(wildcard(true), 0.5)),
            (2, Event::midi1(0xb3, 123, 0)),
            (3, Event::midi1(0xb3, 64, 63)),
            (4, Event::Ump([0x41b2_4000, 0])),
        ];
        let dropped = RackAudio::collect_input(&mut input, |push| {
            for _ in 0..RackAudio::INPUT_EVENTS {
                push(0, Event::midi1(0xb3, 11, 127));
            }
            for (at, event) in protected {
                push(at, event);
            }
        });
        assert_eq!(dropped, protected.len() as u64);
        assert_eq!(input.len(), RackAudio::INPUT_EVENTS);
        assert!(input.ends_with(&protected));

        let dropped = RackAudio::collect_input(&mut input, |push| {
            for _ in 0..=RackAudio::INPUT_EVENTS {
                push(0, Event::NoteOff(wildcard(false)));
            }
        });
        assert_eq!(dropped, RackAudio::INPUT_EVENTS as u64 + 1);
        assert!(input.contains(&(0, Event::Choke(wildcard(false)))));
        assert!(input.contains(&(0, Event::midi1(0xb3, 64, 0))));
        assert!(input.contains(&(0, Event::Ump([0x23bf_4200, 0]))));
    }

    #[test]
    fn audio_thread_profiling_is_disabled_by_default_and_opt_in() {
        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (rack, mut audio) = Rack::new(48_000, store, 128);
        // Ensure explicit off (independent of KONTRA_PERF_AUDIT env).
        if std::env::var_os("KONTRA_PERF_AUDIT").is_none() {
            assert!(
                !rack.perf_profiling(),
                "perf profiling must default to false in production"
            );
        }
        rack.set_perf_profiling(false);
        audio.process(128, &[]);
        let off = audio.channels.stats.take().unwrap();
        assert!(
            off.busy_ns > 0,
            "outer block timer must report real audio CPU load even when stage profiling is off"
        );
        assert!(
            off.slowest.ns > 0,
            "slowest block timing must be populated even when stage profiling is off"
        );
        assert_eq!(
            off.perf.blocks, 0,
            "no perf block recording when profiling is off"
        );
        assert_eq!(
            off.perf.click_count, 0,
            "no click scanning when profiling is off"
        );

        // Opt-in profiling records blocks and timings.
        rack.set_perf_profiling(true);
        audio.process(128, &[]);
        let on = audio.channels.stats.take().unwrap();
        assert_eq!(on.perf.blocks, 1, "opt-in profiling must record blocks");
    }

    #[test]
    fn dirty_output_mask_clears_stale_samples_across_reroute_and_block_resize() {
        use std::sync::Arc;

        use super::{Engine, Event, Mix, Playing};
        use kontra_engine::{HostNote, Region, Zone};
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt};

        let rate = 48_000u32;
        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(rate, store, 256);

        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let frames = 4096u64;
        let bytes: Vec<u8> = (0..frames).flat_map(|_| 0.5_f32.to_le_bytes()).collect();
        let sample = rack
            .store
            .load(
                &BlobKey {
                    file: "dirty_mask_dc".into(),
                    offset: 0,
                    fmt,
                },
                Arc::new(MemSource::new(fmt, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();
        let mut z = Zone::new(
            Region {
                sample,
                start: 0,
                end: frames,
                loops: None,
                mix: None,
                table: None,
                reverse: false,
            },
            60,
            rate,
        );
        z.keys = 0..=127;
        let mut plan = kontra_engine::Plan::new(vec![z], 16);
        plan.groups = vec![kontra_engine::Group::standard()];
        let engine = Box::new(Engine::new(Arc::new(plan), rack.store.client(), rate));
        audio.parts[0] = Some(Playing::new(engine, Mix::DEFAULT, 1, 0, 1));

        // Block 1 (256 frames): note on -> writes non-zero audio to output 0.
        let note_on = Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        audio.process(256, &[(0, note_on)]);
        assert!(
            audio.output(0, 256).iter().any(|f| f[0].abs() > 1e-4),
            "output 0 should carry signal while part plays"
        );
        assert_eq!(audio.dirty_outputs, 1 << 0);

        // Reroute part from output 0 to output 1, and shrink block size to 64.
        audio.parts[0].as_mut().unwrap().mix.output = 1;
        audio.process(64, &[]);
        assert_eq!(audio.dirty_outputs, 1 << 1);
        assert!(
            audio.output(1, 64).iter().any(|f| f[0].abs() > 1e-4),
            "output 1 should now carry signal"
        );

        // Grow block size back to 256: output 0 must have ZERO stale samples in [64..256]!
        audio.parts[0] = None;
        audio.process(256, &[]);
        assert_eq!(audio.dirty_outputs, 0);
        assert!(
            audio
                .output(0, 256)
                .iter()
                .all(|f| f[0] == 0.0 && f[1] == 0.0),
            "output 0 must have no stale samples after reroute + variable block size"
        );
        assert!(
            audio
                .output(1, 256)
                .iter()
                .all(|f| f[0] == 0.0 && f[1] == 0.0),
            "output 1 must be fully cleared after part removal"
        );
    }

    #[cfg(feature = "compat")]
    #[test]
    fn nkm_multi_script_set_engine_par_m_mutates_real_rack_part_audio() {
        use std::sync::Arc;

        use super::{Engine, Event, Mix, Playing, RackAudio};
        use kontra_engine::{HostNote, Region, Zone};
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt};

        let rate = 48_000u32;
        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = crate::rack::Rack::new(rate, store, 256);

        // Build a real sounding instrument for Part 0 and Part 1 directly in the Rack's store.
        let make_part = |store: &mut kontra_stream::Store, tag: &str, freq: f32| -> Box<Engine> {
            let fmt = SampleFmt {
                encoding: Encoding::F32,
                channels: 1,
            };
            let frames = 12_000u64;
            let bytes: Vec<u8> = (0..frames)
                .flat_map(|i| {
                    let s = (std::f32::consts::TAU * freq * i as f32 / rate as f32).sin() * 0.5;
                    s.to_le_bytes()
                })
                .collect();
            let sample = store
                .load(
                    &BlobKey {
                        file: tag.into(),
                        offset: 0,
                        fmt,
                    },
                    Arc::new(MemSource::new(fmt, bytes)),
                    frames,
                    std::slice::from_ref(&(0..frames)),
                )
                .unwrap();
            let mut z = Zone::new(
                Region {
                    sample,
                    start: 0,
                    end: frames,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                60,
                rate,
            );
            z.keys = 0..=127;
            let mut plan = kontra_engine::Plan::new(vec![z], 16);
            plan.groups = vec![kontra_engine::Group::standard()];
            Box::new(Engine::new(Arc::new(plan), store.client(), rate))
        };

        let part0_loud = make_part(&mut rack.store, "multi_p0_loud", 440.0);
        let part0_muted = make_part(&mut rack.store, "multi_p0_muted", 440.0);

        let rms_of = |a: &RackAudio, frames: usize| -> f32 {
            let out = a.output(0, frames);
            let sum: f64 = out
                .iter()
                .map(|&[l, r]| f64::from(l * l) + f64::from(r * r))
                .sum();
            (sum / (2 * frames.max(1)) as f64).sqrt() as f32
        };

        // 1. Baseline: Part 0 without multi-script attenuation.
        audio.parts[0] = Some(Playing::new(part0_loud, Mix::DEFAULT, 1, 0, 1));
        let note = Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };
        audio.process(256, &[(0, note)]);
        let mut loud_rms = rms_of(&audio, 256);
        for _ in 0..4 {
            audio.process(256, &[]);
            loud_rms = loud_rms.max(rms_of(&audio, 256));
        }

        // 2. Attach real `.nkm` multi-script that attenuates Part 0 via `set_engine_par_m`
        //    on incoming MIDI and verifies `get_engine_par_m` + `get_engine_par_disp_m`.
        let multi_src = r#"
on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON)
        set_engine_par_m($ENGINE_PAR_VOLUME, 180000, -1, -1, 0)
        declare $got := get_engine_par_m($ENGINE_PAR_VOLUME, -1, -1, 0)
        declare @disp
        @disp := get_engine_par_disp_m($ENGINE_PAR_VOLUME, -1, -1, 0)
        message($got & "|" & @disp)
    end if
end on
"#;
        rack.set_multi_ksp(&[multi_src]);
        audio.parts[0] = Some(Playing::new(part0_muted, Mix::DEFAULT, 2, 0, 2));
        audio.process(256, &[(0, note)]);
        let mut quiet_rms = rms_of(&audio, 256);
        for _ in 0..4 {
            audio.process(256, &[]);
            quiet_rms = quiet_rms.max(rms_of(&audio, 256));
        }

        assert!(
            loud_rms > 0.1,
            "baseline Rack part 0 must render audible signal: {loud_rms}"
        );
        assert!(
            quiet_rms < loud_rms * 0.15,
            "multi-script set_engine_par_m must audibly attenuate real Rack part 0: loud={loud_rms}, quiet={quiet_rms}"
        );
        let msg = audio
            .multi
            .as_deref()
            .map(Engine::last_message)
            .unwrap_or("");
        assert!(
            msg.starts_with("180000|") && msg.contains("dB"),
            "get_engine_par_m / get_engine_par_disp_m must reflect real rack mutation, got: {msg}"
        );
    }

    #[cfg(feature = "compat")]
    #[test]
    fn nkm_multi_script_set_engine_par_m_drives_knob_law_fx_on_real_rack_part() {
        use std::sync::Arc;

        use super::{Engine, Event, Mix, Playing, RackAudio};
        use kontra_engine::{HostNote, Region, Zone, ir};
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt};

        let rate = 48_000u32;
        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = crate::rack::Rack::new(rate, store, 256);

        // Rich harmonic tone so low-pass cutoff mutation creates a dramatic spectral & RMS delta.
        let make_filtered_part = |store: &mut kontra_stream::Store, tag: &str| -> Box<Engine> {
            let fmt = SampleFmt {
                encoding: Encoding::F32,
                channels: 1,
            };
            let frames = 12_000u64;
            let bytes: Vec<u8> = (0..frames)
                .flat_map(|i| {
                    let t = i as f32 / rate as f32;
                    let s = 0.4 * (std::f32::consts::TAU * 2_400.0 * t).sin()
                        + 0.3 * (std::f32::consts::TAU * 4_800.0 * t).sin();
                    s.to_le_bytes()
                })
                .collect();
            let sample = store
                .load(
                    &BlobKey {
                        file: tag.into(),
                        offset: 0,
                        fmt,
                    },
                    Arc::new(MemSource::new(fmt, bytes)),
                    frames,
                    std::slice::from_ref(&(0..frames)),
                )
                .unwrap();
            let mut z = Zone::new(
                Region {
                    sample,
                    start: 0,
                    end: frames,
                    loops: None,
                    mix: None,
                    table: None,
                    reverse: false,
                },
                60,
                rate,
            );
            z.keys = 0..=127;
            let mut plan = kontra_engine::Plan::new(vec![z], 16);
            plan.groups = vec![kontra_engine::Group::standard()];
            plan.inserts = vec![Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 16_000.0,
                    stages: 2,
                    ladder: None,
                    damping: [0.5; 3],
                    gain: 1.0,
                    octaves: 0.0,
                    q_octaves: 0.0,
                    band_2v1: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            plan.slot_laws.push(ir::SlotLaw {
                at: ir::RackAt::Inserts,
                slot: 0,
                knob: ir::SlotKnob::Cutoff,
                field: ir::EffectParam::FilterHz,
                law: ir::Law::Exp {
                    lo: 20.0,
                    hi: 20_000.0,
                },
            });
            Box::new(Engine::new(Arc::new(plan), store.client(), rate))
        };

        let part_bright = make_filtered_part(&mut rack.store, "multi_fx_bright");
        let part_dark = make_filtered_part(&mut rack.store, "multi_fx_dark");

        let rms_of = |a: &RackAudio, frames: usize| -> f32 {
            let out = a.output(0, frames);
            let sum: f64 = out
                .iter()
                .map(|&[l, r]| f64::from(l * l) + f64::from(r * r))
                .sum();
            (sum / (2 * frames.max(1)) as f64).sqrt() as f32
        };

        let note = Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        };

        // 1. Baseline: filter wide open (16 kHz) passes 2.4 kHz + 4.8 kHz cleanly.
        audio.parts[0] = Some(Playing::new(part_bright, Mix::DEFAULT, 1, 0, 1));
        audio.process(256, &[(0, note)]);
        let mut bright_rms = 0.0f32;
        for _ in 0..16 {
            audio.process(256, &[]);
            bright_rms = rms_of(&audio, 256);
        }

        // 2. Multi-script sets knob-law `$ENGINE_PAR_CUTOFF` on Part 0 insert slot 0 (`generic = 1`)
        //    to `100000` (~40 Hz), attenuating the 2.4 kHz + 4.8 kHz tone heavily!
        let multi_src = r#"
on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON)
        set_engine_par_m($ENGINE_PAR_CUTOFF, 100000, 0, 1, 0)
        declare $got := get_engine_par_m($ENGINE_PAR_CUTOFF, 0, 1, 0)
        message($got)
    end if
end on
"#;
        rack.set_multi_ksp(&[multi_src]);
        audio.parts[0] = Some(Playing::new(part_dark, Mix::DEFAULT, 2, 0, 2));
        audio.process(256, &[(0, note)]);
        let mut dark_rms = 0.0f32;
        for _ in 0..16 {
            audio.process(256, &[]);
            dark_rms = rms_of(&audio, 256);
        }

        assert!(
            bright_rms > 0.2,
            "baseline bright filtered part must render strongly: {bright_rms}"
        );
        assert!(
            dark_rms < bright_rms * 0.10,
            "multi-script set_engine_par_m($ENGINE_PAR_CUTOFF) must audibly low-pass part 0: bright={bright_rms}, dark={dark_rms}"
        );
        let msg = audio
            .multi
            .as_deref()
            .map(Engine::last_message)
            .unwrap_or("");
        let got: i32 = msg
            .parse()
            .unwrap_or_else(|e| panic!("expected integer cutoff readback, got {msg:?}: {e}"));
        assert!(
            (got - 100_000).abs() <= 5,
            "get_engine_par_m($ENGINE_PAR_CUTOFF) must read back ~100000, got {got}"
        );
    }

    #[test]
    fn multi_part_parallel_equals_serial_bit_exact_and_measures_speedup() {
        use std::sync::Arc;

        use super::{Engine, Event, Mix, Playing, RackAudio};
        use kontra_engine::{Group, HostNote, Plan, Region, Zone, ir};
        use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

        const RATE: u32 = 48_000;
        const BLOCK: usize = 256;
        const PARTS: usize = 4;
        const VOICES_PER_PART: usize = 16;

        let build_rack = |workers: usize| -> (Rack, RackAudio) {
            let store = Store::new(StoreConfig::DEFAULT).unwrap();
            let (mut rack, mut audio) = Rack::new(RATE, store, BLOCK);
            audio.set_rt_workers(workers);

            let fmt = SampleFmt {
                encoding: Encoding::F32,
                channels: 1,
            };
            let frames = 24_000u64;
            let bytes: Vec<u8> = (0..frames)
                .flat_map(|i| {
                    let t = i as f32 / RATE as f32;
                    let s = 0.25 * (std::f32::consts::TAU * 220.0 * t).sin()
                        + 0.15 * (std::f32::consts::TAU * 660.0 * t).sin();
                    s.to_le_bytes()
                })
                .collect();
            let sample = rack
                .store
                .load(
                    &BlobKey {
                        file: "multipart_parallel_test".into(),
                        offset: 0,
                        fmt,
                    },
                    Arc::new(MemSource::new(fmt, bytes)),
                    frames,
                    std::slice::from_ref(&(0..frames)),
                )
                .unwrap();

            for (p_idx, part_slot) in audio.parts.iter_mut().take(PARTS).enumerate() {
                let mut zones = Vec::with_capacity(VOICES_PER_PART);
                for v in 0..VOICES_PER_PART {
                    let mut z = Zone::new(
                        Region {
                            sample: Arc::clone(&sample),
                            start: 0,
                            end: frames,
                            loops: None,
                            mix: None,
                            table: None,
                            reverse: false,
                        },
                        52 + (v as u8 % 24),
                        RATE,
                    );
                    z.keys = 0..=127;
                    z.tune = (v as f64) * 0.03 + (p_idx as f64) * 0.01;
                    zones.push(z);
                }
                let mut plan = Plan::new(zones, 64);
                plan.groups = vec![Group::standard()];
                plan.inserts = (0..6)
                    .map(|s| {
                        Some(ir::Effect {
                            kind: ir::EffectKind::Filter(ir::Filter {
                                pass: ir::Pass::Low,
                                hz: 2_000.0 + (p_idx as f32) * 500.0 + (s as f32) * 400.0,
                                stages: 2,
                                ladder: None,
                                damping: [0.45; 3],
                                gain: 1.0,
                                octaves: 0.0,
                                q_octaves: 0.0,
                                band_2v1: false,
                            }),
                            bypass: false,
                            output: 0.9,
                            dry: 0.1,
                        })
                    })
                    .collect();
                let engine = Box::new(Engine::new(Arc::new(plan), rack.store.client(), RATE));
                let mut mix = Mix::DEFAULT;
                mix.channel = p_idx as u8;
                mix.pan = (p_idx as f32 - 1.5) * 0.25;
                *part_slot = Some(Playing::new(
                    engine,
                    mix,
                    (p_idx + 1) as u64,
                    0,
                    (p_idx + 1) as u64,
                ));
            }
            (rack, audio)
        };

        let (_rack_ser, mut audio_ser) = build_rack(0);
        let par_workers = Engine::default_rt_workers().max(2);
        let (_rack_par, mut audio_par) = build_rack(par_workers);
        assert_eq!(audio_ser.rt_workers(), 0);
        assert_eq!(audio_par.rt_workers(), par_workers);

        let mut note_events = Vec::new();
        for p_idx in 0..PARTS {
            note_events.push((
                0u32,
                Event::NoteOn {
                    note: HostNote {
                        port: 0,
                        channel: p_idx as u8,
                        key: 60 + p_idx as u8,
                        id: (p_idx + 1) as i32,
                        clap: true,
                    },
                    velocity: 0.85,
                    tune: 0.0,
                },
            ));
        }

        // First block triggers all 4 parts x 16 voices = 64 active voices + 24 filter stages.
        audio_ser.process(BLOCK, &note_events);
        audio_par.process(BLOCK, &note_events);

        let mut ser_blocks = vec![vec![[0.0f32; 2]; BLOCK]; 32];
        let mut par_blocks = vec![vec![[0.0f32; 2]; BLOCK]; 32];

        let t0 = std::time::Instant::now();
        for blk in &mut ser_blocks {
            audio_ser.process(BLOCK, &[]);
            blk.copy_from_slice(audio_ser.output(0, BLOCK));
        }
        let ser_ns = t0.elapsed().as_nanos();

        let t1 = std::time::Instant::now();
        for blk in &mut par_blocks {
            audio_par.process(BLOCK, &[]);
            blk.copy_from_slice(audio_par.output(0, BLOCK));
        }
        let par_ns = t1.elapsed().as_nanos();

        let mut max_diff = 0.0f32;
        let mut energy = 0.0f64;
        for (sb, pb) in ser_blocks.iter().zip(par_blocks.iter()) {
            for (&[sl, sr], &[pl, pr]) in sb.iter().zip(pb.iter()) {
                max_diff = max_diff.max((sl - pl).abs()).max((sr - pr).abs());
                energy += f64::from(pl * pl) + f64::from(pr * pr);
            }
        }
        assert!(
            energy > 0.01,
            "expected audible multi-part output: {energy}"
        );

        let ser_us = (ser_ns as f64) / 32_000.0;
        let par_us = (par_ns as f64) / 32_000.0;
        eprintln!(
            "[multi-part {PARTS} parts x {VOICES_PER_PART}v, {par_workers} workers] serial={ser_us:.1} us/blk, parallel={par_us:.1} us/blk, speedup={:.2}x, max_diff={max_diff:.2e}",
            ser_us / par_us.max(0.001)
        );
        assert_eq!(
            max_diff, 0.0,
            "multi-part parallel reduction must be 100% bit-exact with serial: max_diff={max_diff}"
        );

        // An omni fan-out that exceeds the shared event arena must still
        // deliver the last release to all four parts.
        for part in audio_par.parts.iter_mut().flatten() {
            assert_ne!(part.held.active_mask(), 0);
            part.mix.channel = 0;
        }
        let mut dense = vec![(0, Event::midi1(0xb0, 11, 100)); 1200];
        dense.push((32, Event::NoteOff(super::wildcard(true))));
        let capacity = audio_par.events.capacity();
        audio_par.process(BLOCK, &dense);
        assert_eq!(audio_par.events.capacity(), capacity);
        for part in audio_par.parts.iter().flatten() {
            assert_eq!(part.held.active_mask(), 0);
        }
    }

    #[cfg(feature = "compat")]
    #[test]
    fn noop_ksp_listener_timer_emits_zero_epoch_bumps_and_wakes() {
        use crate::rack::{Rack, Store, StoreConfig, ir};
        use std::sync::atomic::Ordering;

        let make = |source: &str| {
            let store = Store::new(StoreConfig::DEFAULT).unwrap();
            let (mut rack, mut audio) = Rack::new(48_000, store, 256);
            let mut inst = ir::Instrument {
                name: "ListenerTest".into(),
                ..ir::Instrument::DEFAULT
            };
            inst.scripts.push(ir::Script {
                name: "timer".into(),
                slot: 0,
                dialect: ir::Dialect::Ksp,
                source: source.into(),
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            });
            rack.load_ir(0, inst, None).unwrap();
            // Settle initial install & on init.
            for _ in 0..2 {
                rack.tick();
                audio.process(256, &[]);
            }
            let _ = audio.take_wake();
            rack.tick();
            (rack, audio)
        };

        // 1) No-op on listener running every 5 ms: must not bump ui_epochs or wake Tick.
        let (rack_noop, mut audio_noop) = make(
            "on init
                declare $x := 0
                set_listener($NI_SIGNAL_TIMER_MS, 5000)
            end on
            on listener
                $x := $x + 1
            end on",
        );
        let ep0 = rack_noop.channels.ui_epochs[0].load(Ordering::Acquire);
        let pe0 = rack_noop.channels.persist_epochs[0].load(Ordering::Acquire);
        let mut wakes_noop = 0usize;
        for _ in 0..40 {
            audio_noop.process(256, &[]);
            if audio_noop.take_wake() {
                wakes_noop += 1;
            }
        }
        assert_eq!(
            rack_noop.channels.ui_epochs[0].load(Ordering::Acquire),
            ep0,
            "no-op on listener must not bump ui_epochs"
        );
        assert_eq!(
            rack_noop.channels.persist_epochs[0].load(Ordering::Acquire),
            pe0,
            "no-op on listener must not bump persist_epochs"
        );
        assert_eq!(wakes_noop, 0, "no-op on listener must emit 0 Tick wakes");

        // 2) Mutating on listener changing a UI control value: MUST bump ui_epochs and wake Tick.
        let (rack_mut, mut audio_mut) = make(
            "on init
                declare ui_knob $k(0, 100, 1)
                set_listener($NI_SIGNAL_TIMER_MS, 5000)
            end on
            on listener
                $k := $k + 1
            end on",
        );
        let ep1 = rack_mut.channels.ui_epochs[0].load(Ordering::Acquire);
        let mut wakes_mut = 0usize;
        for _ in 0..40 {
            audio_mut.process(256, &[]);
            if audio_mut.take_wake() {
                wakes_mut += 1;
            }
        }
        assert!(
            rack_mut.channels.ui_epochs[0].load(Ordering::Acquire) > ep1,
            "UI-mutating on listener must bump ui_epochs"
        );
        assert!(
            wakes_mut > 0,
            "UI-mutating on listener must wake Tick immediately"
        );
    }

    #[test]
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    fn enqueue_fading_overflow_defers_engine_return_without_audio_drop() {
        use super::{Engine, FadingOut, Mix, Playing};
        use std::sync::Arc;

        let store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).expect("store");
        let (rack, mut audio) = crate::rack::Rack::new(48_000, store, 256);
        let client = rack.store.client();
        let mk_engine = || {
            Box::new(Engine::new(
                Arc::new(kontra_engine::Plan::new(Vec::new(), 8)),
                client.clone(),
                48_000,
            ))
        };

        // Fill the retired ring completely.
        let mut ring_fill = 0usize;
        while audio.channels.retired.send(mk_engine()).is_ok() {
            ring_fill += 1;
        }
        assert!(ring_fill > 0);
        // Fill every fading pool slot so both fast paths are exhausted.
        for slot in &mut audio.fading {
            *slot = Some(FadingOut {
                engine: mk_engine(),
                cur_l: 0.0,
                cur_r: 0.0,
                output: 0,
                stems: 1,
                left: 0,
                total: 1,
            });
        }
        // Enqueue another silent engine: must stash into `pending_returns` instead of dropping.
        let overflow = Playing::new(mk_engine(), Mix::DEFAULT, 1, 0, 1);
        audio.enqueue_fading(overflow, 0.0);
        assert_eq!(
            audio.dropped, 0,
            "overflow engine must not be dropped on audio thread"
        );
        assert_eq!(
            audio.pending_return_count, 1,
            "overflow engine must wait in pending_returns"
        );

        // Drain one slot from `retired` (simulating control thread), then process one block:
        // `flush_pending_returns()` must deliver the deferred engine cleanly.
        assert!(audio.channels.retired.recv().is_some());
        audio.process(64, &[]);
        assert_eq!(
            audio.pending_return_count, 0,
            "deferred engine must flush once ring has room"
        );
        assert_eq!(audio.dropped, 0);
    }

    #[cfg(feature = "compat")]
    #[test]
    #[allow(clippy::unwrap_used, clippy::expect_used)]
    fn ui_state_fingerprint_detects_runtime_script_faults_without_ui_control_changes() {
        use crate::rack::{Rack, Store, StoreConfig, ir};
        use std::sync::atomic::Ordering;

        let store = Store::new(StoreConfig::DEFAULT).expect("store");
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);
        let mut inst = ir::Instrument {
            name: "FaultTest".into(),
            ..ir::Instrument::DEFAULT
        };
        inst.scripts.push(ir::Script {
            name: "faulty".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init
                declare $x := 0
                set_listener($NI_SIGNAL_TIMER_MS, 5000)
            end on
            on listener
                $x := 1 / 0
            end on"
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        rack.load_ir(0, inst, None).expect("load_ir");
        rack.tick();
        audio.process(256, &[]);
        let ep0 = rack.channels.ui_epochs[0].load(Ordering::Acquire);
        for _ in 0..8 {
            audio.process(256, &[]);
            rack.tick();
        }
        let ep1 = rack.channels.ui_epochs[0].load(Ordering::Acquire);
        assert!(
            ep1 > ep0,
            "runtime divide-by-zero fault must bump ui_epochs so View refreshes Report faults"
        );
        let faults = rack.part_runtime_faults(0);
        assert!(
            faults.iter().any(|(_, _, f)| f.divide_by_zero > 0),
            "rack.part_runtime_faults(0) must surface the live divide_by_zero fault: {faults:?}"
        );
    }
}
