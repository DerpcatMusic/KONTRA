//! The rack's audio side: renders every part into its output pair, from
//! the commands the control side sends.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use kontra_engine::{Engine, Play, RenderMode, SampleTime, Timed, ir};
use kontra_protocol::{
    MAX_PARTS, Meters, PERF_STAGES, PerfCollector, PerfStage, Ring, Slowest, Stats,
};

use super::hold::{Held, Hold};
use super::{Channels, Command, Control, Event, HostPattern, MACROS, MacroTarget, Mix, OUTPUTS};
use crate::persist::Capture;

struct Playing {
    engine: Box<Engine>,
    mix: Mix,
    /// Frames past block start to release held notes/pedal after channel/hold/stop change.
    release: Option<u32>,
    held: Held,
    generation: u64,
    last_ui_seq: u64,
    last_script_fp: u64,
    ui_epoch: u64,
    persist_epoch: u64,
    /// Replaced engines fading out under this one so installs never click.
    outgoing: [Option<Fading>; FADING],
    audible: bool,
    /// Pending [`Command::Recall`] fading this part smoothly to silence.
    recalling: Option<PendingRecall>,
}

impl Playing {
    fn new(
        engine: Box<Engine>,
        mix: Mix,
        generation: u64,
        last_script_fp: u64,
        epoch: u64,
        outgoing: [Option<Fading>; FADING],
    ) -> Self {
        Self {
            engine,
            mix,
            release: None,
            held: Held::new(Hold::default()),
            generation,
            last_ui_seq: 0,
            last_script_fp,
            ui_epoch: epoch,
            persist_epoch: epoch,
            outgoing,
            audible: false,
            recalling: None,
        }
    }
}

struct PendingRecall {
    recalling: Box<super::command::Recalling>,
    left: u32,
    total: u32,
}

struct Fading {
    engine: Box<Engine>,
    left: u32,
    gain: f32,
}

const FADING: usize = 2;
const FADE: f64 = 0.02;
const RETIRES: usize = 1 + FADING;
const CAPTURE_CELLS: usize = 128;
const PLAYED: usize = 64;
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

