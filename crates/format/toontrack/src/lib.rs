//! Toontrack (Superior Drummer / EZdrummer) libraries and presets
//! (`docs/specs/toontrack-format.md`).
//!
//! - [`text`]: the one grammar every config shares, to a tree.
//! - [`config`]: typed views of that tree (pad laws, mics, positions, kits,
//!   presets); keys they do not know are kept, never dropped.
//! - [`ttfs`]: the SD3 `Configs` archive.
//! - [`library`]: a library folder and its configs.
//! - [`stats`]: `soundstats`, the playable takes and their intensities.
//! - [`bank`]: a sound bank's index of takes.
//! - [`kit`]: the kit a preset plays, as a document.
//! - [`laws`], [`chokes`]: velocity layers and chokes, computed at load.
//! - [`fx`]: mixer effect slots as KONTRA units.
//! - [`translate`]: the kit to an [`kontra_ir::Instrument`].
//! - [`format`]: [`Toontrack`], the [`kontra_format::Format`].

pub mod bank;
pub mod chokes;
pub mod config;
pub mod format;
pub mod fx;
pub mod grooves;
pub mod kit;
pub mod laws;
pub mod layout;
pub mod library;
pub mod sqlite;
pub mod stats;
pub mod text;
pub mod translate;
pub mod ttfs;

pub use format::Toontrack;
