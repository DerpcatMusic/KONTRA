//! The editor: header (stats, master, switches), browser, Rack/Report tabs,
//! docked mixer, and keyboard along the foot. Built each frame from [`App`],
//! emitting [`Action`]s for the host.

mod browser;
mod editor;
mod find;
mod mixer;
mod part;
mod pick;
mod preset;
mod rack;
mod report;
pub mod selection;
mod settings;
mod sound;
mod tidy;

pub use kontra_ui_model::Presentation;
pub use preset::{PresetEdit, USER};
pub use selection::{LeftRail, PerformMode, SelectionState, SlotTarget, Workspace};
pub use settings::{Release, changelog, mirror, page};
pub use sound::{Envelope, Filter, Param, Pass, Sound};

use kontra_design::ui::{self, Plane, PressTone, SwitchKind, TextSize, TextTone};
use kontra_design::{
    Icon, Keys, Response, Tone, a11y_button, a11y_role, activated, dim, edges, glyph, hhair,
    hstrip, htight, icon_button, mono_cap, note_name, seam, section, tab, tally, toggle_menu,
};
use kontra_ui_model::Interface;
use morf::{col, dsl::*, fits, row, runtime::*, stack};

use morf_kit_overlay::{Edge, MenuItem, MenuPlace, action_menu_at, item, splitter};
use morf_kit_shell::{Shell, ShellModal};

use crate::Pictures;
use crate::theme::{CONTROL, HAIR, MARK, SIDEBAR, SMALL, SPACE, TEXT, TIGHT, ink, secondary};

const DESIGN_WIDTH: f64 = 1180.;
/// The header strip.
const BAR: f32 = CONTROL + 2. * TIGHT;
/// The piano strip under the work area.
const KEYBED: f32 = CONTROL * 2.;
const BROWSER_SHARE: f64 = 0.25;

/// Interface scales on offer, in percent.
pub const SCALES: [u32; 7] = [50, 67, 75, 100, 125, 150, 200];

/// Library face scales on offer: 0 = smooth fit, or fixed zoom preset.
/// Indices `0..=3` preserve existing saved state and test contracts (`0=Fit`, `1=100%`, `2=150%`, `3=200%`),
/// with `4=50%`, `5=75%`, and `6=125%` ordered monotonically in the Settings menu via [`FACE_SCALE_MENU`].
pub const FACE_SCALES: [f64; 7] = [0., 1., 1.5, 2., 0.5, 0.75, 1.25];

/// Display order `(face_scale_index, label)` for the Settings zoom dropdown.
pub const FACE_SCALE_MENU: [(usize, &str); 7] = [
    (0, "Fit"),
    (4, "50%"),
    (5, "75%"),
    (1, "100%"),
    (6, "125%"),
    (2, "150%"),
    (3, "200%"),
];

/// Compile-time build metadata shown in About.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Build {
    pub version: &'static str,
    pub revision: &'static str,
    pub built: &'static str,
    pub target: &'static str,
    pub formats: &'static str,
    pub changelog: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateInfo {
    pub status: String,
    pub checking: bool,
    pub available: bool,
    /// Only signed plug-in builds support unattended installation.
    pub automatic: Option<bool>,
}

/// Everything the editor shows; `view` is editor-owned state.
#[derive(Debug, Default)]
pub struct App {
    pub libraries: Vec<Library>,
    pub recent: Vec<(usize, usize)>,
    pub parts: Vec<Part>,
    pub stats: Stats,
    pub master: f64,
    pub level: f64,
    /// True stereo Master peak meter `[L, R]` (`0.0..=1.0`).
    pub master_level: [f64; 2],
    /// Keys held on any part, one bit per MIDI note.
    pub held_keys: u128,
    /// Rack-level console mixer channels (`Ch 1`..`Ch 16`) + Master inserts.
    pub console: kontra_protocol::mixer::ConsoleMixer,
    /// Per-channel stereo peak meters (`Ch 1`..`Ch 16`, `0.0..=1.0`).
    pub channel_levels: [[f64; 2]; kontra_protocol::MIXER_CHANNELS],
    pub report: Vec<String>,
    /// Local save feedback, never included in support evidence.
    pub report_notice: Option<String>,
    /// Session entries before the per-part diagnostics in the report.
    pub rack_notice_count: usize,
    /// How often a session entry came again after its first time.
    pub report_repeats: std::sync::Arc<std::collections::BTreeMap<String, u32>>,
    /// Session entries that scrolled out of `report`.
    pub report_omitted: u64,
    pub playback: PlaybackHealth,
    pub report_latent: Vec<String>,
    pub midi_thru: bool,
    /// True when the plugin build/format exposes a real MIDI output port to the host.
    pub midi_thru_supported: bool,
    pub next_channel: bool,
    pub own_output: bool,
    pub build: Build,
    pub updates: Option<UpdateInfo>,
    pub folders: Vec<LibraryFolder>,
    pub scan: Option<ScanProgress>,
    pub scan_summary: Option<ScanSummary>,
    pub scan_issues: Vec<String>,
    /// Scan issues past the ones `scan_issues` lists.
    pub scan_issues_omitted: usize,
    pub snapshot_folder: (String, Option<bool>),
    pub width: f64,
    pub view: View,
    pub pick: Option<FilePick>,
    pub covers: Option<Pictures>,
    pub banners: Option<Pictures>,
    pub loading: Option<Loading>,
    pub load_progress: kontra_protocol::LoadSnapshot,
    pub perf: kontra_protocol::PerfSnapshot,
    /// Dedicated single-library presentation: no browser, Rack/Report tabs,
    /// or add-instrument footer.
    pub single: bool,
    /// Keep the on-screen piano keyboard pinned along the bottom in
    /// single-library mode (set from the config's `keyboard` flag).
    pub single_keyboard: bool,
    /// Display title for single-library mode.
    pub title: String,
    /// Playback tempo shown in the header/part row (host BPM in a DAW, the
    /// standalone app's own tempo in standalone).
    pub bpm: f64,
    /// Editable text of the tempo field while the user types it.
    pub bpm_text: String,
    /// Whether this instance owns its tempo (standalone runner).
    pub bpm_editable: bool,
    /// Settings, About and Diagnostics.
    pub shell: Shell,
    pub surfaces: Surfaces,
    /// Per-instance UI colour look (never shared via process-global state).
    pub look: crate::theme::Look,
}

/// Where the surfaces of [`App::shell`] show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Surfaces {
    /// Over the editor, drawn by [`view`].
    #[default]
    Here,
    /// Where the program around the editor puts them; it closes [`App::shell`] when it takes over.
    Host {
        /// Whether one lies over the editor.
        over: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loading {
    New,
    Part(usize),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub name: String,
    pub dir: String,
    pub format: Format,
    pub protection: Protection,
    pub presets: Vec<String>,
    pub preset_paths: Vec<String>,
    pub recalls: Vec<usize>,
    pub starred: bool,
    pub favorites: Vec<usize>,
    pub art: Vec<String>,
    pub offline: Option<String>,
}

/// DRM protection status surfaced on a browser library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Protection {
    #[default]
    Open,
    Protected {
        system: String,
        detail: String,
    },
}

impl Protection {
    #[must_use]
    pub const fn is_protected(&self) -> bool {
        matches!(self, Self::Protected { .. })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Format {
    Kontra,
    Sfz,
    Sf2,
    DecentSampler,
    Hydrogen,
    Samples,
    #[default]
    Kontakt,
    Uvi,
    Toontrack,
    Ample,
}

impl Format {
    /// All formats in canonical filter chip order.
    pub const ALL: [Self; 10] = [
        Self::Kontakt,
        Self::Uvi,
        Self::Ample,
        Self::Toontrack,
        Self::Kontra,
        Self::Sfz,
        Self::Sf2,
        Self::DecentSampler,
        Self::Hydrogen,
        Self::Samples,
    ];

    /// Human-readable label for chips, scan summaries, and menus.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Kontra => "KONTRA",
            Self::Sfz => "SFZ",
            Self::Sf2 => "SoundFont",
            Self::DecentSampler => "Decent Sampler",
            Self::Hydrogen => "Hydrogen",
            Self::Samples => "Samples",
            Self::Kontakt => "Kontakt",
            Self::Uvi => "UVI",
            Self::Toontrack => "Toontrack",
            Self::Ample => "Ample",
        }
    }
}

/// Counters already transferred by the rack. No per-block logging.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PlaybackHealth {
    pub rate: u32,
    pub voices_stolen: u64,
    pub voices_cut: u64,
    pub notes_refused: u64,
    pub events_refused: u64,
    pub missing_frames: u64,
    pub dropped: u64,
}

