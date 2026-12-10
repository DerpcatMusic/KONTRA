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
}

/// Longer than either fader takes to land (the 3.7 ms volume one-pole
/// reaches its fixed point, the balance moves at most 1 per 50 ms).
const SETTLE_S: f32 = 0.25;

impl BusState {
    /// Every bus of `plan`, each starting muted when the plan silences it
    /// ([`plan::Plan::silenced_buses`]).
    #[must_use]
    pub fn all(plan: &plan::Plan, rate: u32) -> Vec<Self> {
        plan.buses
            .iter()
            .zip(plan.silenced_buses())
            .map(|(b, muted)| Self {
                muted,
                ..Self::new(b, rate)
            })
            .collect()
    }

    #[must_use]
    pub fn new(b: &plan::Bus, rate: u32) -> Self {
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
            sends: b.sends.clone().into(),
            to_main: b.to_main,
            mix: vec![[0.0; 2]; MAX_SPAN as usize].into(),
            scales: vec![1.0; MAX_SPAN as usize].into(),
            peak: [0.0; 2],
            aim: [b.gain, b.pan],
            still: 0,
            settle: (SETTLE_S * rate as f32) as u32,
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
        if aim != self.aim {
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
                } else {
                    let level = send.level * bus.rack.send_scale(n);
                    for (o, m) in to.mix.iter_mut().zip(mix.iter()) {
                        o[0] += m[0] * level * pl;
                        o[1] += m[1] * level * pr;
                    }
                }
            }
        }
    }
    bus.scales = scales;
    if let Some(mix) = bus.mix.get_mut(..len) {
        if !has_pre_fx {
            bus.rack.follow(live);
        }
        bus.rack
            .process_with_sidechain_buses(mix, earlier, taps, live.tempo);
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
                continue;
            }
            // ponytail: other moved levels step once a span; ramp if a ride zippers.
            let level = send.level * bus.rack.send_scale(n);
            for (o, m) in to.mix.iter_mut().zip(mix.iter()) {
                o[0] += m[0] * level * pl;
                o[1] += m[1] * level * pr;
            }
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
}
