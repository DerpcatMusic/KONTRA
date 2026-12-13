//! Zero-latency stereo convolver, its response shaping, the generic
//! algorithmic reverb and the network a translator describes; design in
//! docs/architecture-v3/03-DSP.md.

mod combs;
mod convolver;
mod delight;
mod fade;
mod fdn;
mod hadamard;
mod network;
mod plate;
mod resample;
pub mod shape;
mod space;

pub use combs::Combs;
pub use convolver::{Convolver, ErLrConfig, shape_er_lr_ir};
pub use delight::{DelightType, ReverbDelight, ReverbDelightSettings};
pub use fdn::{Fdn, RaumMode, RaumSettings, Settings};
pub use hadamard::Hadamard;
pub use network::Network;
pub use plate::Plate;
pub use space::{Diffuser, Space};

kontra_dsp_core::impl_dsp_core!(Plate, Convolver, Fdn, Diffuser, Space, ReverbDelight);
