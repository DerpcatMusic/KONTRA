//! A bank of [`COMB_VOICES`] stereo combs on one input. Each voice is a
//! delay line fed the input plus its own soft-clipped, rotated feedback
//! through a linear-phase smoother, read by three heads: a swept main head
//! (heard and fed back), its mirror swept the other way (heard through the
//! width), and a still head further back (heard through zero). A triangle
//! LFO sweeps the heads, or moves a window that fades between the voices.
//! Physical settings in [`CombSettings`]; the reference binary's addresses
//! are in the comments.
//!
//! ponytail: it runs at the host rate. The reference runs at twice 44.1 or
//! 48 kHz behind a resampler whose kernel is unread; delays and the
//! smoother's taps here are in host samples, which keeps the loop length and
//! the smoother's response at those rates. Above 88.2 kHz the reference's
//! smoother zero sits at a quarter of the rate, here at half.

use std::f32::consts::{FRAC_PI_4, PI, SQRT_2};

/// The voices in a bank.
pub const COMB_VOICES: usize = 4;
const VOICES: f32 = COMB_VOICES as f32;
/// The heads' floor, samples: the cubic read needs a newer frame.
const FLOOR: f32 = 3.0;
/// The loop smoother's delay, samples: its centre tap (4 at twice the rate,
/// [ref]).
const SMOOTHER_DELAY: f32 = 2.0;
/// The one-pole that rounds the LFO ([ref](+0x3c0, 4.0)`), run
/// per sample on the triangle before it moves the heads. The reference engine through a
/// steady 500 Hz sine swings 0.185 / 0.366 / 0.747 / 0.956 of the range at
/// Rate 100 / 90 / 75 / 50 %; this pole gives 0.184 / 0.375 / 0.741 / 0.948.
const LFO_SMOOTH_HZ: f32 = 4.0;
/// The one-pole on each voice's scan level ([ref] = -2pi*80).
const SCAN_SMOOTH_HZ: f32 = 80.0;
/// How long a settings change glides ([ref], 15 ms).
/// ponytail: the reference ramps the knobs (chord ratios over 10 ms) and
/// re-runs its laws per sample; this glides the physical settings.
const GLIDE_S: f32 = 0.015;
/// The input shelf's damping `k`, Q sqrt(1/2).
const SHELF_K: f32 = SQRT_2;
/// The scan window's half-width, voices: 1/2.9 of a third.
const SCAN_REACH: f32 = 3.0 / 2.9;

/// What moves the scan window round the voices, from the LFO's phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanShape {
    /// From the first voice to the last and back.
    Triangle,
    /// Once round all the voices, rising.
    SawUp,
    /// Once round, falling.
    SawDown,
}

/// A comb bank in physical units: what its voices share once, and per
/// voice only its interval and detune; [`CombBank`] expands the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombSettings {
    /// The first voice's pitch before its interval and detune, Hz.
    pub root_hz: f32,
    /// Each voice's interval over the root (it also sets the voice's loop
    /// gain) and its detune factor: voice `v` loops at
    /// `root_hz*ratio[v]*detune[v]`.
    pub ratio: [f32; COMB_VOICES],
    pub detune: [f32; COMB_VOICES],
    /// The root's loop gain a pass, before the soft clip: a voice `r` above
    /// takes `feedback^(1/r)`, so all decay alike per second
    /// ([ref]; the detune is not made up).
    pub feedback: f32,
    /// 0..=3: the voices after the first, fading in one by one at equal
    /// power; where the scan window rests (voice 0 at 0).
    pub voices: f32,
    /// 0..=1/4: the loop smoother `(d + (1 - 2d)z^-1 + dz^-2)^2`'s outer tap
    /// `d`; 1/4 is a zero at Nyquist.
    pub damping: f32,
    /// 0..=1: the heads' swing either side of rest, a share of the rest
    /// above the floor.
    pub depth: f32,
    pub lfo_hz: f32,
    /// How much further back the still head reads than the main head's rest.
    pub offset: f32,
    /// +/-1: the main head's sign, out and round the loop.
    pub polarity: f32,
    /// 0..=1: the still head and the input folded into each voice.
    pub thru_zero: f32,
    /// 0..=1: the scan window's levels instead of the voices' fade; it
    /// stills the heads.
    pub scan: f32,
    /// The share of its [`ScanShape`] the LFO moves the window.
    pub scan_depth: f32,
    pub scan_shape: ScanShape,
    /// 0..=1: the heads turned apart, up to +/-45 deg (the mirror head in over
    /// the first tenth), and the feedback turned +/-2.25 deg ([ref]
    /// case 4).
    pub width: f32,
    /// The wet share; the input makes up the rest.
    pub mix: f32,
}

