//! Multi-band ERB spectral envelope morphing filter (16-band log-magnitude transfer).
//!
//! Interpolates 16-band ERB/Bark log-magnitude spectral envelopes across decoded
//! instrument fingerprint layers (or built-in 16-band acoustic profiles) driven
//! by `morph` (`0..=1`) and wet depth `amount` (`0..=1`). Inline-compact for
//! per-voice racks (`<= 768` bytes, zero heap allocation on `Clone` or audio
//! processing), denormal-safe, and rate-invariant.

use std::f32::consts::TAU;
use std::sync::Arc;

use kontra_dsp_core::{finite_clamp, flush_f32 as flush32, math::db_to_gain_f32};

/// Number of ERB/Bark-spaced spectral envelope bands.
pub const SPECTRAL_BANDS: usize = 16;

/// Maximum number of spectral fingerprint morph layers supported per morph map.
pub const MAX_MORPH_LAYERS: usize = 16;

/// 16 ERB-spaced center frequencies (Hz) spanning 80 Hz .. 14.5 kHz.
pub const ERB_BAND_CENTERS_HZ: [f32; SPECTRAL_BANDS] = [
    80.0, 125.0, 190.0, 280.0, 410.0, 590.0, 840.0, 1180.0, 1650.0, 2300.0, 3200.0, 4450.0, 6200.0,
    8600.0, 11_500.0, 14_500.0,
];

/// Peaking filter Q per ERB band for smooth overlapping envelope reconstruction.
const BAND_Q: f32 = 2.4;

/// Physical settings for [`SpectralMorph`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectralMorphSettings {
    /// Morph position across spectral profiles (`0.0..=1.0`).
    pub morph: f32,
    /// Wet morph depth (`0.0..=1.0`).
    pub amount: f32,
    /// Spectral profile bank (`0..=3`, used when no custom fingerprint layers are loaded).
    pub bank: u8,
    /// Optional stereo spectral-shift tracking.
    pub tracking: bool,
}

/// 16-band log-magnitude spectral fingerprint in dB (`-24.0..=+24.0` per ERB band).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpectralEnvelope {
    pub bands_db: [f32; SPECTRAL_BANDS],
}

impl Default for SpectralEnvelope {
    fn default() -> Self {
        Self::FLAT
    }
}

impl SpectralEnvelope {
    /// Unity-gain flat spectral envelope (0 dB across all 16 ERB bands).
    pub const FLAT: Self = Self {
        bands_db: [0.0; SPECTRAL_BANDS],
    };

    /// Constructs a clamped 16-band envelope from dB band values.
    #[must_use]
    pub fn from_db(bands_db: [f32; SPECTRAL_BANDS]) -> Self {
        let mut out = [0.0f32; SPECTRAL_BANDS];
        for (dst, &src) in out.iter_mut().zip(&bands_db) {
            *dst = if src.is_finite() {
                src.clamp(-24.0, 24.0)
            } else {
                0.0
            };
        }
        Self { bands_db: out }
    }

    /// Resamples an arbitrary-length log-magnitude dB profile onto the 16 ERB bands.
    #[must_use]
    pub fn from_resampled_db(profile_db: &[f32]) -> Self {
        if profile_db.is_empty() {
            return Self::FLAT;
        }
        if let Some(&v0) = profile_db.first()
            && profile_db.len() == 1
        {
            let v = if v0.is_finite() {
                v0.clamp(-24.0, 24.0)
            } else {
                0.0
            };
            return Self {
                bands_db: [v; SPECTRAL_BANDS],
            };
        }
        let mut out = [0.0f32; SPECTRAL_BANDS];
        let last = (profile_db.len() - 1) as f32;
        for (i, dst) in out.iter_mut().enumerate() {
            let pos = i as f32 / (SPECTRAL_BANDS - 1) as f32 * last;
            let lo = (pos.floor() as usize).min(profile_db.len() - 1);
            let hi = (lo + 1).min(profile_db.len() - 1);
            let frac = pos - lo as f32;
            let a = profile_db.get(lo).copied().unwrap_or(0.0);
            let b = profile_db.get(hi).copied().unwrap_or(a);
            let v = if a.is_finite() && b.is_finite() {
                a + (b - a) * frac
            } else {
                0.0
            };
            *dst = v.clamp(-24.0, 24.0);
        }
        Self { bands_db: out }
    }

