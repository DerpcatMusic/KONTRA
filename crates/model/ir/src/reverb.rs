//! A reverb's controls as a script moves them. The physical value of each
//! control comes from a [`Law`] the translator supplies, so the engine only
//! ever sees physical units.

pub use kontra_law::{CombNetwork, HadamardNetwork, Law, NETWORK_LINES, ReverbNetwork};

use crate::Shared;

/// Topology mode for a multi-mode ambient reverb ([`Raum`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaumMode {
    Grounded,
    Airy,
    Cosmic,
}

/// Multi-mode ambient reverb parameters (predelay sync/feedback, moving low-shelf,
/// input-muting freeze, and sparse diffusion).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Raum {
    pub mode: RaumMode,
    pub predelay: crate::DelayTime,
    pub predelay_feedback: f32,
    pub low_shelf_hz: f32,
    pub freeze: bool,
    pub sparse: bool,
}

/// A reverb's structure as the translator's law gives it.
#[derive(Clone, Debug, PartialEq)]
pub enum Network {
    /// Prime-length lines through a feedback matrix.
    Lines(Shared<ReverbNetwork>),
    /// Damped combs into allpasses.
    Combs(Shared<CombNetwork>),
    /// Geometric lines through a Hadamard transform.
    Hadamard(HadamardNetwork),
    /// Sixteen-line Walsh-Hadamard plate network with input allpass diffusion
    /// and early-reflection taps.
    Plate,
    /// Multi-mode ambient FDN with Grounded/Airy/Cosmic topologies, real
    /// predelay feedback + live tempo sync, moving low-shelf, and input-muting freeze.
    Raum(Raum),
}

pub use kontra_params::{ReverbControls, ReverbPar};

impl crate::Reverb {
    /// Reads the physical value of a control.
    pub const fn control(&self, par: ReverbPar) -> f32 {
        match par {
            ReverbPar::Seconds => self.seconds,
            ReverbPar::Size => self.size,
            ReverbPar::Damping => self.damping,
            ReverbPar::Diffusion => self.diffusion,
            ReverbPar::Predelay => self.predelay_ms,
            ReverbPar::HighCut => self.high_cut_hz,
            ReverbPar::LowShelf => self.low_shelf_db,
            ReverbPar::Stereo => self.stereo,
            ReverbPar::Modulation => self.modulation_ms,
        }
    }

    /// Sets a control to its physical value.
    pub fn set_control(&mut self, par: ReverbPar, value: f32) {
        match par {
            ReverbPar::Seconds => self.seconds = value,
            ReverbPar::Size => self.size = value,
            ReverbPar::Damping => self.damping = value,
            ReverbPar::Diffusion => self.diffusion = value,
            ReverbPar::Predelay => self.predelay_ms = value,
            ReverbPar::HighCut => self.high_cut_hz = value,
            ReverbPar::LowShelf => self.low_shelf_db = value,
            ReverbPar::Stereo => self.stereo = value,
            ReverbPar::Modulation => self.modulation_ms = value,
        }
    }
}

impl crate::Impulse {
    /// Effective normalized (`0.0..=1.0`) ER/LR crossover boundary, preferring
    /// an explicit [`Self::er_lr_boundary`] and falling back to [`crate::ImpulseCuts::crossover`].
    #[must_use]
    pub fn effective_er_lr_boundary(&self) -> Option<f32> {
        self.er_lr_boundary
            .or_else(|| self.cuts.and_then(|c| c.crossover))
            .map(|x| x.clamp(0.0, 1.0))
    }

    /// Sets an explicit normalized (`0.0..=1.0`) ER/LR crossover boundary.
    #[must_use]
    pub fn with_er_lr_boundary(mut self, boundary: f32) -> Self {
        let b = boundary.clamp(0.0, 1.0);
        self.er_lr_boundary = Some(b);
        if let Some(cuts) = &mut self.cuts {
            cuts.crossover = Some(b);
        }
        self
    }

    /// Sets an 8-knot attack/hold/decay amplitude envelope (`attack_frac`,
    /// `hold_frac` in `0.0..=1.0`; `decay_end_db` in `-96.0..=0.0`).
    #[must_use]
    pub fn with_attack_decay_envelope(
        mut self,
        attack_frac: f32,
        hold_frac: f32,
        decay_end_db: f32,
    ) -> Self {
        let a = attack_frac.clamp(0.0, 0.95);
        let h = (a + hold_frac.clamp(0.0, 1.0 - a)).min(0.99);
        let end_db = decay_end_db.clamp(-96.0, 0.0);
        let start_db = if a > 1e-4 { -60.0 } else { 0.0 };
        let span = (1.0 - h).max(1e-4);
        self.envelope = Some([
            [0.0, start_db],
            [a, 0.0],
            [h, 0.0],
            [h + span * 0.2, end_db * 0.2],
            [h + span * 0.4, end_db * 0.4],
            [h + span * 0.6, end_db * 0.6],
            [h + span * 0.8, end_db * 0.8],
            [1.0, end_db],
        ]);
        self
    }
}
