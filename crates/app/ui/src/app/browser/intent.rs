//! Browser presentation modes, unified filter predicates, loaded-slot matching,
//! and explicit load intent resolution (`Add part`, `Replace → <Part>`,
//! `Recall → <Compatible Part>`, or honest unavailable reasons).
//!
//! Pure data/logic module with zero UI-tree coupling so both docked single-flow
//! and full-canvas two-column views — and W1's `selection.rs` + `app.rs`
//! integration — share one source of truth.

use super::super::{Action, Format, Library, LibraryFilter, LibraryView, Part, USER, tidy};

/// How the browser is mounted in the shell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BrowserMode {
    /// Narrow left rail: single drill-down list (`Libraries → Folders → Playables`)
    /// with breadcrumb bar, one virtualized scroll region, one search bar, and one
    /// explicit action footer.
    #[default]
    Docked,
    /// Full-canvas / empty-rack two-column browse (Libraries left, Results right)
    /// sharing one search bar, one facet row, and one explicit action footer.
    #[cfg_attr(not(test), allow(dead_code))]
    FullCanvas,
}

/// Explicit host/shell context passed into the browser (designed for W1 `selection.rs`
/// integration so the browser never silently guesses a first-open part).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BrowserContext {
    pub mode: BrowserMode,
    /// Explicitly selected active part in the rack (`None` when empty or console-focused).
    pub active_part: Option<usize>,
    /// Optional container width override (when `None`, falls back to `browser_width`
    /// in `Docked` mode or `app.width` in `FullCanvas` mode).
    pub width: Option<f64>,
    /// Whether an isolated, non-mutating preview voice / asset preview is wired.
    /// Defaults to `false` (honest "No preview" state — never fakes audition or
    /// speculatively loads into the rack).
    pub preview_available: bool,
}

impl BrowserContext {
    /// Docked rail browser bound to an explicit `active_part`.
    #[must_use]
    pub const fn docked(active_part: Option<usize>) -> Self {
        Self {
            mode: BrowserMode::Docked,
            active_part,
            width: None,
            preview_available: false,
        }
    }

    /// Full-canvas two-column browser bound to an explicit `active_part` and canvas width.
    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub const fn full_canvas(active_part: Option<usize>, width: f64) -> Self {
        Self {
            mode: BrowserMode::FullCanvas,
            active_part,
            width: Some(width),
            preview_available: false,
        }
    }
}

/// Result-level filter complementing [`LibraryFilter`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ResultFilter {
    #[default]
    All,
    Instruments,
    Snapshots,
    UserPresets,
    /// Surfaces offline, protected/locked, empty libraries, and scan issues honestly.
    Issues,
}

/// User-selected load mode for playable instruments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LoadPreference {
    /// Default safe behavior: instruments add a new part; snapshots/user presets
    /// recall into a compatible part.
    #[default]
    Auto,
    /// Explicitly add as a new part.
    Add,
    /// Explicitly replace the named active part.
    Replace,
}

/// Classification of a preset row inside a library.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PresetKind {
    Instrument,
    Snapshot,
    User,
}

impl PresetKind {
    #[must_use]
    pub const fn is_recall(self) -> bool {
        matches!(self, Self::Snapshot | Self::User)
    }

    #[must_use]
    pub const fn badge(self) -> Option<&'static str> {
        match self {
            Self::Instrument => None,
            Self::Snapshot => Some("Snapshot"),
            Self::User => Some("User"),
        }
    }
}

/// Identity of the preset currently being loaded by the host, pinned to the
/// requested item even if the user subsequently clicks/picks a different row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LoadingTarget {
    pub library: usize,
    pub preset: usize,
    pub path: String,
}

impl LoadingTarget {
    #[must_use]
    pub fn matches(&self, library: usize, preset: usize, path: &str) -> bool {
        self.library == library
            && self.preset == preset
            && (self.path.is_empty() || path.is_empty() || self.path == path)
    }
}

