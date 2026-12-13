//! Host loader for Master Editor Microtuning / Scala (`.scl` and `.kbm`) files.
//!
//! Parses `.scl` and optional `.kbm` files off the audio thread, compiles them
//! into a zero-allocation [`kontra_engine::MicrotuningTable`], and installs the
//! table onto an [`kontra_engine::Engine`].

use std::fmt;
use std::path::Path;

use kontra_engine::{Engine, MicrotuningTable, ScalaError};

/// Errors returned when loading Scala microtuning files from disk or text.
#[derive(Debug)]
pub enum MicrotuningLoadError {
    Io(std::io::Error),
    Scala(ScalaError),
}

impl fmt::Display for MicrotuningLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error reading Scala microtuning file: {e}"),
            Self::Scala(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for MicrotuningLoadError {}

impl From<std::io::Error> for MicrotuningLoadError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<ScalaError> for MicrotuningLoadError {
    fn from(e: ScalaError) -> Self {
        Self::Scala(e)
    }
}

/// Parses `.scl` and optional `.kbm` text into a compiled [`MicrotuningTable`].
pub fn load_scala_str(
    scl_text: &str,
    kbm_text: Option<&str>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    Ok(MicrotuningTable::from_scala(scl_text, kbm_text)?)
}

/// Loads `.scl` and optional `.kbm` files from disk and compiles them into a [`MicrotuningTable`].
pub fn load_scala_files(
    scl_path: &Path,
    kbm_path: Option<&Path>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    let scl_text = std::fs::read_to_string(scl_path)?;
    let kbm_text = match kbm_path {
        Some(p) => Some(std::fs::read_to_string(p)?),
        None => None,
    };
    load_scala_str(&scl_text, kbm_text.as_deref())
}

/// Compiles and installs Scala `.scl` + optional `.kbm` text onto `engine`.
pub fn install_scala_on_engine(
    engine: &mut Engine,
    scl_text: &str,
    kbm_text: Option<&str>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    let table = load_scala_str(scl_text, kbm_text)?;
    engine.set_microtuning(table);
    Ok(table)
}

/// Loads Scala `.scl` + optional `.kbm` files from disk and installs them onto `engine`.
pub fn install_scala_files_on_engine(
    engine: &mut Engine,
    scl_path: &Path,
    kbm_path: Option<&Path>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    let table = load_scala_files(scl_path, kbm_path)?;
    engine.set_microtuning(table);
    Ok(table)
}

/// Resets `engine` microtuning back to standard 12-TET (A4 = 440 Hz).
pub fn clear_microtuning_on_engine(engine: &mut Engine) {
    engine.clear_microtuning();
}
