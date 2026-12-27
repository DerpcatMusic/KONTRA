//! Spatial and modulation units on stereo audio (03-DSP.md §5).

mod ringmod;
mod rotator;
mod stereo_detune;
mod surround_panner;

pub use ringmod::{Ring, RingMod, Source as RingSource};
pub use rotator::{Rotary, RotarySettings};
pub use stereo_detune::{StereoDetune, StereoDetuneSettings};
pub use surround_panner::{SurroundPanner, SurroundPannerSettings, compute_5_1_gains};

kontra_dsp_core::impl_dsp_core!(Ring, StereoDetune, SurroundPanner);