/// UI-local single-flow browser state persisted across frames in `ui.local`.
#[derive(Clone, Debug, Default)]
pub struct BrowserUiState {
    /// Explicit removable search scope (`In <Library> ×`). `None` searches all
    /// indexed libraries.
    pub scope_library: Option<usize>,
    /// Result-level filter (`All`, `Instruments`, `Snapshots`, `UserPresets`, `Issues`).
    pub result_filter: ResultFilter,
    /// Explicit user load intent preference (`Auto`, `Add`, `Replace`).
    pub load_preference: LoadPreference,
    /// Active loading indicator bound to the requested preset rather than `view.picked`.
    pub loading_target: Option<LoadingTarget>,
    /// Explicit compatible part selection when recalling a snapshot with multiple
    /// matching parts in the rack.
    pub recall_part: Option<usize>,
    /// Resizable left-column width in `BrowserMode::FullCanvas` (`0.0` = default).
    pub full_left_width: f32,
}

/// Concrete named operation that will execute when loading a picked preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LoadKind {
    Add,
    Replace { part: usize },
    Recall { part: usize },
}

/// Honest reason a picked preset cannot currently be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadUnavailable {
    Offline { reason: String },
    Protected { system: String, detail: String },
    NoCompatiblePart { library: String },
}

/// Resolved load intent for a `(library, preset)` pair against the current rack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadPlan {
    Ready {
        kind: LoadKind,
        label: String,
        detail: String,
    },
    Unavailable {
        reason: LoadUnavailable,
        label: String,
        detail: String,
    },
}

impl LoadPlan {
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    #[allow(dead_code)]
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Ready { label, .. } | Self::Unavailable { label, .. } => label,
        }
    }

    #[allow(dead_code)]
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Ready { detail, .. } | Self::Unavailable { detail, .. } => detail,
        }
    }
}

/// Human-friendly display name for a rack slot (`"02 Viola"`).
///
/// `slot_id` is the 0-based stable host slot (typically from [`crate::app::selection::slot_id_of`]).
#[must_use]
pub fn part_slot_label(slot_id: usize, part: &Part) -> String {
    let slot = slot_id + 1;
    let raw = if part.name.trim().is_empty() {
        tidy::library(&part.library)
    } else {
        tidy::clean_name(&part.name)
    };
    let name = raw.trim();
    if name.is_empty() {
        format!("{slot:02} Part {slot}")
    } else {
        format!("{slot:02} {name}")
    }
}

/// True ONLY when a library is genuinely playable: online (`offline.is_none()`),
/// unprotected, and containing at least one preset. Offline libraries are NEVER
/// considered playable.
#[must_use]
pub fn is_library_playable(library: &Library) -> bool {
    library.offline.is_none() && !library.protection.is_protected() && !library.presets.is_empty()
}

/// True when a library has a user-visible issue (offline/missing folder,
/// DRM-protected/unsupported, or empty with zero indexed presets).
#[must_use]
pub fn is_library_issue(library: &Library) -> bool {
    library.offline.is_some() || library.protection.is_protected() || library.presets.is_empty()
}

/// Unified format scope predicate shared by Libraries, Search, Favorites, and Recent.
#[must_use]
pub fn in_format_scope(library: &Library, view: LibraryView, format: Format) -> bool {
    view == LibraryView::Unified || library.format == format
}

/// Unified library filter predicate shared across Libraries, Search, Favorites,
/// and Recent. `Playable` strictly excludes offline and protected packs.
#[must_use]
pub fn library_passes_filter(
    library: &Library,
    filter: LibraryFilter,
    result_filter: ResultFilter,
) -> bool {
    let base = match filter {
        LibraryFilter::All => true,
        LibraryFilter::Playable => is_library_playable(library),
        LibraryFilter::HasSnapshots => !library.recalls.is_empty(),
        LibraryFilter::Locked => library.protection.is_protected(),
    };
    if !base {
        return false;
    }
    match result_filter {
        ResultFilter::All => true,
        ResultFilter::Instruments => library
            .presets
            .iter()
            .enumerate()
            .any(|(i, _)| preset_kind(library, i) == PresetKind::Instrument),
        ResultFilter::Snapshots => library
            .presets
            .iter()
            .enumerate()
            .any(|(i, _)| preset_kind(library, i) == PresetKind::Snapshot),
        ResultFilter::UserPresets => library
            .presets
            .iter()
            .enumerate()
            .any(|(i, _)| preset_kind(library, i) == PresetKind::User),
        ResultFilter::Issues => is_library_issue(library),
    }
}

