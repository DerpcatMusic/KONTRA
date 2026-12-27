//! 256-tap minimum-phase FIR speaker cabinet and room early-reflection simulator.
//!
//! Synthesizes genuine 256-tap minimum-phase speaker impulse responses per
//! enclosure model via real-cepstrum synthesis on stack arrays (zero heap
//! allocations on parameter updates or audio processing), convolved with the
//! SIMD 256-tap FIR kernel (`fir_head_256_block`) and paired with rate-invariant
//! low-frequency enclosure shelving and stereo early-reflection room air.
use kontra_dsp_core::{
    Biquad, DelayLine, Side, finite_clamp, flush_f32 as flush32, high_pass, math::db_to_gain_f32,
    peak, shelf, simd::reverb::fir_head_256_block,
};
use moose_dsp::fft::{Complex, RealFft};
use std::f32::consts::{PI, TAU};
/// Number of FIR taps in each speaker cabinet impulse response kernel.
pub const CABINET_FIR_TAPS: usize = 256;
const MAX_FIR_TAPS: usize = 1024;
const MAX_FIR_BLOCKS: usize = MAX_FIR_TAPS / CABINET_FIR_TAPS;
const CEPSTRUM_N: usize = 1024;
const FIR_CHUNK: usize = 64;
const MAX_AIR_MS: f32 = 35.0;
/// Physical settings for [`Cabinet`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CabinetSettings {
    /// Speaker/enclosure voicing index (`0..=11`).
    pub model: u8,
    /// Enclosure size scale (`0.0..=1.0`; larger shifts formants lower).
    pub size: f32,
    /// Room early-reflection mix (`0.0..=1.0`).
    pub air: f32,
    /// Low-shelf tone control in dB (`-18.0..=18.0`).
    pub bass_db: f32,
    /// High-shelf tone control in dB (`-18.0..=18.0`).
    pub treble_db: f32,
}
/// Speaker enclosure acoustic profiles:
/// `[hp_hz, body_hz, body_db, body_q, cone_hz, cone_db, cone_q, lp_hz, trim_db,
///   breakup_hz, breakup_db, breakup_q]`.
const PROFILES: [[f32; 12]; 12] = [
    [
        68.0, 235.0, 5.25, 1.1, 3600.0, 3.2, 1.3, 4870.0, -6.9, 1480.0, -0.6, 3.4,
    ],
    [
        65.0, 190.0, 4.5, 1.2, 2700.0, 4.2, 1.5, 4900.0, -4.5, 1180.0, -1.8, 3.1,
    ],
    [
        60.0, 225.0, 5.2, 1.2, 3400.0, 3.2, 1.3, 3750.0, -2.5, 1620.0, -2.2, 3.5,
    ],
    [
        58.0, 145.0, 4.5, 1.4, 2800.0, 4.5, 1.8, 5200.0, -3.5, 960.0, -2.4, 3.2,
    ],
    [
        78.0, 195.0, 3.5, 1.1, 3100.0, 4.0, 1.5, 5500.0, -4.0, 1340.0, -1.6, 3.0,
    ],
    [
        95.0, 240.0, 4.0, 1.3, 2400.0, 3.2, 1.6, 4400.0, -4.5, 1080.0, -2.0, 3.3,
    ],
    [
        120.0, 260.0, 4.5, 1.5, 1850.0, 3.8, 1.8, 3900.0, -4.5, 860.0, -2.6, 3.5,
    ],
    [
        62.0, 165.0, 2.8, 1.1, 3400.0, 2.5, 1.2, 6200.0, -3.5, 1740.0, -1.4, 2.8,
    ],
    [
        60.0, 140.0, 5.5, 1.3, 1500.0, -3.5, 1.3, 4500.0, -3.5, 820.0, -2.0, 3.0,
    ],
    [
        35.0, 100.0, 3.2, 1.0, 2000.0, -18.5, 2.6, 19_000.0, -2.6, 3100.0, -0.5, 3.4,
    ],
    [
        45.0, 110.0, 4.5, 1.2, 1800.0, 3.0, 1.4, 4500.0, -3.5, 780.0, -2.1, 3.0,
    ],
    [
        38.0, 90.0, 5.5, 1.3, 1250.0, 2.8, 1.5, 4100.0, -3.0, 640.0, -2.3, 3.2,
    ],
];
/// Secondary speaker surround-notch / dust-cap resonance poles per enclosure
/// model: `[hz, db, q]`. Models each driver's upper-mid cone dispersion dip
/// or dust-cap chime independently of the primary voice-coil cone peak.
const SURROUND_MODES: [[f32; 3]; 12] = [
    [2550.0, 0.2, 2.8],  // 0: calibrated baseline 1x12 / reference cab
    [2100.0, -3.2, 2.6], // 1: open-back vintage combo surround notch
    [2850.0, -2.8, 2.9], // 2: closed-back 4x12 upper-mid dip
    [2350.0, 2.4, 2.5],  // 3: modern 4x12 aggressive upper-mid bite
    [3950.0, 3.0, 2.4],  // 4: chimey alnico 2x12 dust-cap bell
    [1750.0, 2.6, 2.2],  // 5: compact 1x10 / studio combo focus
    [1350.0, 3.2, 2.1],  // 6: small vintage tweed nasal bark
    [4300.0, 2.2, 2.6],  // 7: wide-range clean combo top sparkle
    [1080.0, -3.4, 2.4], // 8: dark jazz / warm baffle scoop
    [4100.0, 0.3, 2.8],  // 9: calibrated rotary / tweeter horn profile
    [1250.0, -2.6, 2.3], // 10: 4x10 ported bass cab mid scoop
    [920.0, 2.2, 2.0],   // 11: 1x15 / 8x10 deep bass enclosure punch
];
/// Near-field cabinet baffle diffraction and back-wave reflection tables per
/// enclosure geometry class: `(delay_ms, [left_gain, right_gain])`.
/// - Class 0 (open-back combos): deeper rear-wave comb + wider stereo image
/// - Class 1 (closed-back 4x12 stacks): tight, punchy baffle-edge diffraction
/// - Class 2 (compact combos / horn): short baffle path, faster reflections
/// - Class 3 (large bass cabs): longer cabinet path + floor-coupling bounce
const ENCLOSURE_DIFFRACTION: [[(f32, [f32; 2]); 4]; 4] = [
    [
        (0.78, [0.13, 0.07]),
        (1.65, [-0.11, 0.12]),
        (2.85, [0.08, -0.09]),
        (4.10, [-0.06, 0.07]),
    ],
    [
        (0.65, [0.11, 0.08]),
        (1.35, [-0.08, 0.10]),
        (2.40, [0.06, -0.07]),
        (3.75, [-0.05, 0.05]),
    ],
    [
        (0.42, [0.10, 0.09]),
        (0.95, [-0.09, 0.08]),
        (1.78, [0.07, -0.06]),
        (2.90, [-0.04, 0.05]),
    ],
    [
        (0.92, [0.12, 0.10]),
        (1.95, [-0.07, 0.09]),
        (3.25, [0.07, -0.06]),
        (4.60, [-0.05, 0.04]),
    ],
];
#[inline]
const fn enclosure_class(model_idx: usize) -> usize {
    match model_idx {
        0 | 1 | 4 | 7 => 0,
        2 | 3 => 1,
        5 | 6 | 8 | 9 => 2,
        _ => 3,
    }
}
/// Room early-reflection stereo tap times (ms) and gains `[left_gain, right_gain]`.
const AIR_TAPS: [(f32, [f32; 2]); 6] = [
    (4.3, [0.32, 0.14]),
    (7.9, [0.16, 0.30]),
    (12.7, [-0.24, 0.18]),
    (18.1, [0.15, -0.22]),
    (24.3, [-0.16, -0.12]),
    (31.1, [0.11, -0.14]),
];
/// Squared magnitude response of a biquad `(b0, b1, b2, a1, a2)` at normalized
/// angular frequency `w` (`0..=PI`).
#[inline]
fn eval_biquad_mag_sq(b: [f32; 3], a: [f32; 2], cos_w: f32, cos_2w: f32) -> f32 {
    let num = b[0] * b[0]
        + b[1] * b[1]
        + b[2] * b[2]
        + 2.0 * (b[0] * b[1] + b[1] * b[2]) * cos_w
        + 2.0 * b[0] * b[2] * cos_2w;
    let den =
        1.0 + a[0] * a[0] + a[1] * a[1] + 2.0 * (a[0] + a[0] * a[1]) * cos_w + 2.0 * a[1] * cos_2w;
    (num / den.max(1e-12)).max(1e-12)
}
#[inline]
fn coeff_lp(hz: f32, q: f32, rate: f32) -> ([f32; 3], [f32; 2]) {
    let w0 = TAU * (hz.clamp(20.0, rate * 0.45) / rate);
    let (s, c) = w0.sin_cos();
    let alpha = s / (2.0 * q.max(0.1));
    let a0 = 1.0 + alpha;
    (
        [(1.0 - c) * 0.5 / a0, (1.0 - c) / a0, (1.0 - c) * 0.5 / a0],
        [-2.0 * c / a0, (1.0 - alpha) / a0],
    )
}
#[inline]
fn coeff_peak(hz: f32, q: f32, db: f32, rate: f32) -> ([f32; 3], [f32; 2]) {
    let a = db_to_gain_f32(db * 0.5);
    let w0 = TAU * (hz.clamp(20.0, rate * 0.45) / rate);
    let (s, c) = w0.sin_cos();
    let alpha = s / (2.0 * q.max(0.1));
    let a0 = 1.0 + alpha / a;
    (
        [
            (1.0 + alpha * a) / a0,
            -2.0 * c / a0,
            (1.0 - alpha * a) / a0,
        ],
        [-2.0 * c / a0, (1.0 - alpha / a) / a0],
    )
}
#[inline]
fn coeff_high_shelf(hz: f32, db: f32, slope: f32, rate: f32) -> ([f32; 3], [f32; 2]) {
    let a = db_to_gain_f32(db * 0.5);
    let w0 = TAU * (hz.clamp(20.0, rate * 0.45) / rate);
    let (s, c) = w0.sin_cos();
    let alpha = 0.5 * s * ((a + 1.0 / a) * (1.0 / slope - 1.0) + 2.0).max(0.0).sqrt();
    let t = 2.0 * a.sqrt() * alpha;
    let a0 = (a + 1.0) - (a - 1.0) * c + t;
    (
        [
            a * ((a + 1.0) + (a - 1.0) * c + t) / a0,
            -2.0 * a * ((a - 1.0) + (a + 1.0) * c) / a0,
            a * ((a + 1.0) + (a - 1.0) * c - t) / a0,
        ],
        [
            2.0 * ((a - 1.0) - (a + 1.0) * c) / a0,
            ((a + 1.0) - (a - 1.0) * c - t) / a0,
        ],
    )
}
/// 256-tap FIR speaker cabinet simulator with room early reflections.
#[derive(Clone, Debug)]
pub struct Cabinet {
    s: CabinetSettings,
    rate: u32,
    mic_distance: f32,
    off_axis: f32,
    /// Rate-invariant low-frequency enclosure filters: `[hp, body_resonance, bass_shelf]`.
    low_filters: [Biquad; 3],
    fir_len: usize,
    fir_blocks: usize,
    ir_l: [f32; MAX_FIR_TAPS],
    ir_r: [f32; MAX_FIR_TAPS],
    ir_l_rev: [[f32; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
    ir_r_rev: [[f32; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
    prev_ir_l_rev: [[f32; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
    prev_ir_r_rev: [[f32; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
    xfade_left: u32,
    xfade_total: u32,
    hist_l: [f32; MAX_FIR_TAPS + FIR_CHUNK],
    hist_r: [f32; MAX_FIR_TAPS + FIR_CHUNK],
    ring: DelayLine,
    tap_offsets: [usize; 6],
    air_lp: [f32; 2],
    air_cur: f32,
    air_damp: f32,
    smooth: f32,
    fft: RealFft<f32>,
}
impl Cabinet {
    #[must_use]
    pub fn new(s: CabinetSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let frames = ((MAX_AIR_MS * 0.001 * rate as f32) as usize).max(64) + 8;
        let tap_offsets =
            AIR_TAPS.map(|(ms, _)| ((ms * 0.001 * rate as f32) as usize).clamp(1, frames - 1));
        let fir_len = ((CABINET_FIR_TAPS * rate as usize).div_ceil(48_000))
            .clamp(CABINET_FIR_TAPS, MAX_FIR_TAPS);
        let fir_blocks = fir_len.div_ceil(CABINET_FIR_TAPS);
        let air_damp = if rate == 48_000 {
            0.35
        } else {
            1.0 - (1.0 - 0.35f32).powf(48_000.0 / rate as f32)
        };
        let xfade_total = ((rate as f32 * 0.0015).round() as u32).clamp(32, 128);
        let mut cab = Self {
            s,
            rate,
            mic_distance: 0.0,
            off_axis: 0.0,
            low_filters: std::array::from_fn(|_| high_pass(75.0, 0.707, rate)),
            fir_len,
            fir_blocks,
            ir_l: [0.0; MAX_FIR_TAPS],
            ir_r: [0.0; MAX_FIR_TAPS],
            ir_l_rev: [[0.0; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
            ir_r_rev: [[0.0; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
            prev_ir_l_rev: [[0.0; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
            prev_ir_r_rev: [[0.0; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS],
            xfade_left: 0,
            xfade_total,
            hist_l: [0.0; MAX_FIR_TAPS + FIR_CHUNK],
            hist_r: [0.0; MAX_FIR_TAPS + FIR_CHUNK],
            ring: DelayLine::new(frames),
            tap_offsets,
            air_lp: [0.0; 2],
            air_cur: finite_clamp(s.air, 0.0, 1.0, 0.25),
            air_damp,
            smooth: 1.0 - (-1.0 / (0.010 * rate as f32)).exp(),
            fft: RealFft::new(CEPSTRUM_N),
        };
        cab.retune_low(s);
        cab.retune_fir(s, false);
        cab.prev_ir_l_rev = cab.ir_l_rev;
        cab.prev_ir_r_rev = cab.ir_r_rev;
        cab
    }
    pub fn set(&mut self, s: CabinetSettings) {
        let prev = self.s;
        if prev == s {
            return;
        }
        self.s = s;
        self.retune_low(s);
        // `bass_db` only drives `low_filters[2]` — skip the 3x 1024-pt cepstral
        // FIR synthesis whenever only bass changed.
        let fir_changed = prev.model != s.model
            || (prev.size - s.size).abs() > 1e-6
            || (prev.treble_db - s.treble_db).abs() > 1e-6
            || (prev.air - s.air).abs() > 1e-6;
        if fir_changed {
            self.retune_fir(s, true);
        }
    }
    /// Sets virtual microphone distance (`0.0` = close-miked on grill, `1.0` = far room mic).
    ///
    /// Extension API for hosts/UIs exposing virtual mic placement beyond the
    /// standard 5-parameter cabinet panel.
    pub fn set_mic_distance(&mut self, distance: f32) {
        let d = finite_clamp(distance, 0.0, 1.0, 0.0);
        if (self.mic_distance - d).abs() > 1e-6 {
            self.mic_distance = d;
            self.retune_low(self.s);
            self.retune_fir(self.s, true);
        }
    }
    /// Sets virtual microphone off-axis angle (`0.0` = on-axis cap, `1.0` = off-axis cone edge).
    ///
    /// Extension API for hosts/UIs exposing virtual mic angle beyond the
    /// standard 5-parameter cabinet panel.
    pub fn set_off_axis(&mut self, off_axis: f32) {
        let a = finite_clamp(off_axis, 0.0, 1.0, 0.0);
        if (self.off_axis - a).abs() > 1e-6 {
            self.off_axis = a;
            self.retune_fir(self.s, true);
        }
    }
    /// Returns the active rate-scaled stereo FIR speaker cabinet impulse responses `(left, right)`.
    #[must_use]
    pub fn impulse_response(&self) -> (&[f32], &[f32]) {
        (
            self.ir_l.get(..self.fir_len).unwrap_or(&self.ir_l),
            self.ir_r.get(..self.fir_len).unwrap_or(&self.ir_r),
        )
    }
    pub fn reset(&mut self) {
        for f in &mut self.low_filters {
            f.reset();
        }
        self.hist_l.fill(0.0);
        self.hist_r.fill(0.0);
        self.ring.reset();
        self.air_lp = [0.0; 2];
        self.air_cur = finite_clamp(self.s.air, 0.0, 1.0, 0.25);
        self.xfade_left = 0;
        self.prev_ir_l_rev = self.ir_l_rev;
        self.prev_ir_r_rev = self.ir_r_rev;
    }
    fn retune_low(&mut self, s: CabinetSettings) {
        let idx = usize::from(s.model) % PROFILES.len();
        let [hp_hz, body_hz, body_db, body_q, ..] =
            PROFILES.get(idx).copied().unwrap_or(PROFILES[0]);
        let scale = (0.85 * (0.5 - finite_clamp(s.size, 0.0, 1.0, 0.5))).exp2();
        let (r, prox_db) = (self.rate, -3.0 * self.mic_distance);
        let bass = (finite_clamp(s.bass_db, -18.0, 18.0, 0.0) + prox_db).clamp(-18.0, 18.0);
        let next_low = [
            high_pass(hp_hz * scale, 0.707, r),
            peak(body_hz * scale, body_q, body_db + prox_db * 0.5, r),
            shelf(320.0, bass, 0.65, Side::Low, r),
        ];
        for (dst, src) in self.low_filters.iter_mut().zip(&next_low) {
            dst.retune(src);
        }
    }
    fn retune_fir(&mut self, s: CabinetSettings, crossfade: bool) {
        let idx = usize::from(s.model) % PROFILES.len();
        let [_, _, _, _, c_hz, c_db, c_q, lp_hz, trim_db, b_hz, b_db, b_q] =
            PROFILES.get(idx).copied().unwrap_or(PROFILES[0]);
        let scale = (0.85 * (0.5 - finite_clamp(s.size, 0.0, 1.0, 0.5))).exp2();
        let rf = self.rate as f32;
        if crossfade {
            (self.prev_ir_l_rev, self.prev_ir_r_rev, self.xfade_left) =
                (self.ir_l_rev, self.ir_r_rev, self.xfade_total);
        }
        let axis_lp_scale = (1.0 - 0.42 * self.off_axis) * (1.0 - 0.18 * self.mic_distance);
        let eff_lp = (lp_hz * scale * axis_lp_scale).max(800.0);
        let treble_db = finite_clamp(s.treble_db, -18.0, 18.0, 0.0);
        let [s_hz, s_db, s_q] = SURROUND_MODES
            .get(idx)
            .copied()
            .unwrap_or(SURROUND_MODES[0]);
        let off_axis_notch_hz = (2900.0 * scale * (1.0 - 0.30 * self.off_axis)).max(600.0);
        let off_axis_notch_db = -5.5 * self.off_axis;
        let sections = [
            coeff_peak(c_hz * scale, c_q, c_db, rf),
            coeff_peak(b_hz * scale, b_q, b_db, rf),
            coeff_peak(s_hz * scale, s_q, s_db, rf),
            coeff_peak(off_axis_notch_hz, 2.2, off_axis_notch_db, rf),
            coeff_lp(eff_lp, 0.85, rf),
            coeff_lp(eff_lp * 1.18, 0.707, rf),
            coeff_high_shelf(5200.0, if idx == 9 { 11.2 } else { 0.0 }, 0.7, rf),
            coeff_high_shelf(1450.0, treble_db, 0.65, rf),
        ];
        let trim_sq = db_to_gain_f32(trim_db).powi(2);
        const HALF: usize = CEPSTRUM_N / 2;
        let mut time = [0.0f32; CEPSTRUM_N];
        let mut bins = [Complex::new(0.0f32, 0.0); HALF + 1];
        for (k, bin) in bins.iter_mut().enumerate() {
            let cos_w = (TAU * k as f32 / CEPSTRUM_N as f32).cos();
            let cos_2w = 2.0 * cos_w * cos_w - 1.0;
            let m2 = sections.iter().fold(trim_sq, |acc, &(b, a)| {
                acc * eval_biquad_mag_sq(b, a, cos_w, cos_2w)
            });
            bin.re = 0.5 * m2.max(1e-12).ln();
        }
        // Folding the cepstrum onto its first half gives the phase of the minimum-phase filter.
        self.fft.inverse(&mut bins, &mut time);
        time.iter_mut().take(HALF).skip(1).for_each(|v| *v *= 2.0);
        time.iter_mut().skip(HALF + 1).for_each(|v| *v = 0.0);
        self.fft.forward(&mut time, &mut bins);
        for bin in &mut bins {
            let (sin, cos) = bin.im.sin_cos();
            *bin = Complex::new(cos, sin) * bin.re.clamp(-24.0, 24.0).exp();
        }
        self.fft.inverse(&mut bins, &mut time);
        let (cone_len, mut base) = (self.fir_len.min(512), [0.0f32; 512]);
        let taper = (cone_len / 8).max(32);
        if let (Some(dst), Some(src)) = (base.get_mut(..cone_len), time.get(..cone_len)) {
            dst.copy_from_slice(src);
        }
        if let Some(tail) = base.get_mut(cone_len - taper..cone_len) {
            for (i, v) in tail.iter_mut().enumerate() {
                *v *= 0.5 * (1.0 + (PI * (i + 1) as f32 / (taper + 1) as f32).cos());
            }
        }
        let cone = base.get(..cone_len).unwrap_or(&base);
        for ir in [&mut self.ir_l, &mut self.ir_r] {
            ir.fill(0.0);
            if let Some(dst) = ir.get_mut(..cone_len) {
                dst.copy_from_slice(cone);
            }
        }
        let box_mix =
            (0.35 * finite_clamp(s.air, 0.0, 1.0, 0.25) + 0.65 * self.mic_distance).clamp(0.0, 1.0);
        if box_mix > 1e-4 {
            let taps = ENCLOSURE_DIFFRACTION
                .get(enclosure_class(idx))
                .unwrap_or(&ENCLOSURE_DIFFRACTION[0]);
            for &(ms, [gl, gr]) in taps {
                let d = ((ms * 0.001 * rf).round() as usize).clamp(4, self.fir_len - 2);
                if let (Some(dl_s), Some(dr_s)) = (
                    self.ir_l.get_mut(d..self.fir_len),
                    self.ir_r.get_mut(d..self.fir_len),
                ) {
                    for ((dl, dr), &src) in dl_s.iter_mut().zip(dr_s.iter_mut()).zip(cone) {
                        *dl += src * (gl * box_mix);
                        *dr += src * (gr * box_mix);
                    }
                }
            }
        }
        self.ir_l_rev = [[0.0; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS];
        self.ir_r_rev = [[0.0; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS];
        let pad_len = self.fir_blocks * CABINET_FIR_TAPS;
        let (rev_l, rev_r) = (
            self.ir_l_rev.as_flattened_mut(),
            self.ir_r_rev.as_flattened_mut(),
        );
        for (j, (rl, rr)) in rev_l.iter_mut().zip(rev_r).take(pad_len).enumerate() {
            let m = pad_len - 1 - j;
            (*rl, *rr) = (
                self.ir_l.get(m).copied().unwrap_or(0.0),
                self.ir_r.get(m).copied().unwrap_or(0.0),
            );
        }
    }
    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        for f in &mut self.low_filters {
            f.process(io);
        }
        let (blocks, hist_pad) = (self.fir_blocks, self.fir_blocks * CABINET_FIR_TAPS - 1);
        let air_tgt =
            (finite_clamp(self.s.air, 0.0, 1.0, 0.25) + 0.35 * self.mic_distance).clamp(0.0, 1.0);
        let (smooth, damp) = (self.smooth, self.air_damp);
        let (mut out_l, mut out_r) = ([0.0f32; FIR_CHUNK], [0.0f32; FIR_CHUNK]);
        let (mut prev_l, mut prev_r) = ([0.0f32; FIR_CHUNK], [0.0f32; FIR_CHUNK]);
        let eval_fir =
            |hist: &[f32], rev: &[[f32; CABINET_FIR_TAPS]; MAX_FIR_BLOCKS], out: &mut [f32]| {
                let (n, mut tmp) = (out.len(), [0.0f32; FIR_CHUNK]);
                out.fill(0.0);
                for (b, kernel) in rev.iter().take(blocks).enumerate() {
                    let off = b * CABINET_FIR_TAPS;
                    if let (Some(hin), Some(tout)) = (
                        hist.get(off..off + CABINET_FIR_TAPS - 1 + n),
                        tmp.get_mut(..n),
                    ) {
                        if b == 0 {
                            fir_head_256_block(hin, kernel, out);
                        } else {
                            fir_head_256_block(hin, kernel, tout);
                            out.iter_mut().zip(tout.iter()).for_each(|(d, &s)| *d += s);
                        }
                    }
                }
            };
        for chunk in io.chunks_mut(FIR_CHUNK) {
            let n = chunk.len();
            if let (Some(dl), Some(dr)) = (
                self.hist_l.get_mut(hist_pad..hist_pad + n),
                self.hist_r.get_mut(hist_pad..hist_pad + n),
            ) {
                for ((hl, hr), &[l, r]) in dl.iter_mut().zip(dr.iter_mut()).zip(chunk.iter()) {
                    (*hl, *hr) = (l, r);
                }
            }
            if let (Some(hl), Some(hr), Some(ol), Some(or)) = (
                self.hist_l.get(..hist_pad + n),
                self.hist_r.get(..hist_pad + n),
                out_l.get_mut(..n),
                out_r.get_mut(..n),
            ) {
                eval_fir(hl, &self.ir_l_rev, ol);
                eval_fir(hr, &self.ir_r_rev, or);
                if self.xfade_left > 0
                    && let (Some(pl), Some(pr)) = (prev_l.get_mut(..n), prev_r.get_mut(..n))
                {
                    eval_fir(hl, &self.prev_ir_l_rev, pl);
                    eval_fir(hr, &self.prev_ir_r_rev, pr);
                    let inv = 1.0 / self.xfade_total.max(1) as f32;
                    for ((l, r), (&lp, &rp)) in ol
                        .iter_mut()
                        .zip(or.iter_mut())
                        .zip(pl.iter().zip(pr.iter()))
                    {
                        if self.xfade_left > 0 {
                            let a = self.xfade_left as f32 * inv;
                            (*l, *r) = (*l * (1.0 - a) + lp * a, *r * (1.0 - a) + rp * a);
                            self.xfade_left -= 1;
                        }
                    }
                }
            }
            self.hist_l.copy_within(n..n + hist_pad, 0);
            self.hist_r.copy_within(n..n + hist_pad, 0);
            for ((frame, &l), &r) in chunk.iter_mut().zip(&out_l).zip(&out_r) {
                self.air_cur += (air_tgt - self.air_cur) * smooth;
                self.ring.push(0.5 * (l + r));
                if self.air_cur > 1e-5 {
                    let mut er = [0.0f32; 2];
                    for (&off, &(_, g)) in self.tap_offsets.iter().zip(&AIR_TAPS) {
                        let tap = self.ring.read_int(off);
                        er[0] = er[0].algebraic_add(tap.algebraic_mul(g[0]));
                        er[1] = er[1].algebraic_add(tap.algebraic_mul(g[1]));
                    }
                    self.air_lp[0] =
                        self.air_lp[0].algebraic_add((er[0] - self.air_lp[0]).algebraic_mul(damp));
                    self.air_lp[1] =
                        self.air_lp[1].algebraic_add((er[1] - self.air_lp[1]).algebraic_mul(damp));
                    let wet = 0.65 * self.air_cur;
                    *frame = [
                        l.algebraic_add(wet.algebraic_mul(self.air_lp[0])),
                        r.algebraic_add(wet.algebraic_mul(self.air_lp[1])),
                    ];
                } else {
                    *frame = [l, r];
                }
            }
        }
        self.air_lp = [flush32(self.air_lp[0]), flush32(self.air_lp[1])];
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cabinet_models_and_air_shape_spectrum_cleanly() {
        let mut cab = Cabinet::new(
            CabinetSettings {
                model: 2,
                size: 0.5,
                air: 0.5,
                bass_db: 0.0,
                treble_db: 0.0,
            },
            48_000,
        );
        let (ir_l, ir_r) = cab.impulse_response();
        assert_eq!(ir_l.len(), 256);
        assert!(ir_l.iter().all(|v| v.is_finite()));
        assert!(ir_l.iter().skip(64).any(|v| v.abs() > 1e-6));
        assert!(
            ir_l.iter()
                .zip(ir_r.iter())
                .any(|(a, b)| (a - b).abs() > 1e-4),
            "air > 0 should produce stereo near-field diffraction inside 256-tap FIR"
        );

        let mut io = vec![[0.0f32; 2]; 2048];
        io[0] = [1.0, 1.0];
        cab.process(&mut io);
        assert!(io.iter().flatten().all(|v| v.is_finite()));
        let tail: f32 = io[400..1600].iter().map(|[l, r]| l.abs() + r.abs()).sum();
        assert!(tail > 0.05, "expected cabinet air reflections, got {tail}");
    }

    #[test]
    fn type0_and_type9_match_measured_spectral_targets() {
        let measure_db = |s: CabinetSettings, hz: f64| -> f64 {
            let mut cab = Cabinet::new(s, 48_000);
            let n = 24_000usize;
            let mut io: Vec<[f32; 2]> = (0..n)
                .map(|i| [0.2 * (std::f64::consts::TAU * hz * i as f64 / 48_000.0).sin() as f32; 2])
                .collect();
            let in_pow: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
            cab.process(&mut io);
            let out_pow: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
            10.0 * (out_pow / in_pow.max(1e-30)).log10()
        };
        let t0 = CabinetSettings {
            model: 0,
            size: 0.5,
            air: 0.0,
            bass_db: 0.0,
            treble_db: 0.0,
        };
        let g250 = measure_db(t0, 250.0);
        let g1k = measure_db(t0, 1000.0);
        let g8k = measure_db(t0, 8000.0);
        assert!((g250 - (-1.77)).abs() < 0.35, "g250={g250:.2}");
        assert!((g1k - (-6.45)).abs() < 0.35, "g1k={g1k:.2}");
        assert!((g8k - (-23.29)).abs() < 0.5, "g8k={g8k:.2}");

        let t9 = CabinetSettings {
            model: 9,
            size: 0.5,
            air: 0.0,
            bass_db: 0.0,
            treble_db: 0.0,
        };
        let t9_2k = measure_db(t9, 2000.0);
        let t9_12k = measure_db(t9, 12_000.0);
        assert!((t9_2k - (-21.0)).abs() < 1.0, "t9_2k={t9_2k:.2}");
        assert!((t9_12k - 8.6).abs() < 1.0, "t9_12k={t9_12k:.2}");

        let bass_up = measure_db(
            CabinetSettings {
                bass_db: 18.0,
                ..t0
            },
            100.0,
        ) - measure_db(t0, 100.0);
        let treb_up = measure_db(
            CabinetSettings {
                treble_db: 18.0,
                ..t0
            },
            4000.0,
        ) - measure_db(t0, 4000.0);
        assert!((bass_up - 16.0).abs() < 1.5, "bass_up={bass_up:.2}");
        assert!((treb_up - 15.0).abs() < 1.5, "treb_up={treb_up:.2}");
    }

    #[test]
    fn mic_distance_and_off_axis_reshape_256_tap_fir() {
        let s = CabinetSettings {
            model: 3,
            size: 0.5,
            air: 0.0,
            bass_db: 0.0,
            treble_db: 0.0,
        };
        let close_on = Cabinet::new(s, 48_000);
        let mut far_off = Cabinet::new(s, 48_000);
        far_off.set_mic_distance(0.8);
        far_off.set_off_axis(0.9);
        let (ir_a, _) = close_on.impulse_response();
        let (ir_b, _) = far_off.impulse_response();
        let diff: f32 = ir_a
            .iter()
            .zip(ir_b.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(
            diff > 0.05,
            "expected distinct 256-tap FIR kernels, diff={diff}"
        );
    }

    #[test]
    fn bass_only_skips_fir_resynthesis_and_model_switch_crossfades() {
        let rate = 48_000;
        let mut cab = Cabinet::new(
            CabinetSettings {
                model: 0,
                size: 0.5,
                air: 0.2,
                treble_db: 0.0,
                bass_db: 0.0,
            },
            rate,
        );
        let ir_before = cab.impulse_response().0.to_vec();
        cab.set(CabinetSettings {
            model: 0,
            size: 0.5,
            air: 0.2,
            treble_db: 0.0,
            bass_db: 9.0,
        });
        assert_eq!(
            ir_before.as_slice(),
            cab.impulse_response().0,
            "bass_db-only update must not alter or resynthesize the 256-tap FIR"
        );
        assert_eq!(cab.xfade_left, 0);

        let mut block1: Vec<[f32; 2]> = (0..1024)
            .map(|i| {
                let s = 0.5 * (TAU * 300.0 * i as f32 / rate as f32).sin();
                [s, s]
            })
            .collect();
        cab.process(&mut block1);
        let last_before = block1[1023][0];

        cab.set(CabinetSettings {
            model: 9,
            size: 0.5,
            air: 0.2,
            treble_db: 6.0,
            bass_db: 9.0,
        });
        assert!(cab.xfade_left > 0, "FIR model swap must arm crossfade");
        let mut block2: Vec<[f32; 2]> = (1024..1536)
            .map(|i| {
                let s = 0.5 * (TAU * 300.0 * i as f32 / rate as f32).sin();
                [s, s]
            })
            .collect();
        cab.process(&mut block2);
        let boundary_jump = (block2[0][0] - last_before).abs();
        assert!(
            boundary_jump < 0.08,
            "Cabinet FIR model swap must crossfade smoothly without step click: jump={boundary_jump:.4}"
        );
        assert_eq!(cab.xfade_left, 0);
    }

    #[test]
    fn cabinet_192khz_preserves_late_box_diffraction_taps_past_256() {
        let cab = Cabinet::new(
            CabinetSettings {
                model: 2,
                size: 0.5,
                air: 0.8,
                bass_db: 0.0,
                treble_db: 0.0,
            },
            192_000,
        );
        let (ir_l, ir_r) = cab.impulse_response();
        assert_eq!(ir_l.len(), 1024);
        let late_stereo_diff: f32 = ir_l[680..850]
            .iter()
            .zip(&ir_r[680..850])
            .map(|(l, r)| (l - r).abs())
            .sum();
        assert!(
            late_stereo_diff > 1e-3,
            "3.75 ms box diffraction (~tap 720 at 192 kHz) must not truncate at tap 254: {late_stereo_diff}"
        );
    }

    #[test]
    fn all_12_cabinet_models_and_mic_positions_are_distinct_and_match_f64_oracle() {
        let rate = 48_000u32;
        let rf = f64::from(rate);
        // Independent f64 DFT magnitude of a cabinet's synthesized 256-tap FIR kernel.
        let fir_mag_db = |ir: &[f32], hz: f64| -> f64 {
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (n, &h) in ir.iter().enumerate() {
                let w = std::f64::consts::TAU * hz * n as f64 / rf;
                re += f64::from(h) * w.cos();
                im -= f64::from(h) * w.sin();
            }
            20.0 * re.hypot(im).max(1e-12).log10()
        };
        // Differential f64 oracle: cascaded RBJ biquad magnitude at frequency `hz`.
        let eval_biquad_f64 = |b: [f32; 3], a: [f32; 2], hz: f64| -> f64 {
            let w = std::f64::consts::TAU * hz / rf;
            let (cw, c2w) = (w.cos(), (2.0 * w).cos());
            let (b0, b1, b2) = (f64::from(b[0]), f64::from(b[1]), f64::from(b[2]));
            let (a1, a2) = (f64::from(a[0]), f64::from(a[1]));
            let num =
                b0 * b0 + b1 * b1 + b2 * b2 + 2.0 * (b0 * b1 + b1 * b2) * cw + 2.0 * b0 * b2 * c2w;
            let den = 1.0 + a1 * a1 + a2 * a2 + 2.0 * (a1 + a1 * a2) * cw + 2.0 * a2 * c2w;
            (num / den.max(1e-18)).max(1e-18)
        };

        // 1. Differential f64 check: synthesized cepstral FIR matches analytical biquad cascade.
        for model in [0u8, 2, 4, 9, 11] {
            let s = CabinetSettings {
                model,
                size: 0.5,
                air: 0.0,
                bass_db: 0.0,
                treble_db: 0.0,
            };
            let cab = Cabinet::new(s, rate);
            let (ir_l, _) = cab.impulse_response();
            let idx = usize::from(model);
            let [_, _, _, _, c_hz, c_db, c_q, lp_hz, trim_db, b_hz, b_db, b_q] = PROFILES[idx];
            let [s_hz, s_db, s_q] = SURROUND_MODES[idx];
            let sections = [
                coeff_peak(c_hz, c_q, c_db, rate as f32),
                coeff_peak(b_hz, b_q, b_db, rate as f32),
                coeff_peak(s_hz, s_q, s_db, rate as f32),
                coeff_lp(lp_hz, 0.85, rate as f32),
                coeff_lp(lp_hz * 1.18, 0.707, rate as f32),
                coeff_high_shelf(5200.0, if idx == 9 { 11.2 } else { 0.0 }, 0.7, rate as f32),
            ];
            let trim_sq = 10.0f64.powf(f64::from(trim_db) / 10.0);
            for hz in [400.0, 1200.0, 2600.0, 4800.0] {
                let want_sq = sections
                    .iter()
                    .fold(trim_sq, |acc, &(b, a)| acc * eval_biquad_f64(b, a, hz));
                let want_db = 10.0 * want_sq.log10();
                let got_db = fir_mag_db(ir_l, hz);
                assert!(
                    (got_db - want_db).abs() < 0.75,
                    "model {model} @ {hz} Hz: FIR={got_db:.2} dB vs f64 oracle={want_db:.2} dB"
                );
            }
        }

        // 2. All 12 cabinet models produce pairwise-distinct spectral signatures across the audio band.
        let freqs = [180.0, 650.0, 1500.0, 2800.0, 4600.0, 8000.0];
        let measure_full_db = |model: u8| -> [f64; 6] {
            let s = CabinetSettings {
                model,
                size: 0.5,
                air: 0.4,
                bass_db: 0.0,
                treble_db: 0.0,
            };
            freqs.map(|hz| {
                let mut cab = Cabinet::new(s, rate);
                let n = 8192usize;
                let mut io: Vec<[f32; 2]> = (0..n)
                    .map(|i| [0.2 * (std::f64::consts::TAU * hz * i as f64 / rf).sin() as f32; 2])
                    .collect();
                let in_p: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
                cab.process(&mut io);
                let out_p: f64 = io[n / 2..].iter().map(|f| f64::from(f[0]).powi(2)).sum();
                10.0 * (out_p / in_p.max(1e-30)).log10()
            })
        };
        let curves: Vec<[f64; 6]> = (0..12u8).map(measure_full_db).collect();
        for i in 0..curves.len() {
            for j in (i + 1)..curves.len() {
                let max_delta = curves[i]
                    .iter()
                    .zip(&curves[j])
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f64, f64::max);
                assert!(
                    max_delta > 1.25,
                    "cabinet models {i} and {j} are too similar: max_delta={max_delta:.2} dB ({:?} vs {:?})",
                    curves[i],
                    curves[j]
                );
            }
        }

        // 3. Mic position model: off-axis adds dispersion notch + HF beaming; distance reduces low proximity.
        let base = CabinetSettings {
            model: 2,
            size: 0.5,
            air: 0.0,
            bass_db: 0.0,
            treble_db: 0.0,
        };
        let on_axis = Cabinet::new(base, rate);
        let mut off_axis = Cabinet::new(base, rate);
        off_axis.set_off_axis(1.0);
        let on_4k = fir_mag_db(on_axis.impulse_response().0, 4000.0);
        let off_4k = fir_mag_db(off_axis.impulse_response().0, 4000.0);
        assert!(
            on_4k - off_4k > 6.0,
            "off-axis mic must beam/attenuate 4 kHz: on={on_4k:.2} dB off={off_4k:.2} dB"
        );
    }
}