/// `a` to `b` at `t`, the shape as `b`.
fn lerp(a: &CombSettings, b: &CombSettings, t: f32) -> CombSettings {
    let l = |x: f32, y: f32| x + (y - x) * t;
    let v = |mut x: [f32; COMB_VOICES], y: [f32; COMB_VOICES]| {
        x.iter_mut().zip(y).for_each(|(x, y)| *x = l(*x, y));
        x
    };
    CombSettings {
        root_hz: l(a.root_hz, b.root_hz),
        ratio: v(a.ratio, b.ratio),
        detune: v(a.detune, b.detune),
        feedback: l(a.feedback, b.feedback),
        voices: l(a.voices, b.voices),
        damping: l(a.damping, b.damping),
        depth: l(a.depth, b.depth),
        lfo_hz: l(a.lfo_hz, b.lfo_hz),
        offset: l(a.offset, b.offset),
        polarity: l(a.polarity, b.polarity),
        thru_zero: l(a.thru_zero, b.thru_zero),
        scan: l(a.scan, b.scan),
        scan_depth: l(a.scan_depth, b.scan_depth),
        width: l(a.width, b.width),
        mix: l(a.mix, b.mix),
        scan_shape: b.scan_shape,
    }
}

/// The settings as the sample loop uses them.
#[derive(Clone, Copy, Debug)]
struct Derived {
    s: CombSettings,
    /// Each main head's rest and the still head, samples.
    base: [f32; COMB_VOICES],
    still: [f32; COMB_VOICES],
    /// Each voice's loop gain and level outside a scan.
    feedback: [f32; COMB_VOICES],
    level: [f32; COMB_VOICES],
    /// The shelved input into every loop.
    input: f32,
    /// The swing, the scan's stilling applied.
    depth: f32,
    /// `(cos, sin)` of the heads' and the feedback's turns.
    pan: [f32; 2],
    cross: [f32; 2],
    /// The mirror head's share.
    mirror: f32,
    /// The smoother's taps: outer, next, centre.
    fir: [f32; 3],
    /// The shelf's `g`, `a`, low-pass and band-pass gains.
    shelf: [f32; 4],
    /// The wet sum's gain before the level normalisation.
    wet: f32,
    step: f64,
}

impl Derived {
    fn new(s: CombSettings, rate: f32, longest: f32) -> Self {
        let mut base = [FLOOR; COMB_VOICES];
        let mut feedback = [0.0; COMB_VOICES];
        let per_voice = s.ratio.into_iter().zip(s.detune);
        for ((b, f), (ratio, detune)) in base.iter_mut().zip(&mut feedback).zip(per_voice) {
            let hz = s.root_hz * ratio * detune;
            *b = (rate / hz - SMOOTHER_DELAY).max(FLOOR).min(longest);
            *f = s.feedback.max(0.0).powf(1.0 / ratio);
        }
        let mut level = [1.0; COMB_VOICES];
        for (v, l) in level.iter_mut().enumerate().skip(1) {
            *l = (s.voices + 1.0 - v as f32).clamp(0.0, 1.0).sqrt();
        }
        let depth = (1.0 - s.scan).powi(2) * s.depth;
        let f0 = feedback.first().copied().unwrap_or(0.0);
        let gain = (1.0 - f0).max(0.1);
        let hz = (0.25 * s.root_hz / (1.0 - 0.99 * depth)).min(60.0);
        let g = (PI * hz / (rate * gain.sqrt().sqrt()))
            .clamp(0.0, 1.5)
            .tan();
        let w = s.width;
        let pan = FRAC_PI_4 * w;
        let cross = PI / 80.0 * w;
        let d = s.damping;
        let tz = s.thru_zero * (1.0 + s.polarity).min(1.0);
        Self {
            s,
            base,
            still: base.map(|b| b * (1.0 + s.offset)),
            feedback,
            level,
            input: (1.0 - s.feedback).max(0.0).sqrt().sqrt(),
            depth,
            pan: [pan.cos(), pan.sin()],
            cross: [cross.cos(), cross.sin()],
            mirror: 0.5 * (10.0 * w).min(1.0),
            fir: [d * d, 2.0 * d - 4.0 * d * d, 1.0 - 4.0 * d + 6.0 * d * d],
            shelf: [
                g,
                1.0 / (1.0 + g * (g + SHELF_K)),
                gain - 1.0,
                (gain.sqrt() - 1.0) * SHELF_K,
            ],
            wet: s.mix * (0.5 - 0.25 * tz),
            step: f64::from(s.lfo_hz / rate),
        }
    }
}