/// Classifies a preset entry inside `library` as an Instrument, Snapshot, or User preset.
#[must_use]
pub fn preset_kind(library: &Library, preset: usize) -> PresetKind {
    let Some(raw) = library.presets.get(preset) else {
        return PresetKind::Instrument;
    };
    if raw.starts_with(USER) {
        return PresetKind::User;
    }
    if library.recalls.contains(&preset) {
        return PresetKind::Snapshot;
    }
    let is_nksn = raw
        .rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("nksn"));
    if is_nksn {
        PresetKind::Snapshot
    } else {
        PresetKind::Instrument
    }
}

/// Unified per-preset filter predicate shared across Folder browse, Global search,
/// Favorites, and Recent rows.
#[must_use]
pub fn preset_passes_filters(
    library: &Library,
    preset: usize,
    view: LibraryView,
    format: Format,
    filter: LibraryFilter,
    result_filter: ResultFilter,
) -> bool {
    if !in_format_scope(library, view, format) {
        return false;
    }
    let base_ok = match filter {
        LibraryFilter::All => true,
        LibraryFilter::Playable => is_library_playable(library),
        LibraryFilter::HasSnapshots => !library.recalls.is_empty(),
        LibraryFilter::Locked => library.protection.is_protected(),
    };
    if !base_ok {
        return false;
    }
    match result_filter {
        ResultFilter::All => true,
        ResultFilter::Instruments => preset_kind(library, preset) == PresetKind::Instrument,
        ResultFilter::Snapshots => preset_kind(library, preset) == PresetKind::Snapshot,
        ResultFilter::UserPresets => preset_kind(library, preset) == PresetKind::User,
        ResultFilter::Issues => is_library_issue(library),
    }
}

/// Returns all 0-based part indices currently loaded with `(library, preset)`.
/// Distinguishes duplicate filenames across subfolders and libraries.
#[must_use]
pub fn loaded_slots(library: &Library, preset: usize, parts: &[Part]) -> Vec<usize> {
    let path = library.presets.get(preset).map_or("", String::as_str);
    parts
        .iter()
        .enumerate()
        .filter_map(|(idx, part)| {
            let exact = part.library == library.name && part.preset == Some(preset);
            let by_path = part.preset.is_none()
                && !path.is_empty()
                && (part.library.is_empty() || part.library == library.name)
                && part.name == path;
            (exact || by_path).then_some(crate::app::selection::slot_id_of(parts, idx))
        })
        .collect()
}

/// Formats loaded slot numbers as a distinct check badge (`"✓ 02"`, `"✓ 01, 03"`).
#[must_use]
pub fn format_loaded_badge(slots: &[usize]) -> Option<String> {
    if slots.is_empty() {
        return None;
    }
    let joined = slots
        .iter()
        .map(|&s| format!("{:02}", s + 1))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!("\u{2713} {joined}"))
}

/// The folder immediately below Snapshots identifies the base even when
/// several category folders separate it from the selected patch.
fn snapshot_parent(path: &str) -> Option<&str> {
    let mut components = path.rsplit(['/', '\\']).skip(1);
    let mut child = components.next()?;
    for parent in components {
        if parent.eq_ignore_ascii_case("Snapshots") || parent.eq_ignore_ascii_case("Kontakt") {
            return Some(child);
        }
        child = parent;
    }
    None
}

fn compatible_part(lib: &Library, part: &Part, parent: Option<&str>) -> bool {
    if lib.name.is_empty() || part.library != lib.name {
        return false;
    }
    let Some(parent) = parent else { return true };
    let Some(file) = part
        .health_summary
        .as_ref()
        .and_then(|h| h.source_file.as_deref())
        .or(part.file_path.as_deref())
    else {
        return false;
    };
    let stem = std::path::Path::new(file)
        .file_stem()
        .and_then(|s| s.to_str());
    stem.is_some_and(|stem| stem.eq_ignore_ascii_case(parent))
}

