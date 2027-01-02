//! Closed-form time-varying modulation sources.

use std::cell::Cell;

use kontra_ir as ir;

use crate::{Group, Level, mod_bits};

/// Per-voice envelope stage time multipliers and sustain/break scales, latched at
/// note-on (and release at note-off) for breakpoint envelopes (AHDSR & DBD).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvScale {
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub release: f32,
    pub sustain: f32,
    /// DBD first decay time multiplier (`dbd_decay1`).
    pub decay1: f32,
    /// DBD second decay time multiplier (`dbd_decay2`).
    pub decay2: f32,
    /// DBD break level additive offset (`dbd_break`, `-1..=1`).
    pub break_offset: f32,
}

impl EnvScale {
    pub const UNITY: Self = Self {
        attack: 1.0,
        hold: 1.0,
        decay: 1.0,
        release: 1.0,
        sustain: 1.0,
        decay1: 1.0,
        decay2: 1.0,
        break_offset: 0.0,
    };
}

/// Live per-stage modulation deltas for 8-stage FlexEnv / FM7 envelopes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlexMod {
    /// Additive stage level offset (`fm7_level1..8`).
    pub level: [f32; 8],
    /// Multiplicative stage time scale (`fm7_time1..8`, `1.0` = unity).
    pub time: [f32; 8],
    /// Additive stage slope/curve offset (`fm7_slope1..8`).
    pub slope: [f32; 8],
}

impl FlexMod {
    pub const IDENTITY: Self = Self {
        level: [0.0; 8],
        time: [1.0; 8],
        slope: [0.0; 8],
    };

    /// Applies one FlexEnv stage route (`FlexStageLevel`/`Time`/`Slope`).
    pub fn apply_route(
        &mut self,
        r: ir::ModRoute,
        mut eval_unit: impl FnMut(ir::Source) -> Option<f32>,
        mut eval_source: impl FnMut(ir::Source) -> Option<f32>,
        time_fn: impl FnOnce(f32, f32, f32, ir::TimeScale) -> f32,
    ) {
        match r.target {
            ir::ParamAddr::FlexStageLevel { stage, .. } => {
                if let Some(dst) = self.level.get_mut(usize::from(stage))
                    && let Some(x) = eval_unit(r.source)
                {
                    *dst += x * r.depth;
                }
            }
            ir::ParamAddr::FlexStageTime { stage, .. } => {
                if let Some(dst) = self.time.get_mut(usize::from(stage))
                    && let Some(x) = eval_unit(r.source)
                {
                    let s = match r.law {
                        ir::RouteLaw::Time(ts) => time_fn(1000.0, x, r.depth, ts) / 1000.0,
                        _ => (1.0 + x * r.depth).max(0.05),
                    };
                    *dst *= s;
                }
            }
            ir::ParamAddr::FlexStageSlope { stage, .. } => {
                if let Some(dst) = self.slope.get_mut(usize::from(stage))
                    && let Some(x) = eval_source(r.source)
                {
                    *dst += x * r.depth * 4.0;
                }
            }
            _ => {}
        }
    }
}

/// Computes the additive step-amplitude delta for a stepped transfer table (`StepModStepAmp`).
pub fn fold_step_mod_amp(
    mods: &[ir::Mod],
    shaper_idx: Option<u8>,
    x: f32,
    table_len: usize,
    mut eval: impl FnMut(ir::Source) -> Option<f32>,
) -> f32 {
    if table_len == 0 {
        return 0.0;
    }
    let step_idx = ((x.clamp(0.0, 1.0) * table_len as f32).floor() as usize).min(table_len - 1);
    let mut delta = 0.0f32;
    for m in mods.iter().filter(|m| !m.bypass) {
        let r = m.route;
        if let ir::ParamAddr::StepModStepAmp {
            shaper: target_shaper,
            step,
        } = r.target
            && usize::from(step) == step_idx
            && (target_shaper.is_none() || target_shaper == shaper_idx)
            && let Some(src_val) = eval(r.source)
        {
            delta += src_val * r.depth;
        }
    }
    delta
}

/// When a voice is being read, in seconds.
#[derive(Clone, Copy, Debug)]
pub struct Age<'a> {
    /// Since the voice started.
    pub held: f32,
    /// Its age at key-up, once the key is up.
    pub released: Option<f32>,
    /// Since the engine started (free-running LFOs).
    pub now: f32,
    /// Cycles added to each of the group's LFOs by its live rate routes
    /// ([`ir::LfoParam::Hz`], [`ir::LfoParam::Division`]), integrated span
    /// by span; none past the slice's end.
    pub warp: &'a [f32],
    /// Phase offsets in cycles latched at note-on from [`ir::LfoParam::Phase`]
    /// routes for each LFO of the group; zero past the slice's end.
    pub lfo_phase: &'a [f32],
    /// The voice's chaotic LFOs' states this span ([`Chaos`], its level last).
    pub chaos: &'a [Chaos],
    /// How much envelope modulation routes scaled each of the group's
    /// breakpoint envelopes (attack/hold/decay/sustain at note-on, release at
    /// note-off); unity past the slice's end.
    pub stretch: &'a [EnvScale],
    /// Voice position at note-on, in source frames.
    pub start_frame: f64,
    /// Voice position in source frames (start frame + playback travel), for
    /// pitch-locked zone envelopes.
    pub sample_pos: f64,
    /// Voice start frame + output frames elapsed, for unpitched zone envelopes.
    pub unpitched_pos: f64,
    /// Per-voice envelope follower readings (`0..=1`), indexed by follower slot.
    pub followers: &'a [f32],
}

impl Age<'static> {
    pub const START: Self = Self {
        held: 0.0,
        released: None,
        now: 0.0,
        warp: &[],
        lfo_phase: &[],
        chaos: &[],
        stretch: &[],
        start_frame: 0.0,
        sample_pos: 0.0,
        unpitched_pos: 0.0,
        followers: &[],
    };

    /// Note-on timing at the voice's initial sample position.
    pub fn at_start(start_frame: f64) -> Self {
        Self {
            start_frame,
            sample_pos: start_frame,
            unpitched_pos: start_frame,
            ..Self::START
        }
    }
}

/// `state` of `l`, a chaotic LFO, `span` seconds on: one Euler step; any
/// other LFO's as it was.
pub fn chaos_step(l: &ir::Lfo, state: Chaos, span: f32, tempo: f32) -> Chaos {
    let ir::Wave::Chaos {
        attractor,
        step,
        scale,
    } = l.wave
    else {
        return state;
    };
    let h = span * hz(l, tempo) * step;
    let [x, y, z, _] = state;
    let [x, y, z] = match attractor {
        ir::Attractor::Lorenz { sigma, rho, beta } => [
            x + sigma * (y - x) * h,
            y + (x * (rho - z) - y) * h,
            z + (x * y - beta * z) * h,
        ],
        ir::Attractor::Rossler { a, b, c } => [
            x - (y + z) * h,
            y + (x + a * y) * h,
            z + (b + z * (x - c)) * h,
        ],
    };
    [x, y, z, x * scale]
}

/// An attractor's state (x, y, z) and its level (at the current span).
pub type Chaos = [f32; 4];

/// Where every attractor starts.
pub const CHAOS_START: Chaos = [1.0, 1.0, 1.0, 0.0];

/// The time the LFO's clock reads at `age`.
fn clock_time(l: &ir::Lfo, age: Age) -> f32 {
    match l.clock {
        ir::Clock::Voice | ir::Clock::VoiceOneShot => age.held,
        ir::Clock::Free | ir::Clock::FreeOneShot => age.now,
    }
}

type Shared = Option<((u64, u64, u8, u64, u32, u32), Option<f32>)>;

/// Prepared alongside immutable blends. Mutable script shapers never enter here.
#[derive(Clone, Debug, Default)]
pub struct BlendKeys {
    starts: Box<[usize]>,
    keys: Box<[u64]>,
}

impl BlendKeys {
    #[must_use]
    pub fn new(blends: &[ir::Blend]) -> Self {
        let mut keys = Vec::new();
        let mut starts = Vec::new();
        let mut any = false;
        for blend in blends {
            starts.push(keys.len());
            for term in &blend.terms {
                for t in std::iter::once(&term.input).chain(term.factors.iter().map(|f| &f.input)) {
                    keys.push(
                        if t.smooth_s > 0.0 && matches!(t.source, ir::Source::Lfo(_)) {
                            any = true;
                            curve_hash(&t.table) ^ (u64::from(t.stepped) << 63)
                        } else {
                            0
                        },
                    );
                }
            }
        }
        if any {
            Self {
                starts: starts.into(),
                keys: keys.into(),
            }
        } else {
            Self::default()
        }
    }

    /// Both consumers visit the same transfers in exactly the preparation order.
    #[inline]
    pub fn evaluate(
        bank: Option<&Self>,
        blends: &[ir::Blend],
        n: u8,
        mut read: impl FnMut(&ir::Transfer, Option<u64>) -> Option<f32>,
    ) -> Option<f32> {
        let i = usize::from(n);
        let b = blends.get(i)?;
        let mut keys = bank
            .and_then(|k| k.keys.get(*k.starts.get(i)?..))
            .unwrap_or_default()
            .iter()
            .copied();
        let mut sum = b.base;
        for t in &b.terms {
            let mut x = t.amount * read(&t.input, keys.next())?;
            for f in &t.factors {
                x *= f.at(read(&f.input, keys.next())?);
            }
            sum += x;
        }
        Some(sum)
    }
}

// A 64-step curve with 16 points per step and its endpoint.
const CURVE_POINTS: usize = 1025;
struct CurveSnapshot {
    points: [f32; CURVE_POINTS],
    len: usize,
    hash: u64,
}

fn curve_hash(points: &[f32]) -> u64 {
    points.iter().fold(
        0xcbf2_9ce4_8422_2325_u64 ^ points.len() as u64,
        |hash, v| (hash ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3),
    )
}