/// Where the window sits, voices from the first, at LFO phase `phase`.
fn sweep(s: &CombSettings, phase: f32) -> f32 {
    let shape = match s.scan_shape {
        ScanShape::Triangle => (VOICES - 1.0) * (1.0 - (1.0 - 2.0 * phase).abs()),
        ScanShape::SawUp => VOICES * phase,
        ScanShape::SawDown => VOICES * (1.0 - phase),
    };
    s.voices + s.scan_depth * shape
}

/// Each voice's level with the window at `at`: a triangle [`SCAN_REACH`]
/// either side of the voice on a circle of all the voices, under a square
/// root ([ref]; its wrapped centres are the circle's).
fn window(at: f32) -> [f32; COMB_VOICES] {
    let at = at.rem_euclid(VOICES);
    let mut out = [0.0; COMB_VOICES];
    for (v, l) in out.iter_mut().enumerate() {
        let d = (at - v as f32).abs();
        *l = (1.0 - d.min(VOICES - d) / SCAN_REACH)
            .clamp(0.0, 1.0)
            .sqrt();
    }
    out
}

/// `fb/sqrt(1 + fb^2/4)`: the feedback into the line, within +/-2.
#[inline(always)]
fn soft_clip(x: f32) -> f32 {
    x / (1.0f32.algebraic_add(0.25f32.algebraic_mul(x.algebraic_mul(x)))).sqrt()
}

/// `[[c, -s], [s, c]]*x`.
#[inline(always)]
fn rotate([c, s]: [f32; 2], x: [f32; 2]) -> [f32; 2] {
    [
        c.algebraic_mul(x[0]).algebraic_sub(s.algebraic_mul(x[1])),
        s.algebraic_mul(x[0]).algebraic_add(c.algebraic_mul(x[1])),
    ]
}

/// `a + b`, per channel.
#[inline(always)]
fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0].algebraic_add(b[0]), a[1].algebraic_add(b[1])]
}

/// `k*a`, per channel.
#[inline(always)]
fn scale(k: f32, a: [f32; 2]) -> [f32; 2] {
    [k.algebraic_mul(a[0]), k.algebraic_mul(a[1])]
}

use kontra_dsp_core::flush_f32 as flush;

/// 4-point Catmull-Rom read from a single contiguous power-of-two voice line.
/// Caller guarantees `mask < line.len()`.
#[inline(always)]
fn read_line(line: &[[f32; 2]], at: usize, mask: usize, max_back: f32, back: f32) -> [f32; 2] {
    let back = back.max(1.0).min(max_back);
    let whole = back as usize;
    let t = back - whole as f32;
    let base_idx = at.wrapping_sub(whole);
    let ym1 = line
        .get(base_idx.wrapping_add(1) & mask)
        .copied()
        .unwrap_or([0.0; 2]);
    let y0 = line.get(base_idx & mask).copied().unwrap_or([0.0; 2]);
    let y1 = line
        .get(base_idx.wrapping_sub(1) & mask)
        .copied()
        .unwrap_or([0.0; 2]);
    let y2 = line
        .get(base_idx.wrapping_sub(2) & mask)
        .copied()
        .unwrap_or([0.0; 2]);
    let al = 1.5f32
        .algebraic_mul(y0[0].algebraic_sub(y1[0]))
        .algebraic_add(0.5f32.algebraic_mul(y2[0].algebraic_sub(ym1[0])));
    let ar = 1.5f32
        .algebraic_mul(y0[1].algebraic_sub(y1[1]))
        .algebraic_add(0.5f32.algebraic_mul(y2[1].algebraic_sub(ym1[1])));
    let bl = ym1[0]
        .algebraic_sub(2.5f32.algebraic_mul(y0[0]))
        .algebraic_add(2.0f32.algebraic_mul(y1[0]))
        .algebraic_sub(0.5f32.algebraic_mul(y2[0]));
    let br = ym1[1]
        .algebraic_sub(2.5f32.algebraic_mul(y0[1]))
        .algebraic_add(2.0f32.algebraic_mul(y1[1]))
        .algebraic_sub(0.5f32.algebraic_mul(y2[1]));
    let cl = 0.5f32.algebraic_mul(y1[0].algebraic_sub(ym1[0]));
    let cr = 0.5f32.algebraic_mul(y1[1].algebraic_sub(ym1[1]));
    [
        al.algebraic_mul(t)
            .algebraic_add(bl)
            .algebraic_mul(t)
            .algebraic_add(cl)
            .algebraic_mul(t)
            .algebraic_add(y0[0]),
        ar.algebraic_mul(t)
            .algebraic_add(br)
            .algebraic_mul(t)
            .algebraic_add(cr)
            .algebraic_mul(t)
            .algebraic_add(y0[1]),
    ]
}

