//! Public access failures contain sanitized diagnostics, never private state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccessError {
    Bank(String),
    Content(String),
    Program(String),
    Resource(String),
    Audio(String),
    LegacyEncryptionUnsupported(u32),
    Disabled,
}

impl std::fmt::Display for AccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (stage, reason) = match self {
            Self::Bank(reason) => ("UVI bank", reason.as_str()),
            Self::Content(reason) => ("UVI content access", reason.as_str()),
            Self::Program(reason) => ("UVI program", reason.as_str()),
            Self::Resource(reason) => ("UVI resource", reason.as_str()),
            Self::Audio(reason) => ("UVI audio", reason.as_str()),
            Self::LegacyEncryptionUnsupported(version) => {
                return write!(f, "UFS2 v{version} legacy encryption is not supported");
            }
            Self::Disabled => {
                return f.write_str("UVI bank access needs the library-access feature");
            }
        };
        write!(f, "{stage}: {reason}")
    }
}

impl std::error::Error for AccessError {}

/// Extracts the UFS2 version (`1` or `2`) when `error` was caused by
/// [`AccessError::LegacyEncryptionUnsupported`].
#[must_use]
pub fn legacy_encryption_version(error: &anyhow::Error) -> Option<u32> {
    error
        .chain()
        .find_map(|cause| match cause.downcast_ref::<AccessError>() {
            Some(AccessError::LegacyEncryptionUnsupported(version)) => Some(*version),
            _ => None,
        })
}