/// Resolves the explicit, named load operation for `(library, preset)`.
///
/// - Offline / protected libraries return [`LoadPlan::Unavailable`] with an honest reason.
/// - Snapshots & user presets target `active_part` when compatible, else a compatible
///   part (honoring `recall_part` override when multiple match), and NEVER silently
///   overwrite an incompatible active or first-open part!
/// - Instruments default to [`LoadKind::Add`] (`"Add part"`); [`LoadPreference::Replace`]
///   explicitly names `active_part` (`"Replace → 02 Viola"`).
#[must_use]
pub fn resolve_load_intent(
    libraries: &[Library],
    parts: &[Part],
    active_part: Option<usize>,
    library: usize,
    preset: usize,
    preference: LoadPreference,
    recall_part: Option<usize>,
) -> LoadPlan {
    let Some(lib) = libraries.get(library) else {
        return LoadPlan::Unavailable {
            reason: LoadUnavailable::NoCompatiblePart {
                library: String::new(),
            },
            label: "Unavailable".to_owned(),
            detail: "Library is no longer indexed".to_owned(),
        };
    };
    let lib_title = tidy::library(&lib.name).to_owned();
    if let Some(why) = &lib.offline {
        return LoadPlan::Unavailable {
            reason: LoadUnavailable::Offline {
                reason: why.clone(),
            },
            label: "Offline \u{b7} Locate\u{2026}".to_owned(),
            detail: format!("{lib_title} is offline ({why}). Locate its folder to load."),
        };
    }
    if let super::super::Protection::Protected { system, detail } = &lib.protection {
        return LoadPlan::Unavailable {
            reason: LoadUnavailable::Protected {
                system: system.clone(),
                detail: detail.clone(),
            },
            label: format!("Locked ({system})"),
            detail: detail.clone(),
        };
    }
    let kind = preset_kind(lib, preset);
    let patch_name = lib
        .presets
        .get(preset)
        .map_or("", |p| tidy::clean_name(tidy::name(&lib.name, p)));

    if kind.is_recall() {
        let path = lib
            .preset_paths
            .get(preset)
            .or_else(|| lib.presets.get(preset));
        let parent = path.and_then(|p| snapshot_parent(p));
        let unknown_base = kind == PresetKind::Snapshot
            && parent.is_none()
            && lib.preset_paths.get(preset).is_some_and(|p| !p.is_empty());
        let matches = |idx: &usize| {
            !unknown_base
                && parts
                    .get(*idx)
                    .is_some_and(|part| compatible_part(lib, part, parent))
        };
        let chosen = recall_part
            .filter(matches)
            .or_else(|| active_part.filter(matches))
            .or_else(|| (0..parts.len()).find(matches));
        if let Some(part_idx) = chosen
            && let Some(part) = parts.get(part_idx)
        {
            let target = part_slot_label(crate::app::selection::slot_id_of(parts, part_idx), part);
            return LoadPlan::Ready {
                kind: LoadKind::Recall { part: part_idx },
                label: format!("Recall \u{2192} {target}"),
                detail: format!("Recall \"{patch_name}\" into compatible part {target}"),
            };
        }
        // The loader resolves the actual base using the snapshot folder,
        // metadata and known instruments. Never replace an unrelated part.
        return LoadPlan::Ready {
            kind: LoadKind::Add,
            label: if kind == PresetKind::Snapshot {
                "Load snapshot"
            } else {
                "Load preset"
            }
            .to_owned(),
            detail: format!("Open {patch_name} with its base instrument in a new part"),
        };
    }

    if preference == LoadPreference::Replace
        && let Some(part_idx) = active_part
        && let Some(part) = parts.get(part_idx)
    {
        let target = part_slot_label(crate::app::selection::slot_id_of(parts, part_idx), part);
        return LoadPlan::Ready {
            kind: LoadKind::Replace { part: part_idx },
            label: format!("Replace \u{2192} {target}"),
            detail: format!("Replace {target} with \"{patch_name}\""),
        };
    }

    LoadPlan::Ready {
        kind: LoadKind::Add,
        label: "Add part".to_owned(),
        detail: format!("Add \"{patch_name}\" to a new part"),
    }
}