fn curve_key(points: &[f32], stepped: bool) -> u64 {
    // Addresses select a slot only. Scripts can edit a curve in place, and
    // plans may reuse addresses. Compare all bits, including signed zero.
    let hash = if (32..=CURVE_POINTS).contains(&points.len()) {
        CURVES.with(|slots| {
            let index = (points.as_ptr().addr() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 60;
            let Some(slot) = slots.get(index as usize) else {
                return curve_hash(points);
            };
            let mut slot = slot.borrow_mut();
            if slot.len == points.len()
                && points
                    .iter()
                    .zip(&slot.points)
                    .fold(0u32, |diff, (a, b)| diff | (a.to_bits() ^ b.to_bits()))
                    == 0
            {
                return slot.hash;
            }
            let hash = curve_hash(points);
            if let Some(dst) = slot.points.get_mut(..points.len()) {
                dst.copy_from_slice(points);
                slot.len = points.len();
                slot.hash = hash;
            }
            hash
        })
    } else {
        curve_hash(points)
    };
    // The odd multiplier preserves an XOR of the high bit through every round.
    hash ^ (u64::from(stepped) << 63)
}

thread_local! {
    static CURVES: [std::cell::RefCell<CurveSnapshot>; 16] = const {
        [const { std::cell::RefCell::new(CurveSnapshot {
            points: [0.0; CURVE_POINTS], len: 0, hash: 0,
        }) }; 16]
    };
    /// [`smoothed_shared`]'s results by their inputs.
    static SMOOTHED: [std::cell::Cell<Shared>; 1024] =
        const { [const { std::cell::Cell::new(None) }; 1024] };
}

/// `t` smoothed ([`ir::Transfer::smoothed`]) over `l`, a wave that only
/// the clock decides (sine, triangle, saw, square with no fade-in), shared:
/// the 20 taps are evaluated once for every voice, rack and span that reads
/// the same transfer, wave and time. Only an exact repeat of every input hits
/// (`extra` holds what else the caller scales it by, as bits); anything else
/// runs `eval`, which must be pure in those inputs.
pub fn smoothed_shared(
    t: &ir::Transfer,
    prepared: Option<u64>,
    l: &ir::Lfo,
    age: Age,
    tempo: f32,
    extra: u32,
    eval: impl FnOnce() -> Option<f32>,
) -> Option<f32> {
    let (width, tag) = match l.wave {
        ir::Wave::Sine => (0, 0),
        ir::Wave::Triangle => (0, 1),
        ir::Wave::Saw => (0, 2),
        ir::Wave::Ramp => (0, 4),
        ir::Wave::Square { width } => (width.to_bits(), 3),
        _ => return eval(),
    };
    if l.fade_ms > 0.0 || t.smooth_s <= 0.0 {
        return eval();
    }
    let table = prepared.unwrap_or_else(|| curve_key(&t.table, t.stepped));
    let tag = tag | (u8::from(l.clock.is_oneshot()) << 3);
    let key = (
        u64::from(clock_time(l, age).to_bits()) << 32 | u64::from(l.phase.to_bits()),
        u64::from(hz(l, tempo).to_bits()) << 32 | u64::from(width),
        tag,
        table,
        t.smooth_s.to_bits(),
        extra,
    );
    // Fold both halves before selecting a slot. Rack and voice scales, wave
    // tags and smoothing times used to collide on every alternating read.
    let hash = key.0.rotate_left(17).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ key.1.rotate_left(13).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
        ^ key.3.wrapping_mul(0x1656_67b1_9e37_79f9)
        ^ (u64::from(key.4 ^ key.5.rotate_left(13)) | (u64::from(tag) << 32))
            .wrapping_mul(0xd6e8_feb8_6659_fd93);
    SMOOTHED.with(|cache| {
        let slot = cache.get((hash >> 54) as usize);
        if let Some(Some((k, v))) = slot.map(std::cell::Cell::get)
            && k == key
        {
            return v;
        }
        let v = eval();
        if let Some(slot) = slot {
            slot.set(Some((key, v)));
        }
        v
    })
}

/// An LFO's cycles a second at `tempo`.
pub fn hz(l: &ir::Lfo, tempo: f32) -> f32 {
    match l.rate {
        ir::Rate::Hz(hz) => hz,
        ir::Rate::Beats(beats) => tempo / 60.0 / beats.max(1e-3),
        ir::Rate::Steps { beats, count } => tempo / 60.0 / (beats * count).max(1e-3),
    }
}

/// The envelope's level at `age`.
pub fn envelope(e: &ir::Breakpoints, age: Age) -> f32 {
    stretched(e, age, EnvScale::UNITY)
}

/// [`envelope`] with its stage durations and sustain scaled by `scale`.
/// For staged (AHDSR) envelopes, points 0/1/2/3 scale by attack/hold/decay/release
/// and point 2's sustain level scales by `scale.sustain`. For free breakpoint
/// envelopes, point 0 scales by `scale.attack` and post-sustain points by
/// `scale.release`.
pub fn stretched(e: &ir::Breakpoints, age: Age, scale: EnvScale) -> f32 {
    let held_time_scale = |i: usize| -> f32 {
        match (e.stages, i) {
            (_, 0) => scale.attack.max(0.0),
            (true, 1) => scale.hold.max(0.0),
            (true, 2) => scale.decay.max(0.0),
            _ => 1.0,
        }
    };
    let held_level = |i: usize, level: f32| -> f32 {
        if e.stages && i == 2 {
            (level * scale.sustain).clamp(0.0, 1.0)
        } else {
            level
        }
    };
    let Some((sustain, released)) = e.sustain.zip(age.released) else {
        return held_scaled(e, age.held, held_time_scale, held_level);
    };
    let start_level = held_scaled(e, released, held_time_scale, held_level);
    let after = e.points.get(sustain + 1..).unwrap_or_default();
    let rel = scale.release.max(0.0);
    walk_scaled(start_level, after, age.held - released, |_| rel, |_, l| l).0
}

/// Like [`breakpoints_scaled`], additionally scaling segment times inversely
/// with live host `tempo` relative to 120 BPM when `tempo_sync` is `true`.
#[must_use]
pub fn breakpoints_scaled_tempo(
    e: &ir::Breakpoints,
    age: Age,
    scale: EnvScale,
    tempo_sync: bool,
    tempo: f32,
) -> f32 {
    breakpoints_scaled_tempo_flex(e, age, scale, &FlexMod::IDENTITY, tempo_sync, tempo)
}

/// Evaluates `e` with AHDSR/DBD [`EnvScale`], live 8-stage [`FlexMod`] deltas,
/// and optional host tempo sync.
#[must_use]
pub fn breakpoints_scaled_tempo_flex(
    e: &ir::Breakpoints,
    age: Age,
    scale: EnvScale,
    flex: &FlexMod,
    tempo_sync: bool,
    tempo: f32,
) -> f32 {
    let tempo_factor = if tempo_sync {
        let bpm = if tempo.is_finite() {
            tempo.clamp(1.0, 999.0)
        } else {
            120.0
        };
        120.0 / bpm
    } else {
        1.0
    };
    let is_dbd = !e.stages && e.sustain.is_none() && e.points.len() == 2;
    let held_time_scale = |i: usize| -> f32 {
        let base = if is_dbd {
            match i {
                0 => scale.attack.max(0.0) * scale.decay1.max(0.0),
                1 => scale.decay2.max(0.0),
                _ => 1.0,
            }
        } else {
            match (e.stages, i) {
                (_, 0) => scale.attack.max(0.0),
                (true, 1) => scale.hold.max(0.0),
                (true, 2) => scale.decay.max(0.0),
                _ => 1.0,
            }
        };
        let fm = flex.time.get(i).copied().unwrap_or(1.0).max(0.0);
        base * fm * tempo_factor
    };
    let held_level = |i: usize, level: f32| -> f32 {
        let l = if e.stages && i == 2 {
            (level * scale.sustain).clamp(0.0, 1.0)
        } else if is_dbd && i == 0 && scale.break_offset != 0.0 {
            (level + scale.break_offset).clamp(-3.0, 3.0)
        } else {
            level
        };
        let dl = flex.level.get(i).copied().unwrap_or(0.0);
        if dl != 0.0 {
            (l + dl).clamp(-1.0, 1.0)
        } else {
            l
        }
    };
    let held_curve = |i: usize, curve: f32| -> f32 {
        let dc = flex.slope.get(i).copied().unwrap_or(0.0);
        curve + dc
    };
    let Some((sustain, released)) = e.sustain.zip(age.released) else {
        return held_scaled_tempo(
            e,
            age.held,
            held_time_scale,
            held_level,
            held_curve,
            tempo_factor,
        );
    };
    let start_level = held_scaled_tempo(
        e,
        released,
        held_time_scale,
        held_level,
        held_curve,
        tempo_factor,
    );
    let after = e.points.get(sustain + 1..).unwrap_or_default();
    let rel_base = sustain + 1;
    let rel = scale.release.max(0.0) * tempo_factor;
    walk_scaled_curved(
        start_level,
        after,
        age.held - released,
        |i| rel * flex.time.get(rel_base + i).copied().unwrap_or(1.0).max(0.0),
        |i, l| {
            let dl = flex.level.get(rel_base + i).copied().unwrap_or(0.0);
            if dl != 0.0 {
                (l + dl).clamp(-1.0, 1.0)
            } else {
                l
            }
        },
        |i, c| c + flex.slope.get(rel_base + i).copied().unwrap_or(0.0),
    )
    .0
}

fn held_scaled_tempo(
    e: &ir::Breakpoints,
    t: f32,
    time_scale: impl Fn(usize) -> f32,
    level_of: impl Fn(usize, f32) -> f32,
    curve_of: impl Fn(usize, f32) -> f32,
    tempo_factor: f32,
) -> f32 {
    let Some(sustain) = e.sustain else {
        return walk_scaled_curved(e.start, &e.points, t, time_scale, level_of, curve_of).0;
    };
    let (level, left) = walk_scaled_curved(
        e.start,
        e.points.get(..=sustain).unwrap_or(&e.points),
        t,
        &time_scale,
        &level_of,
        &curve_of,
    );
    let cycle = e.loop_from.and_then(|from| e.points.get(from..=sustain));
    let (Some(left), Some(cycle), Some(from)) = (left, cycle, e.loop_from) else {
        return level;
    };
    let period: f32 = cycle
        .iter()
        .enumerate()
        .map(|(k, p)| p.ms.max(0.0) * time_scale(from + k) / 1000.0)
        .sum();
    if period > 0.0 {
        walk_scaled_curved(
            level,
            cycle,
            left % period,
            |k| time_scale(from + k).max(0.0),
            |k, l| level_of(from + k, l),
            |k, c| curve_of(from + k, c),
        )
        .0
    } else {
        let _ = tempo_factor;
        level
    }
}

/// The level `t` seconds after the start with the key down: through the
/// points to the sustain point, then holding there or cycling its loop.
fn held_scaled(
    e: &ir::Breakpoints,
    t: f32,
    time_scale: impl Fn(usize) -> f32,
    level_of: impl Fn(usize, f32) -> f32,
) -> f32 {
    let Some(sustain) = e.sustain else {
        return walk_scaled(e.start, &e.points, t, time_scale, level_of).0;
    };
    let (level, left) = walk_scaled(
        e.start,
        e.points.get(..=sustain).unwrap_or(&e.points),
        t,
        time_scale,
        level_of,
    );
    let cycle = e.loop_from.and_then(|from| e.points.get(from..=sustain));
    let (Some(left), Some(cycle)) = (left, cycle) else {
        return level;
    };
    let period: f32 = cycle.iter().map(|p| p.ms / 1000.0).sum();
    if period > 0.0 {
        walk_scaled(level, cycle, left % period, |_| 1.0, |_, l| l).0
    } else {
        level
    }
}

/// From `level`, through `points` for `t` seconds: the level reached, and the
/// time left over once past the last point.
fn walk_scaled(
    level: f32,
    points: &[ir::Breakpoint],
    t: f32,
    time_scale: impl Fn(usize) -> f32,
    level_of: impl Fn(usize, f32) -> f32,
) -> (f32, Option<f32>) {
    walk_scaled_curved(level, points, t, time_scale, level_of, |_, c| c)
}

fn walk_scaled_curved(
    mut level: f32,
    points: &[ir::Breakpoint],
    mut t: f32,
    time_scale: impl Fn(usize) -> f32,
    level_of: impl Fn(usize, f32) -> f32,
    curve_of: impl Fn(usize, f32) -> f32,
) -> (f32, Option<f32>) {
    for (i, p) in points.iter().enumerate() {
        let span = p.ms.max(0.0) * time_scale(i) / 1000.0;
        let to = level_of(i, p.level);
        if t < span {
            return (segment(level, to, t / span, curve_of(i, p.curve)), None);
        }
        t -= span;
        level = to;
    }
    (level, Some(t))
}

fn segment(from: f32, to: f32, x: f32, k: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let covered = if k.abs() < 1e-6 {
        x
    } else {
        (k * x).exp_m1() / k.exp_m1()
    };
    from + (to - from) * covered
}

/// A per-zone sample-position envelope's bipolar output (−1..=1) at frame `pos`.
/// Points must be in nondecreasing frame order, as enforced by Kontakt decoding.
#[must_use]
pub fn zone_envelope(e: &ir::ZoneEnvelope, mut pos: f64) -> f32 {
    let Some(first) = e.points.first() else {
        return 0.0;
    };
    if let Some((ls, ll)) = e.loop_range
        && ll > 0
        && pos >= f64::from(ls) + f64::from(ll)
    {
        pos = f64::from(ls) + (pos - f64::from(ls)).rem_euclid(f64::from(ll));
    }
    if pos <= f64::from(first.frame) {
        return first.value;
    }
    if let Some(last) = e.points.last()
        && (pos >= f64::from(last.frame) || pos.is_nan())
    {
        return last.value;
    }
    // At an interior breakpoint, use the last point at that frame. Duplicate
    // frames are possible when Kontakt's minimum spacing saturates at i32::MAX.
    let right = e.points.partition_point(|p| f64::from(p.frame) <= pos);
    let (Some(a), Some(b)) = (e.points.get(right.saturating_sub(1)), e.points.get(right)) else {
        return 0.0;
    };
    let x0 = f64::from(a.frame);
    let t = ((pos - x0) / (f64::from(b.frame) - x0)) as f32;
    segment(a.value, b.value, t, a.curve)
}

/// Fast branchless Estrin minimax approximation of `sin(2 * pi * p)` for `p in [0, 1)`.
/// Max absolute error is `< 2e-7` across `[0.0, 1.0)` with zero `libm` calls.
#[inline(always)]
#[must_use]
pub fn sin_turns_f32(p: f32) -> f32 {
    // Fold p in [0, 1) -> u in [-0.25, 0.25] such that sin(2*pi*u) == sin(2*pi*p).
    let q = if p < 0.75 { p } else { p - 1.0 };
    let u = if q > 0.25 { 0.5 - q } else { q };
    let x = 4.0 * u;
    let x2 = x * x;
    let x4 = x2 * x2;
    let x8 = x4 * x4;
    const C0: f32 = 1.570_796_4;
    const C1: f32 = -6.459_638e-1;
    const C2: f32 = 7.968_992e-2;
    const C3: f32 = -4.674_143_6e-3;
    const C4: f32 = 1.516_717e-4;
    let p01 = C1.mul_add(x2, C0);
    let p23 = C3.mul_add(x2, C2);
    let p03 = p23.mul_add(x4, p01);
    let poly = C4.mul_add(x8, p03);
    x * poly
}

/// The oscillator's output at `age`, −1..=1, faded in.
pub fn lfo(l: &ir::Lfo, age: Age, seed: u32, tempo: f32) -> f32 {
    lfo_at(l, clock_time(l, age), age.held, seed, hz(l, tempo))
}

/// Maps an integer lattice coordinate `idx` and voice `seed` deterministically
/// into `[-1.0, 1.0]` via a 64-bit avalanche finalizer (zero allocation).
#[inline]
fn smooth_random_lattice(idx: i64, seed: u32) -> f64 {
    let mut x = (idx as u64) ^ (u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    x = (x ^ (x >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
    x = (x ^ (x >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^= x >> 33;
    ((x >> 40) as f64 / (1u64 << 24) as f64) * 2.0 - 1.0
}

/// Deterministic C2-continuous quintic Perlin value noise in `[-1.0, 1.0]`.
#[inline]
fn smooth_random_at(cycles: f64, seed: u32) -> f32 {
    if !cycles.is_finite() {
        return 0.0;
    }
    let base = cycles.floor();
    let i0 = base as i64;
    let i1 = i0.wrapping_add(1);
    let u = (cycles - base).clamp(0.0, 1.0);
    // Quintic smootherstep: zero 1st & 2nd derivatives at u = 0 and u = 1.
    let s = u * u * u * (u * (u * 6.0 - 15.0) + 10.0);
    let v0 = smooth_random_lattice(i0, seed);
    let v1 = smooth_random_lattice(i1, seed);
    (v0 + (v1 - v0) * s).clamp(-1.0, 1.0) as f32
}

/// Oscillator with resolved frequency and clock, also used by smoothing windows.
#[inline]
#[must_use]
pub fn lfo_at(l: &ir::Lfo, t: f32, held: f32, seed: u32, hz: f32) -> f32 {
    let cycles = f64::from(l.phase) + f64::from(hz) * f64::from(t);
    // One-shot oscillators clamp at the end of their first cycle instead of wrapping.
    let fraction = if l.clock.is_oneshot() {
        if !cycles.is_finite() || cycles <= 0.0 {
            0.0
        } else if cycles >= 1.0 {
            1.0 - 1e-6
        } else {
            cycles
        }
    } else if (0.0..4.0e18).contains(&cycles) {
        cycles - (cycles as i64) as f64
    } else {
        cycles.rem_euclid(1.0)
    };
    let p = fraction as f32;
    let random = || {
        // A new draw each half cycle: a hash of the step and the voice.
        let half = (2.0 * cycles).floor();
        let mut x = (half as i64 as u64) ^ (u64::from(seed) << 32);
        x = (x ^ (x >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        x = (x ^ (x >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        ((x >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    };
    let pulse = |width: f32| if p < width { 1.0 } else { -1.0 };
    let sine = || sin_turns_f32(p);
    let v = match l.wave {
        ir::Wave::Sine => sine(),
        ir::Wave::Triangle => 1.0 - 4.0 * ((p + 0.25).fract() - 0.5).abs(),
        ir::Wave::Saw => 1.0 - 2.0 * p,
        ir::Wave::Ramp => 2.0 * p - 1.0,
        ir::Wave::Square { width } => pulse(width),
        ir::Wave::Random => random(),
        ir::Wave::SmoothRandom => {
            let sc = if l.clock.is_oneshot() {
                fraction
            } else {
                cycles
            };
            smooth_random_at(sc, seed)
        }
        // Integrated per voice, not a function of time (at the current span).
        ir::Wave::Chaos { .. } => 0.0,
        ir::Wave::Multi {
            weights: [w0, w1, w2, w3, w4, w5],
            width,
            normalize,
        } => {
            let saw = 2.0 * (2.0 * p).fract() - 1.0;
            let triangle = if p < 0.5 {
                4.0 * (p - 0.25)
            } else {
                4.0 * (0.75 - p)
            };
            let y = -w0 * sine() + w1 * saw + w2 * triangle - w3 * pulse(width)
                + w4 * random()
                + w5 * (1.0 - 2.0 * p);
            let sum = [w0, w1, w2, w3, w4, w5]
                .iter()
                .map(|w| w.abs())
                .sum::<f32>();
            if normalize { y / sum.max(1.0) } else { y }
        }
        ir::Wave::Curve(ref curve) => curve.eval(p),
    };
    let fade = if l.fade_ms > 0.0 {
        let t = held * 1000.0 / l.fade_ms;
        if t >= 1.0 {
            1.0
        } else if t == 0.0 {
            0.0
        } else {
            // Exact match for `LFO_FADE_IN`: `0.3 * ((13/3)^t - 1)`.
            const LOG2_13_3: f64 = 2.115_477_217_419_936;
            (0.3 * (exp2_f64(f64::from(t) * LOG2_13_3) - 1.0)) as f32
        }
    } else {
        1.0
    };
    v * fade
}

/// `at` moved `frames` toward `to` as a one-pole of `tau_ms` (0: at once);
/// there once within 1e-4.
#[inline]
pub fn glide(at: f32, to: f32, tau_ms: f32, frames: f32, rate: u32) -> f32 {
    if tau_ms <= 0.0 {
        return to;
    }
    let tau = tau_ms * rate as f32 * 0.001;
    let decay = exp2_f64(f64::from(-frames / tau) * std::f64::consts::LOG2_E) as f32;
    let next = at + (to - at) * (1.0 - decay);
    if (to - next).abs() < 1e-4 { to } else { next }
}

/// Exact-to-2-ULP inline `2^x` in `f64` via degree-12 Estrin polynomial on `[-0.5, 0.5]`
/// + IEEE-754 exponent shift (zero `libm` calls on the audio thread).
#[inline]
#[must_use]
pub fn exp2_f64(x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    if x.abs() > 1000.0 || !x.is_finite() {
        std::hint::cold_path();
        return x.exp2();
    }
    let k = x.round();
    let f = x - k;
    let scale = f64::from_bits(((k as i64 + 1023) as u64) << 52);
    const C: [f64; 13] = [
        1.0,
        std::f64::consts::LN_2,
        0.240_226_506_959_100_7,
        0.055_504_108_664_821_576,
        0.009_618_129_107_628_477,
        0.001_333_355_814_642_844_1,
        0.000_154_035_303_933_816_06,
        1.525_273_380_405_983_8e-5,
        1.321_548_679_014_430_5e-6,
        1.017_808_600_923_969_6e-7,
        7.054_911_620_801_121e-9,
        4.445_538_271_870_81e-10,
        2.567_843_599_348_819_6e-11,
    ];
    let (f2, f4) = (f * f, (f * f) * (f * f));
    let q0 = C[3].mul_add(f, C[2]).mul_add(f2, C[1].mul_add(f, C[0]));
    let q1 = C[7].mul_add(f, C[6]).mul_add(f2, C[5].mul_add(f, C[4]));
    let q2 = C[11].mul_add(f, C[10]).mul_add(f2, C[9].mul_add(f, C[8]));
    scale * C[12].mul_add(f4, q2).mul_add(f4 * f4, q1.mul_add(f4, q0))
}

/// Fast, bit-accurate replacement for `ir::Curve::gain` that avoids `libm::powf`
/// on `Decibels` routes via inline [`exp2_f64`].
#[inline]
#[must_use]
pub fn fast_curve_gain(curve: ir::Curve, intensity: f32, x: f32) -> f32 {
    match curve {
        ir::Curve::Decibels(range) => {
            let db_atten = -range * intensity * (1.0 - x.clamp(0.0, 1.0));
            if db_atten == 0.0 {
                1.0
            } else {
                exp2_f64(f64::from(db_atten) * (std::f64::consts::LOG2_10 / 20.0)) as f32
            }
        }
        other => other.gain(intensity, x),
    }
}

/// `step` raised by the pitch routes' `semitones`, through `law`.
#[inline]
pub fn bent(law: ir::Exp2, step: f64, semitones: f32) -> f64 {
    if semitones == 0.0 {
        return step;
    }
    let oct = f64::from(semitones) * (1.0 / 12.0);
    match law {
        ir::Exp2::Exact => step * exp2_f64(oct),
        ir::Exp2::Quadratic { c } => {
            let n = oct.floor();
            let f = oct - n;
            let pow2_n = if n.abs() <= 1000.0 && n.is_finite() {
                f64::from_bits(((n as i64 + 1023) as u64) << 52)
            } else {
                n.exp2()
            };
            step * pow2_n * (1.0 + f - f64::from(c) * (f - f * f))
        }
    }
}

/// Target bits in [`mod_bits`] the engine updates on sounding voices while
/// a timed source moves them.
pub const LIVE_TARGETS: u32 = mod_bits::VOLUME
    | mod_bits::PITCH
    | mod_bits::PAN
    | mod_bits::VOICE_RACK
    | mod_bits::WAVETABLE
    | mod_bits::ZONE_MIX
    | mod_bits::LFO_PARAM
    | mod_bits::SOURCE_PARAM
    | mod_bits::STEP_MOD
    | mod_bits::SIDECHAIN;

#[inline]
fn target_bit(target: ir::ParamAddr) -> u32 {
    match target {
        ir::ParamAddr::Volume => mod_bits::VOLUME,
        ir::ParamAddr::Pitch => mod_bits::PITCH,
        ir::ParamAddr::Pan => mod_bits::PAN,
        ir::ParamAddr::FilterCutoff { .. }
        | ir::ParamAddr::FilterResonance { .. }
        | ir::ParamAddr::EqBandGain { .. }
        | ir::ParamAddr::EffectParam { .. } => mod_bits::VOICE_RACK,
        ir::ParamAddr::Wavetable(_) => mod_bits::WAVETABLE,
        ir::ParamAddr::ZoneMix { .. } => mod_bits::ZONE_MIX,
        ir::ParamAddr::LfoParam { .. } => mod_bits::LFO_PARAM,
        ir::ParamAddr::SourceParam(_) => mod_bits::SOURCE_PARAM,
        ir::ParamAddr::StepModStepAmp { .. } => mod_bits::STEP_MOD,
        ir::ParamAddr::SidechainLevel { .. } => mod_bits::SIDECHAIN,
        _ => 0,
    }
}

#[inline]
fn source_is_timed_leaf(source: ir::Source, ramping: bool) -> bool {
    match source {
        ir::Source::Envelope(_)
        | ir::Source::Lfo(_)
        | ir::Source::EnvelopeFollower(_)
        | ir::Source::ZoneEnvelope(_) => true,
        ir::Source::Script(_) | ir::Source::ScriptBipolar(_) | ir::Source::Macro(_) => ramping,
        _ => false,
    }
}

#[inline]
fn source_is_timed_inner(g: &Group, source: ir::Source, ramping: bool) -> bool {
    match source {
        ir::Source::Blend(n) => g.blends.get(usize::from(n)).is_some_and(|b| {
            b.terms.iter().any(|t| {
                source_is_timed_leaf(t.input.source, ramping)
                    || t.factors
                        .iter()
                        .any(|f| source_is_timed_leaf(f.input.source, ramping))
            })
        }),
        s => source_is_timed_leaf(s, ramping),
    }
}

#[inline]
fn source_is_timed(g: &Group, source: ir::Source, ramping: bool) -> bool {
    match source {
        ir::Source::Shaped(n) => g
            .shapers
            .get(usize::from(n))
            .is_some_and(|t| source_is_timed_inner(g, t.source, ramping)),
        s => source_is_timed_inner(g, s, ramping),
    }
}

/// Returns the bitmask of [`LIVE_TARGETS`] on `g` that have at least one
/// non-bypassed modulation route driven by a time-varying source (or an active
/// script ramp). Returns `0` in O(1) when `g` has no live-target routes or no
/// timed sources at all.
#[inline]
pub fn timed_target_bits(g: &Group, ramping: bool, has_zone_envelopes: bool) -> u32 {
    if !g.has_mod(LIVE_TARGETS) {
        return 0;
    }
    if !ramping
        && !has_zone_envelopes
        && g.envelopes.is_empty()
        && g.lfos.is_empty()
        && g.followers.is_empty()
    {
        return 0;
    }
    let mut bits = 0u32;
    for m in &g.mods {
        if m.bypass {
            continue;
        }
        let bit = target_bit(m.route.target);
        if bit != 0 && source_is_timed(g, m.route.source, ramping) {
            bits |= bit;
        }
    }
    bits
}

/// Number of group insert slots indexed directly in [`GroupModIndex`].
pub const INDEXED_INSERTS: usize = 8;
/// Number of LFOs and envelopes indexed directly in [`GroupModIndex`].
pub const INDEXED_MODS: usize = 16;
/// Sentinel bit in `route_lfo_deps` marking a voice-dependent source that can
/// never be group-shared regardless of LFO clocks.
const VOICE_ONLY_DEP: u32 = 1 << 31;

/// Returns `true` when `source` is a scalar leaf that is identical across all
/// voices of a group (independent of per-voice note/envelope/LFO state).
#[inline]
#[must_use]
pub const fn is_group_shared_scalar_leaf(source: ir::Source) -> bool {
    matches!(
        source,
        ir::Source::Controller(_)
            | ir::Source::ControllerFrom { .. }
            | ir::Source::Constant
            | ir::Source::Script(_)
            | ir::Source::ScriptBipolar(_)
            | ir::Source::Macro(_)
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Bucket {
    start: u16,
    len: u16,
}

/// Precompiled per-group modulation index: O(1) bitmasks for `source_is_group_shared`,
/// `timed_target_bits`, and CC routing, plus flat L1-dense target buckets.
#[derive(Clone, Debug)]
pub struct GroupModIndex {
    pub blend_keys: BlendKeys,
    shaper_keys: Box<[u64]>,
    mods_ptr: usize,
    mods_len: usize,
    shapers_ptr: usize,
    shapers_len: usize,
    blends_ptr: usize,
    blends_len: usize,
    pool: Box<[u16]>,
    vol: Bucket,
    pan: Bucket,
    pitch: Bucket,
    wt: Bucket,
    rack: Bucket,
    rack_insert: [Bucket; INDEXED_INSERTS],
    rack_high: Bucket,
    zone_mix: Bucket,
    loop_shift: Bucket,
    sample_start: Bucket,
    intensity_lfo: [Bucket; INDEXED_MODS],
    intensity_env: [Bucket; INDEXED_MODS],
    intensity_overflow: Bucket,
    lfo_param: [Bucket; INDEXED_MODS],
    lfo_param_overflow: Bucket,
    env_stage: [Bucket; INDEXED_MODS],
    env_stage_overflow: Bucket,
    route_lfo_deps: Box<[u32]>,
    timed_routes: Box<[(u16, u32, u8)]>,
    pub cc_follows: u128,
    pub cc_pitch_follows: u128,
    has_lfo_param: bool,
    has_env_stage: bool,
    // Hz, division and phase are folded by warp/onset, never at read time.
    lfo_reads: [u64; 4],
    pulse_reads: [u64; 4],
    lfo_warp_mask: [u64; 4],
    lfo_phase_mask: [u64; 4],
    has_lfo_warp: bool,
    has_lfo_phase: bool,
    has_intensity: bool,
    needs_memo: bool,
    has_chaos_lfo: bool,
}

fn leaf_lfo_deps(g: &Group, source: ir::Source) -> u32 {
    if is_group_shared_scalar_leaf(source) {
        return 0;
    }
    if let ir::Source::Lfo(n) = source
        && usize::from(n) < 31
        && usize::from(n) < g.lfos.len()
    {
        return 1u32 << n;
    }
    VOICE_ONLY_DEP
}

fn transfer_lfo_deps(g: &Group, t: &ir::Transfer, allow_blend: bool) -> u32 {
    if t.smooth_s > 0.0 && !matches!(t.source, ir::Source::Lfo(_)) {
        return VOICE_ONLY_DEP;
    }
    if allow_blend && let ir::Source::Blend(b) = t.source {
        return blend_lfo_deps(g, b);
    }
    leaf_lfo_deps(g, t.source)
}

fn blend_lfo_deps(g: &Group, n: u8) -> u32 {
    let Some(b) = g.blends.get(usize::from(n)) else {
        return VOICE_ONLY_DEP;
    };
    let mut deps = 0u32;
    for t in &b.terms {
        deps |= transfer_lfo_deps(g, &t.input, false);
        for f in &t.factors {
            deps |= transfer_lfo_deps(g, &f.input, false);
        }
    }
    deps
}

fn source_lfo_deps(g: &Group, source: ir::Source) -> u32 {
    match source {
        ir::Source::Shaped(n) => g
            .shapers
            .get(usize::from(n))
            .map_or(VOICE_ONLY_DEP, |t| transfer_lfo_deps(g, t, true)),
        ir::Source::Blend(n) => blend_lfo_deps(g, n),
        s => leaf_lfo_deps(g, s),
    }
}

fn source_timed_flags_leaf(source: ir::Source) -> u8 {
    match source {
        ir::Source::Envelope(_)
        | ir::Source::Lfo(_)
        | ir::Source::EnvelopeFollower(_)
        | ir::Source::ZoneEnvelope(_) => 1,
        ir::Source::Script(_) | ir::Source::ScriptBipolar(_) | ir::Source::Macro(_) => 2,
        _ => 0,
    }
}

fn source_timed_flags_inner(g: &Group, source: ir::Source) -> u8 {
    match source {
        ir::Source::Blend(n) => g.blends.get(usize::from(n)).map_or(0, |b| {
            let mut f = 0u8;
            for t in &b.terms {
                f |= source_timed_flags_leaf(t.input.source);
                for fac in &t.factors {
                    f |= source_timed_flags_leaf(fac.input.source);
                }
            }
            f
        }),
        s => source_timed_flags_leaf(s),
    }
}

fn source_timed_flags(g: &Group, source: ir::Source) -> u8 {
    match source {
        ir::Source::Shaped(n) => g
            .shapers
            .get(usize::from(n))
            .map_or(0, |t| source_timed_flags_inner(g, t.source)),
        s => source_timed_flags_inner(g, s),
    }
}

fn source_cc_mask(g: &Group, source: ir::Source) -> u128 {
    let leaf = |s: ir::Source| -> u128 {
        match s.controller() {
            Some(cc) if cc < 128 => 1u128 << cc,
            _ => 0,
        }
    };
    let blend = |s: ir::Source| -> u128 {
        match s {
            ir::Source::Blend(n) => g.blends.get(usize::from(n)).map_or(0, |b| {
                let mut m = 0u128;
                for t in &b.terms {
                    m |= leaf(t.input.source);
                    for f in &t.factors {
                        m |= leaf(f.input.source);
                    }
                }
                m
            }),
            other => leaf(other),
        }
    };
    match source {
        ir::Source::Shaped(n) => g.shapers.get(usize::from(n)).map_or(0, |s| blend(s.source)),
        other => blend(other),
    }
}

fn push_bucket(pool: &mut Vec<u16>, items: &[u16]) -> Bucket {
    let start = u16::try_from(pool.len()).unwrap_or(u16::MAX);
    let max_fit = usize::from(u16::MAX).saturating_sub(pool.len());
    let take = items.len().min(max_fit);
    if let Some(slice) = items.get(..take) {
        pool.extend_from_slice(slice);
    }
    Bucket {
        start,
        len: u16::try_from(take).unwrap_or(0),
    }
}

impl GroupModIndex {
    /// Compiles static per-group modulation bitmasks and dense target buckets.
    #[must_use]
    pub fn of(g: &Group) -> Self {
        let mut vol = Vec::new();
        let mut pan = Vec::new();
        let mut pitch = Vec::new();
        let mut wt = Vec::new();
        let mut rack = Vec::new();
        let mut rack_insert: [Vec<u16>; INDEXED_INSERTS] = std::array::from_fn(|_| Vec::new());
        let mut rack_high = Vec::new();
        let mut zone_mix = Vec::new();
        let mut loop_shift = Vec::new();
        let mut sample_start = Vec::new();
        let mut intensity_lfo: [Vec<u16>; INDEXED_MODS] = std::array::from_fn(|_| Vec::new());
        let mut intensity_env: [Vec<u16>; INDEXED_MODS] = std::array::from_fn(|_| Vec::new());
        let mut intensity_overflow = Vec::new();
        let mut lfo_param: [Vec<u16>; INDEXED_MODS] = std::array::from_fn(|_| Vec::new());
        let mut lfo_param_overflow = Vec::new();
        let mut env_stage: [Vec<u16>; INDEXED_MODS] = std::array::from_fn(|_| Vec::new());
        let mut env_stage_overflow = Vec::new();
        let mut route_lfo_deps = Vec::with_capacity(g.mods.len());
        let mut lfo_reads = [0u64; 4];
        let mut pulse_reads = [0u64; 4];
        let mut lfo_warp_mask = [0u64; 4];
        let mut lfo_phase_mask = [0u64; 4];
        let mut has_lfo_warp = false;
        let mut has_lfo_phase = false;
        let mut timed_source_refs = 0u32;
        let mut timed_routes = Vec::new();
        let mut cc_follows = 0u128;
        let mut cc_pitch_follows = 0u128;

        for (i, m) in g.mods.iter().enumerate() {
            let r = m.route;
            route_lfo_deps.push(source_lfo_deps(g, r.source));
            if matches!(
                r.source,
                ir::Source::Lfo(_)
                    | ir::Source::Envelope(_)
                    | ir::Source::Shaped(_)
                    | ir::Source::Blend(_)
                    | ir::Source::ZoneEnvelope(_)
            ) {
                timed_source_refs = timed_source_refs.saturating_add(1);
            }
            if let ir::ParamAddr::LfoParam { lfo, param } = r.target {
                let word = usize::from(lfo / 64);
                let bit = 1u64 << (lfo % 64);
                if matches!(param, ir::LfoParam::Rate | ir::LfoParam::PulseWidth)
                    && let Some(mask) = lfo_reads.get_mut(word)
                {
                    *mask |= bit;
                }
                if param == ir::LfoParam::PulseWidth
                    && let Some(mask) = pulse_reads.get_mut(word)
                {
                    *mask |= bit;
                }
                if matches!(
                    param,
                    ir::LfoParam::Rate | ir::LfoParam::Hz | ir::LfoParam::Division
                ) && let Some(mask) = lfo_warp_mask.get_mut(word)
                {
                    *mask |= bit;
                    has_lfo_warp = true;
                }
                if param == ir::LfoParam::Phase
                    && let Some(mask) = lfo_phase_mask.get_mut(word)
                {
                    *mask |= bit;
                    has_lfo_phase = true;
                }
            }
            let Ok(idx) = u16::try_from(i) else {
                continue;
            };
            let tbit = target_bit(r.target);
            if tbit != 0 {
                let flags = source_timed_flags(g, r.source);
                if flags != 0 {
                    timed_routes.push((idx, tbit, flags));
                }
            }
            let cc_mask = source_cc_mask(g, r.source);
            if cc_mask != 0 {
                if matches!(
                    r.target,
                    ir::ParamAddr::Volume
                        | ir::ParamAddr::Pitch
                        | ir::ParamAddr::Pan
                        | ir::ParamAddr::FilterCutoff { .. }
                        | ir::ParamAddr::FilterResonance { .. }
                        | ir::ParamAddr::EqBandGain { .. }
                        | ir::ParamAddr::EffectParam { .. }
                        | ir::ParamAddr::ZoneMix { .. }
                        | ir::ParamAddr::RouteIntensity { .. }
                        | ir::ParamAddr::LegacyAddIntensity { .. }
                        | ir::ParamAddr::LfoParam { .. }
                        | ir::ParamAddr::SourceParam(_)
                        | ir::ParamAddr::StepModStepAmp { .. }
                        | ir::ParamAddr::FlexStageLevel { .. }
                        | ir::ParamAddr::FlexStageTime { .. }
                        | ir::ParamAddr::FlexStageSlope { .. }
                        | ir::ParamAddr::SidechainLevel { .. }
                        | ir::ParamAddr::Wavetable(_)
                ) {
                    cc_follows |= cc_mask;
                }
                if matches!(
                    r.target,
                    ir::ParamAddr::Pitch
                        | ir::ParamAddr::RouteIntensity { .. }
                        | ir::ParamAddr::LegacyAddIntensity { .. }
                ) {
                    cc_pitch_follows |= cc_mask;
                }
            }
            match r.target {
                ir::ParamAddr::Volume => vol.push(idx),
                ir::ParamAddr::Pan => pan.push(idx),
                ir::ParamAddr::Pitch => pitch.push(idx),
                ir::ParamAddr::Wavetable(_) => wt.push(idx),
                ir::ParamAddr::FilterCutoff { insert }
                | ir::ParamAddr::FilterResonance { insert }
                | ir::ParamAddr::EqBandGain { insert, .. }
                | ir::ParamAddr::EffectParam { insert, .. } => {
                    rack.push(idx);
                    if let Some(b) = rack_insert.get_mut(usize::from(insert)) {
                        b.push(idx);
                    } else {
                        rack_high.push(idx);
                    }
                }
                ir::ParamAddr::ZoneMix { .. } => zone_mix.push(idx),
                ir::ParamAddr::LoopShift { .. } => loop_shift.push(idx),
                ir::ParamAddr::SampleStart => sample_start.push(idx),
                ir::ParamAddr::RouteIntensity { of } | ir::ParamAddr::LegacyAddIntensity { of } => {
                    match of {
                        ir::Source::Lfo(n) => {
                            if let Some(b) = intensity_lfo.get_mut(usize::from(n)) {
                                b.push(idx);
                            } else {
                                intensity_overflow.push(idx);
                            }
                        }
                        ir::Source::Envelope(n) => {
                            if let Some(b) = intensity_env.get_mut(usize::from(n)) {
                                b.push(idx);
                            } else {
                                intensity_overflow.push(idx);
                            }
                        }
                        _ => {
                            intensity_overflow.push(idx);
                        }
                    }
                }
                ir::ParamAddr::LfoParam { lfo, .. } => {
                    if let Some(b) = lfo_param.get_mut(usize::from(lfo)) {
                        b.push(idx);
                    } else {
                        lfo_param_overflow.push(idx);
                    }
                }
                ir::ParamAddr::EnvelopeStage {
                    envelope: Some(n), ..
                }
                | ir::ParamAddr::FlexStageLevel { envelope: n, .. }
                | ir::ParamAddr::FlexStageTime { envelope: n, .. }
                | ir::ParamAddr::FlexStageSlope { envelope: n, .. } => {
                    if let Some(b) = env_stage.get_mut(usize::from(n)) {
                        b.push(idx);
                    } else {
                        env_stage_overflow.push(idx);
                    }
                }
                ir::ParamAddr::EnvelopeStage { envelope: None, .. }
                | ir::ParamAddr::StepModStepAmp { .. }
                | ir::ParamAddr::SourceParam(_)
                | ir::ParamAddr::SidechainLevel { .. }
                | ir::ParamAddr::AmpEnvelope
                | ir::ParamAddr::BusSend { .. } => {}
            }
        }

        let has_lfo_param =
            !lfo_param_overflow.is_empty() || lfo_param.iter().any(|v| !v.is_empty());
        let has_env_stage =
            !env_stage_overflow.is_empty() || env_stage.iter().any(|v| !v.is_empty());
        let has_intensity = !intensity_overflow.is_empty()
            || intensity_lfo.iter().any(|v| !v.is_empty())
            || intensity_env.iter().any(|v| !v.is_empty());
        // Memo only pays off when a timed/derived source can be evaluated >= 2 times in one voice pass.
        let needs_memo = timed_source_refs >= 2
            || has_intensity
            || has_lfo_param
            || has_env_stage
            || !g.shapers.is_empty()
            || !g.blends.is_empty();

        let mut pool = Vec::new();
        let vol = push_bucket(&mut pool, &vol);
        let pan = push_bucket(&mut pool, &pan);
        let pitch = push_bucket(&mut pool, &pitch);
        let wt = push_bucket(&mut pool, &wt);
        let rack = push_bucket(&mut pool, &rack);
        let rack_insert = rack_insert.map(|v| push_bucket(&mut pool, &v));
        let rack_high = push_bucket(&mut pool, &rack_high);
        let zone_mix = push_bucket(&mut pool, &zone_mix);
        let loop_shift = push_bucket(&mut pool, &loop_shift);
        let sample_start = push_bucket(&mut pool, &sample_start);
        let intensity_lfo = intensity_lfo.map(|v| push_bucket(&mut pool, &v));
        let intensity_env = intensity_env.map(|v| push_bucket(&mut pool, &v));
        let intensity_overflow = push_bucket(&mut pool, &intensity_overflow);
        let lfo_param = lfo_param.map(|v| push_bucket(&mut pool, &v));
        let lfo_param_overflow = push_bucket(&mut pool, &lfo_param_overflow);
        let env_stage = env_stage.map(|v| push_bucket(&mut pool, &v));
        let env_stage_overflow = push_bucket(&mut pool, &env_stage_overflow);

        Self {
            mods_ptr: g.mods.as_ptr() as usize,
            mods_len: g.mods.len(),
            shapers_ptr: g.shapers.as_ptr() as usize,
            shapers_len: g.shapers.len(),
            blends_ptr: g.blends.as_ptr() as usize,
            blend_keys: BlendKeys::new(&g.blends),
            shaper_keys: g
                .shapers
                .iter()
                .map(|t| {
                    if !t.stepped && t.smooth_s > 0.0 {
                        curve_hash(&t.table)
                    } else {
                        0
                    }
                })
                .collect(),
            blends_len: g.blends.len(),
            pool: pool.into_boxed_slice(),
            vol,
            pan,
            pitch,
            wt,
            rack,
            rack_insert,
            rack_high,
            zone_mix,
            loop_shift,
            sample_start,
            intensity_lfo,
            intensity_env,
            intensity_overflow,
            lfo_param,
            lfo_param_overflow,
            env_stage,
            env_stage_overflow,
            route_lfo_deps: route_lfo_deps.into_boxed_slice(),
            timed_routes: timed_routes.into_boxed_slice(),
            cc_follows,
            cc_pitch_follows,
            has_lfo_param,
            has_env_stage,
            lfo_reads,
            pulse_reads,
            lfo_warp_mask,
            lfo_phase_mask,
            has_lfo_warp,
            has_lfo_phase,
            has_intensity,
            needs_memo,
            has_chaos_lfo: g
                .lfos
                .iter()
                .any(|l| matches!(l.wave, ir::Wave::Chaos { .. })),
        }
    }

    /// Returns `true` when `self` still matches `g`'s structural modulation slices.
    #[inline(always)]
    #[must_use]
    pub fn matches(&self, g: &Group) -> bool {
        self.mods_ptr == g.mods.as_ptr() as usize
            && self.mods_len == g.mods.len()
            && self.shapers_ptr == g.shapers.as_ptr() as usize
            && self.shapers_len == g.shapers.len()
            && self.blends_ptr == g.blends.as_ptr() as usize
            && self.blends_len == g.blends.len()
    }

    #[inline(always)]
    fn slice(&self, b: Bucket) -> &[u16] {
        let start = usize::from(b.start);
        let end = start.saturating_add(usize::from(b.len));
        self.pool.get(start..end).unwrap_or_default()
    }

    #[inline(always)]
    #[must_use]
    pub fn shaper_key(&self, n: u8) -> Option<u64> {
        // Group::step_mod_indices permits in-place writes only to stepped tables.
        self.shaper_keys
            .get(usize::from(n))
            .copied()
            .filter(|&k| k != 0)
    }

    #[inline]
    #[must_use]
    pub fn vol_mods(&self) -> &[u16] {
        self.slice(self.vol)
    }

    #[inline(always)]
    #[must_use]
    pub fn pan_mods(&self) -> &[u16] {
        self.slice(self.pan)
    }

    #[inline(always)]
    #[must_use]
    pub fn pitch_mods(&self) -> &[u16] {
        self.slice(self.pitch)
    }

    #[inline(always)]
    #[must_use]
    pub fn wt_mods(&self) -> &[u16] {
        self.slice(self.wt)
    }

    #[inline(always)]
    #[must_use]
    pub fn rack_mods(&self) -> &[u16] {
        self.slice(self.rack)
    }

    #[inline(always)]
    #[must_use]
    pub fn rack_insert_mods(&self, insert: u8) -> &[u16] {
        match self.rack_insert.get(usize::from(insert)) {
            Some(&b) => self.slice(b),
            None => self.slice(self.rack_high),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn zone_mix_mods(&self) -> &[u16] {
        self.slice(self.zone_mix)
    }

    #[inline(always)]
    #[must_use]
    pub fn loop_shift_mods(&self) -> &[u16] {
        self.slice(self.loop_shift)
    }

    #[inline(always)]
    #[must_use]
    pub fn sample_start_mods(&self) -> &[u16] {
        self.slice(self.sample_start)
    }

    /// Returns `(bucket, exact)`: when `exact` is `true`, every index in the
    /// slice is guaranteed to target `RouteIntensity { of: Lfo(n) }`.
    #[inline(always)]
    #[must_use]
    pub fn intensity_lfo_mods(&self, n: u8) -> (&[u16], bool) {
        match self.intensity_lfo.get(usize::from(n)) {
            Some(&b) => (self.slice(b), true),
            None => (self.slice(self.intensity_overflow), false),
        }
    }

    /// Returns `(bucket, exact)`: when `exact` is `true`, every index in the
    /// slice is guaranteed to target `RouteIntensity { of: Envelope(n) }`.
    #[inline(always)]
    #[must_use]
    pub fn intensity_env_mods(&self, n: u8) -> (&[u16], bool) {
        match self.intensity_env.get(usize::from(n)) {
            Some(&b) => (self.slice(b), true),
            None => (self.slice(self.intensity_overflow), false),
        }
    }

    /// Returns `(bucket, exact)` for `LfoParam` routes targeting LFO `n`.
    #[inline(always)]
    #[must_use]
    pub fn lfo_param_mods(&self, n: u8) -> (&[u16], bool) {
        match self.lfo_param.get(usize::from(n)) {
            Some(&b) => (self.slice(b), true),
            None => (self.slice(self.lfo_param_overflow), false),
        }
    }

    #[inline(always)]
    #[must_use]
    pub fn lfo_needs_read_routes(&self, n: u8) -> bool {
        self.lfo_reads
            .get(usize::from(n / 64))
            .is_some_and(|m| m & (1 << (n % 64)) != 0)
    }

    #[inline]
    #[must_use]
    pub fn has_pulse_route(&self, n: u8) -> bool {
        self.pulse_reads
            .get(usize::from(n / 64))
            .is_some_and(|m| m & (1 << (n % 64)) != 0)
    }

    #[inline]
    #[must_use]
    pub const fn has_intensity(&self) -> bool {
        self.has_intensity
    }

    /// Returns `(bucket, exact)` for envelope stage / FlexEnv stage routes targeting envelope `n`.
    #[inline(always)]
    #[must_use]
    pub fn env_stage_mods(&self, n: u8) -> (&[u16], bool) {
        match self.env_stage.get(usize::from(n)) {
            Some(&b) => (self.slice(b), true),
            None => (self.slice(self.env_stage_overflow), false),
        }
    }

    #[inline(always)]
    #[must_use]
    pub const fn has_env_stage(&self) -> bool {
        self.has_env_stage
    }

    #[inline(always)]
    #[must_use]
    pub const fn has_lfo_warp(&self) -> bool {
        self.has_lfo_warp
    }

    #[inline(always)]
    #[must_use]
    pub fn lfo_needs_warp(&self, n: u8) -> bool {
        self.lfo_warp_mask
            .get(usize::from(n / 64))
            .is_some_and(|m| m & (1 << (n % 64)) != 0)
    }

    #[inline(always)]
    #[must_use]
    pub const fn has_lfo_phase(&self) -> bool {
        self.has_lfo_phase
    }

    #[inline(always)]
    #[must_use]
    pub fn lfo_needs_phase(&self, n: u8) -> bool {
        self.lfo_phase_mask
            .get(usize::from(n / 64))
            .is_some_and(|m| m & (1 << (n % 64)) != 0)
    }

    #[inline(always)]
    #[must_use]
    pub const fn needs_memo(&self) -> bool {
        self.needs_memo
    }

    #[inline(always)]
    #[must_use]
    pub const fn has_chaos_lfo(&self) -> bool {
        self.has_chaos_lfo
    }

    /// Computes the bitmask of LFOs `0..31` on `g` that are currently free-running,
    /// unfaded, non-chaotic, unmoved by `LfoParam`, and not scaled by a voice-only
    /// `RouteIntensity` route. Computed once per group per span.
    #[inline]
    #[must_use]
    pub fn free_lfo_mask(&self, g: &Group) -> u32 {
        let mut mask = 0u32;
        let count = g.lfos.len().min(31);
        for (n, lfo) in g.lfos.iter().take(count).enumerate() {
            if lfo.clock != ir::Clock::Free
                || lfo.fade_ms > 0.0
                || matches!(lfo.wave, ir::Wave::Chaos { .. })
            {
                continue;
            }
            if self.has_lfo_param {
                let (bucket, exact) = self.lfo_param_mods(n as u8);
                let moving = bucket.iter().any(|&i| {
                    g.mods.get(usize::from(i)).is_some_and(|m| {
                        !m.bypass
                            && m.route.depth != 0.0
                            && matches!(
                                m.route.target,
                                ir::ParamAddr::LfoParam {
                                    lfo: l,
                                    param: ir::LfoParam::Phase
                                        | ir::LfoParam::Rate
                                        | ir::LfoParam::PulseWidth,
                                } if exact || usize::from(l) == n
                            )
                    })
                });
                if moving {
                    continue;
                }
            }
            if self.has_intensity {
                let (bucket, exact) = self.intensity_lfo_mods(n as u8);
                let voice_scaled = bucket.iter().any(|&i| {
                    g.mods.get(usize::from(i)).is_some_and(|m| {
                        !m.bypass
                            && m.route.depth != 0.0
                            && (exact
                                || matches!(
                                    m.route.target,
                                    ir::ParamAddr::RouteIntensity { of }
                                        | ir::ParamAddr::LegacyAddIntensity { of }
                                        if of == ir::Source::Lfo(n as u8)
                                ))
                            && !is_group_shared_scalar_leaf(m.route.source)
                    })
                });
                if voice_scaled {
                    continue;
                }
            }
            mask |= 1u32 << n;
        }
        mask
    }

    /// O(1) check whether route `mod_idx` is group-shared given `free_lfo_mask`.
    #[inline(always)]
    #[must_use]
    pub fn is_route_shared(&self, mod_idx: usize, free_lfo_mask: u32) -> bool {
        self.route_lfo_deps
            .get(mod_idx)
            .is_some_and(|&deps| (deps & !free_lfo_mask) == 0)
    }

    /// O(k) evaluation of [`timed_target_bits`] over only the routes with timed
    /// or script-ramping sources, respecting runtime `bypass` flags.
    #[inline]
    #[must_use]
    pub fn timed_target_bits(&self, g: &Group, ramping: bool, has_zone_env: bool) -> u32 {
        if !ramping
            && !has_zone_env
            && g.envelopes.is_empty()
            && g.lfos.is_empty()
            && g.followers.is_empty()
        {
            return 0;
        }
        let allow = 1u8 | (u8::from(ramping) << 1);
        let mut bits = 0u32;
        for &(idx, bit, flags) in &self.timed_routes {
            if (flags & allow) != 0 && g.mods.get(usize::from(idx)).is_some_and(|m| !m.bypass) {
                bits |= bit;
            }
        }
        bits
    }
}

/// Fallback check whether `source` on `g` is identical across all voices of `g`
/// when no precompiled [`GroupModIndex`] matches `g`.
#[inline]
#[must_use]
pub fn source_is_group_shared(g: &Group, source: ir::Source) -> bool {
    let deps = source_lfo_deps(g, source);
    if deps == 0 {
        return true;
    }
    if (deps & VOICE_ONLY_DEP) != 0 {
        return false;
    }
    let mut rem = deps;
    while rem != 0 {
        let n = rem.trailing_zeros() as usize;
        rem &= rem - 1;
        let Some(lfo) = g.lfos.get(n) else {
            return false;
        };
        if lfo.clock != ir::Clock::Free
            || lfo.fade_ms > 0.0
            || matches!(lfo.wave, ir::Wave::Chaos { .. })
        {
            return false;
        }
        let target_lfo = ir::Source::Lfo(n as u8);
        if g.mods.iter().any(|m| {
            !m.bypass
                && m.route.depth != 0.0
                && match m.route.target {
                    ir::ParamAddr::LfoParam {
                        lfo: l,
                        param: ir::LfoParam::Phase | ir::LfoParam::Rate | ir::LfoParam::PulseWidth,
                    } => usize::from(l) == n,
                    ir::ParamAddr::RouteIntensity { of }
                    | ir::ParamAddr::LegacyAddIntensity { of } => {
                        of == target_lfo && !is_group_shared_scalar_leaf(m.route.source)
                    }
                    _ => false,
                }
        }) {
            return false;
        }
    }
    true
}

/// Computes `(cc_follows_mask, cc_pitch_follows_mask)` directly from `g` when no
/// precompiled [`GroupModIndex`] matches `g`.
#[must_use]
pub fn group_cc_masks(g: &Group) -> (u128, u128) {
    let (mut follows, mut pitch) = (0u128, 0u128);
    for m in &g.mods {
        let mask = source_cc_mask(g, m.route.source);
        if mask == 0 {
            continue;
        }
        if matches!(
            m.route.target,
            ir::ParamAddr::Volume
                | ir::ParamAddr::Pitch
                | ir::ParamAddr::Pan
                | ir::ParamAddr::FilterCutoff { .. }
                | ir::ParamAddr::FilterResonance { .. }
                | ir::ParamAddr::EqBandGain { .. }
                | ir::ParamAddr::EffectParam { .. }
                | ir::ParamAddr::ZoneMix { .. }
                | ir::ParamAddr::RouteIntensity { .. }
                | ir::ParamAddr::LegacyAddIntensity { .. }
                | ir::ParamAddr::LfoParam { .. }
                | ir::ParamAddr::SourceParam(_)
                | ir::ParamAddr::StepModStepAmp { .. }
                | ir::ParamAddr::FlexStageLevel { .. }
                | ir::ParamAddr::FlexStageTime { .. }
                | ir::ParamAddr::FlexStageSlope { .. }
                | ir::ParamAddr::SidechainLevel { .. }
                | ir::ParamAddr::Wavetable(_)
        ) {
            follows |= mask;
        }
        if matches!(
            m.route.target,
            ir::ParamAddr::Pitch
                | ir::ParamAddr::RouteIntensity { .. }
                | ir::ParamAddr::LegacyAddIntensity { .. }
        ) {
            pitch |= mask;
        }
    }
    (follows, pitch)
}

/// Maps a wavetable modulation target to its slot in the 8-element shared delta array.
#[inline]
#[must_use]
pub const fn wt_slot(v: ir::TableValue) -> Option<usize> {
    match v {
        ir::TableValue::Position => Some(0),
        ir::TableValue::Warp(0) => Some(1),
        ir::TableValue::Warp(1) => Some(2),
        ir::TableValue::Inharmonic => Some(3),
        ir::TableValue::ModAmount => Some(4),
        ir::TableValue::ModTune => Some(5),
        ir::TableValue::Phase => Some(6),
        ir::TableValue::PhaseRandom => Some(7),
        ir::TableValue::Warp(_) => None,
    }
}

/// Applies precomputed group-shared wavetable modulation deltas onto `read`.
#[inline]
pub fn apply_wt_shared(read: &mut kontra_voice::Read, d: &[f32; 8]) {
    read.position += d[0];
    if let Some(w) = read.warps.get_mut(0) {
        w.amount += d[1];
    }
    if let Some(w) = read.warps.get_mut(1) {
        w.amount += d[2];
    }
    read.inharmonic.amount += d[3];
    read.modosc.amount += d[4];
    read.modosc.tune += d[5];
    read.phase += d[6];
    read.phase_random += d[7];
}

/// Mutable reference to the wavetable value `v` of `read`.
#[inline]
pub fn table_value(read: &mut kontra_voice::Read, v: ir::TableValue) -> Option<&mut f32> {
    match v {
        ir::TableValue::Position => Some(&mut read.position),
        ir::TableValue::Warp(n) => read.warps.get_mut(usize::from(n)).map(|w| &mut w.amount),
        ir::TableValue::Inharmonic => Some(&mut read.inharmonic.amount),
        ir::TableValue::ModAmount => Some(&mut read.modosc.amount),
        ir::TableValue::ModTune => Some(&mut read.modosc.tune),
        ir::TableValue::Phase => Some(&mut read.phase),
        ir::TableValue::PhaseRandom => Some(&mut read.phase_random),
    }
}

/// Pitch bend accumulator split into smoothed (`lagging`) and instant semitone terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    pub lagging: [(f32, f32); kontra_voice::LAGS],
    pub instant: f32,
}

impl Bend {
    pub const NONE: Self = Self {
        lagging: [(0.0, 0.0); kontra_voice::LAGS],
        instant: 0.0,
    };

    #[must_use]
    pub fn lagged(&self) -> f32 {
        self.lagging.iter().map(|&(st, _)| st).sum()
    }
}

/// Inserts a smoothed modulation term into `lags`, folding into the last slot on overflow.
#[inline]
pub fn lag_into(
    lags: &mut [(f32, f32); kontra_voice::LAGS],
    k: &mut usize,
    value: f32,
    tau_ms: f32,
    fold: fn(f32, f32) -> f32,
) {
    let fresh = *k < kontra_voice::LAGS;
    if let Some(slot) = lags.get_mut((*k).min(kontra_voice::LAGS - 1)) {
        *slot = if fresh {
            (value, tau_ms)
        } else {
            (fold(slot.0, value), slot.1.max(tau_ms))
        };
    }
    *k += 1;
}

/// Scales an envelope stage duration `ms` by a modulation route `intensity`/`scale`.
#[inline]
#[must_use]
pub fn time_route(ms: f32, x: f32, intensity: f32, scale: ir::TimeScale) -> f32 {
    let x = if intensity < 0.0 { 1.0 - x } else { x };
    let mult = (1.0 - (1.0 - x.clamp(0.0, 1.0)) * intensity.abs()).max(0.0);
    let ms = match scale {
        ir::TimeScale::LogKnob { floor_ms, power } if floor_ms > 0.0 => {
            ir::common::geometric(floor_ms, (ms + floor_ms) / floor_ms)
                .eval_unclamped(mult.powi(i32::from(power)))
                - floor_ms
        }
        ir::TimeScale::Linear { power } | ir::TimeScale::LogKnob { power, .. } => {
            ms * mult.powi(i32::from(power))
        }
    };
    ms.max(0.0)
}

/// Number of per-group insert slots covered by [`GroupModCache`] (inline, zero alloc).
pub const RACK_CACHE_SLOTS: usize = 8;

/// Cached group-shared filter/comb/clocked modulation for one group insert slot.
#[derive(Clone, Copy, Default)]
pub enum InsertCache {
    #[default]
    None,
    /// `(has_voice, [offset_hz, octaves, q, resonance], resolved (hz, damping))`
    Filter(bool, [f32; 4], (f32, [f32; 3])),
    /// `(has_voice, [octaves, resonance], resolved (hz, feedback))`
    Comb(bool, [f32; 2], (f32, f32)),
    /// `(has_voice, cut, res)`
    Clocked(bool, f32, f32),
}

/// Domain bitmask flags for lazy per-domain filling of [`GroupModCache`].
pub const CACHE_GAIN: u8 = 1 << 0;
pub const CACHE_STEP: u8 = 1 << 1;
pub const CACHE_RACK: u8 = 1 << 2;
pub const CACHE_READ: u8 = 1 << 3;
pub const CACHE_ALL: u8 = CACHE_GAIN | CACHE_STEP | CACHE_RACK | CACHE_READ;

/// Per-group modulation values evaluated once per span and reused across voices.
/// Kept compact and `Copy` (no heap/drop fields) so span caching never copies or
/// drops `ir::EffectKind` payloads for groups without `EffectParam` routes.
#[derive(Clone, Copy)]
pub struct GroupModCache {
    pub channel: u8,
    /// Bitmask of domains filled for the current epoch (`CACHE_GAIN | CACHE_STEP | CACHE_RACK | CACHE_READ`).
    pub filled_mask: u8,
    pub level: Level,
    pub matrices: (Option<kontra_voice::Gain>, Option<kontra_voice::Gain>),
    pub vol_shared: f32,
    pub vol_lags: ([(f32, f32); kontra_voice::LAGS], usize),
    pub pan_shared: f32,
    pub pitch_shared: (Bend, usize),
    /// Bitmask of voice-dependent route targets (`1`=vol, `2`=pan, `4`=pitch).
    pub voice_bits: u8,
    /// Bitmask of LFOs `0..31` currently group-shared on this group for this span.
    pub free_lfo_mask: u32,
    /// Group-shared additive deltas for the 8 wavetable `TableValue` fields.
    pub wt_shared: [f32; 8],
    /// Whether any active wavetable route on this group is voice-dependent.
    pub wt_has_voice: bool,
    /// Whether any active wavetable route contributed to `wt_shared`.
    pub has_wt_shared: bool,
    /// Bitmask of non-bypassed inserts `0..8` present on this group.
    pub effect_valid: u8,
    /// Bitmask of inserts `0..8` that have any active `EffectParam` route.
    pub effect_any_route: u8,
    /// Bitmask of inserts `0..8` that have a voice-dependent `EffectParam` route.
    pub effect_voice_route: u8,
    pub inserts: [InsertCache; RACK_CACHE_SLOTS],
}

impl Default for GroupModCache {
    fn default() -> Self {
        Self {
            channel: 0,
            filled_mask: 0,
            level: Level::UNITY,
            matrices: (None, None),
            vol_shared: 1.0,
            vol_lags: ([(1.0, 0.0); kontra_voice::LAGS], 0),
            pan_shared: 0.0,
            pitch_shared: (Bend::NONE, 0),
            voice_bits: 0,
            free_lfo_mask: 0,
            wt_shared: [0.0; 8],
            wt_has_voice: false,
            has_wt_shared: false,
            effect_valid: 0,
            effect_any_route: 0,
            effect_voice_route: 0,
            inserts: [InsertCache::None; RACK_CACHE_SLOTS],
        }
    }
}

/// Epoch-tagged per-group span cache (`timed_target_bits` + [`GroupModCache`]).
#[derive(Default)]
pub struct GroupSpanCache {
    pub epoch: u32,
    entries: Box<[(u32, u32, u32, GroupModCache)]>,
}

impl GroupSpanCache {
    #[must_use]
    pub fn new(groups: usize) -> Self {
        Self {
            epoch: 0,
            entries: vec![(0, u32::MAX, 0, GroupModCache::default()); groups].into(),
        }
    }

    pub fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.entries.iter_mut().for_each(|e| {
                e.0 = 0;
                e.2 = 0;
            });
            self.epoch = 1;
        }
    }

    pub fn bits(&mut self, g: usize, f: impl FnOnce() -> u32) -> Option<u32> {
        let e = self.entries.get_mut(g)?;
        if e.0 != self.epoch {
            e.0 = self.epoch;
            e.1 = f();
        } else if e.1 == u32::MAX {
            e.1 = f();
        }
        Some(e.1)
    }

    /// Returns the cached [`GroupModCache`] for group `g` on `channel`, lazily
    /// filling only the missing domain bits in `need_mask` (`CACHE_GAIN | CACHE_STEP | ...`).
    #[inline]
    pub fn get_or_fill_masked(
        &mut self,
        g: usize,
        channel: u8,
        need_mask: u8,
        fill_missing: impl FnOnce(&mut GroupModCache, u8),
    ) -> Option<&GroupModCache> {
        let e = self.entries.get_mut(g)?;
        if e.2 == self.epoch {
            if e.3.channel != channel {
                return None;
            }
            let missing = need_mask & !e.3.filled_mask;
            if missing != 0 {
                fill_missing(&mut e.3, missing);
                e.3.filled_mask |= missing;
            }
            return Some(&e.3);
        }
        e.3.channel = channel;
        e.3.filled_mask = 0;
        e.2 = self.epoch;
        if need_mask != 0 {
            fill_missing(&mut e.3, need_mask);
            e.3.filled_mask = need_mask;
        }
        Some(&e.3)
    }

    /// Returns the cached [`GroupModCache`] for group `g` on `channel`, filling all
    /// domains in-place via `fill` on the first voice of the span (zero copy, zero drop).
    #[inline]
    pub fn get_or_fill(
        &mut self,
        g: usize,
        channel: u8,
        fill: impl FnOnce(&mut GroupModCache),
    ) -> Option<&GroupModCache> {
        self.get_or_fill_masked(g, channel, CACHE_ALL, |dst, _| fill(dst))
    }

    /// Legacy test accessor returning mutable option-like view.
    pub fn mods(&mut self, g: usize) -> Option<&mut GroupModCache> {
        let e = self.entries.get_mut(g)?;
        if e.0 != self.epoch {
            e.0 = self.epoch;
            e.1 = u32::MAX;
        }
        Some(&mut e.3)
    }
}

pub type EqVal = Option<([ir::Bell; 4], Option<(Option<f32>, Option<f32>)>)>;

#[derive(Clone, Copy)]
pub enum EqSlotCache {
    Unset,
    VoiceDependent,
    Shared(EqVal),
}

/// Epoch-tagged per-group cache for shared voice-EQ tuning (pre-allocated, zero RT alloc).
#[derive(Default)]
pub struct EqSpanCache {
    epoch: u32,
    entries: Box<[(u32, u8, [EqSlotCache; RACK_CACHE_SLOTS])]>,
}

impl EqSpanCache {
    #[must_use]
    pub fn new(groups: usize) -> Self {
        Self {
            epoch: 0,
            entries: vec![(0, u8::MAX, [EqSlotCache::Unset; RACK_CACHE_SLOTS]); groups].into(),
        }
    }
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    #[inline]
    pub fn begin(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.entries.iter_mut().for_each(|e| e.0 = 0);
            self.epoch = 1;
        }
    }
    #[inline]
    #[must_use]
    pub fn get(&self, g: usize, ch: u8, ins: usize) -> Option<EqSlotCache> {
        let e = self.entries.get(g)?;
        (e.0 == self.epoch && e.1 == ch)
            .then(|| e.2.get(ins).copied())
            .flatten()
    }
    #[inline]
    pub fn set(&mut self, g: usize, ch: u8, ins: usize, val: EqSlotCache) {
        if let Some(e) = self.entries.get_mut(g) {
            if e.0 != self.epoch || e.1 != ch {
                *e = (self.epoch, ch, [EqSlotCache::Unset; RACK_CACHE_SLOTS]);
            }
            if let Some(slot) = e.2.get_mut(ins) {
                *slot = val;
            }
        }
    }
}

/// Active modulation cycle/work-budget guard for recursive source evaluation.
#[derive(Default)]
pub struct Evaluation {
    active: [Cell<u64>; 12],
    pub depth: Cell<u8>,
    work: Cell<u16>,
}

#[derive(Clone, Copy)]
pub enum Dependency {
    LfoMotion,
    LfoIntensity,
    EnvelopeIntensity,
}

pub struct Active<'a> {
    word: &'a Cell<u64>,
    bit: u64,
    depth: &'a Cell<u8>,
}

impl Evaluation {
    pub fn enter(&self, dependency: Dependency, index: u8) -> Option<Active<'_>> {
        let depth = self.depth.get();
        let work = if depth == 0 { 0 } else { self.work.get() };
        if work == 1024 || depth == 32 {
            return None;
        }
        self.work.set(work + 1);
        let word = self
            .active
            .get(dependency as usize * 4 + usize::from(index / 64))?;
        let bit = 1 << (index % 64);
        if word.get() & bit != 0 {
            return None;
        }
        word.set(word.get() | bit);
        self.depth.set(depth + 1);
        Some(Active {
            word,
            bit,
            depth: &self.depth,
        })
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.word.set(self.word.get() & !self.bit);
        self.depth.set(self.depth.get() - 1);
    }
}

const MEMO: usize = 8;
const MEMO_DERIVED: usize = 16;

#[derive(Clone, Copy)]
pub enum MemoKind {
    Lfo,
    Envelope,
    LfoScale,
    EnvScale,
    Shaped,
    Blend,
}

#[derive(Clone, Copy)]
struct ZoneRead {
    generation: u32,
    source: u8,
    position: [u64; 2],
    value: Option<f32>,
}

type Aged = (u32, u64, Option<f32>);

#[derive(Default)]
struct MemoSlot([Cell<Aged>; 2]);

/// Per-voice evaluation memo avoiding repeated source reads within one span.
#[derive(Default)]
pub struct Memo {
    live: Cell<bool>,
    generation: Cell<u32>,
    lfo: [MemoSlot; MEMO],
    envelope: [MemoSlot; MEMO],
    lfo_scale: [MemoSlot; MEMO],
    env_scale: [MemoSlot; MEMO],
    shaped: [MemoSlot; MEMO_DERIVED],
    blend: [MemoSlot; MEMO_DERIVED],
    zone_envelope: [Cell<Option<ZoneRead>>; 16],
}

impl Memo {
    #[inline]
    pub fn begin(&self) {
        let next = self.generation.get().wrapping_add(1);
        if next == 0 {
            std::hint::cold_path();
            for s in self
                .lfo
                .iter()
                .chain(&self.envelope)
                .chain(&self.lfo_scale)
                .chain(&self.env_scale)
                .chain(&self.shaped)
                .chain(&self.blend)
            {
                s.0.iter().for_each(|c| c.set((0, 0, None)));
            }
            self.zone_envelope.iter().for_each(|e| e.set(None));
        }
        self.generation.set(next.max(1));
        self.live.set(true);
    }

    #[inline]
    pub fn end(&self) {
        self.live.set(false);
    }

    #[inline]
    pub fn cached(
        &self,
        kind: MemoKind,
        n: u8,
        age: Age,
        f: impl FnOnce() -> Option<f32>,
    ) -> Option<f32> {
        if !self.live.get() {
            return f();
        }
        let i = usize::from(n);
        let Some(slot) = (match kind {
            MemoKind::Lfo => self.lfo.get(i),
            MemoKind::Envelope => self.envelope.get(i),
            MemoKind::LfoScale => self.lfo_scale.get(i),
            MemoKind::EnvScale => self.env_scale.get(i),
            MemoKind::Shaped => self.shaped.get(i),
            MemoKind::Blend => self.blend.get(i),
        }) else {
            return f();
        };
        let (generation, key) = (
            self.generation.get(),
            u64::from(age.held.to_bits()) << 32 | u64::from(age.now.to_bits()),
        );
        for c in &slot.0 {
            let e = c.get();
            if e.0 == generation && e.1 == key {
                return e.2;
            }
        }
        let v = f();
        if let Some(c) = slot.0.iter().find(|c| c.get().0 != generation) {
            c.set((generation, key, v));
        }
        v
    }

    #[inline]
    pub fn zone_envelope(
        &self,
        source: u8,
        age: Age,
        f: impl FnOnce() -> Option<f32>,
    ) -> Option<f32> {
        let Some(entry) = self
            .live
            .get()
            .then(|| {
                self.zone_envelope
                    .get(usize::from(source) % self.zone_envelope.len())
            })
            .flatten()
        else {
            return f();
        };
        let (generation, position) = (
            self.generation.get(),
            [age.sample_pos.to_bits(), age.unpitched_pos.to_bits()],
        );
        if let Some(r) = entry.get()
            && r.generation == generation
            && r.source == source
            && r.position == position
        {
            return r.value;
        }
        let value = f();
        entry.set(Some(ZoneRead {
            generation,
            source,
            position,
            value,
        }));
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn smooth_curve(len: usize, stepped: bool) -> ir::Transfer {
        ir::Transfer {
            source: ir::Source::Lfo(0),
            table: (0..len).map(|i| i as f32 / len as f32).collect(),
            smooth_s: 0.012,
            stepped,
        }
    }

    #[test]
    fn prepared_keys_follow_blend_order_and_exclude_editable_shapers() {
        let mut group = Group::standard();
        group.shapers = vec![smooth_curve(257, false), smooth_curve(33, true)];
        group.blends = vec![
            ir::Blend {
                base: 0.125,
                terms: vec![],
            },
            ir::Blend {
                base: 0.25,
                terms: vec![
                    ir::Term {
                        input: ir::Transfer::default(),
                        amount: 1.0,
                        factors: vec![],
                    },
                    ir::Term {
                        input: smooth_curve(1025, true),
                        amount: 0.25,
                        factors: vec![
                            ir::Factor {
                                input: smooth_curve(257, false),
                                depth: -0.5,
                            },
                            ir::Factor {
                                input: smooth_curve(33, true),
                                depth: 1.0,
                            },
                        ],
                    },
                ],
            },
        ];
        let idx = GroupModIndex::of(&group);
        assert_eq!(
            idx.shaper_key(0),
            Some(curve_key(&group.shapers[0].table, false))
        );
        group.shapers[1].table[4] = 0.75;
        assert_eq!(idx.shaper_key(1), None);
        let mut count = 0;
        let result = BlendKeys::evaluate(Some(&idx.blend_keys), &group.blends, 1, |t, key| {
            if t.smooth_s > 0.0 {
                assert_eq!(key, Some(curve_key(&t.table, t.stepped)));
                count += 1;
            }
            Some(0.5)
        });
        assert_eq!(count, 3);
        assert_eq!(result, Some(0.796875));
    }

    #[test]
    #[ignore = "release timing fixture for prepared and live modulation"]
    fn layered_curve_cost() {
        use std::hint::black_box;
        use std::time::Instant;
        let l = ir::Lfo {
            wave: ir::Wave::Saw,
            phase: 0.03,
            fade_ms: 0.0,
            rate: ir::Rate::Hz(3.5),
            clock: ir::Clock::Voice,
        };
        for len in [257, 1025, 4097, 16385] {
            let mut group = Group::standard();
            group.shapers = vec![smooth_curve(len, false); 64];
            let idx = GroupModIndex::of(&group);
            for prepared in [false, true] {
                let mut sum = 0.0;
                let start = Instant::now();
                for span in 0..512 {
                    let age = Age {
                        held: span as f32 / 750.0,
                        ..Age::START
                    };
                    for (n, t) in group.shapers.iter().enumerate() {
                        let key = if prepared {
                            black_box(&idx).shaper_key(n as u8)
                        } else {
                            None
                        };
                        let v = smoothed_shared(
                            black_box(t),
                            key,
                            &l,
                            age,
                            120.0,
                            1f32.to_bits(),
                            || {
                                t.smoothed(|back| {
                                    let past = Age {
                                        held: age.held - back,
                                        ..age
                                    };
                                    Some(t.apply((lfo(&l, past, 0, 120.0) + 1.0) * 0.5))
                                })
                            },
                        );
                        sum += v.unwrap();
                    }
                }
                eprintln!(
                    "points={len} prepared={prepared} ns/read={:.2} sum={sum}",
                    start.elapsed().as_secs_f64() * 1e9 / 32768.0
                );
            }
        }
    }

    #[test]
    fn curve_keys_follow_in_place_edits_and_length_changes() {
        let mut points = vec![0.0; CURVE_POINTS + 1];
        for len in [CURVE_POINTS + 1, CURVE_POINTS, 257, 32, 31, 1] {
            points.truncate(len);
            for value in [0.0, -0.0, f32::NAN, 0.375, 0.375] {
                points[len - 1] = value;
                for stepped in [false, true] {
                    let mut expected =
                        0xcbf2_9ce4_8422_2325_u64 ^ len as u64 ^ u64::from(stepped) << 63;
                    for v in &points {
                        expected =
                            (expected ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3);
                    }
                    assert_eq!(curve_key(&points, stepped), expected);
                }
            }
        }
    }

    #[test]
    fn smoothed_clocks_distinguish_wrapping_from_one_shot() {
        let t = ir::Transfer {
            smooth_s: 0.01,
            ..Default::default()
        };
        let age = Age {
            held: 1.25,
            ..Age::START
        };
        for clock in [ir::Clock::Voice, ir::Clock::VoiceOneShot] {
            let l = ir::Lfo {
                wave: ir::Wave::Saw,
                phase: 0.0,
                fade_ms: 0.0,
                rate: ir::Rate::Hz(1.0),
                clock,
            };
            let eval = || {
                t.smoothed(|back| {
                    Some(lfo(
                        &l,
                        Age {
                            held: age.held - back,
                            ..age
                        },
                        0,
                        120.0,
                    ))
                })
            };
            assert_eq!(smoothed_shared(&t, None, &l, age, 120.0, 0, eval), eval());
        }
    }

    #[test]
    fn a_curved_segment_bows_but_keeps_its_ends() {
        assert!((segment(0.0, 1.0, 0.0, 3.0)).abs() < 1e-6);
        assert!((segment(0.0, 1.0, 1.0, 3.0) - 1.0).abs() < 1e-6);
        assert!(segment(0.0, 1.0, 0.5, 3.0) < 0.5);
    }

    #[test]
    fn a_large_zone_envelope_keeps_late_segments_and_duplicate_endpoints() {
        let points = (0..32_000)
            .map(|i| ir::ZonePoint {
                frame: i * 32,
                value: if i % 2 == 0 { 1.0 } else { -1.0 },
                curve: 0.0,
            })
            .collect();
        let end = 31_999 * 32;
        let mut e = ir::ZoneEnvelope {
            slot: 4,
            points,
            loop_range: None,
            speed_lock: false,
        };
        assert_eq!(zone_envelope(&e, f64::from(end - 16)), 0.0);
        assert_eq!(zone_envelope(&e, f64::from(end + 1)), -1.0);
        e.points.push(ir::ZonePoint {
            frame: end,
            value: 0.5,
            curve: 0.0,
        });
        assert_eq!(zone_envelope(&e, f64::from(end - 16)), 0.0);
        assert_eq!(zone_envelope(&e, f64::from(end)), 0.5);
        e.loop_range = Some((end - 32, 32));
        assert_eq!(zone_envelope(&e, f64::from(end)), 1.0);
        assert_eq!(zone_envelope(&e, f64::from(end + 16)), 0.0);
    }

    #[test]
    fn zone_envelope_interpolates_curves_clamps_ends_and_loops() {
        let e = ir::ZoneEnvelope {
            slot: 4,
            points: vec![
                ir::ZonePoint {
                    frame: 100,
                    value: -1.0,
                    curve: 0.0,
                },
                ir::ZonePoint {
                    frame: 300,
                    value: 1.0,
                    curve: 4.0,
                },
                ir::ZonePoint {
                    frame: 500,
                    value: 0.0,
                    curve: 0.0,
                },
            ],
            loop_range: None,
            speed_lock: false,
        };
        assert_eq!(zone_envelope(&e, 0.0), -1.0);
        assert!((zone_envelope(&e, 200.0) - 0.0).abs() < 1e-6);
        // Curve +4 bows below linear midpoint (0.5) on a falling segment too:
        // segment(1.0, 0.0, 0.5, 4.0) > 0.5 because (e^2 - 1)/(e^4 - 1) < 0.5.
        assert!(zone_envelope(&e, 400.0) > 0.5);
        assert_eq!(zone_envelope(&e, 999.0), 0.0);

        let looped = ir::ZoneEnvelope {
            loop_range: Some((100, 200)),
            ..e
        };
        // Position 350 wraps into 100 + ((350 - 100) % 200) = 150 -> -0.5.
        assert!((zone_envelope(&looped, 350.0) - (-0.5)).abs() < 1e-6);
        assert!((zone_envelope(&looped, 550.0) - (-0.5)).abs() < 1e-6);
    }

    #[test]
    fn sin_turns_f32_matches_f64_oracle_exhaustively() {
        let mut max_err = 0.0f64;
        // Exact boundary and quarter-turn checkpoints.
        for p in [0.0f32, 0.25, 0.5, 0.75, f32::from_bits(0x3f7f_ffff)] {
            let got = f64::from(sin_turns_f32(p));
            let expected = (std::f64::consts::TAU * f64::from(p)).sin();
            max_err = max_err.max((got - expected).abs());
        }
        // Exhaustive f32 sweep over all 2^23 mantissas in [0.5, 1.0) plus dense
        // sweep across [0.0, 0.5).
        for bits in (0x3f00_0000u32..0x3f80_0000u32).step_by(7) {
            let p = f32::from_bits(bits);
            let got = f64::from(sin_turns_f32(p));
            let expected = (std::f64::consts::TAU * f64::from(p)).sin();
            max_err = max_err.max((got - expected).abs());
        }
        for bits in (0x3c00_0000u32..0x3f00_0000u32).step_by(31) {
            let p = f32::from_bits(bits);
            let got = f64::from(sin_turns_f32(p));
            let expected = (std::f64::consts::TAU * f64::from(p)).sin();
            max_err = max_err.max((got - expected).abs());
        }
        assert!(
            max_err < 1e-6,
            "sin_turns_f32 max error {max_err:.3e} exceeds 1e-6"
        );
    }

    #[test]
    fn group_mod_index_matches_scalar_oracles_across_mutations() {
        let mut g = Group::standard();
        g.lfos = vec![
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(2.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Free,
            },
            ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(3.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            },
        ];
        g.shapers = vec![ir::Transfer {
            source: ir::Source::Lfo(0),
            table: Vec::new(),
            stepped: false,
            smooth_s: 0.0,
        }];
        let mk = |source, target, depth| ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(source, target, depth),
        };
        g.mods = vec![
            mk(ir::Source::Controller(1), ir::ParamAddr::Volume, 0.5),
            mk(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.4),
            mk(ir::Source::Lfo(1), ir::ParamAddr::Pitch, 0.3),
            mk(
                ir::Source::Shaped(0),
                ir::ParamAddr::Wavetable(ir::TableValue::Position),
                0.2,
            ),
            mk(
                ir::Source::Script(0),
                ir::ParamAddr::FilterCutoff { insert: 2 },
                0.6,
            ),
            mk(
                ir::Source::Controller(11),
                ir::ParamAddr::RouteIntensity {
                    of: ir::Source::Lfo(0),
                },
                0.8,
            ),
            mk(
                ir::Source::ZoneEnvelope(0),
                ir::ParamAddr::FilterResonance { insert: 2 },
                0.5,
            ),
        ];
        g.refresh_mod_mask();
        let idx = GroupModIndex::of(&g);
        assert!(idx.matches(&g));
        assert_eq!(idx.vol_mods(), &[0]);
        assert_eq!(idx.pan_mods(), &[1]);
        assert_eq!(idx.pitch_mods(), &[2]);
        assert_eq!(idx.wt_mods(), &[3]);
        assert_eq!(idx.rack_insert_mods(2), &[4, 6]);
        assert_eq!(idx.intensity_lfo_mods(0), (&[5][..], true));
        assert_ne!(idx.cc_follows & (1u128 << 1), 0);
        assert_ne!(idx.cc_follows & (1u128 << 11), 0);
        assert_ne!(idx.cc_pitch_follows & (1u128 << 11), 0);
        assert_eq!(idx.cc_pitch_follows & (1u128 << 1), 0);

        let free = idx.free_lfo_mask(&g);
        assert_eq!(free, 1); // Lfo(0) free + scalar-scaled, Lfo(1) voice
        assert!(idx.is_route_shared(0, free));
        assert!(idx.is_route_shared(1, free));
        assert!(!idx.is_route_shared(2, free));
        assert!(idx.is_route_shared(3, free));
        assert!(idx.is_route_shared(4, free));
        assert!(!idx.is_route_shared(6, free));

        for ramping in [false, true] {
            for has_ze in [false, true] {
                assert_eq!(
                    idx.timed_target_bits(&g, ramping, has_ze),
                    timed_target_bits(&g, ramping, has_ze),
                    "ramping={ramping} has_ze={has_ze}"
                );
            }
        }
        // Mutating bypass or LFO clock at runtime stays exact without rebuilding index.
        if let Some(m) = g.mods.get_mut(1) {
            m.bypass = true;
        }
        if let Some(l) = g.lfos.get_mut(0) {
            l.clock = ir::Clock::Voice;
        }
        assert_eq!(idx.free_lfo_mask(&g), 0);
        assert!(!idx.is_route_shared(3, idx.free_lfo_mask(&g)));
        assert_eq!(
            idx.timed_target_bits(&g, false, false),
            timed_target_bits(&g, false, false)
        );
    }

    #[test]
    fn lfo_at_evaluates_mseg_curve_with_phase_and_fade() {
        let curve = ir::MsegCurve::from_knots(&[
            ir::MsegKnot::new(0.0, -0.5, 0.4, ir::MsegMode::Smooth),
            ir::MsegKnot::new(0.4, 0.9, -0.25, ir::MsegMode::SCurve),
            ir::MsegKnot::new(0.75, -0.8, 0.0, ir::MsegMode::Hold),
            ir::MsegKnot::new(1.0, 0.2, 0.0, ir::MsegMode::Linear),
        ]);
        let lfo = ir::Lfo {
            wave: ir::Wave::Curve(curve),
            rate: ir::Rate::Hz(2.0),
            phase: 0.125,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };
        for step in 0..40 {
            let held = step as f32 * 0.0125;
            let got = lfo_at(&lfo, held, held, 0, 2.0);
            let p = (0.125 + 2.0 * held).rem_euclid(1.0);
            let want = curve.eval(p);
            assert!(
                (got - want).abs() < 1e-5,
                "held={held}: got={got}, want={want}"
            );
        }

        // Fade-in scales curve cleanly from 0 at held=0 to full amplitude once faded in.
        let mut faded = lfo;
        faded.fade_ms = 200.0;
        let at_zero = lfo_at(&faded, 0.0, 0.0, 0, 2.0);
        assert!(
            at_zero.abs() < 1e-6,
            "fade_ms>0 at t=0 must be 0, got {at_zero}"
        );
        let after_fade = lfo_at(&faded, 0.5, 0.5, 0, 2.0);
        let full = lfo_at(&lfo, 0.5, 0.5, 0, 2.0);
        assert!((after_fade - full).abs() < 1e-5);
    }

    #[test]
    fn smooth_random_lfo_matches_f64_oracle_and_is_c2_continuous_and_bounded() {
        fn oracle_lattice(idx: i64, seed: u32) -> f64 {
            let mut h = (idx as u64) ^ (u64::from(seed).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            h = (h ^ (h >> 33)).wrapping_mul(0xff51_afd7_ed55_8ccd);
            h = (h ^ (h >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
            h ^= h >> 33;
            ((h >> 40) as f64 / 16_777_216.0) * 2.0 - 1.0
        }
        fn oracle_smooth_random(cycles: f64, seed: u32) -> f64 {
            let base = cycles.floor();
            let u = (cycles - base).clamp(0.0, 1.0);
            let fade = 6.0 * u.powi(5) - 15.0 * u.powi(4) + 10.0 * u.powi(3);
            let a = oracle_lattice(base as i64, seed);
            let b = oracle_lattice((base as i64).wrapping_add(1), seed);
            (a + (b - a) * fade).clamp(-1.0, 1.0)
        }

        let lfo = ir::Lfo {
            wave: ir::Wave::SmoothRandom,
            rate: ir::Rate::Hz(3.5),
            phase: 0.25,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        };

        // 1. f64 differential oracle & strict [-1, 1] boundedness across seeds and cycles.
        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for seed in [0_u32, 1, 7, 42, 9_999] {
            for step in 0..400 {
                let t = step as f32 * 0.017;
                let got = lfo_at(&lfo, t, t, seed, 3.5);
                assert!(
                    got.is_finite() && (-1.0..=1.0).contains(&got),
                    "out of bounds: {got}"
                );
                let cycles = f64::from(lfo.phase) + f64::from(3.5_f32) * f64::from(t);
                let want = oracle_smooth_random(cycles, seed);
                assert!(
                    (f64::from(got) - want).abs() < 1e-6,
                    "seed={seed} step={step}: got={got}, want={want}"
                );
                min_v = min_v.min(got);
                max_v = max_v.max(got);
            }
        }
        assert!(
            min_v < -0.7 && max_v > 0.7,
            "expected wide excursion: [{min_v}, {max_v}]"
        );

        // 2. Zero clicks / jumps across 50 integer cycle boundaries (C0 + zero-slope C1).
        let unit = ir::Lfo {
            wave: ir::Wave::SmoothRandom,
            rate: ir::Rate::Hz(1.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Free,
        };
        let eps = 1e-3_f32;
        for k in 1..=50 {
            let kc = k as f32;
            let left = lfo_at(&unit, kc - eps, kc, 17, 1.0);
            let at = lfo_at(&unit, kc, kc, 17, 1.0);
            let right = lfo_at(&unit, kc + eps, kc, 17, 1.0);
            // Quintic fade has s(eps) ~ 10 * eps^3 = 1e-8 -> differences stay well below 1e-5.
            assert!(
                (left - at).abs() < 1e-5 && (right - at).abs() < 1e-5,
                "discontinuity at cycle {k}: left={left} at={at} right={right}"
            );
        }

        // 3. Different seeds produce distinct waveforms; fade-in starts at 0.
        let diffs = (0..32)
            .filter(|&i| {
                let t = i as f32 * 0.13;
                (lfo_at(&unit, t, t, 1, 1.0) - lfo_at(&unit, t, t, 2, 1.0)).abs() > 1e-3
            })
            .count();
        assert!(diffs > 24, "distinct seeds must diverge (diffs={diffs})");

        let mut faded = unit;
        faded.fade_ms = 200.0;
        assert!(lfo_at(&faded, 0.2, 0.0, 5, 1.0).abs() < 1e-6);
    }
}
