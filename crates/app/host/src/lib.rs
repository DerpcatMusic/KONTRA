//! Wiring between front ends, formats and the engine (07-APP.md). Each piece
//! here only adapts one crate's output to another's input.

#[cfg(feature = "align")]
pub mod align;
pub mod browser;
pub mod channel_mixer;
pub mod edit;
pub mod instrument;
pub use instrument::{PartLoadSummary, ScriptSlotStatus};
#[cfg(feature = "compat")]
pub mod k8_tools;
pub mod kinds;
#[cfg(feature = "compat")]
pub mod komplete_ui;
pub mod microtuning;
pub mod mixer;
#[cfg(feature = "compat")]
pub mod nks;
#[cfg(feature = "compat")]
pub use kontra_face::perf_view;
pub mod persist;
pub mod presets;
pub mod rack;
pub mod relink;
pub mod script;
pub mod sound;
pub mod state;
pub use kontra_face as ui;
/// The picture a UVI bank shows in the browser.
#[cfg(feature = "compat")]
pub use kontra_format_uvi::cover as bank_cover;
pub mod view;

mod error {
    #![allow(clippy::disallowed_types)]

    /// Structured error returned by host instrument loading and rack operations.
    #[derive(Debug, thiserror::Error)]
    pub enum Error {
        #[error(transparent)]
        Format(#[from] kontra_format::FormatError),
        #[cfg(feature = "compat")]
        #[error(transparent)]
        Kontakt(#[from] kontra_format_kontakt::Error),
        #[cfg(feature = "compat")]
        #[error(transparent)]
        Uvi(#[from] kontra_format_uvi::Error),
        #[error("part {part} is past the rack's {max}")]
        PartOutOfRange { part: usize, max: usize },
        #[error("every part is in use")]
        NoFreePart,
        #[error("multi load failed: {0}")]
        Multi(String),
        #[error("loading crashed inside KONTRA: {0}")]
        Crashed(String),
        #[error("a Kontakt snapshot saves over the snapshot its part loaded")]
        NotSnapshotPart,
    }
}

pub use error::Error;

/// Adapts [`kontra_protocol::LoadProgress`] to [`kontra_stream::LoadObserver`]
/// so `kontra-stream` stays decoupled from `kontra-protocol`.
pub struct ProtocolProgress(pub std::sync::Arc<kontra_protocol::LoadProgress>);

impl kontra_stream::LoadObserver for ProtocolProgress {
    fn begin(&self) {
        self.0.begin();
    }
    fn set_stage(&self, stage: u8) {
        let s = match stage {
            1 => kontra_protocol::LoadStage::Samples,
            2 => kontra_protocol::LoadStage::Scripts,
            3 => kontra_protocol::LoadStage::Interface,
            _ => kontra_protocol::LoadStage::Reading,
        };
        self.0.stage(s);
    }
    fn sample_total(&self, bytes: u64) {
        self.0.sample_total(bytes);
    }
    fn samples(&self, bytes: u64) {
        self.0.samples(bytes);
    }
}