    /// Computes a differential transfer envelope (`target - source`) clamped to `±18 dB`.
    #[must_use]
    pub fn transfer(&self, target: &Self) -> Self {
        let mut out = [0.0f32; SPECTRAL_BANDS];
        for ((dst, &s), &t) in out.iter_mut().zip(&self.bands_db).zip(&target.bands_db) {
            *dst = (t - s).clamp(-18.0, 18.0);
        }
        Self { bands_db: out }
    }

    /// Extracts a zero-mean 16-band ERB log-magnitude fingerprint from mono audio
    /// (offline / load-time analysis, never called on the audio thread).
    #[must_use]
    pub fn analyze_audio(samples: &[f32], rate: u32) -> Self {
        let n = samples.len().min(4096);
        if n < 32 || rate == 0 {
            return Self::FLAT;
        }
        let rf = rate as f32;
        let mut raw_db = [0.0f32; SPECTRAL_BANDS];
        let mut mean = 0.0f32;
        for (dst_raw, &fc) in raw_db.iter_mut().zip(&ERB_BAND_CENTERS_HZ) {
            if fc >= rf * 0.48 {
                *dst_raw = -18.0;
                mean += -18.0;
                continue;
            }
            let w = TAU * fc / rf;
            let coeff = 2.0 * w.cos();
            let (mut s1, mut s2) = (0.0f32, 0.0f32);
            let inv_nm1 = 1.0 / (n - 1) as f32;
            for (i, &x) in samples.iter().take(n).enumerate() {
                let win = 0.5 - 0.5 * (TAU * i as f32 * inv_nm1).cos();
                let s0 = x * win + coeff * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(1e-12) / (n as f32 * n as f32);
            let db = 10.0 * power.log10();
            *dst_raw = db;
            mean += db;
        }
        mean /= SPECTRAL_BANDS as f32;
        let mut out = [0.0f32; SPECTRAL_BANDS];
        for (dst, &v) in out.iter_mut().zip(&raw_db) {
            *dst = (v - mean).clamp(-18.0, 18.0);
        }
        Self { bands_db: out }
    }

    /// Linear-magnitude weighted spectral centroid (Hz) of this envelope.
    #[must_use]
    pub fn centroid_hz(&self) -> f32 {
        let mut num = 0.0f32;
        let mut den = 0.0f32;
        for (&fc, &db) in ERB_BAND_CENTERS_HZ.iter().zip(&self.bands_db) {
            let mag = db_to_gain_f32(db);
            num += fc * mag;
            den += mag;
        }
        if den > 1e-12 { num / den } else { 1000.0 }
    }
}

/// Compact stereo direct-form II transposed peaking band (`36` bytes inline).
#[derive(Clone, Copy, Debug)]
struct CompactBand {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl CompactBand {
    const UNITY: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
        z1: [0.0; 2],
        z2: [0.0; 2],
    };

