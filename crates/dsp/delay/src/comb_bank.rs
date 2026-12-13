//! A bank of [`COMB_VOICES`] stereo combs on one input. Each voice is a
use std::f32::consts::{FRAC_PI_4, PI, SQRT_2};
pub const COMB_VOICES: usize = 4;
const VOICES: f32 = COMB_VOICES as f32;
const FLOOR: f32 = 3.0;
const SMOOTHER_DELAY: f32 = 2.0;
const LFO_SMOOTH_HZ: f32 = 4.0;
const SCAN_SMOOTH_HZ: f32 = 80.0;
const GLIDE_S: f32 = 0.015;
const SHELF_K: f32 = SQRT_2;
const SCAN_REACH: f32 = 3.0 / 2.9;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanShape {
    Triangle,
    SawUp,
    SawDown,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombSettings {
    pub root_hz: f32,
    pub ratio: [f32; COMB_VOICES],
    pub detune: [f32; COMB_VOICES],
    pub feedback: f32,
    pub voices: f32,
    pub damping: f32,
    pub depth: f32,
    pub lfo_hz: f32,
    pub offset: f32,
    pub polarity: f32,
    pub thru_zero: f32,
    pub scan: f32,
    pub scan_depth: f32,
    pub scan_shape: ScanShape,
    pub width: f32,
    pub mix: f32,
}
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
#[derive(Clone, Copy, Debug)]
struct Derived {
    s: CombSettings,
    base: [f32; COMB_VOICES],
    still: [f32; COMB_VOICES],
    feedback: [f32; COMB_VOICES],
    level: [f32; COMB_VOICES],
    input: f32,
    depth: f32,
    pan: [f32; 2],
    cross: [f32; 2],
    mirror: f32,
    fir: [f32; 3],
    shelf: [f32; 4],
    wet: f32,
    step: f64,
}
impl Derived {
    fn new(mut s: CombSettings, rate: f32, longest: f32) -> Self {
        use kontra_dsp_core::finite_clamp as fc;
        s.root_hz = fc(s.root_hz, 1.0, (0.45 * rate).max(1.0), 220.0);
        s.feedback = fc(s.feedback, 0.0, 0.999, 0.0);
        s.voices = fc(s.voices, 1.0, VOICES, 1.0);
        s.damping = fc(s.damping, 0.0, 1.0, 0.0);
        s.depth = fc(s.depth, 0.0, 1.0, 0.0);
        s.lfo_hz = fc(s.lfo_hz, 0.0, 100.0, 0.5);
        s.offset = fc(s.offset, -0.99, 4.0, 0.0);
        s.polarity = fc(s.polarity, -1.0, 1.0, 1.0);
        s.thru_zero = fc(s.thru_zero, 0.0, 1.0, 0.0);
        s.scan = fc(s.scan, 0.0, 1.0, 0.0);
        s.scan_depth = fc(s.scan_depth, 0.0, 1.0, 0.0);
        s.width = fc(s.width, 0.0, 1.0, 0.5);
        s.mix = fc(s.mix, 0.0, 1.0, 0.5);
        s.ratio = s.ratio.map(|r| fc(r, 0.05, 32.0, 1.0));
        s.detune = s.detune.map(|d| fc(d, 0.25, 4.0, 1.0));
        let mut base = [FLOOR; COMB_VOICES];
        let mut feedback = [0.0; COMB_VOICES];
        let per_voice = s.ratio.into_iter().zip(s.detune);
        for ((b, f), (ratio, detune)) in base.iter_mut().zip(&mut feedback).zip(per_voice) {
            let hz = (s.root_hz * ratio * detune).max(1.0);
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
fn sweep(s: &CombSettings, phase: f32) -> f32 {
    let shape = match s.scan_shape {
        ScanShape::Triangle => (VOICES - 1.0) * (1.0 - (1.0 - 2.0 * phase).abs()),
        ScanShape::SawUp => VOICES * phase,
        ScanShape::SawDown => VOICES * (1.0 - phase),
    };
    s.voices + s.scan_depth * shape
}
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
#[inline(always)]
fn soft_clip(x: f32) -> f32 {
    x / (1.0f32.algebraic_add(0.25f32.algebraic_mul(x.algebraic_mul(x)))).sqrt()
}
#[inline(always)]
fn rotate([c, s]: [f32; 2], x: [f32; 2]) -> [f32; 2] {
    [
        c.algebraic_mul(x[0]).algebraic_sub(s.algebraic_mul(x[1])),
        s.algebraic_mul(x[0]).algebraic_add(c.algebraic_mul(x[1])),
    ]
}
#[inline(always)]
fn add(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0].algebraic_add(b[0]), a[1].algebraic_add(b[1])]
}
#[inline(always)]
fn scale(k: f32, a: [f32; 2]) -> [f32; 2] {
    [k.algebraic_mul(a[0]), k.algebraic_mul(a[1])]
}
use kontra_dsp_core::flush_f32 as flush;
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
#[derive(Clone, Copy, Debug)]
struct Clock {
    phase: f64,
    lfo: f32,
    levels: [f32; COMB_VOICES],
    lfo_pole: f32,
    scan_pole: f32,
}
impl Clock {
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
#[derive(Clone, Copy, Debug)]
struct Voice {
    feedback: [f32; 2],
    smoother: [[f32; 2]; 5],
}
#[derive(Debug)]
pub struct CombBank {
    rate: f32,
    longest: f32,
    from: CombSettings,
    to: CombSettings,
    left: u32,
    glide: u32,
    now: Derived,
    ring: [Box<[[f32; 2]]>; COMB_VOICES],
    ring_len: usize,
    at: usize,
    voices: [Voice; COMB_VOICES],
    shelf: [[f32; 2]; 2],
    clock: Clock,
    written: f32,
}
impl CombBank {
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
    pub fn set(&mut self, s: CombSettings) {
        if s == self.to {
            return;
        }
        self.from = self.now.s;
        self.to = s;
        self.left = self.glide;
    }
    fn glide(&mut self) {
        if self.left == 0 {
            return;
        }
        self.left -= 1;
        let t = 1.0 - self.left as f32 / self.glide as f32;
        self.now = Derived::new(lerp(&self.from, &self.to, t), self.rate, self.longest);
    }
    #[must_use]
    pub fn memory(&self) -> usize {
        self.ring_len
    }
    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }
    pub fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.glide();
            self.clock.tick(&self.now);
        }
        let mask = self.ring_len.saturating_sub(1);
        self.at = self.at.wrapping_add(frames) & mask;
    }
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
