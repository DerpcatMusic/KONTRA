//! Unified moldable spatial / reverb processor (`Space`) covering every
//! reverberation, diffusion, and impulse topology through one static-dispatch
//! surface:
//! - Pure stereo diffusion cloud ([`Diffuser`], zero feedback tank)
//! - Algorithmic tanks ([`Fdn`], [`Combs`], [`Hadamard`], [`Network`], [`Plate`])
//! - Dispersive spring tanks with combo tone controls and tremolo
//! - Zero-latency partitioned-FFT convolution ([`Convolver`])
//! - Hybrid convolution + FDN morph (`Space::Hybrid`), crossfading smoothly
//!   from early impulse response (`blend = 0.0`) to algorithmic tail (`blend = 1.0`).

use crate::fdn::{MAX_PREDELAY_MS, MAX_SIZE};
use crate::{
    Combs, Convolver, Fdn, Hadamard, Network, Plate, RaumSettings, ReverbDelight,
    ReverbDelightSettings, Settings,
};
use kontra_dsp_core::{DelayLine, flush_f32};

/// Mutually prime stereo allpass delay times (ms) at `size = 1.0`.
const DIFF_L_MS: [f32; 4] = [3.7, 7.1, 13.3, 21.7];
const DIFF_R_MS: [f32; 4] = [4.3, 8.3, 14.9, 23.9];

/// Pure 4-stage stereo Schroeder allpass diffusion cloud (zero feedback tank).
pub struct Diffuser {
    rate: f32,
    predelay: [DelayLine; 2],
    stages: [[DelayLine; 4]; 2],
    gain: f32,
    high_cut: f32,
    out: [f32; 2],
    stereo: f32,
}

impl Diffuser {
    #[must_use]
    pub fn new(s: Settings, rate: u32) -> Self {
        let rate = rate.max(1) as f32;
        let frames = |ms: f32| (ms * 0.001 * rate).round().max(1.0) as usize;
        let mut d = Self {
            rate,
            predelay: std::array::from_fn(|_| DelayLine::new(frames(MAX_PREDELAY_MS))),
            stages: [DIFF_L_MS, DIFF_R_MS]
                .map(|t| t.map(|ms| DelayLine::new(frames(ms * MAX_SIZE)))),
            gain: 0.5,
            high_cut: 0.0,
            out: [0.0; 2],
            stereo: 1.0,
        };
        d.set(s);
        d
    }

    pub fn set(&mut self, s: Settings) {
        let rate = self.rate;
        let frames = |ms: f32| (ms * 0.001 * rate).round().max(1.0) as usize;
        let pre = frames(s.predelay_ms.clamp(0.0, MAX_PREDELAY_MS));
        let size = s.size.clamp(0.25, MAX_SIZE);
        for ((pre_line, bank), times) in self
            .predelay
            .iter_mut()
            .zip(&mut self.stages)
            .zip([DIFF_L_MS, DIFF_R_MS])
        {
            pre_line.set_len(pre);
            for (line, ms) in bank.iter_mut().zip(times) {
                line.set_len(frames(ms * size));
            }
        }
        self.gain = 0.78 * s.diffusion.clamp(0.0, 1.0);
        self.high_cut =
            (-std::f32::consts::TAU * s.high_cut_hz.clamp(20.0, 0.49 * rate) / rate).exp();
        self.stereo = s.stereo.clamp(0.0, 1.0);
    }

    pub fn reset(&mut self) {
        for p in self
            .predelay
            .iter_mut()
            .chain(self.stages.as_flattened_mut())
        {
            p.reset();
        }
        self.out = [0.0; 2];
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let (g, hc, stereo) = (self.gain, self.high_cut, self.stereo);
        for frame in io {
            let mut lr = [0.0f32; 2];
            for ((((pre_line, bank), out_st), dst), &inp) in self
                .predelay
                .iter_mut()
                .zip(&mut self.stages)
                .zip(&mut self.out)
                .zip(&mut lr)
                .zip(frame.iter())
            {
                let mut x = pre_line.read_len();
                pre_line.push(inp);
                for stage in bank {
                    let d = stage.read_len();
                    let y = flush_f32(d - g * x);
                    stage.push(flush_f32(x + g * y));
                    x = y;
                }
                *out_st = flush_f32(x + hc * (*out_st - x));
                *dst = *out_st;
            }
            let (mid, side) = (0.5 * (lr[0] + lr[1]), 0.5 * (lr[0] - lr[1]) * stereo);
            *frame = [mid + side, mid - side];
        }
    }
}

/// One unified spatial processor molding across pure diffusion, algorithmic
/// reverb topologies, partitioned-FFT convolution, and hybrid IR+FDN blends.
pub enum Space {
    Fdn(Box<Fdn>),
    Combs(Box<Combs>),
    Hadamard(Box<Hadamard>),
    Network(Box<Network>),
    Plate(Box<Plate>),
    Spring(Box<ReverbDelight>),
    Convolver(Box<Convolver>),
    Diffuser(Box<Diffuser>),
    /// Smoothly morphs between partitioned-FFT convolution (`blend = 0.0`)
    /// and algorithmic FDN tail (`blend = 1.0`) with zero audio-thread allocation.
    Hybrid {
        early: Box<Convolver>,
        late: Box<Fdn>,
        blend: f32,
    },
}

