//! Solid Bus Comp wrapper with `COMP_LINK` stereo linking, `TYPE` voicing, and sidechain support.

use kontra_dsp_core::flush_f32;
use kontra_dsp_core::math::fast_tanh_f32;

use crate::compressor::{Compressor, Detector, Settings as CompressorSettings};

/// Solid Bus / Dynamics compressor character (`COMP_TYPE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SolidCompType {
    /// SSL-style VCA bus compressor (2 dB knee, RMS/peak hybrid detector).
    #[default]
    BusVca,
    /// VCA bus compressor with program-dependent dual-stage auto-release.
    BusAutoRelease,
    /// Transparent feed-forward VCA compressor.
    Clean,
    /// Punchy FET/feedback-colored compression with subtle odd-harmonic saturation.
    Punch,
}

/// Stereo detector link topology (`COMP_LINK`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompLinkMode {
    /// Dual-mono independent L/R gain reduction.
    Unlinked,
    /// Linked via signed stereo sum `0.5 * (L + R)` (classic bus VCA sum).
    #[default]
    StereoSum,
    /// Linked via peak-max `max(|L|, |R|)` across channels.
    StereoMax,
}

/// Parameters for [`SolidBusComp`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SolidBusCompSettings {
    /// Threshold in dB.
    pub threshold_db: f32,
    /// Compression ratio (`1.0..=100.0`).
    pub ratio: f32,
    /// Attack time in milliseconds.
    pub attack_ms: f32,
    /// Release time in milliseconds.
    pub release_ms: f32,
    /// Make-up gain in dB.
    pub makeup_db: f32,
    /// Dry/wet parallel mix (`0.0..=1.0`).
    pub mix: f32,
    /// Optional internal sidechain high-pass corner frequency in Hz.
    pub sidechain_hz: Option<f32>,
    /// Compressor character/type (`TYPE`).
    pub comp_type: SolidCompType,
    /// Stereo detector link mode (`COMP_LINK`).
    pub comp_link: CompLinkMode,
}

impl Default for SolidBusCompSettings {
    fn default() -> Self {
        Self {
            threshold_db: -18.0,
            ratio: 4.0,
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 0.0,
            mix: 1.0,
            sidechain_hz: None,
            comp_type: SolidCompType::BusVca,
            comp_link: CompLinkMode::StereoSum,
        }
    }
}

/// Solid Bus Comp processor with `TYPE`, `COMP_LINK`, internal SC HPF, and external sidechain.
#[derive(Clone, Debug)]
pub struct SolidBusComp {
    s: SolidBusCompSettings,
    rate: u32,
    inner: Compressor,
}

impl SolidBusComp {
    /// Creates a new [`SolidBusComp`] initialized to `s` at `rate` Hz.
    #[must_use]
    pub fn new(s: SolidBusCompSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let inner = Compressor::new(to_inner_settings(s), rate);
        Self { s, rate, inner }
    }

    /// Updates all parameters at `rate` Hz without clearing detector state.
    pub fn set(&mut self, s: SolidBusCompSettings, rate: u32) {
        self.rate = rate.max(8_000);
        self.s = s;
        self.inner.set(to_inner_settings(s), self.rate);
    }

    /// Sets `COMP_LINK` stereo linking mode.
    pub fn set_comp_link(&mut self, link: CompLinkMode) {
        self.s.comp_link = link;
        self.inner.set(to_inner_settings(self.s), self.rate);
    }

    /// Sets `TYPE` compressor mode (`BusVca`, `BusAutoRelease`, `Clean`, `Punch`).
    pub fn set_comp_type(&mut self, comp_type: SolidCompType) {
        self.s.comp_type = comp_type;
        self.inner.set(to_inner_settings(self.s), self.rate);
    }

    /// Sets optional internal sidechain HPF corner frequency in Hz.
    pub fn set_sidechain_hz(&mut self, hz: Option<f32>) {
        self.s.sidechain_hz = hz;
        self.inner.set(to_inner_settings(self.s), self.rate);
    }

    /// Returns latest gain reduction in dB `[L, R]`.
    #[must_use]
    pub fn reduction_db(&self) -> [f32; 2] {
        self.inner.reduction()
    }

    /// Resets detector and sidechain filter state.
    pub fn reset(&mut self) {
        self.inner.reset();
    }