impl App {
    /// `entry` of the report, with how often it came when more than once.
    #[must_use]
    pub fn report_line(&self, entry: &str) -> String {
        match self.report_repeats.get(entry) {
            Some(again) => format!("{entry} (×{})", again.saturating_add(1)),
            None => entry.to_owned(),
        }
    }
}

/// Per-slot script compilation or runtime fault status surfaced in the plugin UI
/// and 1-click compatibility report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScriptIssue {
    /// 0-based script slot index.
    pub slot: usize,
    /// Human-readable script slot name (e.g. `"Main"`, `"FX"`).
    pub name: String,
    /// Script dialect label (e.g. `"KSP"`, `"Luau"`).
    pub dialect: String,
    /// Normalized status label: `"compile error"`, `"runtime fault"`, or `"ok"`.
    pub status: String,
    /// Exact compile error or last runtime error message, if any.
    pub detail: String,
    /// Total runtime fault count recorded on this slot.
    pub fault_count: u64,
    /// Structured runtime fault breakdown `(kind, count)` (e.g. `("out_of_range", 3)`).
    pub fault_breakdown: Vec<(String, u64)>,
}

impl ScriptIssue {
    /// True when this script slot failed to compile or parse.
    #[must_use]
    pub fn is_compile_error(&self) -> bool {
        self.status.eq_ignore_ascii_case("compile error")
    }

    /// True when this script slot recorded runtime faults.
    #[must_use]
    pub fn is_runtime_fault(&self) -> bool {
        self.status.eq_ignore_ascii_case("runtime fault") || self.fault_count > 0
    }

    /// True when this script slot is not healthy (`compile error`, `runtime fault`,
    /// or any non-`"ok"` non-empty status).
    #[must_use]
    pub fn is_problem(&self) -> bool {
        self.status != "recovered"
            && (self.is_runtime_fault()
                || (!self.status.is_empty() && !self.status.eq_ignore_ascii_case("ok")))
    }
}

/// Lightweight per-part load & runtime health snapshot surfaced in the part warning
/// banner, Report tab, multi-slot PerfView selector, and exported diagnostics report.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct PartHealth {
    /// Resolved source leaf, including the base NKI behind a snapshot.
    pub source_file: Option<String>,
    /// Detected instrument format label (e.g. `"Kontakt NKI"`, `"UVI"`, `"SFZ"`).
    pub format_label: String,
    /// Total groups in the loaded instrument.
    pub groups: usize,
    /// Total zones translated from the source instrument.
    pub zones_translated: usize,
    /// Total zones successfully prepared for audio playback.
    pub zones_prepared: usize,
    pub zones_dormant: usize,
    pub runtime_gaps: Vec<String>,
    pub unsupported_ui: Vec<String>,
    /// Reasons zones were dropped or unprepared: `(reason, count)`.
    pub unprepared_reasons: Vec<(String, usize)>,
    /// Missing audio samples, convolution IRs, or unresolved UI assets.
    pub missing_files: Vec<String>,
    /// Available `make_perfview` script slots: `(slot_index, label)`.
    pub perf_slots: Vec<(usize, String)>,
    /// Currently active performance view script slot index.
    pub active_perf_slot: usize,
}

impl PartHealth {
    /// Number of translated zones that were not prepared for playback.
    #[must_use]
    pub fn dropped_zones(&self) -> usize {
        self.zones_translated
            .saturating_sub(self.zones_prepared)
            .saturating_sub(self.zones_dormant)
    }

    /// True when this part has dropped/unprepared zones or missing files/assets.
    #[must_use]
    pub fn has_issues(&self) -> bool {
        self.dropped_zones() > 0
            || !self.unprepared_reasons.is_empty()
            || !self.missing_files.is_empty()
            || !self.runtime_gaps.is_empty()
            || !self.unsupported_ui.is_empty()
    }
}

#[derive(Debug, Default)]
pub struct Part {
    /// Stable host rack slot ID (`0..MAX_PARTS`), independent of visual display order.
    pub slot: usize,
    /// Monotonic load generation of the instrument occupying [`Self::slot`].
    pub generation: u64,
    pub name: String,
    pub library: String,
    pub file_path: Option<String>,
    pub preset: Option<usize>,
    pub modified: bool,
    pub channel: u8,
    pub output: u8,
    pub volume: f64,
    pub pan: f64,
    pub tune: f64,
    pub level: Vec<[f64; 2]>,
    pub solo: bool,
    pub mute: bool,
    pub note_length: bool,
    pub velocity: u8,
    pub articulations: Vec<(String, Option<u8>)>,
    pub articulation: usize,
    pub default_articulation: usize,
    /// True when [`Self::articulations`] map to real engine keyswitches (playable &
    /// orderable); false when derived for inspection/filtering only.
    pub articulations_playable: bool,
    /// Lightweight live Perform macros projected immediately on load (no Edit visit needed).
    pub macros: Vec<kontra_protocol::edit::EditorMacro>,
    /// Inclusive playable MIDI key range `(lo, hi)` projected immediately on load.
    pub key_range: Option<(u8, u8)>,
    /// Total prepared/translated zone count projected immediately on load.
    pub zone_count: usize,
    pub keys: Vec<(u8, u8)>,
    pub needs: Vec<String>,
    pub info: Vec<(String, String)>,
    pub scripts: Vec<String>,
    pub groups: Vec<String>,
    pub zones: Vec<Zone>,
    pub sounds: Vec<Sound>,
    pub mixer: kontra_protocol::mixer::MixerModel,
    /// Inline patch mixer strips expanded beside this part's strip in the dock.
    pub mixer_expanded: bool,
    pub face: Option<Face>,
    pub open: bool,
    pub tab: PartTab,
    pub look: Option<Presentation>,
    pub editor: Option<kontra_protocol::edit::EditorSnapshot>,
    /// Active MIDI program number (`0..=127`) when this part holds an `.nkb` bank.
    pub bank_program: Option<u8>,
    /// Sorted `(program_number, name)` entries when this part holds an `.nkb` bank.
    pub bank_programs: Vec<(u8, String)>,
    /// Armed MIDI CC Learn widget name & optional cell on this part, if any.
    pub cc_learn_armed: Option<(String, Option<usize>)>,
    /// Bound MIDI CC assignments `(widget_name, cell, cc_number)` on this part.
    pub cc_bindings: Vec<(String, Option<usize>, u8)>,
    /// Per-slot script compilation & runtime fault status.
    pub script_issues: Vec<ScriptIssue>,
    /// Structured per-part load & runtime health snapshot.
    pub health_summary: Option<PartHealth>,
}

impl Part {
    /// True when this part has any user-visible warning: `needs`, failing/faulting
    /// script slots, unprepared/dropped zones, or missing files/assets.
    #[must_use]
    pub fn has_health_warning(&self) -> bool {
        !self.needs.is_empty()
            || self.script_issues.iter().any(ScriptIssue::is_problem)
            || self
                .health_summary
                .as_ref()
                .is_some_and(PartHealth::has_issues)
    }

    /// True when any script slot failed to compile (highest severity tone).
    #[must_use]
    pub fn has_script_compile_error(&self) -> bool {
        self.script_issues.iter().any(ScriptIssue::is_compile_error)
    }