/// Sends `value` into a return ring, waking control on success or counting a drop.
#[inline]
fn send_return<T>(ring: &Ring<T>, wake: &AtomicBool, dropped: &mut u64, value: T) {
    if let Err(v) = ring.send(value) {
        *dropped += 1;
        drop(v);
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

/// Accumulates fading `tail` into `main_buf` with linear gain `gain * left / fade`.
#[inline]
fn mix_fade_tail(
    main_buf: &mut [[f32; 2]],
    tail: &[[f32; 2]],
    gain: f32,
    left: &mut u32,
    fade: u32,
) {
    let rem_left = *left;
    if rem_left == 0 || gain == 0.0 {
        *left = rem_left.saturating_sub(main_buf.len().min(tail.len()) as u32);
        return;
    }
    let step = gain / fade as f32;
    let n = main_buf.len().min(tail.len()).min(rem_left as usize);
    let mut cur = rem_left;
    if let (Some(dst), Some(src)) = (main_buf.get_mut(..n), tail.get(..n)) {
        let (d_chunks, d_rem) = dst.as_chunks_mut::<4>();
        let (s_chunks, s_rem) = src.as_chunks::<4>();
        for (dc, sc) in d_chunks.iter_mut().zip(s_chunks.iter()) {
            let g0 = (cur as f32).algebraic_mul(step);
            let g1 = ((cur - 1) as f32).algebraic_mul(step);
            let g2 = ((cur - 2) as f32).algebraic_mul(step);
            let g3 = ((cur - 3) as f32).algebraic_mul(step);
            dc[0][0] = dc[0][0].algebraic_add(sc[0][0].algebraic_mul(g0));
            dc[0][1] = dc[0][1].algebraic_add(sc[0][1].algebraic_mul(g0));
            dc[1][0] = dc[1][0].algebraic_add(sc[1][0].algebraic_mul(g1));
            dc[1][1] = dc[1][1].algebraic_add(sc[1][1].algebraic_mul(g1));
            dc[2][0] = dc[2][0].algebraic_add(sc[2][0].algebraic_mul(g2));
            dc[2][1] = dc[2][1].algebraic_add(sc[2][1].algebraic_mul(g2));
            dc[3][0] = dc[3][0].algebraic_add(sc[3][0].algebraic_mul(g3));
            dc[3][1] = dc[3][1].algebraic_add(sc[3][1].algebraic_mul(g3));
            cur -= 4;
        }
        for (d, s) in d_rem.iter_mut().zip(s_rem.iter()) {
            let g = (cur as f32).algebraic_mul(step);
            cur -= 1;
            d[0] = d[0].algebraic_add(s[0].algebraic_mul(g));
            d[1] = d[1].algebraic_add(s[1].algebraic_mul(g));
        }
    }
    *left = cur;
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

/// The audio side: renders every part into its output pair.
pub struct RackAudio {
    channels: Arc<Channels>,
    stream: kontra_stream::StreamClient,
    parts: Vec<Option<Playing>>,
    outputs: Vec<Box<[[f32; 2]]>>,
    scratch: Box<[[f32; 2]]>,
    stem_scratch: Vec<Box<[[f32; 2]]>>,
    tail: Box<[[f32; 2]]>,
    fade: u32,
    events: Vec<Timed<Event>>,
    multi: Option<Box<Engine>>,
    routed: Vec<(u32, Event)>,
    master: f32,
    tempo: Option<f32>,
    rate: f64,
    transport: Option<(Play, f64, (u8, u8))>,
    panic: bool,
    played: Vec<Event>,
    meters: Meters,
    dropped: u64,
    busy_ns: u64,
    span_ns: u64,
    capturing: Box<[Option<Box<Capture>>]>,
    capture_turn: usize,
    mode: RenderMode,
    macros: [Option<MacroTarget>; MACROS],
    ui_scripts_ns: u64,
    stalled: Vec<Command>,
    stalled_next: Vec<Command>,
    next_epoch: u64,
    perf: PerfCollector,
}

impl RackAudio {
    pub(super) fn new(
        channels: Arc<Channels>,
        stream: kontra_stream::StreamClient,
        rate: u32,
        max_block: usize,
    ) -> Self {
        let (outputs, scratch, stem_scratch, tail) = alloc_buffers(max_block.max(1));
        Self {
            channels,
            stream,
            parts: (0..MAX_PARTS).map(|_| None).collect(),
            outputs,
            scratch,
            stem_scratch,
            tail,
            fade: (FADE * f64::from(rate)).max(1.0) as u32,
            events: Vec::with_capacity(4096),
            multi: None,
            routed: Vec::with_capacity(4096),
            master: 1.0,
            tempo: None,
            rate: f64::from(rate.max(1)),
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
            macros: [None; MACROS],
            ui_scripts_ns: 0,
            stalled: Vec::with_capacity(256),
            stalled_next: Vec::with_capacity(256),
            next_epoch: 1,
            perf: PerfCollector::new(),
        }
    }

    /// Consumes the sticky audio→control wake flag (non-blocking, RT-safe).
    #[must_use]
    pub fn take_wake(&self) -> bool {
        self.channels.wake_tick.swap(false, Ordering::AcqRel)
    }

    /// Active voices across all parts (plus fading outgoing engines), RT-safe.
    #[must_use]
    pub fn active_voices(&self) -> usize {
        self.parts
            .iter()
            .flatten()
            .map(|p| {
                p.engine.active_voices()
                    + p.outgoing
                        .iter()
                        .flatten()
                        .map(|f| f.engine.active_voices().max(1))
                        .sum::<usize>()
            })
            .sum()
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
        if let Some(Some(p)) = self.parts.get_mut(part) {
            (p.ui_epoch, p.persist_epoch) = (epoch, epoch);
            p.last_script_fp = script_fingerprint(&p.engine);
        }
        self.publish_epochs(part, epoch);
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
        let t = timed.then(std::time::Instant::now);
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

    /// Switches live vs offline render mode on all active and fading engines.
    pub fn set_render_mode(&mut self, mode: RenderMode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        for p in self.parts.iter_mut().flatten() {
            p.engine.set_render_mode(mode);
            for f in p.outgoing.iter_mut().flatten() {
                f.engine.set_render_mode(mode);
            }
        }
    }

    /// The host moved macro `n` to `normalized` (0..1); returns false if unmapped.
    pub fn move_macro(&mut self, n: usize, normalized: f64) -> bool {
        self.apply_commands();
        let Some(Some(t)) = self.macros.get(n).copied() else {
            return false;
        };
        let Some(p) = self.live_part_mut(t.part, t.generation) else {
            return false;
        };
        let start = std::time::Instant::now();
        let plain = t.plain(normalized);
        match t.control {
            Control::Integer(id) | Control::Real(id) => {
                let value = match t.control {
                    Control::Real(_) => plain.to_bits() as i64,
                    _ => plain.round() as i64,
                };
                p.engine.set_click(t.slot, id, [false; 3], 0);
                p.engine.set_control(t.slot, id, value);
            }
            Control::Widget(n) => p.engine.set_widget(t.slot, n, plain, None),
        }
        self.ui_scripts_ns += ns_since(start);
        self.mark_part_dirty(t.part);
        true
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
        }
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
        let start = std::time::Instant::now();
        let mut stage_ns = [0u64; PERF_STAGES];
        let add_stage = |ns: &mut [u64; PERF_STAGES], st: PerfStage, dt: u64| {
            if let Some(slot) = ns.get_mut(st.index()) {
                *slot = slot.saturating_add(dt);
            }
        };
        let frames = frames.min(self.scratch.len());
        self.ui_scripts_ns = 0;
        self.apply_commands();
        self.read_captures(frames);
        let cmd_total = ns_since(start);
        add_stage(&mut stage_ns, PerfStage::ScriptEvents, cmd_total);
        let commands = cmd_total.saturating_sub(self.ui_scripts_ns);
        let t_clear = std::time::Instant::now();
        for out in &mut self.outputs {
            if let Some(o) = out.get_mut(..frames) {
                o.fill([0.0; 2]);
            }
        }
        add_stage(&mut stage_ns, PerfStage::HostMixOutput, ns_since(t_clear));
        let mut stats = Stats::default();
        let mut routed = std::mem::take(&mut self.routed);
        let t_multi = std::time::Instant::now();
        let input = match self.multi.as_deref_mut() {
            Some(multi) => {
                routed.clear();
                for &(at, event) in input {
                    multi.midi_in(event, &mut |e| {
                        if routed.len() < routed.capacity() {
                            routed.push((at, e));
                        }
                    });
                }
                if let Some(scratch) = self.scratch.get_mut(..frames) {
                    multi.process(scratch, &[]);
                }
                routed.as_slice()
            }
            None => input,
        };
        if self.multi.is_some() {
            add_stage(&mut stage_ns, PerfStage::ScriptEvents, ns_since(t_multi));
        }
        for (n, slot) in self.parts.iter_mut().enumerate() {
            let Some(p) = slot else {
                continue;
            };
            let t_mod = std::time::Instant::now();
            let now = p.engine.now();
            let held = SampleTime(now.0 + u64::from(p.held.hold.max()));
            let channel = p.mix.channel;
            self.events.clear();
            if self.panic {
                self.events
                    .extend(PANIC.map(|body| Timed { at: now, body }));
                if held > now {
                    self.events
                        .extend(PANIC.map(|body| Timed { at: held, body }));
                }
            }
            if let Some(after) = p.release.take() {
                p.held.clear();
                let at = SampleTime(now.0 + u64::from(after));
                self.events.extend(release().map(|body| Timed { at, body }));
            }
            let room = self.events.capacity() - self.events.len();
            if p.recalling.is_none() {
                let played = self.played.iter().map(|&body| (0, body));
                let filtered = input.iter().copied().filter(|(_, e)| listens(channel, e));
                self.events
                    .extend(played.chain(filtered).take(room).map(|(at, body)| Timed {
                        at: SampleTime(p.held.due(now.0 + u64::from(at), &body)),
                        body,
                    }));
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
            add_stage(&mut stage_ns, PerfStage::ModControl, ns_since(t_mod));
            let t_eng = std::time::Instant::now();
            let stems = p.engine.output_count().min(OUTPUTS);
            p.engine.set_stage_timing(true);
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
                    p.engine.process_multi(active, &self.events);
                }
            } else if let Some(scratch) = self.scratch.get_mut(..frames) {
                p.engine.process(scratch, &self.events);
            } else {
                continue;
            }
            let eng_ns = ns_since(t_eng);
            let t_out_fx = std::time::Instant::now();
            let main_buf = if multi_stem {
                self.stem_scratch
                    .first_mut()
                    .and_then(|b| b.get_mut(..frames))
            } else {
                self.scratch.get_mut(..frames)
            };
            if let Some(main_buf) = main_buf {
                for out_slot in &mut p.outgoing {
                    let Some(f) = out_slot else { continue };
                    if let Some(tail) = self.tail.get_mut(..frames) {
                        f.engine.process(tail, &[]);
                        mix_fade_tail(main_buf, tail, f.gain, &mut f.left, self.fade);
                    }
                    if f.left == 0
                        && let Some(f) = out_slot.take()
                    {
                        match self.channels.retired.send(f.engine) {
                            Ok(()) => self.channels.wake_tick.store(true, Ordering::Release),
                            Err(engine) => {
                                *out_slot = Some(Fading {
                                    engine,
                                    left: 0,
                                    gain: 0.0,
                                });
                            }
                        }
                    }
                }
            }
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
            let tail_ns = ns_since(t_out_fx);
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
            if p.outgoing.iter().any(Option::is_some) {
                add_stage(&mut stage_ns, PerfStage::VoiceFxFilters, tail_ns);
            } else {
                add_stage(&mut stage_ns, PerfStage::HostMixOutput, tail_ns);
            }
            let t_drain = std::time::Instant::now();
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
            drain_ok!(drain_unpurges, self.channels.unpurges);
            drain_ok!(drain_files, self.channels.files);
            let fp = script_fingerprint(&p.engine);
            if !self.events.is_empty() || fp != p.last_script_fp {
                p.last_script_fp = fp;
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
            if wake {
                self.channels.wake_tick.store(true, Ordering::Release);
            }
            add_stage(&mut stage_ns, PerfStage::ScriptEvents, ns_since(t_drain));
            let t_mix = std::time::Instant::now();
            let s = p.engine.stats();
            stats.voices += u32::try_from(p.engine.active_voices()).unwrap_or(u32::MAX);
            stats.voices_stolen += s.voices_stolen;
            stats.voices_cut += s.voices_cut;
            stats.notes_refused += s.notes_refused;
            stats.events_refused += s.events_refused;
            stats.missing_frames += s.missing_frames;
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
            if !p.mix.silent {
                let (l, r) = pan_gains(p.mix.gain, p.mix.pan);
                let base_out = usize::from(p.mix.output);
                if multi_stem {
                    for (idx, stem_buf) in self.stem_scratch.iter().take(stems).enumerate() {
                        if let (Some(out), Some(src)) = (
                            self.outputs
                                .get_mut(base_out + idx)
                                .and_then(|o| o.get_mut(..frames)),
                            stem_buf.get(..frames),
                        ) {
                            mix_into(out, src, l, r, self.master, peak);
                        }
                    }
                } else if let (Some(out), Some(src)) = (
                    self.outputs
                        .get_mut(base_out)
                        .and_then(|o| o.get_mut(..frames)),
                    self.scratch.get(..frames),
                ) {
                    mix_into(out, src, l, r, self.master, peak);
                }
            }
            add_stage(&mut stage_ns, PerfStage::HostMixOutput, ns_since(t_mix));
            if p.recalling.as_ref().is_some_and(|r| r.left == 0)
                && !self.channels.recalled.is_full()
                && self.channels.retired.room() >= RETIRES
                && let Some(mut finished) = slot.take()
                && let Some(mut pending) = finished.recalling.take()
            {
                pending.recalling.engine = Some(finished.engine);
                for f in finished.outgoing.into_iter().flatten() {
                    send_return(
                        &self.channels.retired,
                        &self.channels.wake_tick,
                        &mut self.dropped,
                        f.engine,
                    );
                }
                send_return(
                    &self.channels.recalled,
                    &self.channels.wake_tick,
                    &mut self.dropped,
                    pending.recalling,
                );
            }
        }
        self.routed = routed;
        self.panic = false;
        self.played.clear();
        if let (Some((Play::Running, quarters, _)), Some(bpm)) = (&mut self.transport, self.tempo) {
            *quarters += frames as f64 / self.rate * f64::from(bpm) / 60.0;
        }
        let t_master = std::time::Instant::now();
        for o in self.outputs.iter().filter_map(|o| o.get(..frames)) {
            stereo_peak(o, &mut self.meters.master);
        }
        if let Some(master) = self.outputs.first().and_then(|o| o.get(..frames)) {
            self.perf.scan_clicks(master);
        }
        add_stage(&mut stage_ns, PerfStage::HostMixOutput, ns_since(t_master));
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
        self.perf
            .record_block(stage_ns, busy, frames, self.rate, stats.voices);
        stats.perf = *self.perf.snapshot();
        self.channels.meters.publish(&self.meters);
        self.channels.stats.publish(&stats);
        self.meters = Meters::default();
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
            | Command::SlotEdit { part, .. }
            | Command::BusMute { part, .. }
            | Command::NoteLength { part, .. } => Some(part),
            Command::Recall(ref r) => Some(r.part),
            Command::Multi(_)
            | Command::Macro { .. }
            | Command::Master(_)
            | Command::Tempo(_)
            | Command::Panic
            | Command::Play(_)
            | Command::Capture(_)
            | Command::Look(_) => None,
        }
    }

    /// Per-command room check: only requires space in the return ring(s) `cmd` writes to.
    fn can_execute(&self, cmd: &Command, blocked: &[bool; MAX_PARTS]) -> bool {
        if let Some(part) = Self::mutated_part(cmd)
            && blocked.get(part).copied().unwrap_or(false)
        {
            return false;
        }
        let ch = &self.channels;
        match cmd {
            Command::Install { .. } => ch.retired.room() >= 1 && !ch.recalled.is_full(),
            Command::Remove { .. } | Command::Recall(_) => {
                ch.retired.room() >= RETIRES && !ch.recalled.is_full()
            }
            Command::Multi(_) => !ch.retired.is_full(),
            Command::Zones { .. } => !ch.zones.done.is_full(),
            Command::Effect { .. } => !ch.units.is_full(),
            Command::File { .. } => !ch.filed.is_full(),
            Command::Capture(c) => {
                self.capturing.get(c.part).is_none_or(Option::is_none) || !ch.captured.is_full()
            }
            Command::Look(_) => !ch.looks.is_full(),
            Command::Sound { .. } => !ch.sounds.is_full(),
            Command::ControlText { .. } | Command::DropItem { .. } => !ch.typed.is_full(),
            Command::Control { .. }
            | Command::ControlDrop { .. }
            | Command::Widget { .. }
            | Command::SetParam { .. }
            | Command::SlotEdit { .. }
            | Command::BusMute { .. }
            | Command::NoteLength { .. }
            | Command::Mix { .. }
            | Command::Hold { .. }
            | Command::Master(_)
            | Command::Tempo(_)
            | Command::Panic
            | Command::Play(_)
            | Command::Macro { .. }
            | Command::Unpurged { .. } => true,
        }
    }

    fn dispatch_or_defer(
        &mut self,
        command: Command,
        blocked: &mut [bool; MAX_PARTS],
        next: &mut Vec<Command>,
    ) {
        if self.can_execute(&command, blocked) {
            self.execute_command(command);
        } else {
            if let Some(part) = Self::mutated_part(&command)
                && let Some(b) = blocked.get_mut(part)
            {
                *b = true;
            }
            next.push(command);
        }
    }

    fn apply_commands(&mut self) {
        let mut blocked = [false; MAX_PARTS];
        let mut prev = std::mem::take(&mut self.stalled);
        let mut next = std::mem::take(&mut self.stalled_next);
        next.clear();
        for command in prev.drain(..) {
            self.dispatch_or_defer(command, &mut blocked, &mut next);
        }
        while next.len() < next.capacity() {
            let Some(command) = self.channels.commands.recv() else {
                break;
            };
            self.dispatch_or_defer(command, &mut blocked, &mut next);
        }
        (self.stalled, self.stalled_next) = (next, prev);
    }

    fn execute_command(&mut self, command: Command) {
        macro_rules! ret {
            ($ring:expr, $val:expr) => {
                send_return(&$ring, &self.channels.wake_tick, &mut self.dropped, $val)
            };
        }
        match command {
            Command::Install {
                part,
                mut engine,
                mix,
                generation,
            } => {
                let fp = script_fingerprint(&engine);
                let epoch = self.alloc_epoch();
                if let Some(slot) = self.parts.get_mut(part) {
                    if let Some(bpm) = self.tempo {
                        engine.set_tempo(bpm);
                    }
                    let (mut outgoing, mut gone, mut superseded_recall) =
                        ([None, None], None, None);
                    if let Some(mut old) = slot.take() {
                        superseded_recall = old.recalling.take();
                        let level = superseded_recall
                            .as_ref()
                            .map_or(1.0, |r| r.left as f32 / r.total.max(1) as f32);
                        old.engine.reset();
                        let [mut a, mut b] = old.outgoing;
                        for f in [&mut a, &mut b].into_iter().flatten() {
                            f.gain *= level;
                        }
                        let mut all = [
                            Some(Fading {
                                engine: old.engine,
                                left: self.fade,
                                gain: level,
                            }),
                            a,
                            b,
                        ];
                        all.sort_by_key(|f| std::cmp::Reverse(f.as_ref().map_or(0, |f| f.left)));
                        let [a, b, c] = all;
                        (outgoing, gone) = ([a, b], c);
                    }
                    engine.set_render_mode(self.mode);
                    *slot = Some(Playing::new(engine, mix, generation, fp, epoch, outgoing));
                    self.publish_epochs(part, epoch);
                    if let Some(pending) = superseded_recall {
                        ret!(self.channels.recalled, pending.recalling);
                    }
                    if let Some(gone) = gone {
                        ret!(self.channels.retired, gone.engine);
                    }
                } else {
                    self.retire(Some(Playing::new(
                        engine,
                        mix,
                        generation,
                        fp,
                        epoch,
                        [None, None],
                    )));
                }
            }
            Command::Zones {
                part,
                generation,
                mut swap,
            } => {
                if let Some(p) = self.live_part_mut(part, generation) {
                    p.engine.swap_plan(&mut swap.plan, &swap.edits);
                    if let Some(racks) = &mut swap.racks {
                        p.engine.swap_racks(racks);
                    }
                }
                ret!(self.channels.zones.done, swap);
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
                ret!(self.channels.units, unit);
            }
            Command::Recall(mut recalling) => {
                let (part, generation, fade) = (recalling.part, recalling.generation, self.fade);
                if let Some(p) = self.live_part_mut(part, generation) {
                    if let Some(mut prev) = p.recalling.take() {
                        let old = std::mem::replace(&mut prev.recalling, recalling);
                        p.recalling = Some(prev);
                        ret!(self.channels.recalled, old);
                    } else if !p.mix.silent
                        && (p.audible
                            || p.engine.active_voices() > 0
                            || p.outgoing.iter().any(Option::is_some))
                    {
                        p.recalling = Some(PendingRecall {
                            recalling,
                            left: fade,
                            total: fade,
                        });
                    } else {
                        if let Some(p) = self.parts.get_mut(part).and_then(Option::take) {
                            recalling.engine = Some(p.engine);
                            for f in p.outgoing.into_iter().flatten() {
                                ret!(self.channels.retired, f.engine);
                            }
                        }
                        ret!(self.channels.recalled, recalling);
                    }
                } else {
                    ret!(self.channels.recalled, recalling);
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
                ret!(self.channels.filed, (part, generation, reply));
            }
            Command::Remove { part, generation } => {
                let old = self
                    .parts
                    .get_mut(part)
                    .filter(|slot| slot.as_ref().is_some_and(|p| p.generation == generation))
                    .and_then(Option::take);
                self.retire(old);
            }
            Command::Multi(engine) => {
                if let Some(old) = std::mem::replace(&mut self.multi, engine) {
                    ret!(self.channels.retired, old);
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
            Command::Tempo(bpm) => self.set_tempo(bpm),
            Command::Panic => self.panic(),
            Command::Play(event) => {
                if self.played.len() < self.played.capacity() {
                    self.played.push(event);
                } else {
                    self.dropped += 1;
                }
            }
            Command::Capture(c) => match self.capturing.get_mut(c.part) {
                Some(slot @ None) => *slot = Some(c),
                _ => ret!(self.channels.captured, c),
            },
            Command::Look(mut frame) => {
                match self.parts.get(frame.part) {
                    Some(Some(p)) if p.generation == frame.generation => {
                        frame.applied_seq = p.last_ui_seq;
                        frame.ui_epoch = p.ui_epoch;
                        frame.fill(&p.engine);
                    }
                    _ => frame.unfilled(),
                }
                ret!(self.channels.looks, frame);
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
                ret!(self.channels.sounds, insert);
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
            } => self.run_ui_cmd(part, generation, Some(ui_seq), true, |p| {
                let held = [keys.shift, keys.alt, keys.ctrl || keys.cmd];
                p.engine.set_click(slot, id, held, cell);
                p.engine.set_control(slot, id, value);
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
                self.run_ui_cmd(part, generation, Some(ui_seq), true, |p| {
                    match cell {
                        Some(cell) => {
                            if let Some(vm) = p.engine.vm_mut(slot) {
                                vm.set_text(cell as usize, *text);
                            }
                        }
                        None => p.engine.set_picked(slot, id, *text),
                    }
                    p.engine.set_click(slot, id, [false; 3], 0);
                    p.engine.set_control(slot, id, 0);
                });
                ret!(self.channels.typed, text);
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
                ret!(self.channels.typed, text);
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
            } => self.run_ui_cmd(part, generation, Some(ui_seq), true, |p| {
                p.engine.set_widget(slot, n, value, cell);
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
            Command::BusMute {
                part,
                generation,
                ui_seq,
                bus,
                muted,
            } => self.run_ui_cmd(part, generation, Some(ui_seq), false, |p| {
                p.engine.set_bus_muted(bus, muted);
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
        }
    }

    /// Reads active captures up to `frames * CAPTURE_CELLS` cells per block.
    fn read_captures(&mut self, frames: usize) {
        let mut budget = frames.saturating_mul(CAPTURE_CELLS);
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

    fn retire(&mut self, old: Option<Playing>) {
        if let Some(mut p) = old {
            if let Some(pending) = p.recalling.take() {
                send_return(
                    &self.channels.recalled,
                    &self.channels.wake_tick,
                    &mut self.dropped,
                    pending.recalling,
                );
            }
            send_return(
                &self.channels.retired,
                &self.channels.wake_tick,
                &mut self.dropped,
                p.engine,
            );
            for f in p.outgoing.into_iter().flatten() {
                send_return(
                    &self.channels.retired,
                    &self.channels.wake_tick,
                    &mut self.dropped,
                    f.engine,
                );
            }
        }
    }
}

/// Fast, allocation-free fingerprint of an engine's script execution counters.
fn script_fingerprint(engine: &Engine) -> u64 {
    let s = engine.stats();
    let mut h = s
        .script_starts
        .wrapping_add(s.script_resumes.wrapping_mul(31))
        .wrapping_add(s.script_turns.wrapping_mul(131))
        .wrapping_add(s.messages.wrapping_mul(1009));
    for slot in 0..8u8 {
        if let Some(vm) = engine.vm(slot) {
            h = h.wrapping_mul(1_099_511_628_211) ^ u64::from(vm.runs());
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

fn release() -> [Event; 18] {
    std::array::from_fn(|n| match u8::try_from(n) {
        Ok(ch @ 0..=15) => Event::midi1(0xB0 | ch, 64, 0),
        _ => Event::NoteOff(wildcard(n == 16)),
    })
}

fn ns_since(t: std::time::Instant) -> u64 {
    u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

fn pan_gains(gain: f32, pan: f32) -> (f32, f32) {
    let pan = pan.clamp(-1.0, 1.0);
    (gain * (1.0 - pan).min(1.0), gain * (1.0 + pan).min(1.0))
}

fn listens(channel: u8, e: &Event) -> bool {
    match (channel, e.channel()) {
        (0, _) | (_, None) => true,
        (_, Some(c)) if e.port().is_none() => (channel - 1) % 16 == c,
        _ => e.port_channel().is_some_and(|c| c + 1 == channel),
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
    }
}
