//! Scan metadata cache (`.nicnt` product, bank program lists and protection
//! status), keyed by path and reused while file size and mtime are unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kontra_format::ProtectionStatus;
use serde::{Deserialize, Serialize};

use crate::{BankError, BankInspector, BankListing};

const VERSION: u32 = 4;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Metadata {
    Product(String, String),
    NoProduct,
    Programs {
        members: Vec<String>,
        #[serde(default)]
        protection: ProtectionStatus,
    },
    Failed {
        reason: String,
        #[serde(default)]
        protection: ProtectionStatus,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Entry {
    stamp: (u64, u128),
    metadata: Metadata,
}

/// The scan cache. Load before a scan and save after; missing/broken = empty.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Cache {
    version: u32,
    entries: BTreeMap<PathBuf, Entry>,
    #[serde(skip)]
    seen: BTreeSet<PathBuf>,
    #[serde(skip)]
    dirty: bool,
    /// How many files were read rather than reused since loading.
    #[serde(skip)]
    pub reads: usize,
}

fn stamp(path: &Path) -> Option<(u64, u128)> {
    crate::file_stamp(path)
}

impl Cache {
    /// The cache saved at `path`, or an empty one.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        crate::load_json::<Self>(path)
            .filter(|c| c.version == VERSION)
            .unwrap_or_default()
    }

    /// Atomically writes the cache to `path` if dirty.
    ///
    /// # Errors
    /// When the file can't be written.
    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        self.version = VERSION;
        let written = moose_core::file::write(path, serde_json::to_vec(self)?);
        self.dirty = written.is_err();
        written
    }

    /// Number of cached metadata entries currently held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no cached metadata entries are held.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Drops cached entries outside `roots`, marking the cache dirty when any
    /// out-of-scope entries are removed.
    pub fn retain_in_scope(&mut self, roots: &[crate::Root]) -> usize {
        let scope = crate::index::Scope::new(roots);
        let before = self.entries.len();
        self.entries
            .retain(|path, _| scope.contains_descendant(path));
        let dropped = before - self.entries.len();
        self.dirty |= dropped > 0;
        dropped
    }

    /// Drops what the last scan did not touch.
    pub(crate) fn forget_unseen(&mut self) {
        let before = self.entries.len();
        let seen = std::mem::take(&mut self.seen);
        self.entries.retain(|p, _| seen.contains(p));
        self.dirty |= before != self.entries.len();
    }

    /// Evicts protected cached entries when `should_recheck(path)` is true.
    pub fn invalidate_protected(&mut self, mut should_recheck: impl FnMut(&Path) -> bool) -> usize {
        let before = self.entries.len();
        self.entries.retain(|path, entry| {
            let protected = matches!(
                &entry.metadata,
                Metadata::Programs { protection, .. } | Metadata::Failed { protection, .. }
                    if protection.is_protected()
            );
            !(protected && should_recheck(path))
        });
        let dropped = before - self.entries.len();
        self.dirty |= dropped > 0;
        dropped
    }

    fn memo(&mut self, path: &Path, read: impl FnOnce() -> Metadata) -> Metadata {
        self.seen.insert(path.to_path_buf());
        let Some(now) = stamp(path) else {
            return read();
        };
        if let Some(entry) = self.entries.get(path).filter(|e| e.stamp == now) {
            return entry.metadata.clone();
        }
        self.reads += 1;
        let metadata = read();
        self.entries.insert(
            path.to_path_buf(),
            Entry {
                stamp: now,
                metadata: metadata.clone(),
            },
        );
        self.dirty = true;
        metadata
    }

    pub(crate) fn product(&mut self, nicnt: &Path) -> Option<(String, String)> {
        match self.memo(nicnt, || {
            crate::product(nicnt).map_or(Metadata::NoProduct, |(n, c)| Metadata::Product(n, c))
        }) {
            Metadata::Product(name, company) => Some((name, company)),
            _ => None,
        }
    }

    pub(crate) fn bank_listing(
        &mut self,
        bank: &Path,
        inspect: BankInspector<'_>,
    ) -> Result<BankListing, BankError> {
        self.seen.insert(bank.to_path_buf());
        let now = stamp(bank);
        if let Some(now) = now
            && let Some(entry) = self.entries.get(bank).filter(|e| e.stamp == now)
        {
            return match &entry.metadata {
                Metadata::Programs {
                    members,
                    protection,
                } => Ok(BankListing {
                    presets: members.clone(),
                    protection: protection.clone(),
                }),
                Metadata::Failed { reason, protection } if protection.is_protected() => {
                    Err(BankError {
                        reason: reason.clone(),
                        protection: protection.clone(),
                        unsupported: false,
                    })
                }
                _ => inspect(bank),
            };
        }
        self.reads += 1;
        let result = inspect(bank);
        if let Some(now) = now {
            let cacheable = match &result {
                Ok(listing) => Some(Metadata::Programs {
                    members: listing.presets.clone(),
                    protection: listing.protection.clone(),
                }),
                // Only cache genuine DRM protection failures; transient I/O or
                // parse errors are re-checked on the next scan rather than
                // permanently hiding a valid bank.
                Err(err) if err.protection.is_protected() => Some(Metadata::Failed {
                    reason: err.reason.clone(),
                    protection: err.protection.clone(),
                }),
                Err(_) => None,
            };
            if let Some(metadata) = cacheable {
                self.entries.insert(
                    bank.to_path_buf(),
                    Entry {
                        stamp: now,
                        metadata,
                    },
                );
                self.dirty = true;
            }
        }
        result
    }
}