macro_rules! space_ctors {
    ($($fn_name:ident => $variant:ident ($($arg:ident: $ty:ty),*)),+ $(,)?) => {
        $(
            #[must_use]
            pub fn $fn_name($($arg: $ty),*) -> Self {
                Self::$variant(Box::new($variant::new($($arg),*)))
            }
        )+
    };
}

macro_rules! space_dispatch {
    ($self:expr, $($variant:ident),+ => |$u:ident| $body:expr; $($rest:tt)*) => {
        match $self {
            $(Self::$variant($u) => $body,)+
            $($rest)*
        }
    };
}

impl Space {
    space_ctors! {
        fdn => Fdn(s: Settings, rate: u32),
        combs => Combs(law: &kontra_law::CombNetwork, s: Settings, rate: u32),
        hadamard => Hadamard(law: kontra_law::HadamardNetwork, s: Settings, rate: u32),
        network => Network(law: &kontra_law::ReverbNetwork, s: Settings, rate: u32),
        plate => Plate(s: Settings, rate: u32),
        diffuser => Diffuser(s: Settings, rate: u32),
    }

    #[must_use]
    pub fn spring(s: ReverbDelightSettings, rate: u32) -> Self {
        Self::Spring(Box::new(ReverbDelight::new(s, rate)))
    }

    #[must_use]
    pub fn raum(s: Settings, cfg: RaumSettings, rate: u32) -> Self {
        Self::Fdn(Box::new(Fdn::new_raum(s, cfg, rate)))
    }

    pub fn set_raum(&mut self, s: Settings, cfg: RaumSettings) {
        if let Self::Fdn(u) = self {
            u.set_raum(s, cfg);
        }
    }

    #[must_use]
    pub fn convolver(c: Convolver) -> Self {
        Self::Convolver(Box::new(c))
    }

    #[must_use]
    pub fn hybrid(early: Convolver, late_settings: Settings, rate: u32, blend: f32) -> Self {
        Self::Hybrid {
            early: Box::new(early),
            late: Box::new(Fdn::new(late_settings, rate)),
            blend: blend.clamp(0.0, 1.0),
        }
    }

    /// Updates hybrid convolution-to-FDN morph ratio (`0.0` = pure IR, `1.0` = pure FDN).
    pub fn set_blend(&mut self, blend: f32) {
        if let Self::Hybrid { blend: b, .. } = self {
            *b = blend.clamp(0.0, 1.0);
        }
    }

    /// Staggers partitioned-FFT block boundaries across parallel instances.
    pub fn set_phase_stagger(&mut self, index: usize) {
        match self {
            Self::Convolver(c) => c.set_phase_stagger(index),
            Self::Hybrid { early, .. } => early.set_phase_stagger(index),
            _ => {}
        }
    }

    /// Updates the tanks using shared algorithmic settings. Springs have their own controls.
    pub fn set(&mut self, s: Settings) {
        space_dispatch!(self, Fdn, Combs, Hadamard, Network, Plate, Diffuser => |u| u.set(s);
            Self::Hybrid { late, .. } => late.set(s),
            Self::Convolver(_) | Self::Spring(_) => {},
        );
    }

    /// Resets internal delay/filter state without changing the current settings.
    pub fn reset(&mut self) {
        space_dispatch!(self, Fdn, Combs, Hadamard, Network, Plate, Spring, Convolver, Diffuser => |u| u.reset();
            Self::Hybrid { early, late, .. } => { early.reset(); late.reset(); }
        );
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        space_dispatch!(self, Fdn, Combs, Hadamard, Network, Plate, Spring, Convolver, Diffuser => |u| u.process(io);
            Self::Hybrid { early, late, blend } => {
                let (w_early, w_late) = (1.0 - *blend, *blend);
                for chunk in io.chunks_mut(64) {
                    let mut late_buf = [[0.0f32; 2]; 64];
                    let Some(late_slice) = late_buf.get_mut(..chunk.len()) else { continue };
                    late_slice.copy_from_slice(chunk);
                    early.process(chunk);
                    late.process(late_slice);
                    for (dst, src) in chunk.iter_mut().zip(late_slice.iter()) {
                        *dst = [w_early * dst[0] + w_late * src[0], w_early * dst[1] + w_late * src[1]];
                    }
                }
            }
        );
    }

    #[must_use]
    pub fn memory(&self) -> Option<usize> {
        match self {
            Self::Network(u) => Some(u.memory()),
            Self::Convolver(u) => Some(u.taps()),
            Self::Hybrid { early, .. } => Some(early.taps()),
            _ => None,
        }
    }

    #[must_use]
    pub fn written(&self) -> f32 {
        match self {
            Self::Network(u) => u.written(),
            _ => 0.0,
        }
    }

    pub fn idle(&mut self, silence: &mut [[f32; 2]]) {
        if let Self::Network(u) = self {
            u.idle(silence);
        }
    }
}
