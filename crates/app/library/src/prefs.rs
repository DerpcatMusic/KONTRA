//! What the player keeps between sessions about their libraries, whatever
//! the project: the roots, favourites and what they loaded lately.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Root, path_identity};

/// How many recent instruments are kept.
const RECENT: usize = 32;

/// Normalizes a root list in place: canonicalizes identity via [`path_identity`],
/// deduplicates exact matches (preserving first-seen slot order and preferring
/// non-auto / non-single metadata), and collapses nested child roots into any
/// surviving non-single parent root.
///
/// Returns `true` if `roots` changed.
pub fn normalize_roots(roots: &mut Vec<Root>) -> bool {
    let before = roots.clone();

    // 1. Deduplicate exact matches by canonical path identity, preserving order.
    let mut deduped: Vec<(PathBuf, Root)> = Vec::with_capacity(roots.len());
    for root in roots.drain(..) {
        let id = path_identity(&root.path);
        if let Some((_, existing)) = deduped.iter_mut().find(|(eid, _)| *eid == id) {
            if !root.auto {
                existing.auto = false;
            }
            if !root.single {
                existing.single = false;
            }
        } else {
            deduped.push((id, root));
        }
    }

    // 2. Collapse any root strictly nested inside a non-single parent root.
    let parents: Vec<(PathBuf, bool)> = deduped
        .iter()
        .map(|(id, r)| (id.clone(), r.single))
        .collect();
    for (id, root) in deduped {
        let covered = parents
            .iter()
            .any(|(pid, single)| !*single && id != *pid && id.starts_with(pid));
        if !covered {
            roots.push(root);
        }
    }

    *roots != before
}

/// The player's library preferences; the host stores them where it keeps
/// its settings. Fields this version does not know are dropped on save.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub roots: Vec<Root>,
    /// Starred libraries, by folder.
    pub starred: Vec<PathBuf>,
    /// Instruments loaded lately, newest first.
    pub recent: Vec<PathBuf>,
    /// Where a part the browser adds listens and plays: the lowest MIDI
    /// channel no other part has (Kontakt's auto-increment), else every
    /// channel; its own output pair, else the main one.
    pub next_channel: bool,
    pub own_output: bool,
    /// Kontakt's user snapshot folder, when not where Kontakt keeps it
    /// ([`crate::presets::kontakt_folder`]); only read.
    pub kontakt_snapshots: Option<PathBuf>,
    /// Folders the player moved libraries to, as (old, new): samples under
    /// the old one are read from the new.
    pub moved: Vec<(PathBuf, PathBuf)>,
    /// Library folders the last auto-detect / machine scan found, scanned as
    /// auto roots ([`crate::discover::auto_detect`]).
    pub found: Vec<Root>,
    /// Auto roots the player removed: never scanned again until re-added or
    /// auto-detected explicitly.
    pub hidden: Vec<PathBuf>,
}

impl Prefs {
    /// Stars or unstars the library at `dir`, or a preset by its path.
    pub fn star(&mut self, dir: &Path, on: bool) {
        self.starred.retain(|d| d != dir);
        if on {
            self.starred.push(dir.to_path_buf());
        }
    }

    #[must_use]
    pub fn starred(&self, dir: &Path) -> bool {
        self.starred.iter().any(|d| d == dir)
    }

    /// Puts `preset` first among the recent instruments.
    pub fn loaded(&mut self, preset: &Path) {
        self.recent.retain(|p| p != preset);
        self.recent.insert(0, preset.to_path_buf());
        self.recent.truncate(RECENT);
    }

    /// Records `path` in [`Self::hidden`] once (deduplicated by canonical identity).
    pub fn hide_root(&mut self, path: PathBuf) {
        let id = path_identity(&path);
        if !self.hidden.iter().any(|h| path_identity(h) == id) {
            self.hidden.push(path);
        }
    }

    /// Removes `path` (by canonical identity) from [`Self::hidden`].
    pub fn unhide_root(&mut self, path: &Path) {
        let id = path_identity(path);
        self.hidden.retain(|h| path_identity(h) != id);
    }