    /// Concise honest one-line summary for the part warning banner / badge, or
    /// `None` when the part has no warnings.
    #[must_use]
    pub fn health_warning_summary(&self) -> Option<String> {
        if !self.has_health_warning() {
            return None;
        }
        let mut parts = Vec::new();
        let compile_errs = self
            .script_issues
            .iter()
            .filter(|s| s.is_compile_error())
            .count();
        if compile_errs == 1 {
            parts.push("1 script failed to compile".to_owned());
        } else if compile_errs > 1 {
            parts.push(format!("{compile_errs} scripts failed to compile"));
        }
        let runtime_faults: u64 = self
            .script_issues
            .iter()
            .filter(|s| s.is_runtime_fault() && s.is_problem())
            .map(|s| s.fault_count.max(1))
            .sum();
        if runtime_faults == 1 {
            parts.push("1 runtime fault".to_owned());
        } else if runtime_faults > 1 {
            parts.push(format!("{runtime_faults} runtime faults"));
        }
        if let Some(health) = &self.health_summary {
            let gaps = health.runtime_gaps.len() + health.unsupported_ui.len();
            if gaps > 0 {
                parts.push(format!("{gaps} unsupported"));
            }
            let missing = health.missing_files.len();
            if missing == 1 {
                parts.push("1 missing asset".to_owned());
            } else if missing > 1 {
                parts.push(format!("{missing} missing assets"));
            }
            let dropped = health.dropped_zones();
            let unprepared: usize = health.unprepared_reasons.iter().map(|(_, n)| *n).sum();
            let dropped_count = dropped.max(unprepared);
            if dropped_count == 1 {
                parts.push("1 dropped zone".to_owned());
            } else if dropped_count > 1 {
                parts.push(format!("{dropped_count} dropped zones"));
            }
        }
        if parts.is_empty() && !self.needs.is_empty() {
            let n = self.needs.len();
            parts.push(if n == 1 {
                "1 load warning".to_owned()
            } else {
                format!("{n} load warnings")
            });
        }
        Some(parts.join(" · "))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    pub group: usize,
    pub sample: String,
    pub keys: (u8, u8),
    pub velocities: (u8, u8),
    pub root: u8,
    pub tune: f64,
    pub volume: f64,
    pub pan: f64,
}

pub struct Face {
    pub tree: Interface,
    pub pictures: Pictures,
    pub gesture: crate::input::Gesture,
    pub meters: crate::meter::Meters,
}

impl Face {
    /// Records that `self.tree` was mutated so the persistent page index and
    /// outer page memo invalidate with exact granularity (`structural = false`
    /// keeps the cached [`kontra_ui_view::PageIndex`] intact across value/text drags).
    pub fn note_tree_change(&mut self, structural: bool) {
        self.gesture.note_tree_change(structural);
    }
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face")
            .field("widgets", &self.tree.widgets.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PartTab {
    #[default]
    Interface,
    Articulations,
    Mapping,
    Sound,
    Info,
    Scripts,
    Editor,
}

/// Structured health state of a configured library folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum FolderHealth {
    #[default]
    Ok,
    Empty,
    Missing,
    PermissionDenied,
    Error(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryFolder {
    pub path: String,
    pub auto: bool,
    pub health: FolderHealth,
    pub libraries: usize,
    pub patches: usize,
    /// Per-format `(format, libraries, patches)` breakdown.
    pub formats: Vec<(Format, usize, usize)>,
    pub status: String,
    pub hint: Option<String>,
    pub problem: bool,
}

impl LibraryFolder {
    /// Final directory name for compact display, falling back to `path` for roots.
    #[must_use]
    pub fn leaf_name(&self) -> &str {
        self.path
            .rsplit(['/', '\\'])
            .find(|s| !s.is_empty())
            .unwrap_or(&self.path)
    }

    /// Structured health state, inferring from legacy `problem`/`status` fields
    /// when constructed in tests or fixtures without setting `health`.
    #[must_use]
    pub fn effective_health(&self) -> FolderHealth {
        if self.health != FolderHealth::Ok {
            return self.health.clone();
        }
        if self.problem {
            let lower = self.status.to_ascii_lowercase();
            if lower.contains("not found") {
                FolderHealth::Missing
            } else if lower.contains("permission") {
                FolderHealth::PermissionDenied
            } else if lower.starts_with("0 libraries") || self.status.is_empty() {
                FolderHealth::Empty
            } else {
                FolderHealth::Error(self.status.clone())
            }
        } else {
            FolderHealth::Ok
        }
    }
}

impl From<&str> for LibraryFolder {
    fn from(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanProgress {
    pub folder: String,
    pub files: usize,
    pub found: usize,
    pub machine: bool,
}

/// Structured per-format summary shown in the dismissible browser scan banner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanSummary {
    pub id: u64,
    pub root_name: String,
    pub total_libraries: usize,
    pub total_patches: usize,
    /// Per-format `(format, libraries, patches)` breakdown.
    pub by_format: Vec<(Format, usize, usize)>,
}

impl ScanSummary {
    /// Formats a concise one-line scan summary for the browser banner.
    #[must_use]
    pub fn format_banner(&self) -> String {
        if self.by_format.is_empty() {
            return format!("Scanned {} \u{2014} 0 libraries found", self.root_name);
        }
        let breakdown = self
            .by_format
            .iter()
            .map(|(fmt, libs, patches)| {
                let lbl = fmt.label();
                if *patches > 0 {
                    format!("{libs} {lbl} ({patches})")
                } else {
                    format!("{libs} {lbl}")
                }
            })
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        format!("Scanned {} \u{2014} {breakdown}", self.root_name)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub cpu: f64,
    pub peak: f64,
    pub voices: u32,
    pub ram_mb: u32,
    pub samples_mb: u32,
    pub disk_mbs: f64,
    pub cache_mb: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Rack,
    Report,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tiles {
    #[default]
    Compact,
    Grid,
    Cards,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibraryView {
    #[default]
    Unified,
    Separated,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibrarySort {
    #[default]
    NameAsc,
    NameDesc,
    MostPresets,
    FavoritesFirst,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibraryFilter {
    #[default]
    All,
    Playable,
    HasSnapshots,
    Locked,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shelf {
    #[default]
    All,
    Favorites,
    Recent,
}

/// Editor-owned UI state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub tab: Tab,
    pub browser_hidden: bool,
    pub split: f64,
    pub browser_width: f64,
    pub library_view: LibraryView,
    pub format: Format,
    pub shelf: Shelf,
    pub tiles: Tiles,
    pub sort: LibrarySort,
    pub library_filter: LibraryFilter,
    pub search: String,
    pub library: Option<usize>,
    pub preset_search: String,
    pub last: Vec<(usize, usize)>,
    pub reveal: bool,
    pub folder: Vec<String>,
    pub dismissed_scan_summary: Option<u64>,
    pub sheet: Option<Sheet>,
    pub preset_name: String,
    pub select_name: bool,
    pub pick_name: String,
    pub picking: Option<FilePick>,
    pub menu: Option<String>,
    pub files: Option<crate::input::FileDrag>,
    pub pointer: Option<Vec2>,
    pub mixer_open: bool,
    /// The docked mixer's height, dragged at its top edge; 0 is content-derived.
    pub mixer_height: f64,
    pub mixer_wide: bool,
    /// Which mixer insert slot currently has the compact Small FX UI open.
    pub open_fx: Option<OpenFx>,
    /// Set for one frame when [`View::dismiss`] consumed Escape on a menu or sheet,
    /// preventing double-dismissing the floating FX popup in the same keypress.
    pub esc_consumed: bool,
    pub report_search: String,
    pub report_open: Option<usize>,
    pub report_developer: bool,
    /// Where the held articulation is now.
    pub grip: usize,
    pub picked: Option<(usize, usize)>,
    pub clicked: Option<std::time::Instant>,
    pub sound_group: usize,
    /// Explicit multi-group scope in Perform → Controls (`false` = One group by default).
    pub sound_all: bool,
    pub sound_grab: Option<(usize, usize, f64)>,
    pub sound_focus: [usize; 2],
    pub keys_hidden: bool,
    pub keyboard_hidden: bool,
    pub octave: i8,
    pub playing: Option<u8>,
    pub pitch: f64,
    pub modulation: f64,
    pub scale: u32,
    pub face_scale: usize,
    pub face_look: Presentation,
    /// Which sections of the editor's structure tree are folded away.
    pub tree_folds: TreeFolds,
    pub editor_selection: kontra_protocol::edit::EditorSelection,
    /// Authoritative window selection, active slot/generation, display order, and workspace.
    pub selection: SelectionState,
}

/// The sections of the editor's structure tree that are folded away, for every part.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeFolds {
    pub buses: bool,
    pub groups: bool,
}

impl View {
    /// Escape: closes the open menu, else the open sheet, else the open small FX UI.
    pub fn dismiss(&mut self) -> bool {
        if self.menu.take().is_some() {
            self.esc_consumed = true;
            return true;
        }
        if self.sheet.take().is_some() {
            self.esc_consumed = true;
            return true;
        }
        self.open_fx.take().is_some()
    }
}

/// Which mixer insert slot currently has the Studio One-style Small FX UI open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OpenFx {
    Console {
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
    },
    Patch {
        part: usize,
        rack: kontra_protocol::mixer::MixerRack,
        slot: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sheet {
    SavePreset(usize),
    RenamePreset(usize),
    DeletePreset(usize),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilePick {
    pub part: usize,
    pub save: bool,
    pub names: Vec<String>,
}

/// User actions emitted by [`view`] for the host to execute.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Theme(std::collections::BTreeMap<String, String>),
    Load {
        library: usize,
        preset: usize,
        into: Option<usize>,
    },
    Replace {
        part: usize,
        library: usize,
        preset: usize,
    },
    Switch {
        part: usize,
        preset: usize,
    },
    Step {
        part: usize,
        by: i32,
    },
    Preset {
        part: usize,
        edit: PresetEdit,
    },
    Volume(usize, f64),
    Pan(usize, f64),
    Tune(usize, f64),
    Solo(usize, bool),
    Mute(usize, bool),
    /// Play only for the MIDI note length (force a click-free 0 release).
    NoteLength(usize, bool),
    BusVolume {
        part: usize,
        bus: u16,
        db: f64,
    },
    BusPan {
        part: usize,
        bus: u16,
        pan: f64,
    },
    BusSolo {
        part: usize,
        bus: u16,
        solo: bool,
    },
    BusMute {
        part: usize,
        bus: u16,
        mute: bool,
    },
    /// Bus `bus`'s send `send` (`ir::Bus::sends`), linear.
    BusSend {
        part: usize,
        bus: u16,
        send: u8,
        level: f32,
    },
    /// Bus `bus` plays on stem `output` (0 the part's main output).
    BusOutput {
        part: usize,
        bus: u16,
        output: u8,
    },
    /// Auto-assigns all eligible sub-buses of `part` to sequential stems (`st.1..`), keeping Bus 0 on stem `0`.
    BusAutoAssign {
        part: usize,
        skip_aux: bool,
    },
    /// Resets all sub-buses of `part` back to stem `0` in one batched swap.
    BusResetOutputs {
        part: usize,
    },
    /// Toggles mono collapse (`0.5 * (L + R)` pre-rack) vs stereo on IR bus `bus`.
    BusMode {
        part: usize,
        bus: u16,
        mono: bool,
    },
    /// Bypass, or an instrument send level, on slot `slot` of `rack`.
    SlotEdit {
        part: usize,
        rack: kontra_protocol::mixer::MixerRack,
        slot: u8,
        edit: kontra_protocol::mixer::SlotEdit,
    },
    /// Slot `slot` of `rack` becomes effect type `ty`, or empties (`None`).
    SlotSwap {
        part: usize,
        rack: kontra_protocol::mixer::MixerRack,
        slot: u8,
        ty: Option<u16>,
    },
    /// Add/reveal the next rack mixer channel (`Ch 2`..`Ch 16`).
    ConsoleAddChannel,
    /// Remove/reset rack mixer channel `channel` (`channel > 0`).
    ConsoleRemoveChannel(u8),
    ConsoleVolume {
        channel: u8,
        db: f64,
    },
    ConsolePan {
        channel: u8,
        pan: f64,
    },
    ConsoleMute {
        channel: u8,
        mute: bool,
    },
    ConsoleSolo {
        channel: u8,
        solo: bool,
    },
    ConsoleRoute {
        channel: u8,
        route: kontra_protocol::mixer::ChannelRoute,
    },
    ConsoleMode {
        channel: u8,
        mode: kontra_protocol::mixer::ChannelMode,
    },
    ConsoleFxSwap {
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        ty: Option<u16>,
    },
    ConsoleFxBypass {
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        bypassed: bool,
    },
    ConsoleFxParam {
        target: kontra_protocol::mixer::ConsoleTarget,
        slot: u8,
        param: u16,
        norm: f32,
    },
    Channel(usize, u8),
    Output(usize, u8),
    Velocity(usize, u8),
    Articulation(usize, usize),
    Control {
        part: usize,
        widget: usize,
        cell: Option<u32>,
        value: f64,
        keys: kontra_ui_model::UiModifiers,
    },
    /// A note triggered directly by a widget with [`kontra_ui_model::Binding::Note`].
    PartNote {
        part: usize,
        key: u8,
        velocity: u8,
        on: bool,
    },
    /// A `ui_xy` cell moved by the mouse (1 down, 2 up, 3 drag). Carries the
    /// event type scripts read as `$NI_MOUSE_EVENT_TYPE` during the callback.
    ControlMouse {
        part: usize,
        widget: usize,
        cell: u32,
        value: f64,
        keys: kontra_ui_model::UiModifiers,
        event: u8,
    },
    /// A load-time translator option changed by a widget with [`kontra_ui_model::Binding::Rebuild`].
    Rebuild {
        part: usize,
        option: String,
        value: String,
    },
    ControlText {
        part: usize,
        widget: usize,
        text: String,
    },
    ControlDrop {
        part: usize,
        widget: usize,
        drop: bool,
        over: bool,
        items: Vec<(u8, String)>,
    },
    /// A `native_ui` Lua `on_drag_gesture` event (`Start` / `Update` / `Complete`).
    ControlDrag {
        part: usize,
        widget: usize,
        phase: crate::input::DragPhase,
        position: [f64; 2],
        start_position: [f64; 2],
        delta: [f64; 2],
        keys: kontra_ui_model::UiModifiers,
    },
    /// A `native_ui` Lua `on_tap_gesture(double = ...)` double-click event.
    ControlDoubleTap {
        part: usize,
        widget: usize,
        position: [f64; 2],
        keys: kontra_ui_model::UiModifiers,
    },
    Sound {
        part: usize,
        group: Option<usize>,
        param: Param,
        value: f64,
    },
    DefaultArticulation(usize, usize),
    MoveArticulation {
        part: usize,
        from: usize,
        to: usize,
    },
    Duplicate(usize),
    Remove(usize),
    Picked(Option<String>),
    Master(f64),
    /// Standalone playback tempo changed (BPM).
    Bpm(f64),
    Note(u8, bool),
    Pitch(f64),
    Modulation(f64),
    Panic,
    MidiThru(bool),
    Star(usize, bool),
    StarPreset(usize, usize, bool),
    AddFolder,
    /// Opens Settings directly on the Library tab.
    OpenLibrarySettings,
    /// Runs fast cross-platform staged auto-detection of library folders.
    AutoDetectFolders,
    /// Opens a folder picker to atomically replace library folder slot `n`.
    ReplaceFolder(usize),
    ChooseSnapshotFolder,
    /// Resets the custom Kontakt snapshot folder override back to automatic detection.
    ClearSnapshotFolder,
    NewParts {
        next_channel: bool,
        own_output: bool,
    },
    RemoveFolder(usize),
    ScanMachine,
    CancelScan,
    Scale(u32),
    CheckUpdates,
    DownloadUpdate,
    AutomaticUpdates(bool),
    CopyDiagnostics,
    /// Saves the full sanitized compatibility report directly into KONTRA's log
    /// folder as `kontra-report-<timestamp>.txt` off the UI thread.
    SaveDiagnostics,
    /// Switches the active `make_perfview` performance view script slot on `(part, slot)`.
    SelectPerfSlot(usize, usize),
    ExportReport,
    LogFolder,
    Refresh,
    Relink(String),
    Locate(usize),
    Edit {
        part: usize,
        tx_id: u64,
        op: kontra_protocol::edit::EditOp,
    },
    Undo(usize),
    Redo(usize),
    ToggleAB(usize),
    SaveDelta(usize),
    /// Selects program `program` (`0..=127`) on a part holding an `.nkb` instrument bank.
    BankProgram {
        part: usize,
        program: u8,
    },
    /// Arms MIDI CC Learn for `widget` (and optional `cell` axis) of `part`.
    CcLearnArm {
        part: usize,
        widget: usize,
        cell: Option<usize>,
    },
    /// Cancels any active MIDI CC Learn armed mode.
    CcLearnCancel,
    /// Removes the MIDI CC Learn binding on `widget` (and optional `cell`) of `part`.
    CcUnlearn {
        part: usize,
        widget: usize,
        cell: Option<usize>,
    },
    /// Clears all MIDI CC Learn bindings on `part`.
    CcClearAll(usize),
    /// User initiated a MIDI drag-out export from a `ui_label` (`$CONTROL_PAR_DND_BEHAVIOUR = 1`).
    MidiExportDrag {
        part: usize,
        widget: usize,
        area_idx: i32,
    },
    /// Reveals a file or directory in the platform's file manager off the UI thread.
    RevealPath(String),
}

/// The editor for `app`, and what the user did.
pub fn view(ui: &mut Ui, app: &mut App) -> Response<Vec<Action>> {
    kontra_design::with_look(app.look, || view_inner(ui, app))
}

fn view_inner(ui: &mut Ui, app: &mut App) -> Response<Vec<Action>> {
    let mut out = Vec::new();
    kontra_design::use_fonts(ui);
    app.look.sync(ui);
    match ui
        .rect("kontra-root")
        .map(|r| f64::from(r.w))
        .filter(|&w| w > 0.)
    {
        Some(w) if (w - app.width).abs() <= 0.5 => {}
        Some(w) => {
            app.width = w;
            ui.request_frame();
        }
        None => ui.request_frame(),
    }
    if app.single {
        app.view.tab = Tab::Rack;
        app.view.selection.workspace = Workspace::Perform;
        app.view.selection.left_rail = LeftRail::None;
        for p in &mut app.parts {
            p.open = true;
            if p.face.is_some() {
                p.tab = PartTab::Interface;
            }
        }
    } else {
        let mut sel = std::mem::take(&mut app.view.selection);
        sel.sync_from_legacy(&mut app.view, &mut app.parts);
        sel.sync_to_legacy(&mut app.view, &mut app.parts, false);
        app.view.selection = sel;
    }
    let t = app.look.kit();
    let header = (!app.single).then(|| header(ui, &t, app, &mut out));
    if !app.single {
        let mut sel = std::mem::take(&mut app.view.selection);
        sel.sync_to_legacy(&mut app.view, &mut app.parts, false);
        app.view.selection = sel;
    }
    let ws = app.view.selection.workspace;
    let rail = if app.single || ws == Workspace::Health {
        LeftRail::None
    } else {
        app.view.selection.left_rail
    };
    let browser_hidden = rail != LeftRail::Browse;
    let shown = ui.tween("browser-shown", if browser_hidden { 0. } else { 1. });
    let (width, browser_splitter) = browser_edge(ui, &t, app);
    let browser_w = f64::from(shown) * width;
    let mut middle = Vec::new();
    let mut active_part = app.view.selection.active_index(&app.parts);
    let left_w = if browser_w > 0.5 && rail == LeftRail::Browse {
        middle.push(
            ui::region(
                &t,
                Plane::Sidebar,
                browser::view_with(
                    ui,
                    &t,
                    app,
                    browser::BrowserContext::docked(active_part),
                    &mut out,
                )
                .w(Len::Pct(100.)),
            )
            .w(browser_w)
            .shrink(0)
            .clip(),
        );
        middle.push(browser_splitter);
        browser_w
    } else if rail == LeftRail::Parts {
        let parts_w = f64::from(SIDEBAR) * 0.82;
        let prev_active_slot = app.view.selection.active_slot;
        middle.push(
            ui::region(
                &t,
                Plane::Sidebar,
                rack::parts_rail(ui, &t, app, &mut out).w(Len::Pct(100.)),
            )
            .w(parts_w)
            .shrink(0)
            .clip(),
        );
        if app.view.selection.active_slot != prev_active_slot {
            let mut sel = std::mem::take(&mut app.view.selection);
            sel.sync_to_legacy(&mut app.view, &mut app.parts, false);
            app.view.selection = sel;
            active_part = app.view.selection.active_index(&app.parts);
        }
        middle.push(ui::vseam(&t));
        parts_w
    } else {
        0.
    };
    let surface = match app.surfaces {
        Surfaces::Here => app.shell.is_open(),
        Surfaces::Host { over } => over,
    };
    let modal = app.pick.is_some() || app.view.sheet.is_some() || surface;
    let prev_open_fx = app.view.open_fx;
    let had_menu = app.view.menu.is_some() || std::mem::take(&mut app.view.esc_consumed);
    let rack_w = (app.width - left_w).max(0.);
    let mut column = Vec::new();
    let mut mixer_overlays = Vec::new();
    if !app.single && app.view.selection.workspace == Workspace::Mix {
        app.view.mixer_open = true;
        let back = ui::press(
            ui,
            &t,
            "mix-back-perform",
            Some(Icon::Left),
            "Perform",
            PressTone::Quiet,
        );
        if back.changed {
            let mut sel = std::mem::take(&mut app.view.selection);
            sel.apply_workspace_switch(&mut app.view, Workspace::Perform);
            app.view.selection = sel;
        }
        let active_name = active_part
            .and_then(|i| app.parts.get(i).map(|p| (i, p)))
            .map(|(i, p)| {
                let slot_num = selection::slot_id_of(&app.parts, i) + 1;
                format!("{slot_num:02} {}", p.name)
            })
            .unwrap_or_else(|| "Console".to_owned());
        let bar_head = ui::head(
            &t,
            Plane::Sidebar,
            htight([
                ui::text(&t, "Mix", TextSize::Caption, TextTone::Secondary),
                ui::text(&t, active_name, TextSize::Caption, TextTone::Primary),
            ]),
            back.el,
        )
        .shrink(0);
        column.push(bar_head);
        column.push(morf_kit::rule(&t));
        let (mix_body, extras) = mixer::workspace(ui, &t, app, &mut out);
        column.push(mix_body.grow(1).min_w(0).min_h(0));
        mixer_overlays = extras;
        // If user clicked the mixer close button, return cleanly to Perform.
        if !app.view.mixer_open {
            let mut sel = std::mem::take(&mut app.view.selection);
            sel.set_workspace(Workspace::Perform);
            app.view.selection = sel;
        }
    } else {
        let work = main(ui, &t, app, &mut out).grow(1).min_w(0).min_h(0);
        column.push(work);
        if app.view.selection.workspace != Workspace::Health
            && let Some((edge, dock, extras)) = mixer::dock(ui, &t, app, &mut out)
        {
            column.push(edge);
            column.push(dock);
            mixer_overlays = extras;
        }
    }
    let fx_just_opened = app.view.open_fx.is_some() && app.view.open_fx != prev_open_fx;
    let fx_floating = if modal {
        None
    } else {
        mixer::fx_popup(ui, &t, app, fx_just_opened, had_menu, &mut out)
    };
    let pinned_keyboard = app.single && app.single_keyboard;
    let show_keyboard = pinned_keyboard || (!app.single && !app.view.keyboard_hidden);
    if show_keyboard {
        let keyboard = keys(ui, &t, app, rack_w, &mut out, pinned_keyboard);
        if pinned_keyboard || !app.view.keyboard_hidden {
            column.push(morf_kit::rule(&t));
            column.push(
                ui::region(&t, Plane::Shell, keyboard.shrink(0))
                    .shrink(0)
                    .id("keyboard-bar"),
            );
        }
    }
    middle.push(
        col(column)
            .align(Align::Stretch)
            .grow(1)
            .min_w(0)
            .min_h(0)
            .id("work-column"),
    );
    let base = ui::region(
        &t,
        Plane::Stage,
        if let Some(header) = header {
            col![
                ui::region(&t, Plane::Shell, header.shrink(0)).shrink(0),
                loading_bar(&t, app),
                row(middle).grow(1).min_h(0).align(Align::Stretch),
            ]
        } else {
            col![
                loading_bar(&t, app),
                row(middle).grow(1).min_h(0).align(Align::Stretch),
            ]
        }
        .align(Align::Stretch)
        .w(Len::Pct(100.))
        .h(Len::Pct(100.)),
    )
    .when(modal, |e| e.disabled());

    let el = if let Some(pick) = app.pick.clone() {
        let panel = pick::sheet(ui, &t, app, pick, &mut out);
        stack![base, panel.overlay()]
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
    } else if let Some(s) = app.view.sheet {
        let panel = settings::sheet(ui, &t, app, s, &mut out);
        stack![base, panel.overlay()]
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
    } else if surface {
        let over = (app.surfaces == Surfaces::Here)
            .then(|| settings::surface(ui, &t, app, &mut out))
            .flatten();
        stack(std::iter::once(base).chain(over))
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
    } else {
        let mut layers = vec![base];
        if let Some((fx_card, swap_pop)) = fx_floating {
            layers.push(fx_card);
            if let Some(pop) = swap_pop {
                layers.push(pop);
            }
        }
        layers.extend(mixer_overlays);
        if let Some(menu) = browser::context_menu_overlay_with(ui, &t, app, active_part, &mut out) {
            layers.push(menu);
        }
        if let Some(menu) = part::header_context_menu(ui, &t, app, &mut out) {
            layers.push(menu);
        }
        if layers.len() == 1 {
            layers.pop().unwrap_or_else(spacer)
        } else {
            stack(layers).w(Len::Pct(100.)).h(Len::Pct(100.))
        }
    };
    Response {
        el: stack![el]
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
            .id("kontra-root"),
        changed: out,
    }
}

/// The window size single-library mode asks the host for: the face page at
/// 100 % plus KONTRA's slim header, part row, rules and padding — no
/// browser, Rack/Report tabs, or keyboard.
#[must_use]
pub fn single_window_size(app: &App) -> Option<(u32, u32)> {
    let part = app.parts.first()?;
    let face = part.face.as_ref()?;
    let page = face.tree.pages.first()?;
    let row = f64::from(CONTROL + 2. * TIGHT);
    let width = page.size.width + 4. * f64::from(SPACE);
    let keyboard = if app.single_keyboard {
        f64::from(KEYBED + HAIR)
    } else {
        0.
    };
    let height = page.shown_height()
        + row
        + 2. * f64::from(HAIR)
        + f64::from(TIGHT)
        + f64::from(SPACE)
        + keyboard;
    Some((width.ceil().max(1.) as u32, height.ceil().max(1.) as u32))
}

/// The browser's width clamped between `SIDEBAR` and half the window.
pub fn browser_width(view: &View, window: f64) -> f64 {
    let sidebar = f64::from(SIDEBAR);
    let max = (window * 0.5).max(sidebar);
    let wanted = if view.browser_width > 0. {
        view.browser_width
    } else {
        sidebar + BROWSER_SHARE * (window - DESIGN_WIDTH).max(0.)
    };
    wanted.clamp(sidebar, max)
}

/// Recessed `Plane::Well` search entry with inline clear button (`{id}-clear`).
pub(super) fn search_entry(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    id: &str,
    hint: &str,
    value: &mut String,
) -> morf_kit::Response {
    let clear_btn = (!value.is_empty()).then(|| {
        let btn = ui::press(
            ui,
            t,
            format!("{id}-clear"),
            Some(Icon::Close),
            "Clear search",
            PressTone::Quiet,
        );
        if btn.changed {
            value.clear();
        }
        btn
    });
    let cleared = clear_btn.as_ref().is_some_and(|b| b.changed);
    let mut r = ui::entry(ui, t, id, hint, value);
    r.changed |= cleared;
    if let Some(btn) = clear_btn {
        let overlay = row![spacer(), btn.el].align(Align::Center).h(CONTROL);
        r.el = stack![r.el.w(Len::Pct(100.)), overlay].h(CONTROL);
    }
    r.el = r.el.grow(1.0).min_w(CONTROL * 3.0);
    r
}

fn menu_columns(items: &[&str]) -> usize {
    let short = items.len() > 8 && items.iter().all(|i| i.chars().count() <= 4);
    if short { 4 } else { 1 }
}

/// Anchored popup menu on `Plane::Popup` (`ui::menu`) with a crisp 1px `#555555` frame (`ui::framed`).
pub(super) fn framed_menu(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    open: &mut Option<String>,
    anchor: &str,
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let mut shown = open.as_deref() == Some(anchor);
    let was = shown;
    let rows: Vec<MenuItem<usize>> = items
        .iter()
        .enumerate()
        .map(|(i, name)| item(*name, i).selected(selected == Some(i)))
        .collect();
    let place = MenuPlace::default()
        .columns(menu_columns(items))
        .max_height(TEXT * 38.0);
    let (el, changed) = action_menu_at(ui, t, anchor, place, &mut shown, rows);
    if was && !shown {
        *open = None;
    }
    Response {
        changed,
        el: ui::frame_menu(t, el),
    }
}

/// Trigger + hoisted popup menu on `Plane::Popup` with 1px frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn dropdown_floating(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    open: &mut Option<String>,
    id: &str,
    (leading, label_text, tip): (Option<Icon>, &str, &str),
    items: &[&str],
    selected: Option<usize>,
) -> (El, Option<El>, Option<usize>) {
    let hit = activated(ui, id);
    let is_open = toggle_menu(open, id, hit);
    let active = is_open || ui.hovered(id);
    let tint = if active { ink() } else { secondary() };

    let mut cells = Vec::with_capacity(3);
    if let Some(ic) = leading {
        cells.push(glyph(ic, TEXT, tint.clone(), false));
    }
    if !label_text.is_empty() {
        cells.push(ui::text(
            t,
            label_text,
            TextSize::Caption,
            if active {
                TextTone::Primary
            } else {
                TextTone::Secondary
            },
        ));
    }
    cells.push(glyph(
        if is_open { Icon::Up } else { Icon::Down },
        SMALL * 0.9,
        tint,
        false,
    ));

    let face = htight(cells)
        .justify(Justify::Center)
        .pad((TIGHT * 1.5, 0.0))
        .h(CONTROL * 0.9)
        .when(!is_open, |e| e.tip(tip.to_owned()));
    let trigger = if is_open {
        ui::region(t, Plane::Control, face)
    } else {
        face
    }
    .control(a11y_button(tip))
    .cursor(Cursor::Pointer)
    .shrink(0)
    .id(id);
    let trigger = if ui.focus_visible(id) {
        ui::framed(t, trigger)
    } else {
        trigger
    };

    if !is_open {
        return (trigger, None, None);
    }
    let menu = framed_menu(ui, t, open, id, items, selected);
    (trigger, Some(menu.el), menu.changed)
}

/// Inline trigger + anchored popup menu on `Plane::Popup` with 1px frame.
#[allow(clippy::too_many_arguments)]
pub(super) fn dropdown(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    open: &mut Option<String>,
    id: &str,
    face: (Option<Icon>, &str, &str),
    items: &[&str],
    selected: Option<usize>,
) -> Response<Option<usize>> {
    let (trigger, pop, changed) = dropdown_floating(ui, t, open, id, face, items, selected);
    let el = match pop {
        Some(m) => stack![trigger, m].shrink(0),
        None => trigger,
    };
    Response { changed, el }
}

fn browser_edge(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App) -> (f64, El) {
    let sidebar = SIDEBAR;
    let max = ((app.width * 0.5) as f32).max(sidebar);
    let default_w =
        (sidebar + (BROWSER_SHARE * (app.width - DESIGN_WIDTH).max(0.)) as f32).clamp(sidebar, max);
    let before = browser_width(&app.view, app.width) as f32;
    let mut w = before;
    let handle = splitter("browser-edge", &mut w, Edge::Left, sidebar..=max)
        .default_size(default_w)
        .el(ui, t)
        .tip("Drag to widen the browser, double-click to reset");
    if ui.double_click("browser-edge") {
        app.view.browser_width = 0.0;
    } else if (w - before).abs() > 0.01 {
        app.view.browser_width = f64::from(w);
    }
    let handle = ui::region(t, Plane::Sidebar, handle).shrink(0);
    (browser_width(&app.view, app.width), handle)
}

fn master_level_bar(t: &morf_kit::Tokens, level: f32) -> El {
    let norm = level.clamp(0.0, 1.0);
    let mut b = morf_kit_data::Ballistics::new(-60.0);
    let db = b.floor * (1.0 - norm);
    b.shown = db;
    b.hold = db;
    let meter = morf_kit_data::meter(t, b).horizontal(true).el();
    ui::region(t, Plane::Well, meter)
        .pass_through()
        .size(TEXT * 4., MARK)
        .id("master-level")
}

fn loading_bar(t: &morf_kit::Tokens, app: &App) -> El {
    if app.loading.is_none() {
        return morf_kit::rule(t);
    }
    ui::region(t, Plane::Control, row![].w(Len::Pct(100.)).h(HAIR))
        .shrink(0)
        .a11y(a11y_role("Loading", "progressbar", None))
}

fn main(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, out: &mut Vec<Action>) -> El {
    if app.single {
        return rack::view(ui, t, app, out)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.));
    }
    match app.view.selection.workspace {
        Workspace::Perform | Workspace::Edit | Workspace::Mix => rack::view(ui, t, app, out),
        Workspace::Health => {
            let back_label = format!("Back to {}", app.view.selection.previous_workspace.label());
            let back = ui::press(
                ui,
                t,
                "health-back",
                Some(Icon::Left),
                &back_label,
                PressTone::Quiet,
            );
            if back.changed {
                app.view.selection.leave_health();
                app.view.tab = Tab::Rack;
            }
            let head = ui::head(
                t,
                Plane::Sidebar,
                ui::text(t, "Health & Report", TextSize::Caption, TextTone::Primary),
                back.el,
            )
            .shrink(0);
            col![
                head,
                morf_kit::rule(t),
                report::view(ui, t, app, out).grow(1).min_h(0),
            ]
            .align(Align::Stretch)
        }
    }
    .w(Len::Pct(100.))
    .h(Len::Pct(100.))
}

/// Primary musical destinations (`Perform · Edit · Mix`), standing on the header's bottom seam.
fn pages(ui: &mut Ui, app: &mut App) -> El {
    let current = app.view.selection.workspace;
    let tabs = Workspace::PRIMARY.map(|(which, label, id)| {
        let r = tab(ui, id, label, current == which);
        if r.changed {
            let mut sel = std::mem::take(&mut app.view.selection);
            sel.apply_workspace_switch(&mut app.view, which);
            app.view.selection = sel;
        }
        r.el.h(BAR)
    });
    row(tabs).shrink(0)
}

/// The playback-tempo readout/field: editable in the standalone runner, a
/// read-only host tempo in a DAW.
pub(crate) fn tempo(
    ui: &mut Ui,
    t: &morf_kit::Tokens,
    app: &mut App,
    id: &str,
    out: &mut Vec<Action>,
) -> El {
    if !app.bpm_editable {
        return htight([
            glyph(Icon::Clock, TEXT, secondary(), false),
            mono_cap(format!("{:.0} BPM", app.bpm))
                .lines(1)
                .reserve("000 BPM")
                .shrink(0),
        ])
        .shrink(0)
        .tip(format!("Host tempo: {:.0} BPM", app.bpm));
    }
    let entry_id = format!("{id}-value");
    let focused = ui.focused(entry_id.as_str());
    if !focused {
        let text = format!("{:.0}", app.bpm);
        if app.bpm_text != text {
            app.bpm_text = text;
        }
    }
    let mut response = ui::entry(ui, t, entry_id.as_str(), "120", &mut app.bpm_text);
    let submitted = response.submitted;
    let wheel = ui.wheel_over(entry_id.as_str()).y;
    let wheel_step = if wheel < -0.5 {
        1
    } else if wheel > 0.5 {
        -1
    } else {
        0
    };
    let key_step = if focused {
        ui.keys()
            .iter()
            .map(|k| match k.key {
                Key::Up => 1i64,
                Key::Down => -1,
                _ => 0,
            })
            .sum::<i64>()
    } else {
        0
    };
    let step = if key_step != 0 { key_step } else { wheel_step };
    if submitted {
        let parsed = app
            .bpm_text
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(30.0, 300.0).round());
        if let Some(bpm) = parsed {
            app.bpm = bpm;
            app.bpm_text = format!("{bpm:.0}");
            out.push(Action::Bpm(bpm));
        } else {
            app.bpm_text = format!("{:.0}", app.bpm);
        }
    } else if step != 0 {
        let bpm = (app.bpm + step as f64).clamp(30.0, 300.0).round();
        if (bpm - app.bpm).abs() > 0.5 {
            app.bpm = bpm;
            app.bpm_text = format!("{bpm:.0}");
            out.push(Action::Bpm(bpm));
        }
    } else if response.changed {
        ui.request_frame();
    }
    response.el = response.el.w(TEXT * 3.5).h(CONTROL * 0.85).shrink(0);
    htight([
        glyph(Icon::Clock, TEXT, secondary(), false),
        response.el,
        dim("BPM").lines(1).shrink(0),
    ])
    .shrink(0)
    .tip("MIDI groove playback tempo — type a BPM and press Enter")
}

fn header(ui: &mut Ui, t: &morf_kit::Tokens, app: &mut App, out: &mut Vec<Action>) -> El {
    let browse_on = app.view.selection.left_rail == LeftRail::Browse;
    let mut browse_state = browse_on;
    let side = ui::switch(
        ui,
        t,
        "browser",
        SwitchKind::Plain,
        "Browse",
        &mut browse_state,
        true,
    );
    if side.changed {
        app.view.selection.toggle_left_rail(LeftRail::Browse);
        app.view.browser_hidden = app.view.selection.left_rail != LeftRail::Browse;
    }

    let parts_on = app.view.selection.left_rail == LeftRail::Parts;
    let mut parts_state = parts_on;
    let parts_label = if app.parts.is_empty() {
        "Parts".to_owned()
    } else {
        format!("Parts {}", app.parts.len())
    };
    let parts_btn = ui::switch(
        ui,
        t,
        "parts-rail",
        SwitchKind::Plain,
        &parts_label,
        &mut parts_state,
        true,
    );
    if parts_btn.changed {
        app.view.selection.toggle_left_rail(LeftRail::Parts);
        app.view.browser_hidden = app.view.selection.left_rail != LeftRail::Browse;
    }

    // Active part switcher `[02 Part ▾]` using stable slot numbers in user display order.
    let part_picker = (app.parts.len() > 1).then(|| {
        let order = app.view.selection.ordered_indices(&app.parts);
        let active_idx = app.view.selection.active_index(&app.parts);
        let labels: Vec<String> = order
            .iter()
            .filter_map(|&idx| {
                let p = app.parts.get(idx)?;
                let slot_num = selection::slot_id_of(&app.parts, idx) + 1;
                Some(format!("{slot_num:02} {}", p.name))
            })
            .collect();
        let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
        let selected = active_idx.and_then(|ai| order.iter().position(|&idx| idx == ai));
        let shown = selected
            .and_then(|i| refs.get(i).copied())
            .unwrap_or("No part");
        let drop = dropdown(
            ui,
            t,
            &mut app.view.menu,
            "active-part-picker",
            (None, shown, "Active part"),
            &refs,
            selected,
        );
        if let Some(&idx) = drop.changed.and_then(|k| order.get(k)) {
            app.view.selection.select_index(&app.parts, idx);
        }
        drop.el
    });

    let s = app.stats;
    let ram = if s.ram_mb > 0 { s.ram_mb } else { s.samples_mb };
    // Part diagnostics already contribute via the owning part. Only count
    // independent rack notices in addition to those parts.
    let part_warnings = app.parts.iter().filter(|p| p.has_health_warning()).count();
    let notices = app.rack_notice_count;
    let has_warnings = part_warnings + notices > 0;
    let health_open = app.view.selection.workspace == Workspace::Health;
    let health_label = if has_warnings {
        let count = part_warnings + notices;
        format!("{:.0}% · !{count}", s.cpu)
    } else {
        format!("{:.0}% · {}v", s.cpu, s.voices)
    };
    let health_tip = format!(
        "Health & Performance — CPU {:.0}% (Peak {:.0}%), {} voices, {ram} MB RAM, {:.1} MB/s disk",
        s.cpu, s.peak, s.voices, s.disk_mbs
    );
    let mut health_active = health_open;
    let health_btn = ui::switch(
        ui,
        t,
        if has_warnings {
            "warnings"
        } else {
            "shell-health"
        },
        SwitchKind::Plain,
        &health_label,
        &mut health_active,
        true,
    );
    if health_btn.changed {
        let mut sel = std::mem::take(&mut app.view.selection);
        if health_open {
            sel.leave_health();
        } else {
            sel.apply_workspace_switch(&mut app.view, Workspace::Health);
        }
        app.view.selection = sel;
    }

    let mut master = app.master;
    let gain = kontra_design::wedge(
        ui,
        "master",
        "Master gain",
        &mut master,
        (TEXT * 5., CONTROL * 0.6),
    );
    if gain.changed {
        app.master = master;
        out.push(Action::Master(master));
    }
    let keyboard = icon_button(
        ui,
        "keyboard",
        Icon::Piano,
        "Keyboard",
        !app.view.keyboard_hidden,
    );
    if keyboard.changed {
        app.view.keyboard_hidden = !app.view.keyboard_hidden;
    }
    let panic = ui::press(ui, t, "panic", None, "Panic", PressTone::Quiet);
    if panic.changed {
        out.push(Action::Panic);
    }
    #[cfg(feature = "compat")]
    const BRAND_NAME: &str = "KONTRA";
    #[cfg(not(feature = "compat"))]
    const BRAND_NAME: &str = "KONTRA Core";
    #[cfg(not(feature = "compat"))]
    let (brand, brand_hit) = morf_kit_shell::matari::title(ui, t, "about-brand", BRAND_NAME);
    #[cfg(feature = "compat")]
    let (brand, brand_hit) = {
        let word = morf_kit::label(t, BRAND_NAME)
            .ty(kontra_design::Type::Title)
            .face(morf_kit::Face::Brand)
            .el()
            .axes(&[("opsz", 144.0)])
            .features(&[("calt", true), ("ss03", true)])
            .pass_through();
        let button = kontra_design::kit_button(ui, t, "about-brand", "About KONTRA")
            .content(word)
            .variant(kontra_design::Variant::Ghost)
            .inline();
        let hit = button.clicked();
        (button.el().fixed(), hit)
    };
    if brand_hit {
        app.shell.open(ShellModal::About);
    }
    let mut items = vec![
        brand,
        side.el.tip("Toggle browser"),
        parts_btn.el.tip("Toggle parts list"),
    ];
    if let Some(picker) = part_picker {
        items.push(picker.max_w(TEXT * 13.).shrink(1));
    }
    items.push(spacer());
    items.push(pages(ui, app));
    items.push(spacer());
    items.push(health_btn.el.tip(health_tip));
    items.push(
        fits![
            hstrip([seam(), tempo(ui, t, app, "tempo", out)]).shrink(0),
            spacer(),
        ]
        .shrink(1)
        .min_w(0)
        .id("load"),
    );
    items.extend([
        seam(),
        section("Master").shrink(0),
        gain.el,
        tally(db(app.master), "-88.8 dB", Tone::Ink),
        master_level_bar(t, app.level as f32).shrink(0),
        seam(),
        keyboard.el,
        panic.el.tip("Stop every note"),
    ]);
    let hit = activated(ui, "app-menu");
    let open = toggle_menu(&mut app.view.menu, "app-menu", hit);
    let more = icon_button(
        ui,
        "app-menu",
        Icon::Menu,
        if open { "" } else { "Menu" },
        open,
    );
    let mut header = vec![
        hstrip(items)
            .pad((SPACE, 0.))
            .h(BAR)
            .grow(1)
            .shrink(1)
            .min_w(0),
        more.el,
    ];
    if open {
        let picked = framed_menu(
            ui,
            t,
            &mut app.view.menu,
            "app-menu",
            &["Settings", "About", "Diagnostics", "Health & Report"],
            None,
        );
        if let Some(n) = picked.changed {
            match n {
                0 => app.shell.open(ShellModal::Settings),
                1 => app.shell.open(ShellModal::About),
                2 => app.shell.open(ShellModal::Diagnostics),
                3 => {
                    let mut sel = std::mem::take(&mut app.view.selection);
                    sel.apply_workspace_switch(&mut app.view, Workspace::Health);
                    app.view.selection = sel;
                }
                _ => {}
            }
        }
        header.push(picked.el);
    }
    row(header)
        .align(Align::Center)
        .pad(edges(0., SPACE, 0., 0.))
        .shrink(0)
}

fn keys(
    ui: &mut Ui,
    _t: &morf_kit::Tokens,
    app: &mut App,
    width: f64,
    out: &mut Vec<Action>,
    pinned: bool,
) -> El {
    let octaves = (width / (f64::from(SIDEBAR) / 2.)).round().clamp(3., 10.) as u8;
    let v = &mut app.view;
    let down = icon_button(ui, "octave-down", Icon::Left, "Octave down", false);
    let up = icon_button(ui, "octave-up", Icon::Right, "Octave up", false);
    let fold =
        (!pinned).then(|| icon_button(ui, "keys-fold", Icon::Down, "Hide the keyboard", false));
    if down.changed {
        v.octave = (v.octave - 1).max(0);
    }
    if up.changed {
        v.octave = (v.octave + 1).min(5);
    }
    if fold.as_ref().is_some_and(|f| f.changed) {
        v.keyboard_hidden = true;
    }
    if !pinned && v.keyboard_hidden {
        return spacer().h(0);
    }
    let range = keyboard_range(v.octave, octaves);
    let span = format!("{} – {}", note_name(range.0), note_name(range.1));
    let active_idx = v.selection.active_index(&app.parts);
    let focused = active_idx.and_then(|n| app.parts.get(n));
    let face = focused.and_then(|p| p.face.as_ref());
    let note = match face.map(|f| &f.tree.message).filter(|m| !m.is_empty()) {
        Some(m) => dim(m.clone()).tip(m.clone()),
        None => {
            let target_tip = match focused {
                Some(p) => format!("{span} · active part: {}", p.name),
                None => format!("{span} · no active part"),
            };
            dim(span.clone()).tip(target_tip)
        }
    };
    let controls = match fold {
        Some(fold) => row![down.el, up.el, fold.el],
        None => row![down.el, up.el],
    };
    let side = col![controls, note.lines(1).min_w(0).id("keys-range")]
        .align(Align::Center)
        .w(CONTROL * 3.)
        .shrink(0);

    let keybed = face.map_or(&[][..], |f| &f.tree.keybed[..]);
    let (coloured, declared): (Vec<_>, Vec<_>) = keybed.iter().partition(|(_, c)| c.a > 0);
    let script: Vec<_> = coloured
        .into_iter()
        .map(|&(n, c)| (n, crate::view::color(c)))
        .collect();
    let declared = declared
        .into_iter()
        .map(|&(n, c)| {
            (
                n,
                u16::from(c.r) + u16::from(c.g) + u16::from(c.b) > 3 * 127,
            )
        })
        .collect();
    let shown = Keys {
        range,
        held: held_keys(
            face.and_then(|f| f.tree.key_pressed.as_deref()),
            app.held_keys,
            v.playing,
        ),
        spans: app
            .parts
            .iter()
            .enumerate()
            .map(|(n, p)| (p.keys.clone(), crate::theme::part_color(n)))
            .collect(),
        switches: focused
            .filter(|_| script.is_empty())
            .map(|p| {
                p.articulations
                    .iter()
                    .enumerate()
                    .filter_map(|(a, (_, key))| Some(((*key)?, crate::theme::part_color(a))))
                    .collect()
            })
            .unwrap_or_default(),
        script,
        declared,
        names: face.map(|f| f.tree.key_names.clone()).unwrap_or_default(),
    };

    let height = KEYBED;
    let mut pitch = v.pitch;
    let bend = kontra_design::slider(
        ui,
        "pitch",
        "Pitch bend",
        &mut pitch,
        -1.0..=1.0,
        0.,
        (TEXT * 1.5, height),
    );
    if !ui.active("pitch") {
        pitch = 0.;
    }
    if pitch != v.pitch {
        v.pitch = pitch;
        out.push(Action::Pitch(pitch));
    }
    let mut modulation = v.modulation;
    let wheel = kontra_design::slider(
        ui,
        "modulation",
        "Modulation",
        &mut modulation,
        0.0..=1.0,
        0.,
        (TEXT * 1.5, height),
    );
    if wheel.changed {
        v.modulation = modulation;
        out.push(Action::Modulation(modulation));
    }
    let keybed_active = ui.active("keybed");
    let mut playing = if keybed_active {
        app.view.playing
    } else {
        None
    };
    let bed = kontra_design::keyboard(ui, "keybed", &shown, &mut playing, height);
    if keybed_active {
        app.view.playing = playing;
        out.extend(bed.changed.into_iter().map(|(n, on)| Action::Note(n, on)));
    } else if let Some(prev) = app.view.playing.take() {
        out.push(Action::Note(prev, false));
    }
    hhair([bend.el, wheel.el, bed.el, side])
}

/// The notes the keyboard shows down: the `scripted` ones when the
/// instrument's scripts choose them, else those held over MIDI and the one the
/// mouse holds.
fn held_keys(scripted: Option<&[u8]>, held: u128, playing: Option<u8>) -> Vec<u8> {
    if let Some(keys) = scripted {
        return keys.to_vec();
    }
    (0..128)
        .filter(|&n| held >> n & 1 == 1 || playing == Some(n))
        .collect()
}

fn keyboard_range(octave: i8, octaves: u8) -> (u8, u8) {
    let span = u16::from(octaves.clamp(1, 10)) * 12;
    let max_low = ((128u16.saturating_sub(span)) / 12) * 12;
    let wanted_low = u16::from(octave.clamp(0, 5) as u8) * 12;
    let low = wanted_low.min(max_low);
    let high = (low + span - 1).min(127);
    (low as u8, high as u8)
}

fn db(v: f64) -> String {
    if v <= -60. {
        "-inf dB".into()
    } else {
        format!("{v:.1} dB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use morf::{Input, Size as ViewSize};

    #[test]
    fn the_keyboard_shows_midi_held_keys_and_the_mouse_held_one() {
        let held = 1 << 60 | 1 << 64 | 1 << 127;
        assert_eq!(held_keys(None, held, Some(62)), [60, 62, 64, 127]);
        assert_eq!(held_keys(None, held, Some(60)), [60, 64, 127]);
        assert!(held_keys(None, 0, None).is_empty());
        assert_eq!(
            held_keys(Some(&[40]), held, Some(62)),
            [40],
            "scripts choose"
        );
    }

    #[test]
    fn keyboard_range_shifts_low_left_on_ultrawide_without_truncating_above_127() {
        // 10 octaves on an ultrawide monitor at high octave offset must shift `low` left
        // to keep all 120 keys instead of truncating at 127.
        for octave in 0..=5 {
            for octaves in 3..=10 {
                let (lo, hi) = keyboard_range(octave, octaves);
                assert_eq!(
                    lo % 12,
                    0,
                    "low note must stay C-aligned for ({octave}, {octaves})"
                );
                assert!(hi <= 127, "high note {hi} must stay within MIDI 0..=127");
                assert_eq!(
                    u16::from(hi) - u16::from(lo) + 1,
                    u16::from(octaves) * 12,
                    "ultrawide keyboard ({octave}, {octaves}) must preserve full octave span"
                );
            }
        }
        assert_eq!(keyboard_range(5, 10), (0, 119));
        assert_eq!(keyboard_range(5, 6), (48, 119));
    }

    #[test]
    fn hidden_keyboard_omits_keyboard_bar_from_tree() {
        let mut ui = crate::ui();
        let mut app = App {
            width: 1180.,
            ..App::default()
        };
        app.view.keyboard_hidden = true;
        let r = view(&mut ui, &mut app);
        ui.frame(
            r.el,
            Some(ViewSize::new(1180., 780.)),
            Input::default(),
            1. / 60.,
        )
        .expect("frame renders");
        assert!(
            ui.rect("keyboard-bar").is_none(),
            "keyboard-bar must not be emitted when keyboard_hidden is true"
        );
    }
}