/// The LFO and what follows it: its phase, its rounded triangle and the
/// voices' smoothed scan levels.
#[derive(Clone, Copy, Debug)]
struct Clock {
    phase: f64,
    lfo: f32,
    levels: [f32; COMB_VOICES],
    lfo_pole: f32,
    scan_pole: f32,
}

impl Clock {
    /// Moves one frame on; the rounded triangle, -1..=1.
    #[inline(always)]
    fn tick(&mut self, d: &Derived) -> f32 {
        let phase = self.phase as f32;
        let triangle = (2.0 - 4.0 * phase).abs() - 1.0;
        self.lfo = flush(self.lfo_pole * self.lfo + (1.0 - self.lfo_pole) * triangle);
        if d.s.scan > 0.0 {
            let target = window(sweep(&d.s, phase));
            for (l, t) in self.levels.iter_mut().zip(target) {
                *l = flush(self.scan_pole * *l + (1.0 - self.scan_pole) * t);
            }
        }
        let next = self.phase + d.step;
        self.phase = if next >= 1.0 { next.fract() } else { next };
        self.lfo
    }
}

/// One voice's state: its last feedback and its smoother's last 5 inputs.
#[derive(Clone, Copy, Debug)]
struct Voice {
    feedback: [f32; 2],
    smoother: [[f32; 2]; 5],
}

/// See the module docs and [`CombSettings`].
#[derive(Debug)]
pub struct CombBank {
    rate: f32,
    /// The longest main-head rest the ring holds, samples.
    longest: f32,
    /// A glide from `from` to `to` with `left` of `glide` frames to go.
    from: CombSettings,
    to: CombSettings,
    left: u32,
    glide: u32,
    now: Derived,
    /// Every voice's contiguous delay line (SoA by voice), each of length `ring_len`.
    ring: [Box<[[f32; 2]]>; COMB_VOICES],
    ring_len: usize,
    /// The newest frame.
    at: usize,
    voices: [Voice; COMB_VOICES],
    /// The shelf's two states, per channel.
    shelf: [[f32; 2]; 2],
    clock: Clock,
    written: f32,
}

impl CombBank {
    /// Lines for a voice down to `lowest_hz` at the full swing: the main
    /// head reaches twice the rest, the still head less. The LFO starts at
    /// phase 0. Not real-time: allocates.
    #[must_use]
    pub fn new(s: CombSettings, rate: u32, lowest_hz: f32) -> Self {
        let rate = rate as f32;
        let longest = (rate / lowest_hz).clamp(FLOOR, rate);
        let now = Derived::new(s, rate, longest);
        let pole = |hz: f32| (-2.0 * PI * hz / rate).exp();
        let clock = Clock {
            phase: 0.0,
            lfo: 1.0,
            levels: window(sweep(&s, 0.0)),
            lfo_pole: pole(LFO_SMOOTH_HZ),
            scan_pole: pole(SCAN_SMOOTH_HZ),
        };
        let ring_len = (2 * longest as usize + 8).next_power_of_two();
        let ring = std::array::from_fn(|_| vec![[0.0; 2]; ring_len].into_boxed_slice());
        Self {
            rate,
            longest,
            from: s,
            to: s,
            left: 0,
            glide: ((GLIDE_S * rate) as u32).max(1),
            now,
            ring,
            ring_len,
            at: 0,
            voices: [Voice {
                feedback: [0.0; 2],
                smoother: [[0.0; 2]; 5],
            }; COMB_VOICES],
            shelf: [[0.0; 2]; 2],
            clock,
            written: 0.0,
        }
    }