    fn retune_peaking(&mut self, fc_hz: f32, q: f32, db: f32, rate: f32) {
        if db.abs() < 1e-3 || fc_hz >= rate * 0.44 {
            self.b0 = 1.0;
            self.b1 = 0.0;
            self.b2 = 0.0;
            self.a1 = 0.0;
            self.a2 = 0.0;
            return;
        }
        let a = db_to_gain_f32(db * 0.5);
        let w0 = TAU * (fc_hz.clamp(20.0, rate * 0.44) / rate);
        let (s, c) = w0.sin_cos();
        let alpha = s / (2.0 * q.max(0.2));
        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = -2.0 * c / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = -2.0 * c / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    #[inline]
    fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    #[inline]
    fn step(&mut self, x: [f32; 2]) -> [f32; 2] {
        let yl = self.b0.algebraic_mul(x[0]).algebraic_add(self.z1[0]);
        self.z1[0] = self
            .b1
            .algebraic_mul(x[0])
            .algebraic_sub(self.a1.algebraic_mul(yl))
            .algebraic_add(self.z2[0]);
        self.z2[0] = self
            .b2
            .algebraic_mul(x[0])
            .algebraic_sub(self.a2.algebraic_mul(yl));

        let yr = self.b0.algebraic_mul(x[1]).algebraic_add(self.z1[1]);
        self.z1[1] = self
            .b1
            .algebraic_mul(x[1])
            .algebraic_sub(self.a1.algebraic_mul(yr))
            .algebraic_add(self.z2[1]);
        self.z2[1] = self
            .b2
            .algebraic_mul(x[1])
            .algebraic_sub(self.a2.algebraic_mul(yr));
        [yl, yr]
    }
}

/// Built-in 16-band ERB acoustic spectral envelopes (`4 banks × 4 morph anchors`),
/// used when no custom decoded instrument fingerprint layers are supplied.
const BUILTIN_BANKS: [[SpectralEnvelope; 4]; 4] = [
    // Bank 0: acoustic brass / vocal continuum (dark -> open -> bright -> nasal)
    [
        SpectralEnvelope {
            bands_db: [
                3.0, 4.5, 6.0, 6.5, 4.0, 4.5, 3.0, -1.5, -5.0, -6.0, -6.5, -8.0, -9.0, -10.5,
                -11.5, -12.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                1.0, 2.0, 3.0, 4.5, 5.0, 4.0, 5.0, 5.5, 2.5, 3.0, 2.0, -1.5, -3.5, -5.0, -6.5, -7.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -1.5, -0.5, 1.0, 2.5, 3.5, 4.5, 4.5, 6.0, 8.5, 6.0, 6.0, 3.5, 2.5, 1.0, -0.5, -1.5,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -5.0, -4.0, -3.5, -2.5, -1.0, 1.5, 5.0, 7.5, 9.0, 6.5, 5.0, 1.5, -2.5, -5.0, -6.5,
                -7.5,
            ],
        },
    ],
    // Bank 1: bowed string / woodwind body continuum
    [
        SpectralEnvelope {
            bands_db: [
                2.5, 4.5, 6.0, 5.0, 3.5, 3.5, 1.5, -2.0, -4.5, -5.5, -6.5, -7.5, -9.0, -10.0,
                -11.0, -12.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                1.0, 2.0, 3.0, 4.0, 3.5, 4.0, 5.5, 3.5, 3.0, 4.5, 2.5, 0.5, -1.0, -2.5, -4.0, -5.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -1.0, 0.0, 1.0, 2.0, 2.5, 3.5, 4.5, 5.5, 4.5, 6.0, 6.5, 5.0, 3.5, 1.5, 0.0, -1.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -3.5, -2.5, -2.0, -1.0, 0.5, 2.5, 4.5, 5.5, 6.5, 6.5, 8.0, 7.0, 5.5, 4.0, 2.5, 1.5,
            ],
        },
    ],
    // Bank 2: percussive / metallic resonant continuum
    [
        SpectralEnvelope {
            bands_db: [
                3.0, 6.0, 7.5, 4.0, -1.5, -4.5, -1.5, 3.5, 5.5, 1.5, -3.5, -3.5, -1.0, -3.0, -4.5,
                -6.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                0.5, 2.5, 4.5, 5.0, 1.5, 0.5, 5.5, 5.0, -0.5, -2.5, 1.5, 5.5, 4.5, 1.5, -0.5, -2.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -3.0, -2.0, -1.0, 1.0, 2.5, -0.5, 2.5, 5.5, 5.5, 2.5, 7.0, 5.5, 4.0, 2.5, 1.0, 0.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -5.0, -2.5, 0.0, 3.0, 5.5, 2.5, -2.5, -1.0, 3.5, 6.5, 8.0, 5.0, 5.5, 5.5, 3.5, 2.0,
            ],
        },
    ],
    // Bank 3: smooth studio tilt continuum
    [
        SpectralEnvelope {
            bands_db: [
                6.5, 5.8, 5.0, 4.2, 3.4, 2.4, 1.2, 0.0, -1.8, -3.6, -5.4, -7.0, -8.2, -9.2, -9.8,
                -10.5,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                3.5, 3.0, 2.6, 2.2, 1.8, 1.4, 1.0, 0.6, 0.4, 0.2, -0.4, -1.2, -2.0, -2.8, -3.5,
                -4.0,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -2.0, -1.6, -1.2, -0.6, 0.0, 0.8, 1.4, 2.2, 3.0, 3.8, 4.6, 4.8, 4.4, 4.0, 3.6, 3.2,
            ],
        },
        SpectralEnvelope {
            bands_db: [
                -6.0, -5.2, -4.4, -3.4, -2.2, -0.8, 0.6, 2.2, 3.8, 5.2, 6.6, 7.4, 7.8, 8.0, 7.6,
                7.0,
            ],
        },
    ],
];

/// Dynamic 16-band ERB spectral envelope morphing filter (inline-compact for per-voice racks).
#[derive(Clone, Debug)]
pub struct SpectralMorph {
    s: SpectralMorphSettings,
    rate: u32,
    /// Optional shared decoded instrument fingerprint layers (zero-alloc `Arc::clone`).
    custom_layers: Option<Arc<[[f32; SPECTRAL_BANDS]]>>,
    /// Currently interpolated 16-band log-magnitude envelope (dB).
    active_db: [f32; SPECTRAL_BANDS],
    /// 16-band ERB stereo peaking transfer bank (`16 × 36 = 576` bytes).
    bands: [CompactBand; SPECTRAL_BANDS],
    amount_cur: f32,
    smooth: f32,
}

const _: () = assert!(std::mem::size_of::<SpectralMorph>() <= 768);

impl SpectralMorph {
    #[must_use]
    pub fn new(s: SpectralMorphSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let smooth = 1.0 - (-1.0 / (0.010 * rate as f32)).exp();
        let mut m = Self {
            s,
            rate,
            custom_layers: None,
            active_db: [0.0; SPECTRAL_BANDS],
            bands: [CompactBand::UNITY; SPECTRAL_BANDS],
            amount_cur: s.amount.clamp(0.0, 1.0),
            smooth,
        };
        m.retune(s);
        m
    }

