//! Shared read-only discovery of installed Kontakt executables.

#[cfg(feature = "compat")]
pub(super) use kontra_library::kontakt::candidates;

#[cfg(not(feature = "compat"))]
pub(super) fn candidates() -> Vec<std::path::PathBuf> {
    Vec::new()
}