    /// Glides to `s` from where it is; never allocates.
    pub fn set(&mut self, s: CombSettings) {
        if s == self.to {
            return;
        }
        self.from = self.now.s;
        self.to = s;
        self.left = self.glide;
    }

    /// One frame of the glide.
    fn glide(&mut self) {
        if self.left == 0 {
            return;
        }
        self.left -= 1;
        let t = 1.0 - self.left as f32 / self.glide as f32;
        self.now = Derived::new(lerp(&self.from, &self.to, t), self.rate, self.longest);
    }

    /// The ring's length, frames: how long silent input can still echo.
    #[must_use]
    pub fn memory(&self) -> usize {
        self.ring_len
    }

    /// The loudest value the last [`Self::process`] left in its lines,
    /// loops and filters.
    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }

    /// Lets `frames` silent frames pass: the glide, the LFO and its
    /// smoothers move on frame by frame as [`Self::process`] moves them.
    pub fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.glide();
            self.clock.tick(&self.now);
        }
        let mask = self.ring_len.saturating_sub(1);
        self.at = self.at.wrapping_add(frames) & mask;
    }

    /// The input shelf on `x` ([ref], a trapezoidal SVF).
    #[inline(always)]
    fn shelve(&mut self, x: [f32; 2]) -> [f32; 2] {
        let [g, a, low, band] = self.now.shelf;
        let [s1l, s1r] = self.shelf[0];
        let [s2l, s2r] = self.shelf[1];
        let v1l = (s1l + g * (x[0] - s2l)) * a;
        let v1r = (s1r + g * (x[1] - s2r)) * a;
        let lpl = s2l + g * v1l;
        let lpr = s2r + g * v1r;
        self.shelf[0] = [flush(2.0 * v1l - s1l), flush(2.0 * v1r - s1r)];
        self.shelf[1] = [flush(s2l + 2.0 * g * v1l), flush(s2r + 2.0 * g * v1r)];
        [x[0] + low * lpl + band * v1l, x[1] + low * lpr + band * v1r]
    }

    /// Steady-state block processor (`self.left == 0`, `scan == 0.0`) running all
    /// 4 stereo voices in parallel in one 8-lane `__m256` AVX2+FMA register pack.
    #[allow(
        clippy::indexing_slicing,
        reason = "hot DSP loop over fixed-size per-channel/per-line arrays and span-sized buffers"
    )]
    #[inline(always)]
    fn process_steady_no_scan<const HAS_MIRROR: bool, const HAS_TZ: bool>(
        &mut self,
        io: &mut [[f32; 2]],
        written: &mut f32,
    ) {
        let d = self.now;
        let s = d.s;
        let [cos, sin] = d.cross;
        let [pc, ps] = d.pan;
        let one_minus_mirror = 1.0 - d.mirror;
        let pan_a = if HAS_MIRROR {
            [pc * one_minus_mirror, -ps * one_minus_mirror]
        } else {
            [pc, -ps]
        };
        let pan_b = [pc * d.mirror, ps * d.mirror];
        let total: f32 = d.level.iter().sum();
        let fixed_gain = d.wet / total.max(1e-12).sqrt();

        let base_m1 = d.base.map(|b| b - 1.0);
        let swing_scale = d.base.map(|b| d.depth * (b - FLOOR));
        let still_m1 = d.still.map(|st| st - 1.0);
        let fb_cos: [f32; 4] = std::array::from_fn(|v| s.polarity * d.feedback[v] * cos);
        let fb_sin: [f32; 4] = std::array::from_fn(|v| {
            let fg = s.polarity * d.feedback[v] * sin;
            if v % 2 == 0 { -fg } else { fg }
        });

        let mut feedback = [
            self.voices[0].feedback,
            self.voices[1].feedback,
            self.voices[2].feedback,
            self.voices[3].feedback,
        ];
        let mut smoother: [[[f32; 2]; 4]; 4] = std::array::from_fn(|v| {
            let [h0, h1, h2, h3, _] = self.voices[v].smoother;
            [h0, h1, h2, h3]
        });

        let [r0, r1, r2, r3] = &mut self.ring;
        let mut state = kontra_dsp_core::simd::fx::CombBankBlockState {
            ring0: r0,
            ring1: r1,
            ring2: r2,
            ring3: r3,
            ring_len: self.ring_len,
            at: &mut self.at,
            feedback: &mut feedback,
            smoother: &mut smoother,
            shelf: &mut self.shelf,
            phase: &mut self.clock.phase,
            lfo: &mut self.clock.lfo,
            lfo_pole: self.clock.lfo_pole,
            step: d.step,
            shelf_c: d.shelf,
            input_gain: d.input,
            fir: d.fir,
            base_m1,
            swing_scale,
            still_m1,
            fb_cos,
            fb_sin,
            level: d.level,
            pan_a,
            pan_b,
            polarity: s.polarity,
            thru_zero: s.thru_zero,
            fixed_gain,
            dry: 1.0 - s.mix,
        };
        let w =
            kontra_dsp_core::simd::fx::comb_bank_4voice_block::<HAS_MIRROR, HAS_TZ>(&mut state, io);
        *written = (*written).max(w);

        for v in 0..COMB_VOICES {
            self.voices[v].feedback = feedback[v];
            let [h0, h1, h2, h3] = smoother[v];
            self.voices[v].smoother = [h0, h1, h2, h3, [0.0; 2]];
        }
    }

    /// Steady-state block processor when `scan > 0.0`.
    #[inline(always)]
    fn process_steady_scan<const HAS_MIRROR: bool, const HAS_TZ: bool>(
        &mut self,
        io: &mut [[f32; 2]],
        written: &mut f32,
    ) {
        let mask = self.ring_len.saturating_sub(1);
        let max_back = self.ring_len.saturating_sub(3) as f32;
        let d = self.now;
        let s = d.s;
        let [outer, next, centre] = d.fir;
        let [cos, sin] = d.cross;
        let [pc, ps] = d.pan;
        let one_minus_mirror = 1.0 - d.mirror;
        let pan_a = if HAS_MIRROR {
            [pc * one_minus_mirror, -ps * one_minus_mirror]
        } else {
            [pc, -ps]
        };
        let pan_b = [pc * d.mirror, ps * d.mirror];
        let one_minus_scan = 1.0 - s.scan;
        let dry = 1.0 - s.mix;
        let mut local_written = *written;

        for frame in io {
            let lfo = self.clock.tick(&d);
            let x = *frame;
            let xf = self.shelve(x);
            let feed = scale(d.input, xf);
            self.at = self.at.wrapping_add(1) & mask;
            let at = self.at;
            let levels = self.clock.levels;
            let (mut sum, mut total) = ([0.0f32; 2], 0.0f32);

            let per_voice = d
                .base
                .iter()
                .zip(d.still)
                .zip(d.feedback)
                .zip(d.level)
                .zip(levels);
            for (v, ((((((&base, still), gain), d_level), scan), voice), line)) in per_voice
                .zip(self.voices.iter_mut())
                .zip(self.ring.iter_mut())
                .enumerate()
            {
                if mask >= line.len() {
                    continue;
                }
                let [h0, h1, h2, h3, _] = voice.smoother;
                let fresh = [
                    feed[0] + soft_clip(voice.feedback[0]),
                    feed[1] + soft_clip(voice.feedback[1]),
                ];
                voice.smoother = [fresh, h0, h1, h2, h3];
                let yl =
                    flush(outer * (fresh[0] + h3[0]) + next * (h0[0] + h2[0]) + centre * h1[0]);
                let yr =
                    flush(outer * (fresh[1] + h3[1]) + next * (h0[1] + h2[1]) + centre * h1[1]);
                local_written = local_written.max(yl.abs()).max(yr.abs());
                if let Some(slot) = line.get_mut(at) {
                    *slot = [yl, yr];
                }

                let level = s.scan * scan + one_minus_scan * d_level;
                let swing = d.depth * lfo * (base - FLOOR);
                let a = read_line(line, at, mask, max_back, base + swing - 1.0);
                let turn = if v % 2 == 0 { [cos, -sin] } else { [cos, sin] };
                let fb = rotate(turn, a).map(|y| flush(s.polarity * gain * y));
                voice.feedback = fb;
                if level == 0.0 {
                    continue;
                }
                let x0 = add(feed, fb);
                let t = if HAS_TZ {
                    let c = read_line(line, at, mask, max_back, still - 1.0);
                    add(x0, scale(s.thru_zero, add(scale(s.polarity, x0), c)))
                } else {
                    x0
                };
                let ya = rotate(pan_a, add(scale(s.polarity, a), t));
                let y = if HAS_MIRROR {
                    let b = read_line(line, at, mask, max_back, base - swing - 1.0);
                    let yb = rotate(pan_b, add(scale(s.polarity, b), t));
                    add(ya, yb)
                } else {
                    ya
                };
                sum = add(sum, scale(level, y));
                total += level;
            }

            let gain = d.wet / total.max(1e-12).sqrt();
            *frame = [gain * sum[0] + dry * x[0], gain * sum[1] + dry * x[1]];
        }
        *written = local_written;
    }

    /// Gliding block processor (`self.left > 0`).
    fn process_gliding(&mut self, io: &mut [[f32; 2]], written: &mut f32) {
        let mask = self.ring_len.saturating_sub(1);
        let max_back = self.ring_len.saturating_sub(3) as f32;
        let mut local_written = *written;

        for frame in io {
            self.glide();
            let lfo = self.clock.tick(&self.now);
            let d = self.now;
            let s = d.s;
            let x = *frame;
            let xf = self.shelve(x);
            let feed = scale(d.input, xf);
            self.at = self.at.wrapping_add(1) & mask;
            let at = self.at;
            let [outer, next, centre] = d.fir;
            let levels = self.clock.levels;
            let (mut sum, mut total) = ([0.0f32; 2], 0.0f32);
            let has_mirror = d.mirror != 0.0;
            let has_tz = s.thru_zero != 0.0;
            let [cos, sin] = d.cross;
            let [pc, ps] = d.pan;
            let one_minus_mirror = 1.0 - d.mirror;
            let one_minus_scan = 1.0 - s.scan;

            let per_voice = d
                .base
                .iter()
                .zip(d.still)
                .zip(d.feedback)
                .zip(d.level)
                .zip(levels);
            for (v, ((((((&base, still), gain), d_level), scan), voice), line)) in per_voice
                .zip(self.voices.iter_mut())
                .zip(self.ring.iter_mut())
                .enumerate()
            {
                if mask >= line.len() {
                    continue;
                }
                let [h0, h1, h2, h3, _] = voice.smoother;
                let fresh = [
                    feed[0] + soft_clip(voice.feedback[0]),
                    feed[1] + soft_clip(voice.feedback[1]),
                ];
                voice.smoother = [fresh, h0, h1, h2, h3];
                let yl =
                    flush(outer * (fresh[0] + h3[0]) + next * (h0[0] + h2[0]) + centre * h1[0]);
                let yr =
                    flush(outer * (fresh[1] + h3[1]) + next * (h0[1] + h2[1]) + centre * h1[1]);
                local_written = local_written.max(yl.abs()).max(yr.abs());
                if let Some(slot) = line.get_mut(at) {
                    *slot = [yl, yr];
                }

                let level = s.scan * scan + one_minus_scan * d_level;
                let swing = d.depth * lfo * (base - FLOOR);
                let a = read_line(line, at, mask, max_back, base + swing - 1.0);
                let turn = if v % 2 == 0 { [cos, -sin] } else { [cos, sin] };
                let fb = rotate(turn, a).map(|y| flush(s.polarity * gain * y));
                voice.feedback = fb;
                if level == 0.0 {
                    continue;
                }
                let x0 = add(feed, fb);
                let t = if has_tz {
                    let c = read_line(line, at, mask, max_back, still - 1.0);
                    add(x0, scale(s.thru_zero, add(scale(s.polarity, x0), c)))
                } else {
                    x0
                };
                let ya = rotate([pc, -ps], add(scale(s.polarity, a), t));
                let y = if has_mirror {
                    let b = read_line(line, at, mask, max_back, base - swing - 1.0);
                    let yb = rotate([pc, ps], add(scale(s.polarity, b), t));
                    add(scale(one_minus_mirror, ya), scale(d.mirror, yb))
                } else {
                    ya
                };
                sum = add(sum, scale(level, y));
                total += level;
            }

            let gain = d.wet / total.max(1e-12).sqrt();
            let dry = 1.0 - s.mix;
            *frame = [gain * sum[0] + dry * x[0], gain * sum[1] + dry * x[1]];
        }
        *written = local_written;
    }

    /// Replaces `io` with the output: the wet sum and the input's share.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let mut written = 0.0f32;
        let rest = if self.left > 0 {
            let split = io.len().min(self.left as usize);
            let (gliding, steady) = io.split_at_mut(split);
            self.process_gliding(gliding, &mut written);
            steady
        } else {
            io
        };

        if !rest.is_empty() {
            let has_mirror = self.now.mirror != 0.0;
            let has_tz = self.now.s.thru_zero != 0.0;
            if self.now.s.scan == 0.0 {
                match (has_mirror, has_tz) {
                    (false, false) => {
                        self.process_steady_no_scan::<false, false>(rest, &mut written)
                    }
                    (false, true) => self.process_steady_no_scan::<false, true>(rest, &mut written),
                    (true, false) => self.process_steady_no_scan::<true, false>(rest, &mut written),
                    (true, true) => self.process_steady_no_scan::<true, true>(rest, &mut written),
                }
            } else {
                match (has_mirror, has_tz) {
                    (false, false) => self.process_steady_scan::<false, false>(rest, &mut written),
                    (false, true) => self.process_steady_scan::<false, true>(rest, &mut written),
                    (true, false) => self.process_steady_scan::<true, false>(rest, &mut written),
                    (true, true) => self.process_steady_scan::<true, true>(rest, &mut written),
                }
            }
        }

        let held = self
            .voices
            .iter()
            .flat_map(|v| v.smoother.into_iter().chain([v.feedback]).flatten());
        let states = held.chain(self.shelf.into_iter().flatten());
        self.written = states.fold(written, |m, v| m.max(v.abs()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Voice 0 alone at `hz`, fed back at `feedback`, no swing, all wet.
    fn one(hz: f32, feedback: f32) -> CombSettings {
        CombSettings {
            root_hz: hz,
            ratio: [1.0; COMB_VOICES],
            detune: [1.0; COMB_VOICES],
            feedback,
            voices: 0.0,
            damping: 0.0,
            depth: 0.0,
            lfo_hz: 1.0,
            offset: 0.0,
            polarity: 1.0,
            thru_zero: 0.0,
            scan: 0.0,
            scan_depth: 0.0,
            scan_shape: ScanShape::Triangle,
            width: 0.0,
            mix: 1.0,
        }
    }

    #[test]
    fn echoes_are_a_loop_apart() {
        let mut bank = CombBank::new(one(400.0, 0.5), 48_000, 20.0);
        let mut io = vec![[0.0f32; 2]; 400];
        io[0] = [1.0, 0.0];
        bank.process(&mut io);
        let hits: Vec<usize> = (io.iter().enumerate())
            .filter(|(_, f)| f[0].abs() > 0.02)
            .map(|(n, _)| n)
            .collect();
        assert_eq!(hits, [0, 119, 239, 359]);
    }

    #[test]
    fn the_soft_clip_bounds_the_loop() {
        let mut bank = CombBank::new(one(400.0, 0.999), 48_000, 20.0);
        let mut io = vec![[10.0f32; 2]; 48_000];
        bank.process(&mut io);
        let loudest = io.iter().flatten().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(loudest.is_finite() && loudest < 20.0, "{loudest}");
        let last = io.last().map_or(0.0, |f| f[0].abs());
        assert!(last > 1.0, "{last}");
        assert!(soft_clip(1e6) <= 2.0 && soft_clip(-1e6) >= -2.0);
    }

    #[test]
    fn the_scan_window_fades_round_a_circle() {
        let side = (1.0f32 - 2.9 / 3.0).sqrt();
        let want = [1.0, side, 0.0, side];
        for at in [0.0, 4.0] {
            let got = window(at);
            assert!(
                got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-6),
                "{got:?}"
            );
        }
        let half = window(0.5);
        assert!(
            (half[0] - half[1]).abs() < 1e-6 && half[2] == 0.0,
            "{half:?}"
        );
    }
}