    /// Compresses `io` in place using `io` as the detector signal.
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        self.process_inner(io, None);
    }

    /// Compresses `io` in place using an external sidechain `key` signal.
    pub fn process_sidechain(&mut self, io: &mut [[f32; 2]], key: &[[f32; 2]]) {
        self.process_inner(io, Some(key));
    }

    fn process_inner(&mut self, io: &mut [[f32; 2]], sidechain: Option<&[[f32; 2]]>) {
        if io.is_empty() {
            return;
        }
        match (self.s.comp_link, sidechain) {
            (CompLinkMode::StereoMax, _) => {
                const CHUNK: usize = 64;
                let mut key_buf = [[0.0f32; 2]; CHUNK];
                for (blk, chunk) in io.chunks_mut(CHUNK).enumerate() {
                    let n = chunk.len();
                    let Some(ks) = key_buf.get_mut(..n) else {
                        continue;
                    };
                    let base = blk * CHUNK;
                    for (i, (k, &aud)) in ks.iter_mut().zip(chunk.iter()).enumerate() {
                        let src = sidechain
                            .and_then(|sc| sc.get(base + i).copied())
                            .unwrap_or(aud);
                        let m = src[0].abs().max(src[1].abs());
                        *k = [m, m];
                    }
                    self.inner.process_sidechain(chunk, ks);
                }
            }
            (_, Some(sc)) => self.inner.process_sidechain(io, sc),
            (_, None) => self.inner.process(io),
        }

        if self.s.comp_type == SolidCompType::Punch {
            // Subtle odd-harmonic transformer warmth on Punch mode with exact unity small-signal slope.
            for frame in io {
                frame[0] = flush_f32(fast_tanh_f32(frame[0] * 0.45) / 0.45);
                frame[1] = flush_f32(fast_tanh_f32(frame[1] * 0.45) / 0.45);
            }
        }
    }
}

fn to_inner_settings(s: SolidBusCompSettings) -> CompressorSettings {
    let (detector, knee_db) = match s.comp_type {
        SolidCompType::BusVca => (
            Detector::Bus {
                auto_release: false,
            },
            2.0,
        ),
        SolidCompType::BusAutoRelease => (Detector::Bus { auto_release: true }, 2.0),
        SolidCompType::Clean => (Detector::Input, 1.5),
        SolidCompType::Punch => (Detector::Output, 3.0),
    };
    CompressorSettings {
        threshold_db: s.threshold_db,
        ratio: s.ratio,
        knee_db,
        attack_ms: s.attack_ms,
        release_ms: s.release_ms,
        makeup_db: s.makeup_db,
        link: s.comp_link != CompLinkMode::Unlinked,
        mix: s.mix,
        detector,
        sidechain_hz: s.sidechain_hz,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_dsp_core::contract::assert_block_invariant_and_finite;

    #[test]
    fn comp_link_and_sidechain_and_type_behave_as_expected() {
        let mut sbc = SolidBusComp::new(
            SolidBusCompSettings {
                threshold_db: -24.0,
                ratio: 8.0,
                attack_ms: 1.0,
                release_ms: 80.0,
                comp_link: CompLinkMode::StereoMax,
                ..SolidBusCompSettings::default()
            },
            48_000,
        );
        // External loud key on L only ducks R equally under StereoMax.
        let mut io = vec![[0.1f32, 0.1f32]; 2048];
        let key: Vec<[f32; 2]> = (0..2048)
            .map(|i| {
                [
                    0.8 * (std::f64::consts::TAU * 500.0 * i as f64 / 48_000.0).sin() as f32,
                    0.0,
                ]
            })
            .collect();
        sbc.process_sidechain(&mut io, &key);
        assert!(
            io[1500][1].abs() < 0.05,
            "R should be ducked by L key: {}",
            io[1500][1]
        );
        assert!((io[1500][0] - io[1500][1]).abs() < 1e-6);

        // Unlinked leaves quiet R channel untouched when L key fires.
        sbc.reset();
        sbc.set_comp_link(CompLinkMode::Unlinked);
        let mut io_unlinked = vec![[0.1f32, 0.1f32]; 2048];
        sbc.process_sidechain(&mut io_unlinked, &key);
        assert!((io_unlinked[1500][1] - 0.1).abs() < 1e-4);
        assert!(io_unlinked[1500][0] < 0.05);
    }

    #[test]
    fn block_invariant_and_finite() {
        assert_block_invariant_and_finite(
            "SolidBusComp",
            || SolidBusComp::new(SolidBusCompSettings::default(), 48_000),
            512,
            1e-5,
        );
    }
}
