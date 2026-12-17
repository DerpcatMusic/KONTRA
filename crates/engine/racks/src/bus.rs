//! An instrument bus: what it carries mixed, then its rack, fader, sends,
//! balance and meter. The audio graph runs it as an
//! [`ir::GraphNodeKind::InstrumentBus`] node.

use kontra_effects::MAX_SPAN;
use kontra_effects::matrix::balance;
use kontra_ir as ir;
use kontra_plan as plan;

use crate::graph::GraphRuntime;
use crate::rack::{Live, Rack};

/// A bus moving to another stem: the graph its plan lowers to, built off
/// the audio thread ([`Reroute::new`]). The bus's own fader takes it down,
/// the graph swaps in at silence and the fader brings it back, so neither
/// port steps. After the swap it holds the graph it replaced, which leaves
/// the audio thread with the next route or the engine.
pub struct Reroute {
    bus: usize,
    graph: GraphRuntime,
    /// Frames left until the swap.
    left: u32,
    swapped: bool,
    /// The bus's own mute, given back after the swap.
    muted: bool,
}

/// How long a moving bus fades before its graph swaps: eight time constants
/// of the 3.7 ms bus fader, so less than -60 dB of it is left.
const ROUTE_FADE_S: f64 = 0.03;

impl Reroute {
    /// Builds the lowered graph for `plan` at `rate` so plan bus `bus` can
    /// move to its new stem off the audio thread. Not real-time.
    #[must_use]
    pub fn new(plan: &plan::Plan, rate: u32, bus: usize) -> Box<Self> {
        let span = MAX_SPAN as usize;
        Box::new(Self {
            bus,
            graph: GraphRuntime::lowered(plan, rate, span, &plan.impulses),
            left: 0,
            swapped: false,
            muted: false,
        })
    }

    /// Starts the route in `next`, handing back the one it replaces (a route
    /// still fading gives its bus's mute back first). Allocates nothing.
    pub fn take(
        slot: &mut Option<Box<Self>>,
        next: &mut Option<Box<Self>>,
        buses: &mut [BusState],
        rate: u32,
    ) {
        if let Some(r) = slot.as_deref()
            && !r.swapped
            && let Some(b) = buses.get_mut(r.bus)
        {
            b.muted = r.muted;
        }
        std::mem::swap(slot, next);
        let left = (ROUTE_FADE_S * f64::from(rate)) as u32;
        if let Some(r) = slot.as_deref_mut()
            && let Some(b) = buses.get_mut(r.bus)
        {
            (r.left, r.muted) = (left, b.muted);
            b.muted = true;
        }
    }

    /// Counts a moving bus's fade down by `len` frames. Allocates nothing.
    pub fn step(slot: &mut Option<Box<Self>>, len: usize) {
        if let Some(r) = slot.as_deref_mut()
            && !r.swapped
        {
            r.left = r
                .left
                .saturating_sub(u32::try_from(len).unwrap_or(u32::MAX));
        }
    }

    /// At the end of a block whose fade is over, the new graph takes over and
    /// the bus's own mute comes back. Only between blocks: the host sizes a
    /// block's stems from `Engine::output_count` before it renders, so a graph
    /// swapped mid-block would play the new stem's first frames nowhere while
    /// the bus comes back up. Allocates nothing.
    pub fn finish(slot: &mut Option<Box<Self>>, graph: &mut GraphRuntime, buses: &mut [BusState]) {
        let Some(r) = slot.as_deref_mut() else {
            return;
        };
        if r.swapped || r.left > 0 {
            return;
        }
        std::mem::swap(graph, &mut r.graph);
        r.swapped = true;
        if let Some(b) = buses.get_mut(r.bus) {
            b.muted = r.muted;
        }
    }

    /// Whether bus `bus` is fading to another stem: its mute is held for the
    /// route and set after it.
    pub fn held_mute(slot: &mut Option<Box<Self>>, bus: usize) -> Option<&mut bool> {
        slot.as_deref_mut()
            .filter(|r| !r.swapped && r.bus == bus)
            .map(|r| &mut r.muted)
    }
}

/// A bus: what it carries mixed, then its rack, fader and balance.
pub struct BusState {
    pub gain: f32,
    /// Mixer mute multiplier (`true` drives the fader smoothly to `0.0`
    /// without touching `gain` or purging voices via `enabled`).
    pub muted: bool,
    pub enabled: bool,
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
}