    /// Constructs a morphing filter pre-loaded with decoded spectral fingerprint layers.
    #[must_use]
    pub fn from_fingerprints(
        s: SpectralMorphSettings,
        layers: &[SpectralEnvelope],
        rate: u32,
    ) -> Self {
        let mut m = Self::new(s, rate);
        m.set_fingerprint_layers(layers);
        m
    }

    /// Installs up to [`MAX_MORPH_LAYERS`] decoded spectral fingerprint layers.
    /// Passing an empty slice reverts to the built-in 16-band acoustic bank.
    ///
    /// Allocates via `Arc::from`; call off the audio thread (prepare/load time).
    /// RT callers must use [`Self::set_shared_fingerprints`] instead.
    pub fn set_fingerprint_layers(&mut self, layers: &[SpectralEnvelope]) {
        if layers.is_empty() {
            self.custom_layers = None;
        } else {
            let count = layers.len().min(MAX_MORPH_LAYERS);
            self.custom_layers = layers
                .get(..count)
                .map(|s| Arc::from_iter(s.iter().map(|e| e.bands_db)));
        }
        self.retune(self.s);
    }

    /// Installs pre-allocated shared fingerprint layers with zero allocation.
    pub fn set_shared_fingerprints(&mut self, layers: Option<Arc<[[f32; SPECTRAL_BANDS]]>>) {
        let next = layers.filter(|l| !l.is_empty());
        if self.custom_layers.as_ref().map(Arc::as_ptr) == next.as_ref().map(Arc::as_ptr) {
            return;
        }
        self.custom_layers = next;
        self.retune(self.s);
    }

    /// Returns the currently interpolated 16-band ERB envelope (dB).
    #[must_use]
    pub fn active_envelope(&self) -> &[f32; SPECTRAL_BANDS] {
        &self.active_db
    }

    /// Returns the number of active morph layers (`1..=MAX_MORPH_LAYERS`).
    #[must_use]
    pub fn layer_count(&self) -> usize {
        self.custom_layers
            .as_deref()
            .map_or(4, <[[f32; SPECTRAL_BANDS]]>::len)
    }

    pub fn set(&mut self, s: SpectralMorphSettings) {
        if self.s == s {
            return;
        }
        self.s = s;
        self.retune(s);
    }

    pub fn reset(&mut self) {
        for b in &mut self.bands {
            b.reset();
        }
        self.amount_cur = finite_clamp(self.s.amount, 0.0, 1.0, 0.75);
    }

    fn retune(&mut self, s: SpectralMorphSettings) {
        let builtin = BUILTIN_BANKS
            .get(usize::from(s.bank) % BUILTIN_BANKS.len())
            .unwrap_or(&BUILTIN_BANKS[0]);
        let count = self
            .custom_layers
            .as_deref()
            .map_or(builtin.len(), |l| l.len())
            .max(1);
        let layer_at = |idx: usize| -> [f32; SPECTRAL_BANDS] {
            if let Some(custom) = self.custom_layers.as_deref() {
                custom.get(idx).copied().unwrap_or([0.0; SPECTRAL_BANDS])
            } else {
                builtin
                    .get(idx)
                    .map_or([0.0; SPECTRAL_BANDS], |e| e.bands_db)
            }
        };
        let morph = finite_clamp(s.morph, 0.0, 1.0, 0.5);
        if count == 1 {
            self.active_db = layer_at(0);
        } else {
            let scaled = morph * (count - 1) as f32;
            let lo = (scaled.floor() as usize).min(count - 2);
            let hi = lo + 1;
            let t = scaled - lo as f32;
            let l_lo = layer_at(lo);
            let l_hi = layer_at(hi);
            for ((dst, &a), &b) in self.active_db.iter_mut().zip(&l_lo).zip(&l_hi) {
                *dst = a + (b - a) * t;
            }
        }

        let rf = self.rate as f32;
        let track_scale = if s.tracking { 1.04 } else { 1.0 };
        for ((band, &raw_db), &center) in self
            .bands
            .iter_mut()
            .zip(&self.active_db)
            .zip(&ERB_BAND_CENTERS_HZ)
        {
            let db = (raw_db * 0.78).clamp(-18.0, 18.0);
            band.retune_peaking(center * track_scale, BAND_Q, db, rf);
        }
    }