    /// Normalizes `roots`, `found`, and `hidden`: deduplicates by canonical
    /// identity, collapses nested children into non-single parents, and drops
    /// `found` entries already covered by `roots` or `hidden`.
    ///
    /// Returns `true` if any field changed.
    pub fn normalize_roots(&mut self) -> bool {
        let mut changed = normalize_roots(&mut self.roots);

        let before_hidden = self.hidden.len();
        let mut seen_hidden = HashSet::new();
        self.hidden.retain(|h| seen_hidden.insert(path_identity(h)));
        if self.hidden.len() != before_hidden {
            changed = true;
        }

        if normalize_roots(&mut self.found) {
            changed = true;
        }

        let user_ids: Vec<(PathBuf, bool)> = self
            .roots
            .iter()
            .map(|r| (path_identity(&r.path), r.single))
            .collect();
        let before_found = self.found.len();
        self.found.retain(|f| {
            let fid = path_identity(&f.path);
            let hidden = seen_hidden.contains(&fid);
            let covered_by_user = user_ids
                .iter()
                .any(|(uid, single)| *uid == fid || (!*single && fid.starts_with(uid)));
            !hidden && !covered_by_user
        });
        if self.found.len() != before_found {
            changed = true;
        }

        changed
    }

    /// Adds a user root once, un-hiding it and normalizing overlapping roots.
    pub fn add_root(&mut self, mut root: Root) {
        root.auto = false;
        self.unhide_root(&root.path);
        let id = path_identity(&root.path);
        if !self.roots.iter().any(|r| path_identity(&r.path) == id) {
            self.roots.push(root);
        }
        self.normalize_roots();
    }

    /// Atomically replaces user root at `index` with `new_path`, preserving
    /// slot order, un-hiding `new_path`, and normalizing overlaps.
    ///
    /// Returns the replaced path, or `None` if `index` is out of bounds.
    pub fn replace_root(&mut self, index: usize, new_path: PathBuf) -> Option<PathBuf> {
        let slot = self.roots.get_mut(index)?;
        let old = std::mem::replace(
            slot,
            Root {
                path: new_path.clone(),
                single: false,
                auto: false,
            },
        );
        self.unhide_root(&new_path);
        self.normalize_roots();
        Some(old.path)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn root(path: impl Into<PathBuf>) -> Root {
        Root {
            path: path.into(),
            single: false,
            auto: false,
        }
    }

    #[test]
    fn normalize_roots_deduplicates_and_collapses_nested_children_into_parent() {
        let mut roots = vec![
            root("/storage/Libraries"),
            root("/storage/Libraries/Kontakt"),
            root("/storage/Libraries/UVI"),
            root("/storage/Libraries/SFZ"),
            root("/storage/Libraries/Ample"),
            root("/storage/Libraries/"),
            root("/other/Audio"),
        ];
        assert!(normalize_roots(&mut roots));
        let paths: Vec<&Path> = roots.iter().map(|r| r.path.as_path()).collect();
        assert_eq!(
            paths,
            [Path::new("/storage/Libraries"), Path::new("/other/Audio")]
        );
        assert!(!normalize_roots(&mut roots), "idempotent on second pass");
    }

    #[test]
    fn normalize_roots_keeps_child_when_parent_is_single_library() {
        let mut roots = vec![
            Root {
                path: "/storage/LibA".into(),
                single: true,
                auto: false,
            },
            root("/storage/LibA/SubLib"),
        ];
        assert!(!normalize_roots(&mut roots));
        assert_eq!(roots.len(), 2);
    }

    #[test]
    fn normalize_roots_collapses_parent_added_after_children_and_cleans_found() {
        let mut prefs = Prefs {
            roots: vec![
                root("/storage/Libraries/Kontakt"),
                root("/storage/Libraries/UVI"),
                root("/storage/Libraries"),
            ],
            found: vec![
                Root {
                    path: "/storage/Libraries/Ample".into(),
                    single: false,
                    auto: true,
                },
                Root {
                    path: "/extra/Toontrack".into(),
                    single: false,
                    auto: true,
                },
            ],
            hidden: vec![PathBuf::from("/extra/Toontrack")],
            ..Prefs::default()
        };
        assert!(prefs.normalize_roots());
        assert_eq!(prefs.roots.len(), 1);
        assert_eq!(prefs.roots[0].path, Path::new("/storage/Libraries"));
        assert!(
            prefs.found.is_empty(),
            "covered and hidden auto roots must be pruned"
        );
    }

    #[test]
    fn replace_root_preserves_slot_order_and_unhides_new_path() {
        let mut prefs = Prefs {
            roots: vec![root("/a"), root("/b"), root("/c")],
            hidden: vec![PathBuf::from("/b_moved")],
            ..Prefs::default()
        };
        let old = prefs.replace_root(1, PathBuf::from("/b_moved"));
        assert_eq!(old.as_deref(), Some(Path::new("/b")));
        let paths: Vec<&Path> = prefs.roots.iter().map(|r| r.path.as_path()).collect();
        assert_eq!(
            paths,
            [Path::new("/a"), Path::new("/b_moved"), Path::new("/c")]
        );
        assert!(prefs.hidden.is_empty());
    }
}