/// Emits the host [`Action`] corresponding to a [`LoadPlan::Ready`].
/// Returns `true` when an action was emitted, `false` when unavailable.
pub fn emit_load_plan(
    plan: &LoadPlan,
    library: usize,
    preset: usize,
    out: &mut Vec<Action>,
) -> bool {
    let LoadPlan::Ready { kind, .. } = plan else {
        return false;
    };
    match *kind {
        LoadKind::Add => out.push(Action::Load {
            library,
            preset,
            into: None,
        }),
        LoadKind::Replace { part } => out.push(Action::Replace {
            part,
            library,
            preset,
        }),
        LoadKind::Recall { part } => out.push(Action::Load {
            library,
            preset,
            into: Some(part),
        }),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Protection;

    fn sample_libraries() -> Vec<Library> {
        vec![
            Library {
                name: "Strings".into(),
                format: Format::Kontakt,
                presets: vec![
                    "Long/Sus Soft.nki".into(),
                    "Snapshots/Airy.nksn".into(),
                    "User/My Warm Sus.kontra".into(),
                ],
                recalls: vec![1],
                ..Library::default()
            },
            Library {
                name: "Brass".into(),
                format: Format::Uvi,
                presets: vec!["Horns/Horn Solo.uvip".into()],
                offline: Some("Drive disconnected".into()),
                ..Library::default()
            },
            Library {
                name: "Locked Pack".into(),
                format: Format::Kontakt,
                presets: vec!["Secret.nki".into()],
                protection: Protection::Protected {
                    system: "NKX".into(),
                    detail: "Encrypted archive".into(),
                },
                ..Library::default()
            },
        ]
    }

    #[test]
    fn offline_and_protected_libraries_are_never_playable_and_appear_in_issues() {
        let libs = sample_libraries();
        assert!(is_library_playable(&libs[0]));
        assert!(!is_library_issue(&libs[0]));

        assert!(
            !is_library_playable(&libs[1]),
            "offline library must never be labeled playable"
        );
        assert!(is_library_issue(&libs[1]));
        assert!(!library_passes_filter(
            &libs[1],
            LibraryFilter::Playable,
            ResultFilter::All
        ));
        assert!(library_passes_filter(
            &libs[1],
            LibraryFilter::All,
            ResultFilter::Issues
        ));

        assert!(!is_library_playable(&libs[2]));
        assert!(is_library_issue(&libs[2]));
        assert!(library_passes_filter(
            &libs[2],
            LibraryFilter::All,
            ResultFilter::Issues
        ));
    }

    #[test]
    fn instrument_defaults_to_add_and_replace_names_explicit_active_part() {
        let libs = sample_libraries();
        let parts = vec![
            Part {
                name: "Keys".into(),
                library: "Piano".into(),
                open: true,
                ..Part::default()
            },
            Part {
                name: "Viola".into(),
                library: "Strings".into(),
                open: false,
                ..Part::default()
            },
        ];

        // Auto mode for an instrument NEVER silently overwrites first-open Part 0!
        let auto = resolve_load_intent(&libs, &parts, Some(1), 0, 0, LoadPreference::Auto, None);
        assert_eq!(auto.label(), "Add part");
        assert!(matches!(
            auto,
            LoadPlan::Ready {
                kind: LoadKind::Add,
                ..
            }
        ));

        // Explicit Replace targets active_part (1 = 02 Viola), NOT first-open Part 0!
        let rep = resolve_load_intent(&libs, &parts, Some(1), 0, 0, LoadPreference::Replace, None);
        assert_eq!(rep.label(), "Replace \u{2192} 02 Viola");
        let mut actions = Vec::new();
        assert!(emit_load_plan(&rep, 0, 0, &mut actions));
        assert_eq!(
            actions,
            vec![Action::Replace {
                part: 1,
                library: 0,
                preset: 0
            }]
        );
    }

    #[test]
    fn snapshot_recall_targets_compatible_part_and_refuses_incompatible_overwrite() {
        let libs = sample_libraries();
        let parts = vec![
            Part {
                name: "Keys".into(),
                library: "Piano".into(),
                open: true,
                ..Part::default()
            },
            Part {
                name: "Viola".into(),
                library: "Strings".into(),
                open: false,
                ..Part::default()
            },
        ];

        // Active part 1 (Strings) is compatible -> Recall -> 02 Viola.
        let ok = resolve_load_intent(&libs, &parts, Some(1), 0, 1, LoadPreference::Auto, None);
        assert_eq!(ok.label(), "Recall \u{2192} 02 Viola");
        let mut actions = Vec::new();
        assert!(emit_load_plan(&ok, 0, 1, &mut actions));
        assert_eq!(
            actions,
            vec![Action::Load {
                library: 0,
                preset: 1,
                into: Some(1)
            }]
        );

        // Only incompatible part in rack -> refuses to overwrite Piano!
        let only_piano = vec![Part {
            name: "Keys".into(),
            library: "Piano".into(),
            open: true,
            ..Part::default()
        }];
        let blocked = resolve_load_intent(
            &libs,
            &only_piano,
            Some(0),
            0,
            1,
            LoadPreference::Auto,
            None,
        );
        let mut actions = Vec::new();
        assert!(emit_load_plan(&blocked, 0, 1, &mut actions));
        assert_eq!(
            actions,
            [Action::Load {
                library: 0,
                preset: 1,
                into: None
            }]
        );

        // Offline library returns honest offline reason.
        let offline = resolve_load_intent(&libs, &parts, Some(0), 1, 0, LoadPreference::Auto, None);
        assert!(!offline.is_ready());
        assert!(offline.label().contains("Offline"));
    }

    #[test]
    fn nested_snapshot_opens_its_parent_and_never_replaces_a_sibling() {
        assert_eq!(
            snapshot_parent(r"C:\User Content\Kontakt\Viola\Pad.nksn"),
            Some("Viola")
        );
        let mut libs = sample_libraries();
        libs[0].preset_paths = vec![
            String::new(),
            r"C:\Pack\Snapshots\Viola\Factory\Soft\Airy.nksn".into(),
        ];
        let part = |name: &str| Part {
            library: "Strings".into(),
            file_path: Some(format!("/Pack/{name}.nki")),
            ..Part::default()
        };
        let plan = |parts: &[Part]| {
            resolve_load_intent(&libs, parts, Some(0), 0, 1, LoadPreference::Replace, None)
        };
        for parts in [vec![], vec![part("Cello")]] {
            assert!(matches!(
                plan(&parts),
                LoadPlan::Ready {
                    kind: LoadKind::Add,
                    ..
                }
            ));
        }
        assert!(matches!(
            plan(&[part("Cello"), part("Viola")]),
            LoadPlan::Ready {
                kind: LoadKind::Recall { part: 1 },
                ..
            }
        ));
    }

    #[test]
    fn loaded_slots_and_badge_distinguish_duplicate_paths_and_format_slots() {
        let libs = [
            Library {
                name: "Strings".into(),
                presets: vec!["FolderA/Init.nki".into(), "FolderB/Init.nki".into()],
                ..Library::default()
            },
            Library {
                name: "Brass".into(),
                presets: vec!["FolderA/Init.nki".into()],
                ..Library::default()
            },
        ];
        let parts = vec![
            Part {
                name: "Other".into(),
                library: "Brass".into(),
                preset: Some(0),
                ..Part::default()
            },
            Part {
                name: "Init.nki".into(),
                library: "Strings".into(),
                preset: Some(0),
                ..Part::default()
            },
        ];
        let s00 = loaded_slots(&libs[0], 0, &parts);
        assert_eq!(s00, vec![1]);
        assert_eq!(format_loaded_badge(&s00).as_deref(), Some("\u{2713} 02"));
        assert!(loaded_slots(&libs[0], 1, &parts).is_empty());
        assert_eq!(loaded_slots(&libs[1], 0, &parts), vec![0]);
    }
}