    /// Processes stereo audio in place with zero allocations.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let tgt = finite_clamp(self.s.amount, 0.0, 1.0, 0.75);
        let smooth = self.smooth;
        for frame in io.iter_mut() {
            self.amount_cur += (tgt - self.amount_cur) * smooth;
            let dry = [flush32(frame[0]), flush32(frame[1])];
            let mut y = dry;
            for b in &mut self.bands {
                y = b.step(y);
            }
            let wet = self.amount_cur;
            let dry_g = 1.0 - wet;
            *frame = [
                flush32(
                    dry[0]
                        .algebraic_mul(dry_g)
                        .algebraic_add(y[0].algebraic_mul(wet)),
                ),
                flush32(
                    dry[1]
                        .algebraic_mul(dry_g)
                        .algebraic_add(y[1].algebraic_mul(wet)),
                ),
            ];
        }
        for b in &mut self.bands {
            b.z1 = [flush32(b.z1[0]), flush32(b.z1[1])];
            b.z2 = [flush32(b.z2[0]), flush32(b.z2[1])];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn morph_sweeps_spectral_response_smoothly() {
        let make = |morph: f32| {
            let mut f = SpectralMorph::new(
                SpectralMorphSettings {
                    morph,
                    amount: 1.0,
                    bank: 0,
                    tracking: false,
                },
                48_000,
            );
            let mut io: Vec<[f32; 2]> = (0..1024)
                .map(|n| [(TAU * 1650.0 * n as f32 / 48_000.0).sin() * 0.4; 2])
                .collect();
            f.process(&mut io);
            let e: f32 = io[256..].iter().map(|[l, _]| l * l).sum();
            (e / 768.0).sqrt()
        };
        let dark = make(0.0);
        let bright = make(0.67);
        assert!(
            bright > dark * 1.4,
            "expected 1650 Hz boost at bright morph: dark={dark} bright={bright}"
        );
    }

    #[test]
    fn custom_fingerprint_layers_shift_spectral_centroid_smoothly() {
        let mut dark_bands = [0.0f32; SPECTRAL_BANDS];
        let mut bright_bands = [0.0f32; SPECTRAL_BANDS];
        for i in 0..SPECTRAL_BANDS {
            let t = i as f32 / (SPECTRAL_BANDS - 1) as f32;
            dark_bands[i] = 10.0 * (1.0 - 2.0 * t);
            bright_bands[i] = 10.0 * (2.0 * t - 1.0);
        }
        let layers = [
            SpectralEnvelope::from_db(dark_bands),
            SpectralEnvelope::from_db(bright_bands),
        ];

        let measure_hi_lo_ratio = |morph: f32| -> f32 {
            let mut m = SpectralMorph::from_fingerprints(
                SpectralMorphSettings {
                    morph,
                    amount: 1.0,
                    bank: 0,
                    tracking: false,
                },
                &layers,
                48_000,
            );
            let run = |m: &mut SpectralMorph, hz: f32| -> f32 {
                m.reset();
                let mut io: Vec<[f32; 2]> = (0..2048)
                    .map(|n| [(TAU * hz * n as f32 / 48_000.0).sin() * 0.25; 2])
                    .collect();
                m.process(&mut io);
                (io[512..].iter().map(|f| f[0] * f[0]).sum::<f32>() / 1536.0).sqrt()
            };
            let lo = run(&mut m, 280.0);
            let hi = run(&mut m, 6200.0);
            hi / lo.max(1e-6)
        };

        let r0 = measure_hi_lo_ratio(0.0);
        let r_mid = measure_hi_lo_ratio(0.5);
        let r1 = measure_hi_lo_ratio(1.0);
        assert!(
            r0 < r_mid && r_mid < r1 && r1 > r0 * 5.0,
            "expected monotonic spectral tilt morph: r0={r0} r_mid={r_mid} r1={r1}"
        );
    }
}