/// A stereo bus delay built on the shared `DelayLine` primitive, with a
/// runtime-adjustable integer delay up to its preallocated capacity.
struct StereoDelay {
    left: kontra_dsp::core::DelayLine,
    right: kontra_dsp::core::DelayLine,
    delay: usize,
    max: usize,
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
        }
    }

    fn set_delay(&mut self, frames: usize) {
        self.delay = frames.min(self.max);
        self.left.set_len(self.delay);
        self.right.set_len(self.delay);
    }

    #[inline]
    fn process(&mut self, io: &mut [[f32; 2]]) {
        if self.max == 0 {
            return;
        }
        if self.delay == 0 {
            for frame in io {
                self.left.push(frame[0]);
                self.right.push(frame[1]);
            }
            return;
        }
        for frame in io {
            let out = [self.left.read_len(), self.right.read_len()];
            self.left.push(frame[0]);
            self.right.push(frame[1]);
            *frame = out;
        }
    }
}

/// Whole-frame processing latency of a bus's active insert rack.
fn rack_latency(inserts: &[Option<ir::Effect>], rate: u32) -> usize {
    inserts
        .iter()
        .flatten()
        .filter(|e| !e.bypass && e.output != 0.0)
        .map(|e| kontra_effects::processors::latency(&e.kind, rate) as usize)
        .sum()
}

/// Largest latency the rack can have while live bypasses or parameter edits
/// toggle its slots on and off.
fn rack_max_latency(inserts: &[Option<ir::Effect>], rate: u32) -> usize {
    inserts
        .iter()
        .flatten()
        .map(|e| kontra_effects::processors::latency(&e.kind, rate) as usize)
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

impl BusState {
    /// Every bus of `plan`, each starting muted when the plan silences it
    /// ([`plan::Plan::silenced_buses`]).
    #[must_use]
    pub fn all(plan: &plan::Plan, rate: u32) -> Vec<Self> {
        let latencies: Vec<usize> = plan
            .buses
            .iter()
            .map(|b| rack_latency(&b.inserts, rate))
            .collect();
        let max = plan
            .buses
            .iter()
            .map(|b| rack_max_latency(&b.inserts, rate))
            .max()
            .unwrap_or(0)
            .max(latencies.iter().copied().max().unwrap_or(0));
        plan.buses
            .iter()
            .zip(plan.silenced_buses())
            .zip(latencies)
            .map(|((b, muted), latency)| Self {
                muted,
                ..Self::new_with_delay(b, rate, max - latency, max)
            })
            .collect()
    }

    #[must_use]
    pub fn new(b: &plan::Bus, rate: u32) -> Self {
        Self::new_with_delay(b, rate, 0, 0)
    }

    fn new_with_delay(b: &plan::Bus, rate: u32, delay: usize, target: usize) -> Self {
        let mut compensate = StereoDelay::new(target);
        compensate.set_delay(delay);
        Self {
            gain: b.gain,
            muted: false,
            enabled: b.enabled,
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
        }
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
    let mut scales = std::mem::take(&mut bus.scales);
    let has_pre_fx = bus.sends.iter().any(|s| s.pre_fx);
    if has_pre_fx {
        bus.rack.follow(live);
        if let Some(mix) = bus.mix.get(..len)
            && !mix.iter().all(|m| *m == [0.0; 2])
        {
            for (n, send) in bus.sends.iter().enumerate().filter(|(_, s)| s.pre_fx) {
                let Some(to) = send.bus.checked_sub(at + 1).and_then(|k| later.get_mut(k)) else {
                    continue;
                };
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
        if !has_pre_fx {
            bus.rack.follow(live);
        }
        if bus.latency_target > 0 {
            // Live bypass / output edits change the active rack delay; keep
            // the bus aligned to the same global target without reallocating.
            let active = bus.rack.slots.iter().flatten()
                .filter(|e| !e.bypass && e.output != 0.0)
                .map(|e| kontra_effects::processors::latency(&e.kind, rate) as usize)
                .sum::<usize>();
            bus.compensate.set_delay(bus.latency_target.saturating_sub(active));
        }
        bus.rack
            .process_with_sidechain_buses(mix, earlier, taps, live.tempo);
        bus.compensate.process(mix);
    }
    if bus.idle(len) {
        return;
    }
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
    for m in mix.iter() {
        bus.peak = [bus.peak[0].max(m[0].abs()), bus.peak[1].max(m[1].abs())];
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
        let latency = rack_latency(&plan.buses[1].inserts, rate);
        assert!(latency >= 2, "the oversampler has its group delay");
        let buses = BusState::all(&plan, rate);
        assert_eq!(buses[0].compensate.delay, latency);
        assert_eq!(buses[1].compensate.delay, 0);
        // The bypassed/active slots can toggle; all buses keep capacity for the target.
        assert_eq!(buses[0].latency_target, latency);
        assert_eq!(buses[1].latency_target, latency);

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
        assert_eq!(rack_latency(&[Some(strip)], rate), 0);
    }

}
