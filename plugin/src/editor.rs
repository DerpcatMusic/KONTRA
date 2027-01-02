//! The editor: [`kontra_ui::app::view`] in a moose window. It draws from a
//! [`Snapshot`] of the rack that [`crate::Tick`] refreshes, so a frame never
//! waits on a load, and it hands what the user does back as [`Edit`]s for
//! the tick to carry out.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use kontra_host::browser::Browser;
use kontra_host::rack::{Event, HostNote, HostPattern, Mix, Rack};
use kontra_host::state::SavedView;
use kontra_host::ui::Library;
use kontra_protocol::Stats;
use kontra_ui::app::{self, Action, App, Face, Part};
use kontra_ui::input::{self, Set};
use kontra_ui::{Pictures, layout};
use kontra_ui_model::Interface;
use moose::core::EditorGate;
use moose::core::editor::{Editor, PluginContext, RawWindowHandle};
use moose::prelude::*;
use morf_kit_shell::{Chord, Pages, ShellHost, ShellModal, ShellPage, ShellWindows, Shortcuts};

use crate::diagnostics_report::{format_diagnostics_report, save_diagnostics_report};
use crate::lock;
use crate::readout::Readout;
use crate::{KontraParams, P, Request};

/// Report lines kept; older ones scroll away.
const REPORT: usize = 200;
/// The most scan issues the report carries.
const SCAN_ISSUES: usize = 50;
/// Maximum uncompacted incremental patches retained on a [`PartView`] before
/// `apply_extract` folds older patches into `tree` outside the rack lock.
const MAX_SNAPSHOT_PATCHES: usize = 64;
/// Trailing patches kept after compaction so contiguous readers stay incremental.
const KEEP_TRAILING_PATCHES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TreeUpdate {
    changed: bool,
    structural: bool,
}

/// One rack part as the editor shows it.
#[derive(Clone, Debug)]
pub(crate) struct PartView {
    pub(crate) slot: usize,
    /// Which load of the part this is.
    generation: u64,
    path: Option<PathBuf>,
    /// The instrument file its pictures are found near: a user preset's
    /// base, not the preset in KONTRA's own folder.
    source: Option<PathBuf>,
    /// Instrument's declared preferred `.nkr` container filename, if any.
    preferred_container: Option<String>,
    /// Base interface snapshot at `tree_revision`; kept immutable during
    /// incremental drags so `Snapshot::extract` never deep-clones under the
    /// rack lock, and compacted outside the lock when `patches` grows past 64.
    tree: Option<Arc<Interface>>,
    tree_revision: u64,
    patches: Vec<Arc<kontra_host::view::TreePatch>>,
    revision: u64,
    /// Highest UI command sequence acknowledged by the audio thread in a
    /// returned `LookFrame` (or applied directly for `Binding::Param`).
    applied_seq: u64,
    /// Each group's sound, copied when an edit moves it
    /// ([`kontra_host::sound::Sounds::revision`]).
    sounds: (u64, Arc<Vec<app::Sound>>),
    /// Format-neutral patch mixer derived from the loaded plan, copied only
    /// when [`kontra_host::mixer::Mixer::revision`] advances.
    mixer: (u64, Arc<kontra_protocol::mixer::MixerModel>),
    /// The keys its zones play, read again when its plan changes (a load,
    /// a zone edit, a sound swap).
    keys: PlayedKeys,
    name: String,
    /// Its library's name in the browser, if the browser lists it.
    library: String,
    /// The preset it plays, as its library's preset index, found by path.
    preset: Option<usize>,
    /// The player changed it since the preset loaded.
    modified: bool,
    mix: Mix,
    /// Instrument-level header tune offset in semitones (`-36.0..=36.0`).
    tune: f32,
    solo: bool,
    mute: bool,
    note_length: bool,
    /// Diagnostic count when `needs`/`diag_visible`/`diag_latent` were built.
    diag_count: usize,
    /// Actionable Broken/Audible items for the part's header warning popup.
    needs: Arc<Vec<String>>,
    /// Broken/Audible/Cosmetic diagnostics shown in the Report tab by default.
    diag_visible: Arc<Vec<String>>,
    /// Developer-only (`Impact::Latent`) diagnostics hidden behind Developer toggle.
    diag_latent: Arc<Vec<String>>,
    /// Allocation-free rack health fingerprint gating `extract_part_health`.
    health_fp: u64,
    /// Per-slot script compilation and runtime fault snapshot.
    script_issues: Arc<Vec<app::ScriptIssue>>,
    /// Structured per-part load & runtime health snapshot.
    health_summary: Option<Arc<app::PartHealth>>,
    /// Live Editor Mode snapshot projected from `Rack::editor_snapshot`,
    /// revision-gated by `(editor_revision, plan_ptr)` and `Arc`-shared so
    /// unchanged ticks and frames never rebuild or clone all zones.
    editor: (
        Option<(u64, usize)>,
        Option<Arc<kontra_protocol::edit::EditorSnapshot>>,
    ),
    /// Lightweight live Perform projection (macros, playable key range, group
    /// names, and keyswitch-backed articulations), available on initial load
    /// without opening Edit.
    perform: (
        Option<(u64, usize)>,
        Option<crate::PartArticulationState>,
        Arc<kontra_host::state::PerformProjection>,
    ),
    /// Per-part audition velocity override (`0` = Played, `1..=127` = fixed).
    velocity: u8,
    /// Active playable articulation index after persisted order resolution.
    articulation: usize,
    /// Default playable articulation index after persisted order resolution.
    default_articulation: usize,
    bank_rev: u64,
    bank_program: Option<u8>,
    bank_programs: Arc<Vec<(u8, String)>>,
    cc_learn_armed: Option<(String, Option<usize>)>,
    cc_bindings_rev: u64,
    cc_bindings: Arc<Vec<(String, Option<usize>, u8)>>,
}

#[cfg(test)]
impl Default for PartView {
    fn default() -> Self {
        Self {
            slot: 0,
            generation: 0,
            path: None,
            source: None,
            preferred_container: None,
            tree: None,
            tree_revision: 0,
            patches: Vec::new(),
            revision: 0,
            applied_seq: 0,
            sounds: Default::default(),
            mixer: Default::default(),
            keys: Default::default(),
            name: String::new(),
            library: String::new(),
            preset: None,
            modified: false,
            mix: Mix::DEFAULT,
            tune: 0.0,
            solo: false,
            mute: false,
            note_length: false,
            diag_count: 0,
            needs: Arc::default(),
            diag_visible: Arc::default(),
            diag_latent: Arc::default(),
            health_fp: 0,
            script_issues: Arc::default(),
            health_summary: None,
            editor: Default::default(),
            perform: Default::default(),
            velocity: 0,
            articulation: 0,
            default_articulation: 0,
            bank_rev: 0,
            bank_program: None,
            bank_programs: Arc::default(),
            cc_learn_armed: None,
            cc_bindings_rev: 0,
            cc_bindings: Arc::default(),
        }
    }
}

impl PartView {
    /// Builds a resolved full [`Interface`] from this snapshot (used on initial
    /// face creation or when a reader fell behind the incremental patch window).
    fn full_resolved(&self) -> Option<Interface> {
        let mut tree = (**self.tree.as_ref()?).clone();
        for patch in &self.patches {
            if patch.to_revision > self.tree_revision {
                let _ = patch.apply(&mut tree);
            }
        }
        #[cfg(test)]
        bump_resolves();
        let all = 0..tree.widgets.len();
        layout::resolve(&mut tree, all);
        Some(tree)
    }

    /// Compacts older incremental patches into `self.tree` outside the rack
    /// lock once the sliding window exceeds [`MAX_SNAPSHOT_PATCHES`], keeping
    /// the trailing [`KEEP_TRAILING_PATCHES`] patches so active readers remain
    /// contiguous.
    fn compact_tree(&mut self) {
        if self.patches.len() <= MAX_SNAPSHOT_PATCHES {
            return;
        }
        let Some(t_arc) = self.tree.as_mut() else {
            return;
        };
        let cut = self.patches.len().saturating_sub(KEEP_TRAILING_PATCHES);
        let mut tree = (**t_arc).clone();
        let mut new_tree_rev = self.tree_revision;
        for patch in self.patches.iter().take(cut) {
            if patch.to_revision > new_tree_rev {
                let _ = patch.apply(&mut tree);
                new_tree_rev = patch.to_revision;
            }
        }
        *t_arc = Arc::new(tree);
        self.tree_revision = new_tree_rev;
        self.patches.drain(..cut);
    }

    /// Applies incremental patches from `prev_rev` to `self.revision` directly
    /// onto `tree`, resolving layout only on changed widgets (0 full-tree
    /// clones and 0 full-tree resolves on single-slider drags). `touched` names
    /// the widgets changed by an update that is not structural.
    fn update_tree(
        &self,
        tree: &mut Interface,
        prev_rev: u64,
        touched: &mut Vec<usize>,
    ) -> TreeUpdate {
        if prev_rev == self.revision {
            return TreeUpdate {
                changed: false,
                structural: false,
            };
        }
        let contiguous = self
            .patches
            .first()
            .is_some_and(|p| p.from_revision <= prev_rev)
            && self
                .patches
                .last()
                .is_some_and(|p| p.to_revision == self.revision);
        if contiguous {
            let mut changed = Vec::new();
            let mut structural = false;
            let mut expected = prev_rev;
            let mut full = false;
            let mut before: Vec<(usize, kontra_ui_model::Widget)> = Vec::new();
            for patch in &self.patches {
                if patch.to_revision <= prev_rev {
                    continue;
                }
                if patch.from_revision != expected {
                    full = true;
                    break;
                }
                expected = patch.to_revision;
                if patch.page.is_some() || patch.paint_order.is_some() {
                    structural = true;
                }
                if let kontra_host::view::WidgetPatch::InPlace(updates) = &patch.widgets
                    && !structural
                {
                    for (idx, _) in updates {
                        if !before.iter().any(|(i, _)| i == idx) {
                            if let Some(cur) = tree.widgets.get(*idx) {
                                before.push((*idx, cur.clone()));
                            } else {
                                structural = true;
                                break;
                            }
                        }
                    }
                }
                match patch.apply(tree) {
                    Some(indices) => changed.extend(indices),
                    None => {
                        full = true;
                        break;
                    }
                }
            }
            if !full && expected == self.revision {
                changed.sort_unstable();
                changed.dedup();
                layout::resolve(tree, changed.iter().copied());
                *touched = changed;
                if !structural {
                    structural = before.iter().any(|(idx, prev_w)| {
                        tree.widgets
                            .get(*idx)
                            .is_none_or(|after_w| !widgets_structurally_same(prev_w, after_w))
                    });
                }
                return TreeUpdate {
                    changed: true,
                    structural,
                };
            }
        }
        if let Some(fresh) = self.full_resolved() {
            *tree = fresh;
            return TreeUpdate {
                changed: true,
                structural: true,
            };
        }
        TreeUpdate {
            changed: false,
            structural: false,
        }
    }

    /// Clean authoritative widget at `index` (used to revert an optimistic
    /// hold when a script rejects/clamps a move without bumping `revision`).
    fn widget_at(&self, index: usize) -> Option<kontra_ui_model::Widget> {
        for patch in self.patches.iter().rev() {
            if patch.to_revision <= self.tree_revision {
                break;
            }
            match &patch.widgets {
                kontra_host::view::WidgetPatch::ReplaceAll(full) => {
                    return full.widgets.get(index).cloned();
                }
                kontra_host::view::WidgetPatch::InPlace(updates) => {
                    if let Some((_, w)) = updates.iter().rev().find(|(i, _)| *i == index) {
                        return Some(w.clone());
                    }
                }
            }
        }
        self.tree.as_ref()?.widgets.get(index).cloned()
    }

    pub(crate) fn widget_name(&self, index: usize) -> Option<String> {
        for patch in self.patches.iter().rev() {
            if patch.to_revision <= self.tree_revision {
                break;
            }
            match &patch.widgets {
                kontra_host::view::WidgetPatch::ReplaceAll(full) => {
                    return full.widgets.get(index).map(|w| w.name.clone());
                }
                kontra_host::view::WidgetPatch::InPlace(updates) => {
                    if let Some((_, w)) = updates.iter().rev().find(|(i, _)| *i == index) {
                        return Some(w.name.clone());
                    }
                }
            }
        }
        self.tree
            .as_ref()?
            .widgets
            .get(index)
            .map(|w| w.name.clone())
    }
}

fn widgets_structurally_same(a: &kontra_ui_model::Widget, b: &kontra_ui_model::Widget) -> bool {
    // A picture-only label paints behind its neighbours (`draw_order`).
    let wordless = |w: &kontra_ui_model::Widget| {
        !w.hide.background && w.text.is_empty() && w.value_text.is_none()
    };
    a.hidden == b.hidden
        && (!matches!(a.kind, kontra_ui_model::Kind::Label) || wordless(a) == wordless(b))
        && a.enabled == b.enabled
        && a.intercepts_mouse == b.intercepts_mouse
        && a.parent == b.parent
        && a.page == b.page
        && a.z == b.z
        && a.rect == b.rect
        && a.viewport == b.viewport
        && a.shows == b.shows
        && a.spells == b.spells
        && a.active_index == b.active_index
        && a.highlight_boost == b.highlight_boost
        && a.text_shift_on_press == b.text_shift_on_press
        && a.state_styles == b.state_styles
        && a.name == b.name
        && std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
        && match (&a.kind, &b.kind) {
            (
                kontra_ui_model::Kind::ValueEdit { arrows: a0, .. },
                kontra_ui_model::Kind::ValueEdit { arrows: b0, .. },
            ) => a0 == b0,
            (
                kontra_ui_model::Kind::Button { momentary: a0 },
                kontra_ui_model::Kind::Button { momentary: b0 },
            ) => a0 == b0,
            _ => true,
        }
        && std::mem::discriminant(&a.binding) == std::mem::discriminant(&b.binding)
        && a.images.len() == b.images.len()
        && a.images.iter().zip(&b.images).all(|(x, y)| {
            x.role == y.role && x.hit_shape == y.hit_shape && x.strip_mode == y.strip_mode
        })
}

/// How long a library control the player let go keeps the editor's value
/// once at least two audio blocks have run past `Tick` dispatch without a
/// `LookFrame` acknowledgement (e.g. a script that ignored the move).
const HOLD: Duration = Duration::from_millis(250);
const MAX_HELD_PER_PART: usize = 256;

/// A library control the player moved: its last move, sent as edit `seq`.
struct Held {
    edit: input::Edit,
    seq: u64,
    /// `Shared::audio_epoch` observed when this edit was sent.
    epoch_at_send: u64,
    /// Set by [`Mine::keep`] while the pointer still holds this part's face.
    kept: bool,
    /// Fallback deadline start once `Tick` dispatched `seq` AND `audio_epoch`
    /// has advanced by at least 2 blocks without echoing `applied_seq >= seq`.
    fallback_since: Option<Instant>,
}

/// The editor's own edits, which the rack's copy may not show yet.
#[derive(Default)]
pub(crate) struct Mine {
    /// By rack slot: the last edit sent ([`crate::Shared::request_ui`]).
    sent: HashMap<usize, u64>,
    /// Last rack-level console mixer edit sequence sent (`Action::Console*`),
    /// preventing stale snapshots from snapping a mid-drag fader/knob back.
    console_sent: u64,
    /// By `(rack slot, load generation)`: the library controls the player moved.
    /// Scoped by generation so a previous load's tweaks never stamp onto a
    /// newly loaded preset.
    touched: HashMap<(usize, u64), Vec<Held>>,
}

impl Mine {
    /// Notes `action`, sent to rack `slot` (at load `generation`) as edit `seq`.
    pub(crate) fn note(
        &mut self,
        slot: usize,
        generation: u64,
        seq: u64,
        audio_epoch: u64,
        action: &Action,
    ) {
        self.sent.insert(slot, seq);
        let (widget, to) = match action {
            Action::Control {
                widget,
                cell: Some(k),
                value,
                ..
            } => (*widget, Set::Cell(*k, *value)),
            Action::Control { widget, value, .. } => (*widget, Set::Value(*value)),
            Action::ControlMouse {
                widget,
                cell,
                value,
                ..
            } => (*widget, Set::Cell(*cell, *value)),
            Action::ControlText { widget, text, .. } => (*widget, Set::Text(text.clone())),
            _ => return,
        };
        let edit = input::Edit {
            widget: kontra_ui_model::WidgetRef(widget),
            to,
            keys: Default::default(),
        };
        let mine = self.touched.entry((slot, generation)).or_default();
        let same = |e: &input::Edit| {
            e.widget == edit.widget
                && match (&e.to, &edit.to) {
                    (Set::Cell(a, _), Set::Cell(b, _)) => a == b,
                    (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
                }
        };
        mine.retain(|h| !same(&h.edit));
        if mine.len() >= MAX_HELD_PER_PART {
            let _ = mine.remove(0);
        }
        mine.push(Held {
            edit,
            seq,
            epoch_at_send: audio_epoch,
            kept: false,
            fallback_since: None,
        });
    }

    /// The player still holds a control on rack `slot`'s face: its last
    /// move stays over every copy until the press ends.
    fn keep(&mut self, slot: usize, generation: u64) {
        let last = self.touched.get_mut(&(slot, generation));
        if let Some(h) = last.and_then(|held| held.last_mut()) {
            h.kept = true;
            h.fallback_since = None;
        }
    }

    /// Lets go of what the audio thread has acknowledged (`p.applied_seq >= h.seq`),
    /// or after [`HOLD`] once `Tick` dispatched `seq` and `current_audio_epoch`
    /// has advanced by `>= 2` blocks without an audio reply. While `process()`
    /// is suspended (`audio_epoch` stationary), holds stay intact indefinitely.
    /// Returns `(slot, widget_index)` pairs that were just released.
    pub(crate) fn prune(
        &mut self,
        parts: &[Arc<PartView>],
        tick_applied: u64,
        current_audio_epoch: u64,
        now: Instant,
    ) -> Vec<(usize, usize)> {
        self.sent
            .retain(|slot, _| parts.iter().any(|p| p.slot == *slot));
        let mut released = Vec::new();
        self.touched.retain(|&(slot, generation), held| {
            let Some(p) = (parts.iter()).find(|p| (p.slot, p.generation) == (slot, generation))
            else {
                return false;
            };
            held.retain_mut(|h| {
                if std::mem::take(&mut h.kept) {
                    return true;
                }
                if p.applied_seq >= h.seq {
                    released.push((slot, h.edit.widget.0));
                    return false;
                }
                if tick_applied < h.seq {
                    return true;
                }
                if current_audio_epoch.wrapping_sub(h.epoch_at_send) < 2 {
                    h.fallback_since = None;
                    return true;
                }
                let since = *h.fallback_since.get_or_insert(now);
                if now.duration_since(since) < HOLD {
                    true
                } else {
                    released.push((slot, h.edit.widget.0));
                    false
                }
            });
            !held.is_empty()
        });
        released
    }

    /// The edits to rack `slot`'s face (for load `generation`) still held.
    fn held(&self, slot: usize, generation: u64) -> Vec<input::Edit> {
        (self.touched.get(&(slot, generation)).into_iter().flatten())
            .map(|h| h.edit.clone())
            .collect()
    }
}

/// The rack as the editor last saw it.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub(crate) parts: Vec<Arc<PartView>>,
    /// Per-part output + bus peak meters, stored parallel to `parts` so meter
    /// motion during audio playback never invalidates immutable `Arc<PartView>`s.
    part_levels: Vec<[[f32; 2]; 1 + kontra_protocol::BUSES]>,
    /// The opening that needs a new copy and the one this copy is ready for.
    pub(crate) open_epoch: u64,
    pub(crate) ready_epoch: u64,
    /// The browser as lane D's app lists it, and which change of it.
    libraries: (u64, Arc<Vec<app::Library>>),
    recent: Vec<(usize, usize)>,
    folders: Vec<app::LibraryFolder>,
    /// A running library scan, read every tick.
    scan: Option<app::ScanProgress>,
    /// Most recent completed folder scan summary for the browser banner.
    scan_summary: Option<app::ScanSummary>,
    /// What the last scan could not read, for the report.
    scan_issues: Vec<String>,
    scan_issues_omitted: usize,
    snapshot_folder: (String, Option<bool>),
    /// [`kontra_library::Prefs::next_channel`] and `own_output`.
    new_parts: (bool, bool),
    level: f32,
    master_level: [f32; 2],
    /// Keys held on any part, one bit per MIDI note.
    held_keys: u128,
    channel_levels: [[f32; 2]; kontra_protocol::MIXER_CHANNELS],
    console: (u64, Arc<kontra_protocol::mixer::ConsoleMixer>),
    pub(crate) stats: Stats,
    pub(crate) readout: Readout,
    report: Arc<Vec<String>>,
    report_repeats: Arc<std::collections::BTreeMap<String, u32>>,
    report_omitted: u64,
    report_notice: Option<String>,
    playback: app::PlaybackHealth,
    /// A file a part's script asks the player to pick, by the part's row.
    pick: Option<app::FilePick>,
    /// How many of the editor's edits ([`crate::Shared::request_ui`]) the
    /// rack had carried out when this copy was taken.
    pub(crate) applied: u64,
    /// Whether live Report-tab profiling was active when this snapshot ran.
    perf_profiling: bool,
    /// Monotonic sequence incremented whenever snapshot content changes.
    snapshot_seq: u64,
    /// Cached `shown_hash()` computed once in `apply_extract` for O(1) `fill_with`.
    cached_shown_hash: Option<u64>,
}

/// Raw per-part data pulled while holding the rack lock, before computing
/// hashes, browser metadata, or publishing an immutable [`Snapshot`].
pub(crate) struct RackExtract {
    parts: Vec<(Arc<PartView>, bool)>,
    part_levels: Vec<[[f32; 2]; 1 + kontra_protocol::BUSES]>,
    parts_changed: bool,
    pick: Option<(usize, bool, Vec<String>)>,
    level: f32,
    master_level: [f32; 2],
    /// Keys held on any part, one bit per MIDI note.
    held_keys: u128,
    channel_levels: [[f32; 2]; kontra_protocol::MIXER_CHANNELS],
    console: Option<(u64, Arc<kontra_protocol::mixer::ConsoleMixer>)>,
    pub(crate) stats: Option<Stats>,
    pub(crate) rate: u32,
    perf_profiling: bool,
    pub(crate) stream_stats: kontra_host::rack::StreamStats,
    pub(crate) pinned_bytes: u64,
    editor_changed: bool,
    completed_recent: Vec<PathBuf>,
}

/// Browser data pulled after releasing the rack lock.
pub(crate) struct BrowserExtract {
    generation: u64,
    libraries: Option<Arc<Vec<app::Library>>>,
    recent: Vec<(usize, usize)>,
    folders: Vec<app::LibraryFolder>,
    scan_summary: Option<app::ScanSummary>,
    scan_issues: Vec<String>,
    scan_issues_omitted: usize,
    new_parts: (bool, bool),
    snapshot_folder: (String, Option<bool>),
    scan: Option<app::ScanProgress>,
}

impl BrowserExtract {
    pub(crate) fn from_browser(prev: &Snapshot, browser: &Browser) -> Self {
        let rescanned = prev.libraries.0 != browser.generation;
        let (libraries, recent, folders, scan_summary, scan_issues, new_parts, snapshot_folder) =
            if rescanned {
                (
                    Some(Arc::new(libraries(browser))),
                    browser.recent(),
                    browser
                        .folders()
                        .into_iter()
                        .map(|f| app::LibraryFolder {
                            path: f.path.display().to_string(),
                            auto: f.auto,
                            health: ui_folder_health(f.health),
                            libraries: f.libraries,
                            patches: f.patches,
                            formats: f
                                .formats
                                .into_iter()
                                .map(|(fmt, libs, patches)| (ui_format(fmt), libs, patches))
                                .collect(),
                            status: f.summary,
                            hint: f.hint,
                            problem: f.problem,
                        })
                        .collect(),
                    browser.scan_summary().map(|s| app::ScanSummary {
                        id: s.id,
                        root_name: s.root_name.clone(),
                        total_libraries: s.total_libraries,
                        total_patches: s.total_patches,
                        by_format: s
                            .by_format
                            .iter()
                            .map(|&(fmt, libs, patches)| (ui_format(fmt), libs, patches))
                            .collect(),
                    }),
                    browser
                        .catalog
                        .issues
                        .iter()
                        .take(SCAN_ISSUES)
                        .map(|i| format!("{}: {}", i.path.display(), i.reason))
                        .collect(),
                    (browser.prefs.next_channel, browser.prefs.own_output),
                    match browser.kontakt() {
                        Some(f) => (f.display().to_string(), Some(f.is_dir())),
                        None => (String::new(), None),
                    },
                )
            } else {
                (
                    None,
                    Vec::new(),
                    Vec::new(),
                    None,
                    Vec::new(),
                    (false, false),
                    (String::new(), None),
                )
            };
        let scan = browser
            .progress()
            .map(|(folder, files, found, machine)| app::ScanProgress {
                folder,
                files,
                found,
                machine,
            });
        Self {
            generation: browser.generation,
            libraries,
            recent,
            folders,
            scan_summary,
            scan_issues,
            scan_issues_omitted: browser.catalog.issues.len().saturating_sub(SCAN_ISSUES),
            new_parts,
            snapshot_folder,
            scan,
        }
    }
}

impl Snapshot {
    #[cfg(test)]
    pub(crate) fn ready(&self) -> bool {
        self.ready_epoch == self.open_epoch
    }

    /// Copies what the editor shows from `rack`, with this tick's `report`;
    /// whether any of it changed, so an idle editor draws no frames.
    #[cfg(test)]
    pub fn refresh(&mut self, rack: &Rack, browser: &Browser, report: Vec<String>) -> bool {
        self.refresh_with_meters(rack, rack.meters(), browser, report)
    }

    /// Extracts raw rack fields under the rack lock so hashing, browser lookup,
    /// readout sampling, and snapshot publication all execute after unlocking.
    pub(crate) fn extract(
        prev: &Snapshot,
        rack: &Rack,
        meters: kontra_host::rack::Meters,
        browser_generation: u64,
        part_velocity: &HashMap<usize, (u64, u8)>,
        part_articulations: &HashMap<usize, crate::PartArticulationState>,
    ) -> RackExtract {
        let rescanned = prev.libraries.0 != browser_generation;
        let part_level = |slot: usize| {
            let mut out = [[0.0f32; 2]; 1 + kontra_protocol::BUSES];
            out[0] = meters.parts.get(slot).copied().unwrap_or_default();
            if let Some(buses) = meters.buses.get(slot) {
                for (dst, &src) in out.iter_mut().skip(1).zip(buses) {
                    *dst = src;
                }
            }
            out
        };
        let cc_bindings_rev = rack.cc_bindings_revision();
        let cc_learn_armed = rack.cc_learn_armed();
        let mut editor_changed = false;
        let mut parts_changed = false;
        let mut parts = Vec::with_capacity(prev.parts.len());
        let mut part_levels = Vec::with_capacity(prev.parts.len());
        for (slot, p) in rack.parts().iter().enumerate() {
            let Some(p) = p.as_ref() else {
                continue;
            };
            part_levels.push(part_level(slot));
            let generation = p.script.generation();
            let same = prev
                .parts
                .iter()
                .find(|v| v.slot == slot && v.generation == generation);
            let revision = p.view.as_ref().map_or(0, |v| v.revision);
            let applied_seq = p.view.as_ref().map_or(0, |v| v.applied_seq);
            let diag_count = p.diagnostics.len();
            let health_fp = rack.part_health_fingerprint(slot);
            let editor_key = rack.editor_revision(slot);
            let bank_rev = rack.bank_revision(slot);
            let bank_program = rack.bank(slot).map(|b| b.active);
            let velocity = part_velocity
                .get(&slot)
                .copied()
                .filter(|&(g, _)| g == generation)
                .map_or(0, |(_, v)| v);
            let art_state_ref = part_articulations
                .get(&slot)
                .filter(|s| s.generation == generation);
            let cc_armed_for_slot = cc_learn_armed
                .filter(|(part, _, _)| *part == slot)
                .map(|(_, w, c)| (w, c));
            let need_lookup = !same.is_some_and(|v| !rescanned && v.path == p.path);

            // Fast path: reuse unchanged `Arc<PartView>` with zero allocations
            // (including during active audio playback when only meters move).
            if let Some(v) = same
                && !need_lookup
                && v.revision == revision
                && v.applied_seq == applied_seq
                && v.sounds.0 == p.sounds.revision
                && v.mixer.0 == p.mixer.revision
                && same_plan(v.keys.0.as_ref(), p.plan.as_ref())
                && v.diag_count == diag_count
                && v.health_fp == health_fp
                && v.editor.0 == editor_key
                && v.perform.0 == editor_key
                && v.perform.1.as_ref() == art_state_ref
                && v.name == p.name
                && v.modified == p.modified
                && v.mix.channel == p.mix.channel
                && v.mix.output == p.mix.output
                && v.mix.gain.to_bits() == p.mix.gain.to_bits()
                && v.mix.pan.to_bits() == p.mix.pan.to_bits()
                && v.mix.silent == p.mix.silent
                && v.tune.to_bits() == p.editor_state.instrument_mix.2.to_bits()
                && v.solo == p.solo
                && v.mute == p.mute
                && v.note_length == p.note_length
                && v.velocity == velocity
                && v.bank_rev == bank_rev
                && v.bank_program == bank_program
                && v.cc_bindings_rev == cc_bindings_rev
                && v.cc_learn_armed.as_ref().map(|(w, c)| (w.as_str(), *c)) == cc_armed_for_slot
                && v.patches.len() <= MAX_SNAPSHOT_PATCHES
            {
                parts.push((Arc::clone(v), false));
                continue;
            }

            parts_changed = true;
            let same_ref = same.map(Arc::as_ref);
            let (tree, tree_revision, patches) = match same_ref {
                Some(v) if v.revision == revision => {
                    (v.tree.clone(), v.tree_revision, v.patches.clone())
                }
                Some(v) if v.tree.is_some() => {
                    match p
                        .view
                        .as_ref()
                        .and_then(|view| view.patches_since(v.revision))
                    {
                        Some(new_patches)
                            if !new_patches.iter().any(|patch| {
                                matches!(
                                    patch.widgets,
                                    kontra_host::view::WidgetPatch::ReplaceAll(_)
                                )
                            }) =>
                        {
                            // Keep `v.tree` uncloned under the rack lock;
                            // `apply_extract` compacts outside the lock once
                            // `patches` exceeds `MAX_SNAPSHOT_PATCHES`.
                            let mut patches = v.patches.clone();
                            patches.extend(new_patches);
                            (v.tree.clone(), v.tree_revision, patches)
                        }
                        _ => (
                            p.view.as_ref().map(|v| Arc::new(v.tree().clone())),
                            revision,
                            Vec::new(),
                        ),
                    }
                }
                _ => (
                    p.view.as_ref().map(|v| Arc::new(v.tree().clone())),
                    revision,
                    Vec::new(),
                ),
            };
            let sounds = match same_ref {
                Some(v) if v.sounds.0 == p.sounds.revision => v.sounds.clone(),
                _ => (p.sounds.revision, Arc::new(sounds(&p.sounds))),
            };
            let mixer = match same_ref {
                Some(v) if v.mixer.0 == p.mixer.revision => v.mixer.clone(),
                _ => (p.mixer.revision, Arc::new(p.mixer.model().clone())),
            };
            let keys = match same_ref {
                Some(v) if same_plan(v.keys.0.as_ref(), p.plan.as_ref()) => v.keys.clone(),
                _ => (
                    p.plan.as_ref().map(Arc::downgrade),
                    Arc::new(p.played_keys()),
                ),
            };
            let (library, preset) = match same_ref {
                Some(v) if !need_lookup => (v.library.clone(), v.preset),
                _ => (String::new(), None),
            };
            let (needs, diag_visible, diag_latent) = match same_ref {
                Some(v) if v.diag_count == diag_count => (
                    Arc::clone(&v.needs),
                    Arc::clone(&v.diag_visible),
                    Arc::clone(&v.diag_latent),
                ),
                _ => (
                    Arc::new(p.needs()),
                    Arc::new(p.visible_diagnostics(slot)),
                    Arc::new(p.latent_diagnostics(slot)),
                ),
            };
            let (script_issues, health_summary) = match same_ref {
                Some(v) if v.health_fp == health_fp => {
                    (Arc::clone(&v.script_issues), v.health_summary.clone())
                }
                _ => {
                    let (issues, summary) =
                        crate::diagnostics_report::extract_part_health(rack, slot);
                    let script_issues = match same_ref {
                        Some(v) if *v.script_issues == issues => Arc::clone(&v.script_issues),
                        _ => Arc::new(issues),
                    };
                    let health_summary = match same_ref {
                        Some(v) if v.health_summary.as_deref() == summary.as_ref() => {
                            v.health_summary.clone()
                        }
                        _ => summary.map(Arc::new),
                    };
                    (script_issues, health_summary)
                }
            };
            let (editor, ed_changed) = match same_ref {
                Some(v) if v.editor.0 == editor_key && v.name == p.name => {
                    (v.editor.clone(), false)
                }
                _ => ((editor_key, rack.editor_snapshot(slot).map(Arc::new)), true),
            };
            let art_state = art_state_ref.cloned();
            let (perform, articulation, default_articulation, perf_changed) = match same_ref {
                Some(v) if v.perform.0 == editor_key && v.perform.1 == art_state => (
                    v.perform.clone(),
                    v.articulation,
                    v.default_articulation,
                    false,
                ),
                _ => {
                    let mut proj = rack.perform_projection(slot).unwrap_or_default();
                    let (ordered, active_idx, default_idx) =
                        crate::resolve_articulations(&proj, art_state.as_ref());
                    proj.articulations = ordered;
                    proj.default_articulation = default_idx;
                    (
                        (editor_key, art_state, Arc::new(proj)),
                        active_idx,
                        default_idx,
                        true,
                    )
                }
            };
            editor_changed |= ed_changed || perf_changed;
            let bank_programs = match same_ref {
                Some(v) if v.bank_rev == bank_rev => Arc::clone(&v.bank_programs),
                _ => Arc::new(
                    rack.bank(slot)
                        .map(kontra_host::rack::Bank::entries)
                        .unwrap_or_default(),
                ),
            };
            let cc_bindings = match same_ref {
                Some(v) if v.cc_bindings_rev == cc_bindings_rev => Arc::clone(&v.cc_bindings),
                _ => Arc::new(
                    rack.cc_bindings()
                        .iter()
                        .filter(|b| b.part == slot)
                        .map(|b| (b.widget.clone(), b.cell, b.cc))
                        .collect(),
                ),
            };
            parts.push((
                Arc::new(PartView {
                    slot,
                    generation,
                    path: p.path.clone(),
                    source: p.source.clone().or_else(|| p.path.clone()),
                    preferred_container: p.preferred_container.clone(),
                    tree,
                    tree_revision,
                    patches,
                    revision,
                    applied_seq,
                    sounds,
                    mixer,
                    keys,
                    name: p.name.clone(),
                    library,
                    preset,
                    modified: p.modified,
                    mix: p.mix,
                    tune: p.editor_state.instrument_mix.2,
                    solo: p.solo,
                    mute: p.mute,
                    note_length: p.note_length,
                    diag_count,
                    needs,
                    diag_visible,
                    diag_latent,
                    health_fp,
                    script_issues,
                    health_summary,
                    editor,
                    perform,
                    velocity,
                    articulation,
                    default_articulation,
                    bank_rev,
                    bank_program,
                    bank_programs,
                    cc_learn_armed: cc_armed_for_slot.map(|(w, c)| (w.to_owned(), c)),
                    cc_bindings_rev,
                    cc_bindings,
                }),
                need_lookup,
            ));
        }
        if parts.len() != prev.parts.len()
            || parts
                .iter()
                .zip(&prev.parts)
                .any(|((a, _), b)| a.slot != b.slot || a.generation != b.generation)
        {
            parts_changed = true;
        }
        let pick = rack.pick().map(|pick| (pick.part, pick.save, pick.names));
        let console_rev = rack.console_revision();
        let console =
            (prev.console.0 != console_rev).then(|| (console_rev, Arc::new(rack.console_mixer())));
        RackExtract {
            parts,
            part_levels,
            parts_changed,
            pick,
            level: meters.master[0].max(meters.master[1]),
            master_level: meters.master,
            // A removed part's meter keeps its last notes until audio runs again.
            held_keys: (rack.parts().iter().zip(&meters.active_notes))
                .filter(|(part, _)| part.is_some())
                .fold(0, |all, (_, n)| all | n),
            channel_levels: meters.channels,
            console,
            stats: rack.stats(),
            rate: rack.rate(),
            perf_profiling: rack.perf_profiling(),
            stream_stats: rack.store().stats(),
            pinned_bytes: rack.store().pinned_bytes(),
            editor_changed,
            completed_recent: rack.take_completed_recent(),
        }
    }

    fn resolve_part_libraries_readonly(extract: &mut RackExtract, browser: &Browser) {
        for (part, need_lookup) in &mut extract.parts {
            if *need_lookup {
                let found = part.path.as_deref().and_then(|path| {
                    browser.find(path).or_else(|| {
                        crate::diagnostics_report::multi_parent(path)
                            .and_then(|parent| browser.find(parent))
                    })
                });
                let library = found.and_then(|(l, _)| browser.catalog.libraries.get(l));
                let pv = Arc::make_mut(part);
                pv.library = library.map(|l| l.name.clone()).unwrap_or_default();
                pv.preset = found.map(|(_, n)| n);
                *need_lookup = false;
            }
        }
    }

    /// Resolves browser library names/indices for parts whose path changed or
    /// after a rescan, and records any async browser loads that completed
    /// `Ok(())` into `prefs.recent`. Runs after releasing the rack lock.
    pub(crate) fn resolve_part_libraries(extract: &mut RackExtract, browser: &mut Browser) {
        for path in std::mem::take(&mut extract.completed_recent) {
            browser.loaded(&path);
        }
        Self::resolve_part_libraries_readonly(extract, browser);
    }

    /// Allocation-free check whether applying `(extract, browser, readout)` would
    /// produce any editor-visible difference from `self`, allowing idle `Tick`
    /// runs to skip cloning and republishing `Arc<Snapshot>`.
    pub(crate) fn has_extract_changes(
        &self,
        extract: &RackExtract,
        browser: &BrowserExtract,
        readout: &Readout,
    ) -> bool {
        if self.snapshot_seq == 0
            || extract.parts_changed
            || extract.editor_changed
            || extract.console.is_some()
            || browser.libraries.is_some()
            || browser.scan != self.scan
            || extract.perf_profiling != self.perf_profiling
            || readout.shown() != self.readout.shown()
            || readout.cache_mb != self.readout.cache_mb
        {
            return true;
        }
        let stats = extract.stats.as_ref().unwrap_or(&self.stats);
        let playback = app::PlaybackHealth {
            rate: extract.rate,
            voices_stolen: stats.voices_stolen,
            voices_cut: stats.voices_cut,
            notes_refused: stats.notes_refused,
            events_refused: stats.events_refused,
            missing_frames: stats.missing_frames,
            dropped: stats.dropped,
        };
        if playback != self.playback
            || stats.voices != self.stats.voices
            || extract.held_keys != self.held_keys
            || (extract.perf_profiling && stats.perf.blocks != self.stats.perf.blocks)
        {
            return true;
        }
        if extract.part_levels.len() != self.part_levels.len()
            || extract
                .part_levels
                .iter()
                .zip(&self.part_levels)
                .any(|(a, b)| !level_bins_same(a, b))
            || meter_bin(extract.level) != meter_bin(self.level)
            || meter_bin(extract.master_level[0]) != meter_bin(self.master_level[0])
            || meter_bin(extract.master_level[1]) != meter_bin(self.master_level[1])
            || extract
                .channel_levels
                .iter()
                .zip(&self.channel_levels)
                .any(|(a, b)| {
                    meter_bin(a[0]) != meter_bin(b[0]) || meter_bin(a[1]) != meter_bin(b[1])
                })
        {
            return true;
        }
        match (&extract.pick, &self.pick) {
            (None, None) => false,
            (Some((slot, save, names)), Some(prev)) => {
                let part = extract.parts.iter().position(|(v, _)| v.slot == *slot);
                part != Some(prev.part) || *save != prev.save || names != &prev.names
            }
            _ => true,
        }
    }

    /// Applies extracted rack and browser data onto `self` without holding any
    /// rack or browser lock. Pass `Some(readout)` when the caller already
    /// sampled [`Readout`], or `None` to sample it directly on `self.readout`.
    pub(crate) fn apply_extract(
        &mut self,
        extract: RackExtract,
        browser: BrowserExtract,
        report: Vec<String>,
        readout: Option<Readout>,
    ) -> bool {
        let before = self.cached_shown_hash.unwrap_or_else(|| self.shown_hash());
        if let Some(libraries) = browser.libraries {
            self.libraries = (browser.generation, libraries);
            self.recent = browser.recent;
            self.folders = browser.folders;
            self.scan_summary = browser.scan_summary;
            self.scan_issues = browser.scan_issues;
            self.scan_issues_omitted = browser.scan_issues_omitted;
            self.new_parts = browser.new_parts;
            self.snapshot_folder = browser.snapshot_folder;
        }
        self.scan = browser.scan;
        self.parts = extract
            .parts
            .into_iter()
            .map(|(mut p, _)| {
                if p.patches.len() > MAX_SNAPSHOT_PATCHES {
                    Arc::make_mut(&mut p).compact_tree();
                }
                p
            })
            .collect();
        self.part_levels = extract.part_levels;
        self.pick = extract.pick.and_then(|(slot, save, names)| {
            let part = self.parts.iter().position(|v| v.slot == slot)?;
            Some(app::FilePick { part, save, names })
        });
        self.level = extract.level;
        self.master_level = extract.master_level;
        self.held_keys = extract.held_keys;
        self.channel_levels = extract.channel_levels;
        if let Some(console) = extract.console {
            self.console = console;
        }
        if let Some(s) = extract.stats {
            if readout.is_none() {
                self.readout.peak(&s, extract.rate);
            }
            self.stats = s;
        }
        self.playback = app::PlaybackHealth {
            rate: extract.rate,
            voices_stolen: self.stats.voices_stolen,
            voices_cut: self.stats.voices_cut,
            notes_refused: self.stats.notes_refused,
            events_refused: self.stats.events_refused,
            missing_frames: self.stats.missing_frames,
            dropped: self.stats.dropped,
        };
        self.perf_profiling = extract.perf_profiling;
        match readout {
            Some(r) => self.readout = r,
            None => {
                self.readout
                    .sample_stats(&self.stats, extract.stream_stats, extract.pinned_bytes)
            }
        }
        let reported = self.report(report);
        let after = self.shown_hash();
        self.cached_shown_hash = Some(after);
        let changed = reported | extract.editor_changed | (after != before);
        if changed || self.snapshot_seq == 0 {
            self.snapshot_seq = self.snapshot_seq.wrapping_add(1).max(1);
        }
        changed
    }

    /// Like [`Self::refresh`], using a pre-sampled [`kontra_host::rack::Meters`] snapshot
    /// (already fed into any active `native_ui` meters).
    #[cfg(test)]
    pub fn refresh_with_meters(
        &mut self,
        rack: &Rack,
        meters: kontra_host::rack::Meters,
        browser: &Browser,
        report: Vec<String>,
    ) -> bool {
        let empty_vel = HashMap::new();
        let empty_art = HashMap::new();
        let mut extract = Self::extract(
            self,
            rack,
            meters,
            browser.generation,
            &empty_vel,
            &empty_art,
        );
        Self::resolve_part_libraries_readonly(&mut extract, browser);
        let browser_extract = BrowserExtract::from_browser(self, browser);
        self.apply_extract(extract, browser_extract, report, None)
    }

    /// Adds this tick's `report`; whether it held anything.
    pub fn report(&mut self, report: Vec<String>) -> bool {
        let reported = !report.is_empty();
        if reported {
            let list = Arc::make_mut(&mut self.report);
            for message in report {
                if message.starts_with("Exported diagnostics report to ")
                    || message.starts_with("Saved diagnostics report to ")
                {
                    self.report_notice = Some(message);
                } else {
                    // A notice that keeps coming must not push out the others.
                    if let Some(at) = list.iter().position(|old| *old == message) {
                        list.remove(at);
                        let again = Arc::make_mut(&mut self.report_repeats)
                            .entry(message.clone())
                            .or_default();
                        *again = again.saturating_add(1);
                    }
                    list.push(message);
                }
            }
            let over = list.len().saturating_sub(REPORT);
            self.report_omitted += over as u64;
            for old in list.drain(..over) {
                if self.report_repeats.contains_key(&old) {
                    Arc::make_mut(&mut self.report_repeats).remove(&old);
                }
            }
            self.snapshot_seq = self.snapshot_seq.wrapping_add(1).max(1);
            self.cached_shown_hash = None;
        }
        reported
    }

    #[cfg(test)]
    pub(crate) fn reports(&self) -> &[String] {
        &self.report
    }

    /// Allocation-free fingerprint of what a frame draws of this snapshot:
    /// CPU load in whole percent, Report profiler block count, and each part's
    /// interface by load/revision/mix/meters.
    fn shown_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.libraries.0, self.parts.len(), self.playback).hash(&mut h);
        for (idx, p) in self.parts.iter().enumerate() {
            (
                p.slot,
                p.generation,
                p.revision,
                p.applied_seq,
                p.bank_program,
                p.bank_programs.len(),
                &p.cc_learn_armed,
                &p.cc_bindings,
                p.sounds.0,
                p.keys.0.as_ref().map(|w| w.as_ptr() as usize),
                p.editor.0,
                p.mixer.0,
            )
                .hash(&mut h);
            (
                p.perform.0,
                p.velocity,
                p.articulation,
                p.default_articulation,
                p.perform.2.articulations.len(),
                p.perform.2.macros.len(),
                p.perform.2.key_range,
                p.perform.2.zone_count,
            )
                .hash(&mut h);
            if let Some(st) = &p.perform.1 {
                (st.active, st.default_key, &st.order).hash(&mut h);
            }
            (p.script_issues.as_ref(), p.health_summary.as_deref()).hash(&mut h);
            (
                p.diag_count,
                p.name.as_str(),
                p.library.as_str(),
                p.preset,
                p.modified,
                p.mix.channel,
                p.mix.output,
                p.mix.gain.to_bits(),
                p.mix.pan.to_bits(),
                p.mix.silent,
                p.solo,
                p.mute,
            )
                .hash(&mut h);
            p.tune.to_bits().hash(&mut h);
            let levels = self.part_levels.get(idx).unwrap_or(&ZERO_PART_LEVEL);
            (p.note_length, levels.len()).hash(&mut h);
            for l in levels {
                (meter_bin(l[0]), meter_bin(l[1])).hash(&mut h);
            }
        }
        (
            meter_bin(self.level),
            meter_bin(self.master_level[0]),
            meter_bin(self.master_level[1]),
            self.held_keys,
            self.console.0,
            self.readout.shown(),
            self.stats.voices,
            self.perf_profiling,
            self.perf_profiling.then_some(self.stats.perf.blocks),
        )
            .hash(&mut h);
        for l in &self.channel_levels {
            (meter_bin(l[0]), meter_bin(l[1])).hash(&mut h);
        }
        self.pick
            .as_ref()
            .map(|p| (p.part, p.save, &p.names))
            .hash(&mut h);
        self.scan
            .as_ref()
            .map(|s| (&s.folder, s.files, s.found, s.machine))
            .hash(&mut h);
        self.scan_summary.as_ref().map(|s| s.id).hash(&mut h);
        h.finish()
    }

    /// Fills `app` for a frame, keeping each part's own view state keyed by
    /// rack slot (never positional Vec index). `mine` is what the editor sent:
    /// a part's mix this copy predates, and a library control [`Mine`] still
    /// holds, keep what the editor drew, so a drag never springs back.
    #[cfg(test)]
    fn fill(&self, app: &mut App, shown: &mut Shown, mine: &Mine) {
        self.fill_with(app, shown, mine, &[], None);
    }

    fn fill_with(
        &self,
        app: &mut App,
        shown: &mut Shown,
        mine: &Mine,
        released: &[(usize, usize)],
        wake: Option<&Arc<dyn Fn() + Send + Sync>>,
    ) -> bool {
        let snap_hash = self.cached_shown_hash.unwrap_or_else(|| self.shown_hash());
        let ws_needs_editor = matches!(
            app.view.selection.workspace,
            app::Workspace::Edit | app::Workspace::Mix | app::Workspace::Health
        );
        let needs_editor_hydrate = app.parts.iter().enumerate().any(|(i, part)| {
            (part.tab == app::PartTab::Editor || ws_needs_editor)
                && part.editor.is_none()
                && self.parts.get(i).is_some_and(|pv| pv.editor.1.is_some())
        });
        // Fast path: when Snapshot did not change since the last frame and no
        // held edit was released or Editor tab needs hydration, skip rebuilding
        // all `HashMap`/`Vec` state and cloning `report`/`pick`/`scan`.
        let console_ready =
            shown.console_rev != self.console.0 && mine.console_sent <= self.applied;
        let covers_missing =
            !self.libraries.1.is_empty() && (app.covers.is_none() || app.banners.is_none());
        if shown.last_seq == Some(self.snapshot_seq)
            && shown.last_hash == snap_hash
            && shown.last_applied == self.applied
            && shown.browser == self.libraries.0
            && !covers_missing
            && !console_ready
            && shown.last_report_len == self.report.len()
            && released.is_empty()
            && !needs_editor_hydrate
            && shown.parked_faces.is_empty()
            && app.parts.len() == self.parts.len()
        {
            for pictures in [&mut app.covers, &mut app.banners].into_iter().flatten() {
                pictures.poll();
            }
            for face in app.parts.iter_mut().filter_map(|p| p.face.as_mut()) {
                face.pictures.poll();
            }
            return false;
        }
        let sent = &mine.sent;
        let same_parts_in_place = shown.last_seq.is_some()
            && app.parts.len() == self.parts.len()
            && shown.part_views.len() == self.parts.len()
            && shown.parked_faces.is_empty()
            && released.is_empty()
            && !needs_editor_hydrate
            && shown.browser == self.libraries.0
            && !covers_missing
            && self.parts.iter().zip(&shown.part_views).all(|(p, prev)| {
                let held_now = sent.get(&p.slot).is_some_and(|&s| s > self.applied);
                prev.0 == p.slot && Arc::ptr_eq(&prev.1, p) && prev.2 == held_now
            });
        if same_parts_in_place {
            // Hot-path audio playback update: zero `HashMap`/`Vec`/`Part`
            // allocations when only meters, stats, console, or report moved.
            for (idx, part) in app.parts.iter_mut().enumerate() {
                copy_part_levels(
                    &mut part.level,
                    self.part_levels.get(idx).unwrap_or(&ZERO_PART_LEVEL),
                );
            }
            for pictures in [&mut app.covers, &mut app.banners].into_iter().flatten() {
                pictures.poll();
            }
            for face in app.parts.iter_mut().filter_map(|p| p.face.as_mut()) {
                face.pictures.poll();
            }
        } else {
            if shown.browser != self.libraries.0 || covers_missing {
                let fresh = self.libraries.1.as_ref();
                // A load or a star changes the list, not its art: the covers
                // decoded so far stay (they are keyed by library and art).
                let same = (app.libraries.iter().map(|l| &l.art)).eq(fresh.iter().map(|l| &l.art));
                if app.covers.is_none() || !same {
                    app.covers = Some(match wake {
                        Some(w) => Pictures::with_look_and_wake(
                            Box::new(cover),
                            cover_thumb,
                            Arc::clone(w),
                        ),
                        None => Pictures::with_look(Box::new(cover), cover_thumb),
                    });
                    app.banners = Some(match wake {
                        Some(w) => Pictures::with_look_and_wake(
                            Box::new(cover),
                            kontra_ui::artwork::banner,
                            Arc::clone(w),
                        ),
                        None => Pictures::with_look(Box::new(cover), kontra_ui::artwork::banner),
                    });
                }
                app.libraries = fresh.clone();
                app.recent.clone_from(&self.recent);
                app.folders.clone_from(&self.folders);
                app.scan_summary.clone_from(&self.scan_summary);
                app.scan_issues.clone_from(&self.scan_issues);
                app.scan_issues_omitted = self.scan_issues_omitted;
                app.snapshot_folder.clone_from(&self.snapshot_folder);
                (app.next_channel, app.own_output) = self.new_parts;
                shown.browser = self.libraries.0;
            }
            for pictures in [&mut app.covers, &mut app.banners].into_iter().flatten() {
                pictures.poll();
            }
            let prev_slots = std::mem::take(&mut shown.slots);
            let mut old_by_slot: HashMap<usize, Part> = prev_slots
                .into_iter()
                .zip(std::mem::take(&mut app.parts))
                .collect();
            let prev_parts = std::mem::take(&mut shown.parts);
            let prev_part_views = std::mem::take(&mut shown.part_views);
            let mut parked_faces = std::mem::take(&mut shown.parked_faces);
            let parts = self.parts.iter().enumerate().map(|(idx, p)| {
                let levels = self.part_levels.get(idx).unwrap_or(&ZERO_PART_LEVEL);
                let mut old = old_by_slot.remove(&p.slot);
                let prev = prev_parts.get(&p.slot);
                let prev_entry = prev_part_views.iter().find(|e| e.0 == p.slot);
                let mut rehydrated_parked = false;
                if let (Some(old_part), Some(pf)) = (old.as_mut(), parked_faces.remove(&p.slot))
                    && old_part.face.is_none()
                    && prev.is_some_and(|s| {
                        s.0 == p.generation || (p.source.is_some() && s.2 == p.source)
                    })
                {
                    old_part.face = Some(Face {
                        tree: pf.tree,
                        pictures: part_pictures(
                            p.source.clone().or(pf.source),
                            p.preferred_container.clone(),
                            wake,
                        ),
                        gesture: Default::default(),
                        meters: pf.meters,
                    });
                    rehydrated_parked = true;
                }
                let held = sent.get(&p.slot).is_some_and(|&s| s > self.applied)
                    && prev.is_some_and(|s| s.0 == p.generation)
                    && old.is_some();
                if let Some(mut old_part) = old.take_if(|old_part| {
                    !rehydrated_parked
                        && prev_entry.is_some_and(|e| Arc::ptr_eq(&e.1, p) && e.2 == held)
                        && !released.iter().any(|&(s, _)| s == p.slot)
                        && !((old_part.tab == app::PartTab::Editor || ws_needs_editor)
                            && old_part.editor.is_none()
                            && p.editor.1.is_some())
                }) {
                    copy_part_levels(&mut old_part.level, levels);
                    return old_part;
                }
                let prev_view = prev_entry.map(|e| &e.1);
                let (open, tab, look, mixer_expanded) = old
                    .as_ref()
                    .map_or((true, Default::default(), None, false), |old| {
                        (old.open, old.tab, old.look, old.mixer_expanded)
                    });
                let at = (p.generation, p.revision);
                // The editor's own edit shows at once; the rack's copy once it moved.
                let sounds = match old.as_mut() {
                    Some(old)
                        if prev_view.is_some_and(|v| {
                            v.generation == p.generation && v.sounds.0 == p.sounds.0
                        }) =>
                    {
                        std::mem::take(&mut old.sounds)
                    }
                    _ => p.sounds.1.as_ref().clone(),
                };
                let mixer = match old.as_mut() {
                    Some(old)
                        if held
                            || prev_view.is_some_and(|v| {
                                v.generation == p.generation && v.mixer.0 == p.mixer.0
                            }) =>
                    {
                        std::mem::take(&mut old.mixer)
                    }
                    _ => p.mixer.1.as_ref().clone(),
                };
                let editor_same = prev_view
                    .is_some_and(|v| v.generation == p.generation && v.editor.0 == p.editor.0);
                let editor = if tab == app::PartTab::Editor || ws_needs_editor {
                    match old.as_mut() {
                        Some(old) if editor_same && old.editor.is_some() => {
                            std::mem::take(&mut old.editor)
                        }
                        _ => p.editor.1.as_deref().cloned(),
                    }
                } else {
                    match old.as_mut() {
                        Some(old) if editor_same => std::mem::take(&mut old.editor),
                        _ => None,
                    }
                };
                let face = match old.as_mut() {
                    Some(old) if prev.is_some_and(|s| (s.0, s.1) == at) => {
                        let mut f = old.face.take();
                        if let Some(f) = f.as_mut() {
                            // Revert any optimistic hold that just released without
                            // a revision bump (e.g. script clamped/rejected edit).
                            let mut reverted = Vec::new();
                            for &(slot, idx) in released {
                                if slot == p.slot
                                    && let Some(clean) = p.widget_at(idx)
                                    && let Some(dst) = f.tree.widgets.get_mut(idx)
                                {
                                    *dst = clean;
                                    reverted.push(idx);
                                }
                            }
                            if !reverted.is_empty() {
                                layout::resolve(&mut f.tree, reverted);
                                f.note_tree_change(true);
                            }
                        }
                        f
                    }
                    // Same load: patch only changed widgets incrementally without
                    // cloning or re-resolving the whole tree.
                    Some(old) if prev.is_some_and(|s| s.0 == p.generation) => {
                        let prev_rev = prev.map_or(0, |s| s.1);
                        old.face.take().map(|mut f| {
                            let mut touched = Vec::new();
                            let update = p.update_tree(&mut f.tree, prev_rev, &mut touched);
                            if update.structural {
                                f.note_tree_change(true);
                            } else if update.changed {
                                f.gesture.note_widgets_changed(touched);
                            }
                            f
                        })
                    }
                    // Different load of the same instrument asset root (e.g.
                    // snapshot swap): keep decoded Pictures cached to avoid flashes.
                    Some(old) if prev.is_some_and(|s| p.source.is_some() && s.2 == p.source) => {
                        old.face.take().zip(p.full_resolved()).map(|(mut f, tree)| {
                            f.tree = tree;
                            f.gesture = Default::default();
                            f
                        })
                    }
                    _ => p.full_resolved().map(|tree| {
                        face_resolved(tree, p.source.clone(), p.preferred_container.clone(), wake)
                    }),
                };
                // The controls the player is moving show where the player put
                // them until the script has had them.
                let mut face = face;
                if let Some(f) = face.as_mut() {
                    let held_edits = mine.held(p.slot, p.generation);
                    if !held_edits.is_empty() {
                        input::apply(&mut f.tree, &held_edits);
                        f.gesture.note_edits(&held_edits);
                    }
                }
                let (volume, pan, tune) = match &old {
                    Some(old) if held => (old.volume, old.pan, old.tune),
                    _ => (
                        f64::from(linear_to_db(p.mix.gain)),
                        f64::from(p.mix.pan),
                        f64::from(p.tune),
                    ),
                };
                let (mix_held, old_mix) = match &old {
                    Some(old) if held => (
                        true,
                        (old.channel, old.output, old.solo, old.mute, old.note_length),
                    ),
                    _ => (false, Default::default()),
                };
                let (channel, output, solo, mute, note_length) = if mix_held {
                    old_mix
                } else {
                    (
                        p.mix.channel,
                        p.mix.output + 1,
                        p.solo,
                        p.mute,
                        p.note_length,
                    )
                };
                let proj = &p.perform.2;
                let velocity = match &old {
                    Some(old) if held => old.velocity,
                    _ => p.velocity,
                };
                let art_len = proj.articulations.len();
                let articulation = match &old {
                    Some(old) if held => old.articulation.min(art_len.saturating_sub(1)),
                    _ => p.articulation.min(art_len.saturating_sub(1)),
                };
                let default_articulation = match &old {
                    Some(old) if held => old.default_articulation.min(art_len.saturating_sub(1)),
                    _ => p.default_articulation.min(art_len.saturating_sub(1)),
                };
                let mut level = old
                    .as_mut()
                    .map_or_else(Vec::new, |o| std::mem::take(&mut o.level));
                copy_part_levels(&mut level, levels);
                Part {
                    slot: p.slot,
                    generation: p.generation,
                    face,
                    name: p.name.clone(),
                    library: p.library.clone(),
                    file_path: p
                        .path
                        .as_ref()
                        .or(p.source.as_ref())
                        .map(|path| path.display().to_string()),
                    preset: p.preset,
                    modified: p.modified,
                    channel,
                    output,
                    velocity,
                    volume,
                    pan,
                    tune,
                    level,
                    solo,
                    mute,
                    note_length,
                    keys: p.keys.1.as_ref().clone(),
                    groups: proj.group_names.clone(),
                    articulations: proj.articulations.clone(),
                    articulations_playable: proj.articulations_playable,
                    articulation,
                    default_articulation,
                    macros: proj.macros.clone(),
                    key_range: proj.key_range,
                    zone_count: proj.zone_count,
                    needs: p.needs.as_ref().clone(),
                    open,
                    tab,
                    look,
                    sounds,
                    mixer,
                    mixer_expanded,
                    editor,
                    bank_program: p.bank_program,
                    bank_programs: p.bank_programs.as_ref().clone(),
                    cc_learn_armed: p.cc_learn_armed.clone(),
                    cc_bindings: p.cc_bindings.as_ref().clone(),
                    script_issues: (*p.script_issues).clone(),
                    health_summary: p.health_summary.as_deref().cloned(),
                    ..Part::default()
                }
            });
            app.parts = parts.collect();
            app.midi_thru_supported = crate::MIDI_OUTPUT_SUPPORTED;
            if !crate::MIDI_OUTPUT_SUPPORTED {
                app.midi_thru = false;
            }
            app.view.selection.reconcile(&app.parts);
            // What the picture workers decoded since the last frame.
            for face in app.parts.iter_mut().filter_map(|p| p.face.as_mut()) {
                face.pictures.poll();
            }
            shown.slots = self.parts.iter().map(|p| p.slot).collect();
            shown.parts = self
                .parts
                .iter()
                .map(|p| (p.slot, (p.generation, p.revision, p.source.clone())))
                .collect();
            shown.part_views = self
                .parts
                .iter()
                .map(|p| {
                    let held = sent.get(&p.slot).is_some_and(|&s| s > self.applied);
                    (p.slot, Arc::clone(p), held)
                })
                .collect();
        }
        app.level = f64::from(self.level);
        app.held_keys = self.held_keys;
        app.master_level = [
            f64::from(self.master_level[0]),
            f64::from(self.master_level[1]),
        ];
        for (dst, src) in app.channel_levels.iter_mut().zip(&self.channel_levels) {
            *dst = [f64::from(src[0]), f64::from(src[1])];
        }
        if shown.console_rev != self.console.0 && mine.console_sent <= self.applied {
            app.console = (*self.console.1).clone();
            shown.console_rev = self.console.0;
        }
        let r = &self.readout;
        app.stats = app::Stats {
            cpu: r.cpu,
            peak: r.peak,
            voices: self.stats.voices,
            ram_mb: r.process_mb.unwrap_or(0),
            samples_mb: r.samples_mb,
            disk_mbs: r.disk_mbs,
            cache_mb: r.cache_mb,
        };
        app.perf = self.stats.perf;
        app.playback = self.playback;
        let report_changed = !same_parts_in_place
            || !shown
                .last_report
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &self.report))
            || !shown
                .last_report_repeats
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(r, &self.report_repeats))
            || app.report_omitted != self.report_omitted
            || app.report_notice != self.report_notice;
        if report_changed {
            app.report_notice.clone_from(&self.report_notice);
            app.rack_notice_count = self.report.len();
            app.report_repeats.clone_from(&self.report_repeats);
            app.report_omitted = self.report_omitted;
            app.report.clear();
            app.report.extend(self.report.iter().cloned());
            app.report.extend(
                self.parts
                    .iter()
                    .flat_map(|p| p.diag_visible.iter().cloned()),
            );
            app.report_latent.clear();
            app.report_latent.extend(
                self.parts
                    .iter()
                    .flat_map(|p| p.diag_latent.iter().cloned()),
            );
            shown.last_report = Some(Arc::clone(&self.report));
            shown.last_report_repeats = Some(Arc::clone(&self.report_repeats));
        }
        if app.pick != self.pick {
            app.pick.clone_from(&self.pick);
        }
        if app.scan != self.scan {
            app.scan.clone_from(&self.scan);
        }
        shown.last_seq = Some(self.snapshot_seq);
        shown.last_hash = snap_hash;
        shown.last_applied = self.applied;
        shown.last_report_len = self.report.len();
        true
    }
}

const ZERO_PART_LEVEL: [[f32; 2]; 1 + kontra_protocol::BUSES] =
    [[0.0; 2]; 1 + kontra_protocol::BUSES];

fn level_bins_same(a: &[[f32; 2]], b: &[[f32; 2]]) -> bool {
    a.iter()
        .zip(b)
        .all(|(x, y)| meter_bin(x[0]) == meter_bin(y[0]) && meter_bin(x[1]) == meter_bin(y[1]))
}

fn copy_part_levels(dst: &mut Vec<[f64; 2]>, src: &[[f32; 2]]) {
    dst.resize(src.len(), [0.0; 2]);
    for (d, s) in dst.iter_mut().zip(src) {
        *d = [f64::from(s[0]), f64::from(s[1])];
    }
}

/// Whether `a` and `b` are the same plan, or both none (a weak one keeps
/// its allocation, so no new plan takes its address).
fn same_plan<T>(a: Option<&std::sync::Weak<T>>, b: Option<&Arc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => std::ptr::eq(a.as_ptr(), Arc::as_ptr(b)),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// Which change of the rack's parts and of the browser the editor shows.
/// Keyed by rack slot so removing or inserting parts never aliases state.
#[derive(Default)]
struct Shown {
    /// Rack slot for each entry in `app.parts`, in `app.parts` order.
    slots: Vec<usize>,
    /// By rack slot: its load generation, interface revision, and instrument source path.
    parts: HashMap<usize, (u64, u64, Option<PathBuf>)>,
    /// Last applied `(slot, view, held)` per row in `app.parts` order; enables
    /// zero-allocation in-place meter updates and per-part pointer reuse.
    part_views: Vec<(usize, Arc<PartView>, bool)>,
    /// Faces parked on editor close, rehydrated lazily in `Snapshot::fill_with` only for live parts.
    parked_faces: HashMap<usize, ParkedFace>,
    last_report: Option<Arc<Vec<String>>>,
    last_report_repeats: Option<Arc<std::collections::BTreeMap<String, u32>>>,
    browser: u64,
    console_rev: u64,
    /// Snapshot sequence & content hash last copied into `app`.
    last_seq: Option<u64>,
    last_hash: u64,
    last_applied: u64,
    last_report_len: usize,
}

/// Quantises a linear peak meter level into visible dB bins (`0..=200`, matching
/// `kontra_ui::meter::fraction`'s −54.2 dB floor) so sub-audible denormal/reverb
/// noise and sub-pixel float jitter never trigger spurious editor redraws.
fn meter_bin(peak: f32) -> u8 {
    let frac = kontra_ui::meter::fraction(f64::from(peak));
    (frac * 200.0).round() as u8
}

/// Saves, renames or deletes the player's preset `part` plays, under the
/// browser's presets folder, and lists the user presets again.
fn edit_preset(
    rack: &mut Rack,
    browser: &mut Browser,
    part: usize,
    edit: app::PresetEdit,
) -> std::io::Result<()> {
    use kontra_host::presets::{self, Overwrite};
    let folder = browser
        .user
        .clone()
        .ok_or_else(|| std::io::Error::other("no presets folder"))?;
    let playing = rack.parts().get(part).and_then(Option::as_ref);
    let path = playing.and_then(|p| p.path.clone());
    let library = (path.as_deref().and_then(|p| browser.find(p)))
        .and_then(|(l, _)| browser.catalog.libraries.get(l))
        .map(|l| l.name.clone())
        .ok_or_else(|| std::io::Error::other("not in a listed library"))?;
    match (edit, path) {
        (app::PresetEdit::Save(name), _) => {
            let saved = rack.save_preset(part, &folder, &library, &name, Overwrite::Create);
            if let Err(e) = saved {
                // The list was stale: read again, Save preset as… offers Replace.
                browser.user_changed();
                return Err(match e.kind() {
                    std::io::ErrorKind::AlreadyExists => std::io::Error::new(
                        e.kind(),
                        format!("\"{name}\" exists: Save preset as… again to replace it"),
                    ),
                    _ => e,
                });
            }
        }
        (app::PresetEdit::Replace(name), _) => {
            rack.save_preset(part, &folder, &library, &name, Overwrite::Replace)?;
        }
        (app::PresetEdit::Rename(name), Some(path)) => {
            let to = presets::rename(&folder, &path, &name)?;
            rack.preset_moved(&path, Some(&to));
        }
        // What plays stays; it is its base instrument, changed, from now on.
        (app::PresetEdit::Delete, Some(path)) => {
            presets::delete(&folder, &path)?;
            rack.preset_moved(&path, None);
        }
        _ => return Err(std::io::Error::other("the part plays no user preset")),
    }
    browser.user_changed();
    Ok(())
}

pub(crate) fn ui_format(format: kontra_library::Format) -> app::Format {
    match format {
        kontra_library::Format::Kontra => app::Format::Kontra,
        kontra_library::Format::Sfz => app::Format::Sfz,
        kontra_library::Format::Sf2 => app::Format::Sf2,
        kontra_library::Format::DecentSampler => app::Format::DecentSampler,
        kontra_library::Format::Hydrogen => app::Format::Hydrogen,
        kontra_library::Format::Samples => app::Format::Samples,
        kontra_library::Format::Kontakt => app::Format::Kontakt,
        kontra_library::Format::Uvi => app::Format::Uvi,
        kontra_library::Format::Toontrack => app::Format::Toontrack,
        kontra_library::Format::Ample => app::Format::Ample,
        _ => app::Format::Kontakt,
    }
}

/// Resolves a real or virtual archive/container path (such as
/// `.../Bank.ufs/Presets/Patch.uvip`, `.../Lib.nkx::sample.ncw`, or
/// `.../SL-Avatar/Configs/Kit`) to the closest existing real file or directory
/// on disk so the OS file manager can reveal it.
pub(crate) fn resolve_reveal_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let base = trimmed
        .split_once("::")
        .map_or(trimmed, |(container, _)| container);
    let candidate = Path::new(base);
    if candidate.exists() {
        return candidate.to_path_buf();
    }
    for ancestor in candidate.ancestors().skip(1) {
        if !ancestor.as_os_str().is_empty() && ancestor.exists() {
            return ancestor.to_path_buf();
        }
    }
    candidate.to_path_buf()
}

/// The catalog as the browser lists it: presets by path inside their
/// library, without the extension.
pub(crate) fn libraries(browser: &Browser) -> Vec<app::Library> {
    // Kontakt's user snapshots, read only: `User Content/<instrument>/<name>`.
    let kontakt = browser.kontakt();
    let user_content = kontakt.as_deref().and_then(|k| k.parent());
    (browser.catalog.libraries.iter())
        .map(|l| app::Library {
            name: l.name.clone(),
            dir: l.dir.display().to_string(),
            format: ui_format(l.format),
            protection: match &l.protection {
                kontra_library::ProtectionStatus::Open => app::Protection::Open,
                kontra_library::ProtectionStatus::Protected { system, detail } => {
                    app::Protection::Protected {
                        system: system.to_string(),
                        detail: detail.clone(),
                    }
                }
            },
            recalls: (l.presets.iter().enumerate())
                .filter_map(|(n, p)| is_preset(p).then_some(n))
                .collect(),
            presets: (l.presets.iter())
                .map(
                    |p| match browser.user.as_deref().filter(|u| p.starts_with(u)) {
                        // The player's own, in a folder of their own.
                        Some(_) => format!(
                            "{}{}",
                            app::USER,
                            p.file_stem().unwrap_or_default().display()
                        ),
                        None => {
                            let from = user_content.filter(|k| p.starts_with(k));
                            let from = from.unwrap_or(&l.dir);
                            let p = p.strip_prefix(from).unwrap_or(p).with_extension("");
                            p.to_string_lossy().into_owned()
                        }
                    },
                )
                .collect(),
            preset_paths: l.presets.iter().map(|p| p.display().to_string()).collect(),
            starred: browser.prefs.starred(&l.dir),
            favorites: (l.presets.iter().enumerate())
                .filter_map(|(n, p)| browser.prefs.starred(p).then_some(n))
                .collect(),
            art: art(&l.art),
            offline: l.offline.clone(),
        })
        .collect()
}

/// Pictures the library holds inside a resource container, best first:
/// its library-browser banner (stored with the dot), then its artwork.
const HELD: [&str; 2] = [".LibBrowser.png", "MST_artwork.png"];

/// A part's played key ranges and the plan they were read from.
type PlayedKeys = (
    Option<std::sync::Weak<kontra_host::rack::Plan>>,
    Arc<Vec<(u8, u8)>>,
);

/// The cover keys of a library's ranked pictures and containers: a PNG's
/// path, or a container's path, a NUL, and the picture's name inside it
/// (none for a UVI bank, which picks its own).
/// Any container reads the whole library's, so only the first is asked.
pub(crate) fn art(paths: &[PathBuf]) -> Vec<String> {
    let mut keys = Vec::new();
    let mut held = false;
    for path in paths {
        let ext = path.extension().map(|e| e.to_ascii_lowercase());
        let name = path.to_string_lossy();
        match ext.as_ref().and_then(|e| e.to_str()) {
            Some("png" | "jpg" | "jpeg") => keys.push(name.into_owned()),
            Some("nicnt" | "nkr") if !held => {
                held = true;
                keys.extend(HELD.iter().map(|n| format!("{name}\0{n}")));
            }
            // A bank chooses its own cover when read (an empty name).
            Some("ufs") => keys.push(format!("{name}\0")),
            _ => {}
        }
    }
    keys
}

/// Maximum dimension (in pixels) for decoded browser library cover thumbnails,
/// preventing full-resolution wallpapers/covers from overflowing the GPU image atlas.
const COVER_MAX_SIDE: u32 = 512;

fn cover_thumb(image: &kontra_ui::pictures::Image) -> Option<kontra_ui::pictures::Image> {
    let max_dim = image.width.max(image.height);
    if max_dim <= COVER_MAX_SIDE || image.width == 0 || image.height == 0 {
        return None;
    }
    let scale = f64::from(COVER_MAX_SIDE) / f64::from(max_dim);
    let w = (f64::from(image.width) * scale).round().max(1.0) as u32;
    let h = (f64::from(image.height) * scale).round().max(1.0) as u32;
    kontra_ui::pictures::resample(image, w, h)
}

/// The bytes of the cover picture `key` names (see [`art`]).
pub(crate) fn cover(key: &str) -> Option<Vec<u8>> {
    match key.split_once('\0') {
        #[cfg(feature = "compat")]
        Some((bank, "")) => kontra_host::bank_cover(bank.as_ref()),
        #[cfg(not(feature = "compat"))]
        Some((_, "")) => None,
        Some((container, name)) => Library::open(AsRef::<Path>::as_ref(container)).read(name),
        None => {
            let file = std::fs::File::open(key).ok()?;
            let mut bytes = Vec::new();
            std::io::Read::read_to_end(&mut std::io::Read::take(file, COVER_BYTES), &mut bytes)
                .ok()?;
            Some(bytes)
        }
    }
}

/// Places a part the browser added where the player's prefs say: the
/// lowest MIDI channel no other part has, its own output pair. Also records
/// any async browser loads that landed `Ok(())` into `prefs.recent`.
pub fn place(rack: &mut Rack, browser: &mut Browser, part: usize) {
    let parts = rack.parts();
    let Some(mut mix) = parts.get(part).and_then(Option::as_ref).map(|p| p.mix) else {
        return;
    };
    if browser.prefs.next_channel {
        let taken = |c: &u8| {
            (parts.iter().enumerate())
                .any(|(n, p)| n != part && p.as_ref().is_some_and(|p| p.mix.channel == *c))
        };
        mix.channel = (1..=64).find(|c| !taken(c)).unwrap_or(0);
    }
    if browser.prefs.own_output {
        mix.output = u8::try_from(part.min(crate::OUTPUTS - 1)).unwrap_or(0);
    }
    rack.set_mix(part, mix);
    for path in rack.take_completed_recent() {
        browser.loaded(&path);
    }
}

/// The largest cover file read.
const COVER_BYTES: u64 = 32 << 20;

fn load_and_record(
    rack: &mut Rack,
    browser: &mut Browser,
    part: usize,
    path: &Path,
    after: impl FnOnce(&mut Rack, &mut Browser, usize),
    report: &mut Vec<String>,
) {
    match rack.load(part, path) {
        Ok(()) => {
            after(rack, browser, part);
            if rack.has_background_loader() {
                rack.track_recent_load(part, path.to_path_buf());
            } else {
                browser.loaded(path);
            }
        }
        Err(e) => report.push(format!("{}: {e}", path.display())),
    }
}

/// Carries out a browser action: a preset loads into the first free part.
pub fn browse(rack: &mut Rack, browser: &mut Browser, action: Action, report: &mut Vec<String>) {
    match action {
        Action::Load {
            library,
            preset,
            into,
        } => {
            let Some(path) = browser.preset(library, preset) else {
                return;
            };
            let into = into
                .filter(|_| is_preset(&path))
                .filter(|&p| rack.parts().get(p).is_some_and(Option::is_some));
            match (into, rack.free()) {
                (Some(part), _) => {
                    load_and_record(rack, browser, part, &path, |_, _, _| {}, report)
                }
                (None, Some(part)) => load_and_record(rack, browser, part, &path, place, report),
                (None, None) => report.push(format!(
                    "{}: {}",
                    path.display(),
                    kontra_host::Error::NoFreePart
                )),
            }
        }
        Action::Switch { part, preset } => {
            let library = rack
                .parts()
                .get(part)
                .and_then(Option::as_ref)
                .and_then(|p| browser.find(p.path.as_deref()?));
            if let Some(path) = library.and_then(|(l, _)| browser.preset(l, preset)) {
                load_and_record(rack, browser, part, &path, |_, _, _| {}, report);
            }
        }
        Action::Replace {
            part,
            library,
            preset,
        } => {
            if let Some(path) = browser.preset(library, preset) {
                load_and_record(rack, browser, part, &path, |_, _, _| {}, report);
            }
        }
        Action::Step { part, by } => {
            let found = rack
                .parts()
                .get(part)
                .and_then(Option::as_ref)
                .and_then(|p| browser.find(p.path.as_deref()?));
            let Some((library, preset)) = found else {
                return;
            };
            let family = browser
                .catalog
                .libraries
                .get(library)
                .map(|l| kontra_ui_model::preset_family(&l.dir, &l.presets, Some(preset)))
                .unwrap_or_default();
            let Some(at) = family.iter().position(|&n| n == preset) else {
                return;
            };
            let step = by.unsigned_abs() as usize % family.len();
            if step == 0 {
                return;
            }
            let next = if by < 0 {
                at + family.len() - step
            } else {
                at + step
            } % family.len();
            if let Some(&preset) = family.get(next) {
                browse(rack, browser, Action::Switch { part, preset }, report);
            }
        }
        Action::Preset { part, edit } => {
            if let Err(e) = edit_preset(rack, browser, part, edit) {
                report.push(format!("preset: {e}"));
            }
        }
        Action::Star(library, on) => browser.star(library, on),
        Action::StarPreset(library, preset, on) => browser.star_preset(library, preset, on),
        Action::Refresh => browser.refresh(),
        Action::AutoDetectFolders | Action::ScanMachine => browser.auto_detect(),
        Action::ClearSnapshotFolder => browser.clear_kontakt_snapshots(),
        Action::CancelScan => browser.cancel(),
        Action::Relink(line) => {
            if let Some(o) = rack.take_offer(&line) {
                browser.relink(o.from, o.to);
                rack.know(browser);
                let scripts = rack.saved_scripts(o.part);
                if let Err(e) = rack.load_saved(o.part, &o.path, &scripts, &Default::default()) {
                    report.push(format!("{}: {e}", o.path.display()));
                }
            }
        }
        Action::RemoveFolder(n) => browser.remove_root(n),
        Action::Picked(name) => rack.picked(name.as_deref()),
        Action::NewParts {
            next_channel,
            own_output,
        } => browser.new_parts(next_channel, own_output),
        Action::Theme(tokens) => browser.set_theme(&tokens),
        _ => {}
    }
}

/// A library's interface for the editor, laid out, its pictures read from
/// the library at `path` off the UI thread.
#[cfg(test)]
fn face(tree: &Interface, path: Option<PathBuf>) -> Face {
    face_resolved(resolved(tree), path, None, None)
}

fn part_pictures(
    path: Option<PathBuf>,
    preferred_container: Option<String>,
    wake: Option<&Arc<dyn Fn() + Send + Sync>>,
) -> Pictures {
    #[cfg(test)]
    bump_picture_pools();
    let library = Mutex::new(None);
    let read = Box::new(move |p: &str| {
        let path = path.as_deref()?;
        let mut library = library.lock().ok()?;
        library
            .get_or_insert_with(|| Library::open_preferring(path, preferred_container.as_deref()))
            .read(p)
    });
    match wake {
        Some(w) => Pictures::with_wake(read, Arc::clone(w)),
        None => Pictures::new(read),
    }
}

fn face_resolved(
    tree: Interface,
    path: Option<PathBuf>,
    preferred_container: Option<String>,
    wake: Option<&Arc<dyn Fn() + Send + Sync>>,
) -> Face {
    #[cfg(test)]
    bump_faces();
    Face {
        tree,
        pictures: part_pictures(path, preferred_container, wake),
        gesture: Default::default(),
        meters: Default::default(),
    }
}

// Library faces built and trees laid out on this thread, for probes and tests.
// Thread-local so parallel `cargo test` runs never race across tests.
#[cfg(test)]
thread_local! {
    static FACES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static RESOLVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static PICTURE_POOLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn bump_faces() {
    FACES.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
fn bump_resolves() {
    RESOLVES.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
fn bump_picture_pools() {
    PICTURE_POOLS.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
fn faces_count() -> usize {
    FACES.with(std::cell::Cell::get)
}

#[cfg(test)]
fn resolves_count() -> usize {
    RESOLVES.with(std::cell::Cell::get)
}

#[cfg(test)]
fn picture_pools_count() -> usize {
    PICTURE_POOLS.with(std::cell::Cell::get)
}

/// `tree` laid out.
#[cfg(test)]
fn resolved(tree: &Interface) -> Interface {
    bump_resolves();
    let mut tree = tree.clone();
    let all = 0..tree.widgets.len();
    layout::resolve(&mut tree, all);
    tree
}

/// A user's edit to one rack part, or to the whole rack.
pub struct Edit {
    pub(crate) slot: Option<usize>,
    pub(crate) action: Action,
    pub(crate) seq: u64,
}

/// Carries out `edit` on the rack.
pub fn apply(rack: &mut Rack, edit: Edit) {
    let seq = edit.seq;
    let part = edit
        .slot
        .and_then(|s| Some((s, rack.parts().get(s)?.as_ref()?)));
    let mix = |(slot, p): (usize, &kontra_host::rack::Part)| (slot, p.mix, p.solo, p.mute);
    let Some((slot, mut m, solo, mute)) = part.map(mix) else {
        match edit.action {
            Action::Panic => rack.panic(),
            Action::CcLearnCancel => rack.cancel_cc_learn(),
            Action::ConsoleAddChannel => {
                let _ = rack.add_console_channel();
            }
            Action::ConsoleRemoveChannel(ch) => rack.remove_console_channel(ch),
            Action::ConsoleVolume { channel, db } => rack.set_console_volume(channel, db as f32),
            Action::ConsolePan { channel, pan } => rack.set_console_pan(channel, pan as f32),
            Action::ConsoleMute { channel, mute } => rack.set_console_mute(channel, mute),
            Action::ConsoleSolo { channel, solo } => rack.set_console_solo(channel, solo),
            Action::ConsoleRoute { channel, route } => rack.set_console_route(channel, route),
            Action::ConsoleMode { channel, mode } => rack.set_console_mode(channel, mode),
            Action::ConsoleFxSwap { target, slot, ty } => rack.swap_console_fx(target, slot, ty),
            Action::ConsoleFxBypass {
                target,
                slot,
                bypassed,
            } => rack.set_console_fx_bypass(target, slot, bypassed),
            Action::ConsoleFxParam {
                target,
                slot,
                param,
                norm,
            } => rack.set_console_fx_param(target, slot, param, norm),
            _ => {}
        }
        return;
    };
    match edit.action {
        Action::Volume(_, db) => m.gain = db_to_linear(db as f32),
        Action::Pan(_, pan) => m.pan = pan as f32,
        Action::Tune(_, semi) => return rack.set_instrument_tune(slot, semi as f32),
        Action::Channel(_, c) => m.channel = c.min(64),
        // Output 0 lets the host pick, which is the first pair.
        Action::Output(_, o) => m.output = o.saturating_sub(1),
        Action::Solo(_, on) => return rack.set_solo_mute(slot, on, mute),
        Action::Mute(_, on) => return rack.set_solo_mute(slot, solo, on),
        Action::NoteLength(_, on) => return rack.set_note_length(slot, on),
        Action::BankProgram { program, .. } => {
            let _ = rack.select_bank_program(slot, program);
            return;
        }
        Action::CcLearnArm { widget, cell, .. } => {
            let _ = rack.arm_cc_learn(slot, widget, cell);
            return;
        }
        Action::CcLearnCancel => {
            rack.cancel_cc_learn();
            return;
        }
        Action::CcUnlearn { widget, cell, .. } => {
            let name = rack
                .parts()
                .get(slot)
                .and_then(Option::as_ref)
                .and_then(|p| p.view.as_ref())
                .and_then(|v| v.tree().widgets.get(widget))
                .map(|w| w.name.clone());
            if let Some(name) = name {
                let _ = rack.unlearn_cc(slot, &name, cell);
            }
            return;
        }
        Action::CcClearAll(_) => {
            rack.clear_cc_bindings(Some(slot));
            return;
        }
        Action::MidiExportDrag {
            widget, area_idx, ..
        } => {
            let caption = rack
                .parts()
                .get(slot)
                .and_then(Option::as_ref)
                .and_then(|p| p.view.as_ref())
                .and_then(|v| v.tree().widgets.get(widget))
                .map(|w| w.text.clone());
            let _ = rack.request_midi_export_named(slot, area_idx, caption.as_deref());
            return;
        }
        Action::BusVolume { bus, db, .. } => {
            return rack.set_param_with_seq(
                slot,
                kontra_host::rack::ir::Scope::Bus(bus),
                kontra_host::rack::ir::ParamAddr::Volume,
                db_to_linear(db as f32),
                seq,
            );
        }
        Action::BusPan { bus, pan, .. } => {
            return rack.set_param_with_seq(
                slot,
                kontra_host::rack::ir::Scope::Bus(bus),
                kontra_host::rack::ir::ParamAddr::Pan,
                pan as f32,
                seq,
            );
        }
        Action::BusSolo { bus, solo, .. } => {
            return rack.set_bus_solo_with_seq(slot, bus, solo, seq);
        }
        Action::BusMute { bus, mute, .. } => {
            return rack.set_bus_mute_with_seq(slot, bus, mute, seq);
        }
        Action::BusSend {
            bus, send, level, ..
        } => {
            return rack.set_param_with_seq(
                slot,
                kontra_host::rack::ir::Scope::Bus(bus),
                kontra_host::rack::ir::ParamAddr::BusSend { send },
                level,
                seq,
            );
        }
        Action::BusOutput { bus, output, .. } => return rack.route_bus(slot, bus, output),
        Action::BusAutoAssign { skip_aux, .. } => {
            let _ = rack.auto_assign_buses(slot, skip_aux);
            return;
        }
        Action::BusResetOutputs { .. } => {
            let _ = rack.reset_bus_outputs(slot);
            return;
        }
        Action::BusMode { bus, mono, .. } => {
            return rack.set_bus_mode_with_seq(slot, bus, mono, seq);
        }
        Action::SlotEdit {
            rack: at,
            slot: n,
            edit,
            ..
        } => return rack.edit_slot(slot, at, n, edit, seq),
        Action::SlotSwap {
            rack: at,
            slot: n,
            ty,
            ..
        } => return rack.swap_slot(slot, at, n, ty),
        Action::Remove(_) => return rack.remove(slot),
        Action::Control {
            widget,
            cell,
            value,
            keys,
            ..
        } => return rack.control_with_seq(slot, widget, cell, value, keys, seq),
        Action::ControlMouse {
            widget,
            cell,
            value,
            keys,
            event,
            ..
        } => {
            return rack.control_mouse_with_seq(slot, widget, Some(cell), value, keys, seq, event);
        }
        Action::ControlText { widget, text, .. } => {
            return rack.control_text_with_seq(slot, widget, &text, seq);
        }
        Action::ControlDrop {
            widget,
            drop,
            over,
            ref items,
            ..
        } => return rack.control_drop(slot, widget, (drop, over), items),
        Action::ControlDrag {
            widget,
            phase,
            position,
            start_position,
            delta,
            keys,
            ..
        } => {
            let phase = match phase {
                input::DragPhase::Start => kontra_host::rack::NuiDragPhase::Start,
                input::DragPhase::Update => kontra_host::rack::NuiDragPhase::Update,
                input::DragPhase::Complete => kontra_host::rack::NuiDragPhase::Complete,
            };
            return rack.drag_with_seq(
                slot,
                widget,
                phase,
                position,
                start_position,
                delta,
                keys,
                seq,
            );
        }
        Action::ControlDoubleTap {
            widget,
            position,
            keys,
            ..
        } => return rack.double_tap_with_seq(slot, widget, position, keys, seq),
        Action::Rebuild { option, value, .. } => {
            let _ = rack.rebuild_option(slot, option, value);
            return;
        }
        Action::SelectPerfSlot(_, perf_slot) => {
            let _ = rack.set_perf_slot(slot, perf_slot);
            return;
        }
        Action::Sound {
            group,
            param,
            value,
            ..
        } => return rack.set_sound(slot, group, param_of(param), value),
        _ => return,
    }
    rack.set_mix(slot, m);
}

/// Each group's sound as the Sound tab draws it.
fn sounds(s: &kontra_host::sound::Sounds) -> Vec<app::Sound> {
    use kontra_host::sound::BandKind;
    let filter = |b: kontra_host::sound::Band| app::Filter {
        pass: match b.kind {
            BandKind::Low => app::Pass::Low,
            BandKind::High => app::Pass::High,
            BandKind::Band => app::Pass::Band,
            BandKind::Notch => app::Pass::Notch,
            BandKind::Peak => app::Pass::Peak,
            BandKind::LowShelf => app::Pass::LowShelf,
            BandKind::HighShelf => app::Pass::HighShelf,
        },
        hz: b.hz,
        q: b.q,
        gain_db: b.gain_db,
        poles: b.poles,
    };
    (0..s.len())
        .map(|g| app::Sound {
            envelope: s
                .envelope(g)
                .map(|[attack, hold, decay, sustain, release]| app::Envelope {
                    attack,
                    hold,
                    decay,
                    sustain,
                    release,
                }),
            filters: s.bands(g).into_iter().map(filter).collect(),
            ..app::Sound::default()
        })
        .collect()
}

pub(crate) fn param_of(p: app::Param) -> kontra_host::sound::Param {
    use kontra_host::sound::Param as H;
    match p {
        app::Param::Attack => H::Attack,
        app::Param::Hold => H::Hold,
        app::Param::Decay => H::Decay,
        app::Param::Sustain => H::Sustain,
        app::Param::Release => H::Release,
        app::Param::Hz(n) => H::Hz(n),
        app::Param::Q(n) => H::Q(n),
        app::Param::Gain(n) => H::Gain(n),
    }
}

/// The rack part an action names, by its place in the editor's list.
fn part_of(action: &Action) -> Option<usize> {
    match *action {
        Action::Volume(n, _)
        | Action::Pan(n, _)
        | Action::Tune(n, _)
        | Action::Channel(n, _)
        | Action::Output(n, _)
        | Action::Velocity(n, _)
        | Action::Solo(n, _)
        | Action::Mute(n, _)
        | Action::NoteLength(n, _)
        | Action::Duplicate(n)
        | Action::Articulation(n, _)
        | Action::DefaultArticulation(n, _)
        | Action::MoveArticulation { part: n, .. }
        | Action::BankProgram { part: n, .. }
        | Action::CcLearnArm { part: n, .. }
        | Action::CcUnlearn { part: n, .. }
        | Action::CcClearAll(n)
        | Action::MidiExportDrag { part: n, .. }
        | Action::BusVolume { part: n, .. }
        | Action::BusPan { part: n, .. }
        | Action::BusSolo { part: n, .. }
        | Action::BusMute { part: n, .. }
        | Action::BusSend { part: n, .. }
        | Action::BusOutput { part: n, .. }
        | Action::BusAutoAssign { part: n, .. }
        | Action::BusResetOutputs { part: n, .. }
        | Action::BusMode { part: n, .. }
        | Action::SlotEdit { part: n, .. }
        | Action::SlotSwap { part: n, .. }
        | Action::Remove(n)
        | Action::Control { part: n, .. }
        | Action::ControlMouse { part: n, .. }
        | Action::ControlText { part: n, .. }
        | Action::ControlDrop { part: n, .. }
        | Action::ControlDrag { part: n, .. }
        | Action::ControlDoubleTap { part: n, .. }
        | Action::Rebuild { part: n, .. }
        | Action::SelectPerfSlot(n, _)
        | Action::Sound { part: n, .. } => Some(n),
        _ => None,
    }
}

struct ParkedFace {
    source: Option<PathBuf>,
    tree: Interface,
    meters: kontra_ui::meter::Meters,
}

/// The editor's state between frames. It outlives the window: closing
/// the editor drops all [`Pictures`] worker thread pools (decoded bytes stay
/// in `kontra_ui_pictures`'s process-wide cache) while preserving laid-out
/// [`Interface`] trees in `shown.parked_faces`, rehydrated lazily inside
/// [`Snapshot::fill_with`] only for parts that are still live.
pub(crate) struct Kept {
    app: App,
    shown: Shown,
    mine: Mine,
    /// Where it goes back to when the editor closes.
    home: Option<Arc<KontraParams>>,
}

impl Kept {
    /// What the last editor of `params` left, or a fresh state.
    fn take(params: &Arc<KontraParams>) -> Self {
        let kept = lock(&params.shared.editor).take();
        let mut kept = kept.unwrap_or_else(|| {
            let look = lock(&params.shared.browser)
                .as_ref()
                .map(|b| kontra_ui::theme::Look::from_tokens(&b.theme()))
                .unwrap_or_default();
            Self {
                app: App {
                    build: crate::BUILD,
                    look,
                    ..App::default()
                },
                shown: Shown::default(),
                mine: Mine::default(),
                home: None,
            }
        });
        // A press the last window saw never ends in this one.
        for face in kept.app.parts.iter_mut().filter_map(|p| p.face.as_mut()) {
            face.gesture.cancel();
        }
        kept.home = Some(Arc::clone(params));
        kept
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let Some(home) = self.home.take() else { return };
        let mut app = std::mem::take(&mut self.app);
        let mut shown = std::mem::take(&mut self.shown);
        // Release all cover, banner, and per-part `Pictures` decode worker pools
        // so closed editors keep 0 background threads alive.
        app.covers = None;
        app.banners = None;
        for (&slot, part) in shown.slots.iter().zip(app.parts.iter_mut()) {
            if let Some(face) = part.face.take() {
                let source = shown.parts.get(&slot).and_then(|(_, _, src)| src.clone());
                shown.parked_faces.insert(
                    slot,
                    ParkedFace {
                        source,
                        tree: face.tree,
                        meters: face.meters,
                    },
                );
            }
        }
        let kept = Self {
            app,
            shown,
            mine: std::mem::take(&mut self.mine),
            home: None,
        };
        *lock(&home.shared.editor) = Some(kept);
    }
}

/// The window a fresh editor opens at, in logical points at 100 %.
const SIZE: (u32, u32) = (1180, 780);
/// The smallest window, in logical points: the chrome still fits at 100 %.
const MIN: (u32, u32) = (940, 600);
/// Single-kit mode hides the browser/rack chrome, so its window may shrink
/// further while the instrument face scales down to fit.
const SINGLE_MIN: (u32, u32) = (720, 460);

/// The interface scale in percent: one of [`app::SCALES`], 0 or another
/// value is 100.
fn percent(scale: u32) -> u32 {
    if app::SCALES.contains(&scale) {
        scale
    } else {
        100
    }
}

/// Sane monitor work-area ceiling for scaled minimum window sizes so high UI
/// scales (e.g. 200%) stay comfortably within a 1080p work area.
const MAX_SCALED_MIN: (u32, u32) = (1720, 980);

/// Keyboard commands owned by [`KontraView`]; idle Space passes through to the DAW transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EditorCommand {
    Dismiss,
    Undo,
    Redo,
    Delete,
    NavUp,
    NavDown,
    NavLeft,
    NavRight,
}

const SHORTCUTS: Shortcuts<EditorCommand> = Shortcuts::new(&[
    (morf::Key::Escape, Chord::Any, EditorCommand::Dismiss),
    (morf::Key::Delete, Chord::Plain, EditorCommand::Delete),
    (morf::Key::Backspace, Chord::Plain, EditorCommand::Delete),
    (morf::Key::Up, Chord::Plain, EditorCommand::NavUp),
    (morf::Key::Down, Chord::Plain, EditorCommand::NavDown),
    (morf::Key::Left, Chord::Plain, EditorCommand::NavLeft),
    (morf::Key::Right, Chord::Plain, EditorCommand::NavRight),
])
.history(EditorCommand::Undo, EditorCommand::Redo);

fn host_bounds_for_scale(pct: u32) -> morf::HostBounds {
    let min = if crate::single::active().is_some() {
        SINGLE_MIN
    } else {
        MIN
    };
    let pct = percent(pct);
    let default = (SIZE.0 * pct / 100, SIZE.1 * pct / 100);
    morf::HostBounds::new(default, min)
}

fn scaled_min_for(base: (u32, u32), pct: u32) -> (u32, u32) {
    let s = f64::from(percent(pct)) / 100.;
    (
        ((f64::from(base.0) * s).ceil() as u32)
            .max(base.0)
            .min(MAX_SCALED_MIN.0),
        ((f64::from(base.1) * s).ceil() as u32)
            .max(base.1)
            .min(MAX_SCALED_MIN.1),
    )
}

fn scaled_min(pct: u32) -> (u32, u32) {
    let base = if crate::single::active().is_some() {
        SINGLE_MIN
    } else {
        MIN
    };
    scaled_min_for(base, pct)
}

fn saved_scale_percent(params: &KontraParams) -> u32 {
    let saved = SavedView::read(&params.look.read().unwrap_or_else(PoisonError::into_inner));
    percent(crate::look::scale_of(saved.scale))
}

/// A new interface scale: the text and controls take it at once and the
/// layout reflows into the window. The window, last laid out at `logical`
/// points (already scaled at `before`%), is asked to grow or shrink by
/// `percent / before` so custom aspect/reflow expansion holds.
fn rescale(zoom: &AtomicU32, pct: u32, logical: (f64, f64), resize: impl FnOnce(u32, u32) -> bool) {
    let pct = percent(pct);
    let before = percent(zoom.swap(pct, Ordering::AcqRel));
    if before != pct && logical.0 > 0. && logical.1 > 0. {
        let ratio = f64::from(pct) / f64::from(before);
        let floor = scaled_min(pct);
        let by = |v: f64, min: u32| ((v * ratio).round() as u32).max(min);
        let _ = resize(by(logical.0, floor.0), by(logical.1, floor.1));
    }
}

/// Host gestures for controls the view drags in the param's plain units:
/// each build binds the params it drags, a bound param begins once and is
/// set, and a param a build leaves unbound ends (the press let go).
#[derive(Default)]
pub(crate) struct Gestures {
    open: Vec<u32>,
    bound: Vec<u32>,
}

impl Gestures {
    /// Drag `id` to `plain` in this build.
    pub(crate) fn drag(&mut self, ctx: &PluginContext, id: impl Into<u32>, plain: f64) {
        let id = id.into();
        if !plain.is_finite() {
            return;
        }
        let range = (ctx.params().param_infos().into_iter())
            .find(|i| i.id == id && !i.flags.contains(moose::params::ParamFlags::READONLY))
            .map(|i| i.range);
        let Some(range) = range else { return };
        self.bound.push(id);
        if !self.open.contains(&id) {
            ctx.begin_edit(id);
            self.open.push(id);
        }
        ctx.set_param(id, range.normalize(plain));
    }

    /// The build is done: params it did not drag end their gesture.
    pub(crate) fn finish(&mut self, ctx: &PluginContext) {
        let bound = std::mem::take(&mut self.bound);
        self.open.retain(|id| {
            let held = bound.contains(id);
            if !held {
                ctx.end_edit(*id);
            }
            held
        });
    }
}

/// Settings, About and Diagnostics, whichever window they are in.
#[derive(Default)]
struct Dialog {
    /// The part of the editor's state that they read and change.
    app: App,
    parts: usize,
    actions: Vec<Action>,
    /// Whether a surface was open when `app` was last filled; if not, it has nothing to give back.
    open: bool,
}

impl Pages for Dialog {
    fn tokens(&mut self, ui: &mut morf::Ui) -> morf_kit::Tokens {
        kontra_design::use_fonts(ui);
        self.app.look.sync(ui);
        kontra_design::ui::dialog(&self.app.look.kit())
    }

    fn page<'a>(
        &'a mut self,
        ui: &mut morf::Ui,
        _: &morf_kit::Tokens,
        modal: ShellModal,
    ) -> ShellPage<'a> {
        app::page(ui, &mut self.app, self.parts, modal, &mut self.actions)
    }

    fn window(&self, modal: ShellModal) -> Option<(u32, u32)> {
        Some(match modal {
            ShellModal::About => (768, 552),
            ShellModal::Diagnostics => (696, 504),
            _ => (744, 552),
        })
    }
}

/// The editor's state on its own thread: [`kontra_ui::app::view`] fed from
/// the rack's [`Snapshot`], its actions handed back as requests.
pub(crate) struct KontraView {
    p: Arc<KontraParams>,
    ctx: PluginContext,
    updates: Option<Arc<moose::core::updates::UpdateChecker>>,
    // Faces, pictures and view state the last window left.
    kept: Kept,
    look: SavedView,
    waiting: Vec<kontra_host::state::SavedPartView>,
    // The host macro of the panel control being dragged, and its value: its
    // gesture stays open until the press ends, or the host would play its
    // own older value back between moves and the control would jump.
    dragging: Option<(u32, f64)>,
    restored: Option<u32>,
    // Where the last load the editor asked for lands.
    target: app::Loading,
    buttons: Option<morf::Buttons>,
    // Between builds: the frame before's paint and submit, and any idle wait.
    last: Option<Instant>,
    // Host input cancellation (focus loss, a modal dialog): clears any
    // in-flight library-face gesture and macro drag.
    cancelled: bool,
    // The interface scale in percent, and shared host bounds handle.
    zoom: Arc<AtomicU32>,
    bounds: moose_morf::EditorBoundsHandle,
    picture_wake: Arc<dyn Fn() + Send + Sync>,
    gestures: Gestures,
    /// Whether `self.look` should be recomputed and persisted after `build()`.
    look_dirty: bool,
    /// The single-library window size last asked of the host.
    single_resized: Option<(u32, u32)>,
    /// Last immutable snapshot acquired without blocking on `Tick::run`.
    snapshot: Arc<Snapshot>,
    /// Cached rack player handle refreshed via `try_lock` when `player_gen` advances.
    player: Option<kontra_host::rack::Player>,
    player_gen: u64,
    /// Whether this view has handed `ctx.tasks::<Tick>()` to `Shared` yet.
    tasks_installed: bool,
    surfaces: ShellWindows<Dialog>,
    /// Tracks whether a text field held focus on the previous frame for `View::claims_key`.
    text_focused: bool,
    /// Standalone dirty-patch close confirmation sheet is showing.
    confirm_close: bool,
    /// User explicitly confirmed discarding unsaved edits on close.
    close_confirmed: bool,
    /// Resting gate wired to the host editor waker for event-driven 0-Hz idle.
    gate: Arc<EditorGate>,
    /// Last progress watermark observed while loading/scanning with suspended audio.
    last_progress: Option<u64>,
    /// Throttle timestamp for waking background ticks during active loads/scans.
    last_pump: Option<Instant>,
}

impl KontraView {
    #[cfg(test)]
    pub(crate) fn new(
        params: &Arc<KontraParams>,
        ctx: PluginContext,
        zoom: Arc<AtomicU32>,
    ) -> Self {
        Self::new_with_windows(
            params,
            ctx,
            zoom,
            moose_morf::EditorWindows::headless(moose_morf::WindowCaps::default()),
        )
    }

    pub(crate) fn new_with_windows(
        params: &Arc<KontraParams>,
        ctx: PluginContext,
        zoom: Arc<AtomicU32>,
        wins: moose_morf::EditorWindows,
    ) -> Self {
        let picture_wake: Arc<dyn Fn() + Send + Sync> = {
            let p = Arc::clone(params);
            Arc::new(move || p.shared.wake_editor())
        };
        let gate = {
            let p = Arc::clone(params);
            Arc::new(EditorGate::new(move || p.shared.wake_editor()))
        };
        let pct = percent(zoom.load(Ordering::Acquire));
        let bounds = moose_morf::EditorBoundsHandle::with_min_size(MIN);
        bounds.set_user_scale_override(Some(pct as f32 / 100.));
        let mut kept = Kept::take(params);
        kept.app.surfaces = app::Surfaces::Host { over: false };
        kept.app.midi_thru_supported = crate::MIDI_OUTPUT_SUPPORTED;
        let surfaces = ShellWindows::new(crate::NAME, wins, ShellHost::PLUGIN, Dialog::default());
        // The scale goes through the host, from KONTRA's own row.
        surfaces.shell().settings.common.ui_scale_choices.clear();
        let snapshot = params
            .shared
            .view
            .try_load()
            .unwrap_or_else(|| Arc::new(Snapshot::default()));
        Self {
            p: Arc::clone(params),
            ctx,
            updates: moose::diagnostics::current_session().and_then(|session| {
                let (id, version) = session.plugin_identity();
                let checker = moose::core::updates::checker(&id, &version);
                checker.is_enabled().then_some(checker)
            }),
            kept,
            look: SavedView::default(),
            waiting: Vec::new(),
            dragging: None,
            restored: None,
            target: app::Loading::New,
            buttons: None,
            last: None,
            cancelled: false,
            zoom,
            bounds,
            picture_wake,
            gestures: Gestures::default(),
            look_dirty: true,
            single_resized: None,
            snapshot,
            player: None,
            player_gen: 0,
            tasks_installed: false,
            surfaces,
            text_focused: false,
            confirm_close: false,
            close_confirmed: false,
            gate,
            last_progress: None,
            last_pump: None,
        }
    }

    /// Whether any loaded part has unsaved preset modifications or live Editor edits.
    fn has_unsaved_edits(&self) -> bool {
        self.kept.app.parts.iter().any(|part| {
            part.modified
                || part.editor.as_ref().is_some_and(|ed| {
                    !ed.delta_saved && (ed.delta_count > 0 || ed.override_count > 0)
                })
        })
    }

    fn finish_confirmed_standalone_close(&self) {
        #[cfg(not(test))]
        if self.p.shared.standalone.load(Ordering::Acquire) {
            // `morf::host::View` currently has no `should_close()` push-back hook
            // to close an already-vetoed standalone window after async modal
            // confirmation. Exit cleanly immediately once the user confirms
            // "Discard & Close" so closing never traps the user or needs a
            // second OS close click.
            std::process::exit(0);
        }
    }

    fn confirm_close_sheet(&mut self, ui: &mut morf::Ui) -> morf::El {
        kontra_design::with_look(self.kept.app.look, || {
            let t = self.kept.app.look.kit();
            let keep = kontra_design::button(ui, "confirm-close-keep", "Keep Editing", false);
            let discard =
                kontra_design::kit_button(ui, &t, "confirm-close-discard", "Discard & Close")
                    .label("Discard & Close")
                    .variant(kontra_design::Variant::Solid)
                    .tone(kontra_design::Tone::Accent);
            let discard_hit = discard.clicked();
            let discard = discard.el();
            if keep.changed {
                self.confirm_close = false;
            }
            if discard_hit {
                self.close_confirmed = true;
                self.confirm_close = false;
                self.finish_confirmed_standalone_close();
            }
            let body = kontra_design::vgroup([
                kontra_design::dim_body(
                    "One or more loaded patches have unsaved edits. Keep editing, or discard changes and close?",
                ),
                kontra_design::hstrip([morf::prelude::spacer(), keep.el, discard]),
            ]);
            let sheet = kontra_design::sheet(ui, "confirm-close", "Unsaved changes", body);
            if sheet.changed {
                self.confirm_close = false;
            }
            kontra_design::scrim_backdrop(sheet.el).overlay()
        })
    }

    /// Takes over what was changed in Settings, and what it asks for.
    fn absorb_dialog(&mut self) -> Vec<Action> {
        let mut dialog = self.surfaces.pages();
        if dialog.open {
            let (from, to) = (&dialog.app, &mut self.kept.app);
            let changed = to.view.face_scale != from.view.face_scale
                || to.view.face_look != from.view.face_look
                || to.midi_thru != from.midi_thru
                || to.next_channel != from.next_channel
                || to.own_output != from.own_output
                || to.look != from.look;
            if changed {
                to.view.face_scale = from.view.face_scale;
                to.view.face_look = from.view.face_look;
                to.midi_thru = from.midi_thru;
                to.next_channel = from.next_channel;
                to.own_output = from.own_output;
                to.look = from.look;
                self.look_dirty = true;
            }
        }
        std::mem::take(&mut dialog.actions)
    }

    /// The open surface, if it lies over the editor.
    fn show_dialog(&mut self, ui: &mut morf::Ui) -> Option<morf::El> {
        let app = &mut self.kept.app;
        if app.shell.is_open() {
            self.surfaces.shell().settings.active_tab = app.shell.settings.active_tab;
            self.surfaces.shell().open(app.shell.active());
            app.shell.close();
        }
        let open = self.surfaces.active().is_open();
        if self.surfaces.active() == ShellModal::Settings
            && let Some(checker) = &self.updates
        {
            self.surfaces
                .set_content_revision(ShellModal::Settings, u64::from(checker.revision()));
        }
        {
            let mut dialog = self.surfaces.pages();
            app::mirror(&mut dialog.app, app);
            if open {
                dialog.app.updates = self.updates.as_ref().map(|checker| {
                    use moose::core::updates::UpdateStatus;
                    let state = checker.status();
                    let checking = matches!(state, UpdateStatus::Checking);
                    let available = matches!(state, UpdateStatus::Available(_));
                    let status = match state {
                        UpdateStatus::Idle => format!("{} {}", crate::NAME, crate::BUILD.version),
                        UpdateStatus::Checking => "Checking for releases".into(),
                        UpdateStatus::Current => "Up to date".into(),
                        UpdateStatus::Available(r) => format!("Version {} available", r.version),
                        UpdateStatus::Installed(r) => {
                            format!("Version {} installed. Restart your host.", r.version)
                        }
                        UpdateStatus::Failed => "Update check failed".into(),
                    };
                    app::UpdateInfo {
                        status,
                        checking,
                        available,
                        automatic: checker.has_installer().then(|| checker.is_automatic()),
                    }
                });
            }
            dialog.parts = app.parts.len();
            dialog.open = open;
            if !open {
                dialog.app.view.menu = None;
            }
        }
        let pct = percent(self.zoom.load(Ordering::Acquire));
        self.surfaces.shell().settings.common.ui_scale_pct = pct as u16;
        let t = app.look.kit();
        let el = kontra_design::with_look(app.look, || self.surfaces.show(ui, &t));
        let over = app::Surfaces::Host {
            over: self.surfaces.covers(),
        };
        if std::mem::replace(&mut app.surfaces, over) != over {
            self.p.shared.wake_editor();
        }
        el
    }

    fn with_bounds_handle(mut self, bounds: moose_morf::EditorBoundsHandle) -> Self {
        self.bounds = bounds;
        self
    }

    /// Files dragged over or dropped on the window this frame: the browser's
    /// drop areas see them, and a drop adds folders and loads instruments.
    fn files(&mut self, ui: &morf::Ui) -> Option<kontra_ui::input::FileDrag> {
        let drag = ui.files()?;
        let at = ui.last_pointer().unwrap_or_default();
        let paths: Vec<PathBuf> = drag.paths.clone();
        if drag.dropped {
            let shared = &self.p.shared;
            for path in paths.iter().filter(|p| p.is_dir() || is_bank(p)) {
                shared.request(Request::AddRoot(path.clone()));
                if is_bank(path) {
                    shared.request(Request::Notice(format!(
                        "{} is a bank of programs: it is added to the browser, load one from there",
                        path.display()
                    )));
                }
            }
            for path in paths.iter().filter(|p| is_instrument(p)) {
                shared.request(Request::Load {
                    part: None,
                    path: path.clone(),
                });
            }
        }
        Some(kontra_ui::input::FileDrag {
            at,
            paths: paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect(),
            dropped: drag.dropped,
        })
    }
}

impl morf::host::View for KontraView {
    fn build(&mut self, ui: &mut morf::Ui) -> morf::El {
        let p = Arc::clone(&self.p);
        let start = Instant::now();
        kontra_design::use_fonts(ui);
        let dialog_actions = self.absorb_dialog();
        let mut shortcut_actions = Vec::new();
        for cmd in SHORTCUTS.pressed(ui) {
            match cmd {
                EditorCommand::Dismiss => {
                    if self.confirm_close {
                        self.confirm_close = false;
                    } else if !self.surfaces.covers() {
                        self.kept.app.view.dismiss();
                    }
                }
                EditorCommand::Undo if !self.surfaces.covers() && !self.confirm_close => {
                    if let Some(idx) = active_edit_shortcut_target(&self.kept.app, false) {
                        shortcut_actions.push(Action::Undo(idx));
                    }
                }
                EditorCommand::Redo if !self.surfaces.covers() && !self.confirm_close => {
                    if let Some(idx) = active_edit_shortcut_target(&self.kept.app, true) {
                        shortcut_actions.push(Action::Redo(idx));
                    }
                }
                _ => {}
            }
        }
        if std::mem::take(&mut self.cancelled) {
            for part in &mut self.kept.app.parts {
                if let Some(face) = part.face.as_mut() {
                    face.gesture.cancel();
                }
            }
            self.dragging = None;
        }
        if let Some(t) = self.last.replace(start) {
            crate::frames::note("between", start - t);
        }
        // Refresh the closed editor's stale snapshot on Moose's background
        // worker. Opening the window must return even if a load holds the rack.
        // Install the task spawner once via try_lock so frames never block.
        if (!self.tasks_installed || !p.shared.has_tasks.load(Ordering::Acquire))
            && let Some(tasks) = self.ctx.tasks::<crate::Tick>()
            && p.shared.try_set_tasks(tasks)
        {
            self.tasks_installed = true;
        }
        if !p.shared.shown.load(Ordering::Acquire) {
            p.shared.open_editor();
        }
        // On opening, and whenever the host loads a state: its view.
        let now = p.shared.restored.load(Ordering::Acquire);
        if self.restored != Some(now) {
            let had_prior = self.restored.replace(now).is_some();
            self.look = SavedView::read(&p.look.read().unwrap_or_else(PoisonError::into_inner));
            crate::look::apply(&mut self.kept.app, &self.look);
            self.waiting.clone_from(&self.look.parts);
            if had_prior && self.look.scale != 0 {
                let pct = percent(crate::look::scale_of(self.look.scale));
                self.bounds.set_user_scale_override(Some(pct as f32 / 100.));
                let (hw, hh) = ui.viewport().host_logical;
                let ctx = &self.ctx;
                rescale(&self.zoom, pct, (f64::from(hw), f64::from(hh)), |w, h| {
                    ctx.request_resize(w, h)
                });
            }
        }
        if crate::single::active().is_some()
            && self.kept.app.single
            && let Some(size) = kontra_ui::app::single_window_size(&self.kept.app)
            && self.single_resized != Some(size)
        {
            self.single_resized = Some(size);
            let _ = self.ctx.request_resize(size.0, size.1);
        }
        let files = self.files(ui);
        let Kept {
            app, shown, mine, ..
        } = &mut self.kept;
        let current_open = p.shared.view.open_epoch();
        if let Some(fresh) = p.shared.view.try_load() {
            self.snapshot = fresh;
        } else {
            p.shared.wake_editor();
        }
        // An older tick may still publish while the editor reopens.
        // Build no interactive rows until a tick for this opening finishes.
        if !p.shared.shown.load(Ordering::Acquire) || self.snapshot.ready_epoch != current_open {
            let t = self.kept.app.look.kit();
            return morf::col![
                morf_kit::label(&t, "Refreshing rack…")
                    .ty(morf_kit::Type::Body)
                    .tone(morf_kit::Tone::Ink)
                    .weight(kontra_design::WEIGHT_SEMIBOLD)
                    .el(),
            ]
            .center()
            .pad(kontra_design::INSET)
            .grow(1.0)
            .align_self(morf::prelude::Align::Stretch);
        }
        let exported_midi = p
            .shared
            .exported_midi
            .try_lock()
            .ok()
            .and_then(|mut slot| slot.take());
        let (slots_buf, slot_gens_buf, slot_count, snapshot_changed) = {
            let view = &self.snapshot;
            // A control pressed on a face keeps its move for as long as the
            // press lasts, keyed by each part's own rack slot (never Vec index).
            for (part, &slot) in app.parts.iter().zip(&shown.slots) {
                if part.face.as_ref().is_some_and(|f| f.gesture.held())
                    && let Some(&(generation, ..)) = shown.parts.get(&slot)
                {
                    mine.keep(slot, generation);
                }
            }
            let now = Instant::now();
            let audio_epoch = p.shared.audio_epoch.load(Ordering::Acquire);
            let released = mine.prune(&view.parts, view.applied, audio_epoch, now);
            let changed = view.fill_with(app, shown, mine, &released, Some(&self.picture_wake));
            let mut slots_buf = [0usize; kontra_protocol::MAX_PARTS];
            let mut slot_gens_buf = [(0usize, 0u64); kontra_protocol::MAX_PARTS];
            let mut count = 0usize;
            for ((sd, gd), v) in slots_buf
                .iter_mut()
                .zip(&mut slot_gens_buf)
                .zip(&view.parts)
            {
                *sd = v.slot;
                *gd = (v.slot, v.generation);
                count += 1;
            }
            (slots_buf, slot_gens_buf, count, changed)
        };
        let slots = slots_buf.get(..slot_count).unwrap_or(&[]);
        let slot_gens = slot_gens_buf.get(..slot_count).unwrap_or(&[]);
        if let Some(midi_path) = exported_midi {
            ui.drag_files([midi_path]);
        }
        let restored_parts = crate::look::parts(app, slots, &mut self.waiting);
        let restored_any = !restored_parts.is_empty();
        for w in restored_parts {
            let Some(&(_, generation)) = slot_gens.iter().find(|&&(s, _)| s == w.part) else {
                continue;
            };
            if w.velocity > 0 {
                crate::lock(&p.shared.part_velocity)
                    .insert(w.part, (generation, w.velocity.min(127)));
            }
            if w.default_articulation.is_some() || !w.articulation_order.is_empty() {
                crate::lock(&p.shared.part_articulations).insert(
                    w.part,
                    crate::PartArticulationState {
                        generation,
                        active: w.default_articulation,
                        default_key: w.default_articulation,
                        order: w.articulation_order,
                    },
                );
            }
        }
        if restored_any {
            if !self.look.display_order.is_empty() {
                app.view
                    .selection
                    .display_order
                    .clone_from(&self.look.display_order);
            }
            if let Some(slot) = self.look.active_slot {
                let _ = app.view.selection.select_slot(&app.parts, slot);
            }
        }
        app.view.selection.reconcile(&app.parts);
        app.master = f64::from(p.volume.value());
        app.bpm_editable = p.shared.standalone.load(Ordering::Relaxed);
        app.bpm = f64::from(if app.bpm_editable {
            p.shared.manual_bpm()
        } else {
            p.shared.host_bpm()
        });
        app.loading = p.shared.loading().then_some(self.target);
        app.load_progress = p.shared.progress.snapshot();
        crate::frames::note("fill", start.elapsed());
        app.view.files = files;
        app.view.pointer = ui.last_pointer();
        if let Some(single) = crate::single::active() {
            app.single = true;
            app.title.clone_from(&single.name);
            app.single_keyboard = single.keyboard;
        } else {
            app.single = false;
            app.title.clear();
            app.single_keyboard = false;
        }
        let response = crate::frames::time("view", || kontra_ui::app::view(ui, app));
        app.view.files = None;
        app.view.pointer = None;
        // Enable detailed 12-stage audio profiling only while the Health/Report surface is open
        // (preserving KONTRA_PERF_AUDIT=1 override in Tick::run).
        let report_open = app.view.selection.workspace == app::Workspace::Health
            || app.view.tab == app::Tab::Report;
        if p.shared.report_open.swap(report_open, Ordering::AcqRel) != report_open {
            p.shared.wake_tick();
        }
        // Enable `Command::ReadEdit` snapshots while Edit, Mix (FX inspector), Health (part readings),
        // or a part's Edit tab is open.
        let edit_open = matches!(
            app.view.selection.workspace,
            app::Workspace::Edit | app::Workspace::Mix | app::Workspace::Health
        ) || app
            .parts
            .iter()
            .any(|part| part.tab == app::PartTab::Editor && part.open);
        if p.shared.edit_open.swap(edit_open, Ordering::AcqRel) != edit_open {
            p.shared.wake_tick();
        }
        // A frame reads its input as it builds, so what a press or release
        // changes (a switch applied to the face, a row selected) shows in
        // the frame after it: ask for that one, or it waits for more input.
        let held = ui.last_buttons();
        let buttons_changed = self.buttons.replace(held) != Some(held);
        let mut all_actions = response.changed;
        all_actions.extend(dialog_actions);
        all_actions.extend(shortcut_actions);
        let actions_non_empty = !all_actions.is_empty();
        if buttons_changed || actions_non_empty {
            p.shared.wake_editor();
        }
        let ask_folder = |wanted: crate::folder::Wanted, from: Option<PathBuf>| {
            let wake_params = Arc::clone(&p);
            let wake = Arc::new(move || wake_params.shared.wake_tick());
            p.shared.folder.ask_with_wake(wanted, from, Some(wake));
            if p.shared.folder.has_result() {
                p.shared.wake_tick();
            }
        };
        let row_target = |n: usize| slot_gens.get(n).copied();
        for action in all_actions {
            let asked = match &action {
                Action::Load {
                    library,
                    preset,
                    into: Some(n),
                } if app
                    .libraries
                    .get(*library)
                    .is_some_and(|l| l.recalls.binary_search(preset).is_ok()) =>
                {
                    Some(app::Loading::Part(*n))
                }
                Action::Load { .. } => Some(app::Loading::New),
                Action::Replace { part, .. }
                | Action::Switch { part, .. }
                | Action::Step { part, .. } => Some(app::Loading::Part(*part)),
                _ => None,
            };
            if let Some(t) = asked {
                self.target = t;
                p.shared.wake_editor();
            }
            if let Some(event) = played_for_app(&action, app) {
                let gen_now = p.shared.player_gen.load(Ordering::Acquire);
                if (self.player.is_none() || self.player_gen != gen_now)
                    && let Ok(guard) = p.shared.player.try_lock()
                {
                    self.player = guard.clone();
                    self.player_gen = gen_now;
                }
                if let Some(player) = self.player.as_ref() {
                    let target_slot = match action {
                        Action::PartNote { part, .. } => row_target(part).map(|(slot, _)| slot),
                        Action::Note(..) | Action::Pitch(_) | Action::Modulation(_) => app
                            .view
                            .selection
                            .active_index(&app.parts)
                            .and_then(row_target)
                            .map(|(slot, _)| slot),
                        _ => None,
                    };
                    if let Some(slot) = target_slot {
                        player.play_part(slot, event);
                    } else {
                        player.play(event);
                    }
                }
                continue;
            }
            match action {
                Action::Scale(scale) => {
                    let pct = percent(scale);
                    self.bounds.set_user_scale_override(Some(pct as f32 / 100.));
                    let (hw, hh) = ui.viewport().host_logical;
                    let ctx = &self.ctx;
                    rescale(&self.zoom, pct, (f64::from(hw), f64::from(hh)), |w, h| {
                        ctx.request_resize(w, h)
                    });
                }
                Action::Master(db) => self.gestures.drag(&self.ctx, P::Volume, db),
                Action::Bpm(bpm) if p.shared.standalone.load(Ordering::Relaxed) => {
                    p.shared.set_manual_bpm(bpm as f32);
                    crate::save_manual_bpm(bpm as f32);
                }
                Action::Bpm(_) => {}
                Action::AddFolder => ask_folder(
                    crate::folder::Wanted::Libraries,
                    app.folders
                        .first()
                        .and_then(|f| existing_dir_or_parent(Path::new(&f.path))),
                ),
                Action::OpenLibrarySettings => {
                    self.surfaces.shell().settings.active_tab = 1;
                    self.surfaces.shell().open(ShellModal::Settings);
                }
                Action::ReplaceFolder(n) => {
                    let seed = app
                        .folders
                        .get(n)
                        .and_then(|f| existing_dir_or_parent(Path::new(&f.path)));
                    ask_folder(crate::folder::Wanted::ReplaceFolder(n), seed);
                }
                Action::Locate(n) => ask_folder(crate::folder::Wanted::Locate(n), None),
                Action::ChooseSnapshotFolder => ask_folder(crate::folder::Wanted::Snapshots, None),
                Action::CheckUpdates => {
                    if let Some(checker) = &self.updates {
                        let weak = Arc::downgrade(&p);
                        checker.check_now(move || {
                            if let Some(p) = weak.upgrade() {
                                p.shared.wake_editor();
                            }
                        });
                    }
                }
                Action::DownloadUpdate => {
                    if let Some(checker) = &self.updates
                        && let moose::core::updates::UpdateStatus::Available(release) =
                            checker.status()
                    {
                        moose_morf::kit::open_url(&release.url);
                    }
                }
                Action::AutomaticUpdates(on) => {
                    if let Some(checker) = &self.updates {
                        checker.set_automatic(on);
                    }
                }
                Action::CopyDiagnostics => ui.set_clipboard(format_diagnostics_report(
                    app,
                    p.shared.diagnostic_host.get(),
                    Some(ui.viewport()),
                )),
                Action::SaveDiagnostics => {
                    save_diagnostics_report(
                        &p,
                        log_dir(),
                        format_diagnostics_report(
                            app,
                            p.shared.diagnostic_host.get(),
                            Some(ui.viewport()),
                        ),
                    );
                }
                Action::ExportReport => {
                    let contents = format_diagnostics_report(
                        app,
                        p.shared.diagnostic_host.get(),
                        Some(ui.viewport()),
                    );
                    let dir = log_dir();
                    if let Some(d) = &dir {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let wake_params = Arc::clone(&p);
                    let wake = Arc::new(move || wake_params.shared.wake_tick());
                    p.shared
                        .folder
                        .ask_save_report_with_wake(contents, dir, Some(wake));
                    if p.shared.folder.has_result() {
                        p.shared.wake_tick();
                    }
                }
                Action::LogFolder => open_log_folder(&p),
                Action::RevealPath(path) => reveal_path_async(&p, path),
                Action::Load {
                    library,
                    preset,
                    into,
                } => {
                    let target = into.and_then(row_target);
                    if into.is_some() && target.is_none() {
                        continue;
                    }
                    p.shared.request_targeted(
                        Request::Browse(Action::Load {
                            library,
                            preset,
                            into: target.map(|(s, _)| s),
                        }),
                        target.map(|(_, g)| g),
                    );
                }
                a @ (Action::Star(..)
                | Action::StarPreset(..)
                | Action::Refresh
                | Action::AutoDetectFolders
                | Action::ScanMachine
                | Action::ClearSnapshotFolder
                | Action::CancelScan
                | Action::Relink(_)
                | Action::RemoveFolder(_)
                | Action::NewParts { .. }
                | Action::Theme(_)
                | Action::Picked(_)) => p.shared.request(Request::Browse(a)),
                Action::Edit { part, tx_id, op } => {
                    if let Some((part, g)) = row_target(part) {
                        p.shared
                            .request_targeted(Request::Edit { part, tx_id, op }, Some(g));
                    }
                }
                Action::Undo(part)
                | Action::Redo(part)
                | Action::ToggleAB(part)
                | Action::SaveDelta(part)
                | Action::Switch { part, .. }
                | Action::Step { part, .. }
                | Action::Preset { part, .. }
                | Action::Replace { part, .. } => {
                    if let Some((part, g)) = row_target(part) {
                        let req = match action {
                            Action::Undo(_) => Request::UndoEdit(part),
                            Action::Redo(_) => Request::RedoEdit(part),
                            Action::ToggleAB(_) => Request::ToggleAb(part),
                            Action::SaveDelta(_) => Request::SaveDelta(part),
                            Action::Switch { preset, .. } => {
                                Request::Browse(Action::Switch { part, preset })
                            }
                            Action::Step { by, .. } => Request::Browse(Action::Step { part, by }),
                            Action::Preset { edit, .. } => {
                                Request::Browse(Action::Preset { part, edit })
                            }
                            Action::Replace {
                                library, preset, ..
                            } => Request::Browse(Action::Replace {
                                part,
                                library,
                                preset,
                            }),
                            _ => continue,
                        };
                        p.shared.request_targeted(req, Some(g));
                    }
                }
                action => {
                    if matches!(action, Action::MidiThru(_)) && !crate::MIDI_OUTPUT_SUPPORTED {
                        app.midi_thru = false;
                    }
                    let part_idx = part_of(&action);
                    let target = part_idx.and_then(row_target);
                    if part_idx.is_some() && target.is_none() {
                        continue;
                    }
                    let slot = target.map(|(s, _)| s);
                    let expected_gen = target.map(|(_, g)| g);
                    // A panel control moved: its host macro records the move,
                    // taking the next free one the first time.
                    let mut widget_name = String::new();
                    if let (
                        Action::Control {
                            part,
                            widget,
                            value,
                            cell,
                            ..
                        },
                        Some(slot),
                    ) = (&action, slot)
                    {
                        let shown = app.parts.get(*part);
                        let title = shown.map_or("", |s| s.name.as_str());
                        let w = shown
                            .and_then(|p| p.face.as_ref())
                            .and_then(|f| f.tree.widgets.get(*widget));
                        if let Some(w) = w {
                            widget_name.clone_from(&w.name);
                        }
                        let allow_cell = cell.is_none()
                            || w.is_some_and(|w| {
                                matches!(w.kind, kontra_ui_model::Kind::Xy { .. })
                            });
                        if allow_cell
                            && let Some((id, value)) = w.and_then(|w| {
                                crate::macros::touch_cell(
                                    &p,
                                    slot,
                                    title,
                                    w,
                                    cell.map(|c| c as usize),
                                    *value,
                                )
                            })
                        {
                            self.gestures.drag(&self.ctx, id, value);
                            self.dragging = Some((id, value));
                        }
                    }
                    let is_console = matches!(
                        action,
                        Action::ConsoleAddChannel
                            | Action::ConsoleRemoveChannel(_)
                            | Action::ConsoleVolume { .. }
                            | Action::ConsolePan { .. }
                            | Action::ConsoleMute { .. }
                            | Action::ConsoleSolo { .. }
                            | Action::ConsoleRoute { .. }
                            | Action::ConsoleMode { .. }
                            | Action::ConsoleFxSwap { .. }
                            | Action::ConsoleFxBypass { .. }
                            | Action::ConsoleFxParam { .. }
                    );
                    let noted = slot.map(|s| (s, action.clone()));
                    let seq = p.shared.request_ui_targeted(
                        Edit {
                            slot,
                            action,
                            seq: 0,
                        },
                        expected_gen,
                        widget_name,
                    );
                    if is_console {
                        mine.console_sent = mine.console_sent.max(seq);
                    }
                    if let Some((slot, action)) = noted {
                        let generation = expected_gen.unwrap_or(0);
                        let audio_epoch = p.shared.audio_epoch.load(Ordering::Acquire);
                        mine.note(slot, generation, seq, audio_epoch, &action);
                    }
                }
            }
        }
        let pressed = (app.parts.iter()).any(|s| s.face.as_ref().is_some_and(|f| f.gesture.held()));
        match self.dragging {
            Some((id, value)) if pressed => self.gestures.drag(&self.ctx, id, value),
            _ => self.dragging = None,
        }
        self.gestures.finish(&self.ctx);
        // Parts not loaded yet keep how they were saved. Skip allocating a fresh
        // `SavedView` on pure hover frames when nothing interactive or structural changed.
        let need_look = self.look_dirty
            || snapshot_changed
            || actions_non_empty
            || buttons_changed
            || !held.is_empty()
            || !ui.keys().is_empty()
            || !self.waiting.is_empty();
        if need_look {
            self.look_dirty = false;
            let mut now = crate::look::saved(app, slots);
            now.parts.extend_from_slice(&self.waiting);
            if now != self.look {
                *p.look.write().unwrap_or_else(PoisonError::into_inner) = now.write();
                self.look = now;
            }
        }
        let root = match self.show_dialog(ui) {
            Some(over) => morf::stack![response.el, over].full(),
            None => response.el,
        };
        self.text_focused = ui.focus_is_text();
        if self.confirm_close {
            if !self.has_unsaved_edits() {
                self.confirm_close = false;
                return root;
            }
            let prompt = self.confirm_close_sheet(ui);
            return morf::stack![root.disabled(), prompt].full();
        }
        root
    }

    // Only events draw: a change the tick or the view marked, a picture that
    // arrived, or live progress while an active load/scan is running.
    // Idle open editors genuinely sit at 0 Hz with zero background polling threads.
    fn changed(&mut self) -> bool {
        let shared = &self.p.shared;
        let active_bg = shared.loading() || shared.scanning.load(Ordering::Acquire);
        if active_bg {
            let now = Instant::now();
            if self
                .last_pump
                .is_none_or(|prev| now.duration_since(prev) >= ACTIVE_PUMP_INTERVAL)
            {
                self.last_pump = Some(now);
                pump_suspended_work(shared, &mut self.last_progress);
            }
        } else {
            self.last_progress = None;
            self.last_pump = None;
        }
        let pictures_arrived = (!self.kept.app.parts.is_empty()
            || !self.kept.app.libraries.is_empty())
            && kontra_ui::pictures::arrived();
        shared.dirty.swap(false, Ordering::AcqRel) | pictures_arrived | self.surfaces.changed()
    }

    fn wants_frame(&self) -> bool {
        self.p.shared.loading() || self.p.shared.scanning.load(Ordering::Acquire)
    }

    fn after_frame(&mut self, _ui: &mut morf::Ui) {
        self.gate.rest(!self.wants_frame());
    }

    // When hidden, skip all pure pointer hover completely.
    fn still(&self, _ui: &morf::Ui) -> bool {
        !self.p.shared.shown.load(Ordering::Acquire)
    }

    // When open & idle, skip redundant intra-widget `PointerMove` rebuilds while still waking
    // whenever the hovered widget, scrollbar, OS cursor, or tooltip target changes. Disabled
    // while an open menu, drag, file drop, text focus, or hover-reactive face is active.
    fn hover_only_on_target_change(&self, ui: &morf::Ui) -> bool {
        if !self.p.shared.shown.load(Ordering::Acquire) {
            return true;
        }
        let app = &self.kept.app;
        if app.view.menu.is_some()
            || self.surfaces.covers()
            || self.confirm_close
            || ui.files().is_some()
            || self.dragging.is_some()
            || !ui.last_buttons().is_empty()
            || ui.focus_is_text()
        {
            return false;
        }
        let has_hover_face = app.view.tab == app::Tab::Rack
            && app.parts.iter().any(|part| {
                part.open
                    && part.tab == app::PartTab::Interface
                    && part
                        .face
                        .as_ref()
                        .is_some_and(|face| face_needs_hover(&face.tree))
            });
        !has_hover_face
    }

    fn cancel(&mut self, _ui: &mut morf::Ui) {
        self.cancelled = true;
        self.p.shared.wake_editor();
    }

    fn claims_key(&self, key: &morf::Key, mods: morf::Mods) -> bool {
        if self.text_focused {
            return matches!(
                key,
                morf::Key::Char(_)
                    | morf::Key::Space
                    | morf::Key::Backspace
                    | morf::Key::Delete
                    | morf::Key::Enter
                    | morf::Key::Escape
                    | morf::Key::Left
                    | morf::Key::Right
                    | morf::Key::Up
                    | morf::Key::Down
                    | morf::Key::Home
                    | morf::Key::End
            );
        }
        SHORTCUTS.command(*key, mods).is_some()
    }

    fn on_close_requested(&mut self) -> bool {
        if !self.p.shared.standalone.load(Ordering::Acquire) {
            return true;
        }
        if self.close_confirmed || !self.has_unsaved_edits() {
            self.confirm_close = false;
            return true;
        }
        self.confirm_close = true;
        self.p.shared.wake_editor();
        false
    }

    // A resized window reflows: the browser and rack share the room, and
    // text and controls keep the interface scale.
    fn host_bounds(&self) -> Option<morf::HostBounds> {
        Some(host_bounds_for_scale(self.zoom.load(Ordering::Acquire)))
    }

    fn user_scale_override(&self) -> Option<f32> {
        Some(percent(self.zoom.load(Ordering::Acquire)) as f32 / 100.)
    }

    fn request_resize(&mut self, width: u32, height: u32) -> bool {
        self.ctx.request_resize(width, height)
    }
}

/// Minimum interval between suspended-audio tick nudges while a load or scan
/// is actively running; zero wakeups occur while idle.
const ACTIVE_PUMP_INTERVAL: Duration = Duration::from_millis(100);

/// Event/push-driven wakeup for suspended-audio hosts: nudges the coalescing
/// task pool only when work is queued, a scan is active, or a load is running,
/// and wakes the editor only when visible load progress advances.
fn pump_suspended_work(shared: &crate::Shared, last_progress: &mut Option<u64>) {
    let loading = shared.loading();
    let scanning = shared.scanning.load(Ordering::Acquire);
    let pending = shared.pending_tick.load(Ordering::Acquire) || shared.has_pending_work();
    if pending || scanning || loading {
        if shared.has_tasks.load(Ordering::Acquire) {
            shared.wake_tick();
        } else {
            shared.pending_tick.store(true, Ordering::Release);
        }
    }
    if loading {
        let progress = shared.progress.snapshot();
        let visible = ((progress.stage as u64) << 56)
            | (u64::from(progress.percent) << 48)
            | (progress.bytes / 1_000_000).min((1 << 48) - 1);
        if last_progress.replace(visible) != Some(visible) {
            shared.wake_editor();
        }
    } else {
        *last_progress = None;
    }
}

/// KONTRA's moose editor: a [`moose_morf::PluginEditor`] running
fn face_needs_hover(tree: &kontra_ui_model::Interface) -> bool {
    tree.widgets.iter().enumerate().any(|(n, w)| {
        tree.visible(kontra_ui_model::WidgetRef(n))
            && (kontra_ui::view::hovers(w)
                || kontra_ui::view::has_alpha_hit(w)
                || matches!(
                    w.kind,
                    kontra_ui_model::Kind::MouseArea { .. }
                        | kontra_ui_model::Kind::ValueEdit { arrows: true, .. }
                )
                || w.highlight_boost > 0
                || w.images.iter().any(|i| {
                    matches!(
                        i.role,
                        kontra_ui_model::Role::Hover
                            | kontra_ui_model::Role::HoverPressed
                            | kontra_ui_model::Role::Highlight
                    )
                }))
    })
}

/// [`KontraView`], plus what the window's life means to the plugin (the
/// folder picker's parent and event-driven wakeups for suspended-audio hosts).
pub(crate) struct KontraEditor<E: Editor = moose_morf::PluginEditor> {
    inner: E,
    params: Arc<KontraParams>,
    last_progress: Option<u64>,
}

impl<E: Editor> KontraEditor<E> {
    fn pump_on_open(&mut self, opened: bool) -> bool {
        if opened {
            pump_suspended_work(&self.params.shared, &mut self.last_progress);
        }
        opened
    }
}

macro_rules! forward_editor {
    ($( $(#[$meta:meta])* fn $name:ident(&self $(, $arg:ident : $ty:ty)*) -> $ret:ty; )*) => {
        $(
            $(#[$meta])*
            fn $name(&self $(, $arg: $ty)*) -> $ret { self.inner.$name($($arg),*) }
        )*
    };
}

macro_rules! forward_editor_mut {
    ($( fn $name:ident(&mut self $(, $arg:ident : $ty:ty)*) $(-> $ret:ty)?; )*) => {
        $(
            fn $name(&mut self $(, $arg: $ty)*) $(-> $ret)? { self.inner.$name($($arg),*) }
        )*
    };
}

impl<E: Editor> Editor for KontraEditor<E> {
    forward_editor! {
        fn has_ui(&self) -> bool;
        fn size(&self) -> (u32, u32);
        fn can_resize(&self) -> bool;
        fn can_maximize(&self) -> bool;
        fn min_size(&self) -> (u32, u32);
        fn max_size(&self) -> (u32, u32);
        fn size_increment(&self) -> Option<(u32, u32)>;
        fn aspect_ratio(&self) -> Option<(u32, u32)>;
        fn prefers_pow2(&self) -> bool;
        fn window_scale(&self) -> Option<f64>;
        fn is_open(&self) -> bool;
        fn supports_floating_x11(&self) -> bool;
        fn supports_floating_wayland(&self) -> bool;
        fn supports_wayland_embedding(&self) -> bool;
        #[cfg(unix)]
        fn event_fd(&self) -> Option<std::os::fd::RawFd>;
        fn wants_write(&self) -> bool;
        fn param_at(&self, x: i32, y: i32) -> Option<u32>;
    }
    forward_editor_mut! {
        fn set_size(&mut self, w: u32, h: u32) -> bool;
        fn set_view_size(&mut self, logical: (u32, u32), pixels: (u32, u32)) -> bool;
        fn set_scale_factor(&mut self, scale: f64);
        fn set_uses_system_scale(&mut self, yes: bool);
        fn set_floating_title(&mut self, title: &str);
        fn on_fd(&mut self);
        fn set_wayland_sync(&mut self, sync: bool);
        fn set_wayland_transient(&mut self, handle: &str) -> bool;
        fn set_wayland_activation_token(&mut self, token: &str) -> bool;
        fn on_host_key(&mut self, event: moose::core::HostKeyEvent) -> bool;
        fn state_changed(&mut self);
        fn screenshot(&mut self, params: Arc<dyn Params>) -> Option<(Vec<u8>, u32, u32)>;
    }

    fn on_timer(&mut self) {
        pump_suspended_work(&self.params.shared, &mut self.last_progress);
        self.inner.on_timer();
    }

    fn idle(&mut self) {
        pump_suspended_work(&self.params.shared, &mut self.last_progress);
        self.inner.idle();
    }

    fn open_floating_x11(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        let opened = self.inner.open_floating_x11(context, title, closed);
        self.pump_on_open(opened)
    }

    fn open_floating_wayland(
        &mut self,
        context: PluginContext,
        title: &str,
        closed: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        let opened = self.inner.open_floating_wayland(context, title, closed);
        self.pump_on_open(opened)
    }

    fn open(&mut self, parent: RawWindowHandle, context: PluginContext) {
        self.inner.open(parent, context);
        if self.inner.is_open() {
            // Set after `inner.open` because `PluginEditor::open` closes any
            // prior session first (running `on_close`, which clears the parent).
            match parent {
                RawWindowHandle::X11(xid) => {
                    self.params.shared.folder.set_x11_parent(Some(xid as u32));
                }
                RawWindowHandle::Win32(hwnd) if !hwnd.is_null() => {
                    self.params
                        .shared
                        .folder
                        .set_owner(Some(hwnd.expose_provenance().cast_signed()));
                }
                _ => {}
            }
        }
        self.pump_on_open(self.inner.is_open());
    }

    fn close(&mut self) {
        self.params.shared.folder.cancel_for_editor_close();
        self.last_progress = None;
        self.inner.close();
    }
}

impl<E: Editor> Drop for KontraEditor<E> {
    fn drop(&mut self) {
        self.close();
    }
}

pub(crate) fn build_plugin_editor(params: Arc<KontraParams>) -> moose_morf::PluginEditor {
    // Cargo invoked with --manifest-path from another workspace can miss our
    // local config. Never let one edition offer the other edition's binaries.
    let personal_feed = option_env!("MOOSE_DEFAULT_UPDATE_ENDPOINT")
        == Some("https://derpcatmusic.github.io/KONTRA/updates/latest.json");
    let personal_identity = option_env!("MOOSE_UPDATE_NAMESPACE") == Some("DerpcatMusic/KONTRA");
    if personal_feed != cfg!(feature = "compat")
        || personal_identity != cfg!(feature = "compat")
        || crate::single::active().is_some()
    {
        moose::core::updates::disable_for_store_build();
    }
    // The interface scale: text and controls at this percent of their size,
    // laid out into whatever window the host gives (not zoomed to fit it).
    let pct = saved_scale_percent(&params);
    let min = if crate::single::active().is_some() {
        SINGLE_MIN
    } else {
        MIN
    };
    let bounds_handle = moose_morf::EditorBoundsHandle::with_min_size(min);
    let zoom = Arc::new(AtomicU32::new(pct));
    let view_params = Arc::clone(&params);
    let view_bounds = bounds_handle.clone();
    let scale_params = Arc::clone(&params);
    let close_params = Arc::clone(&params);
    let inner = moose_morf::PluginEditor::from_bounds_with_windows(
        crate::NAME,
        host_bounds_for_scale(pct),
        move |ctx, wins| {
            KontraView::new_with_windows(&view_params, ctx, Arc::clone(&zoom), wins)
                .with_bounds_handle(view_bounds.clone())
        },
    )
    .with_bounds_handle(bounds_handle)
    .with_scale_sync(move || Some(saved_scale_percent(&scale_params) as f32 / 100.))
    .with_wake_slot(params.shared.waker.clone())
    .on_close(move || {
        let shared = &close_params.shared;
        shared.shown.store(false, Ordering::Release);
        if shared.report_open.swap(false, Ordering::AcqRel) {
            shared.wake_tick();
        }
        shared.folder.cancel_for_editor_close();
        #[cfg(target_os = "linux")]
        shared.folder.cancel();
        shared.folder.set_x11_parent(None);
        shared.folder.set_owner(None);
    });
    if crate::single::active().is_none() {
        inner.with_persisted_size(crate::VENDOR, crate::NAME)
    } else {
        inner
    }
}

pub fn editor(params: Arc<KontraParams>) -> Box<dyn Editor> {
    let inner = build_plugin_editor(Arc::clone(&params));
    Box::new(KontraEditor {
        inner,
        params,
        last_progress: None,
    })
}

/// Directory where KONTRA writes and exports diagnostic logs.
pub(crate) fn log_dir() -> Option<PathBuf> {
    dirs::data_local_dir()
        .or_else(dirs::cache_dir)
        .map(|base| base.join("kontra-v3").join("logs"))
}

/// Ensures parent directories exist before writing an exported diagnostics report.
pub(crate) fn write_diagnostics_report(path: &Path, contents: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, contents)
}

fn ui_folder_health(health: kontra_library::FolderHealth) -> app::FolderHealth {
    match health {
        kontra_library::FolderHealth::Ok => app::FolderHealth::Ok,
        kontra_library::FolderHealth::Empty => app::FolderHealth::Empty,
        kontra_library::FolderHealth::Missing => app::FolderHealth::Missing,
        kontra_library::FolderHealth::PermissionDenied => app::FolderHealth::PermissionDenied,
        kontra_library::FolderHealth::Error(e) => app::FolderHealth::Error(e),
    }
}

fn existing_dir_or_parent(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf)
}

/// Opens KONTRA's log directory in the platform's file manager off the UI thread.
fn open_log_folder(params: &Arc<KontraParams>) {
    let Some(dir) = log_dir() else {
        params.shared.request(Request::Notice(
            "Could not locate the KONTRA log folder on this system.".into(),
        ));
        return;
    };
    let params = Arc::clone(params);
    let _ = std::thread::Builder::new()
        .name("kontra-log-folder".into())
        .spawn(move || {
            if let Err(err) = std::fs::create_dir_all(&dir) {
                params.shared.request(Request::Notice(format!(
                    "Could not create log folder {}: {err}",
                    dir.display()
                )));
                return;
            }
            if !moose_morf::kit::open_folder(&dir) {
                params.shared.request(Request::Notice(format!(
                    "Could not open log folder {}.",
                    dir.display()
                )));
            }
        });
}

/// Resolves and reveals a library/preset path in the OS file manager off the UI thread.
fn reveal_path_async(params: &Arc<KontraParams>, path: String) {
    let params = Arc::clone(params);
    let _ = std::thread::Builder::new()
        .name("kontra-reveal-path".into())
        .spawn(move || {
            let resolved = resolve_reveal_path(&path);
            if !moose_morf::kit::reveal_in_file_manager(&resolved) {
                params
                    .shared
                    .request(Request::Notice(format!("Could not reveal folder {path}.")));
            }
        });
}

/// The port the editor's notes come from: no host port, so a host note-off
/// never ends a key the editor holds, nor the other way round.
const EDITOR_PORT: u8 = 255;

/// Resolves the validated active part for global Undo/Redo keyboard shortcuts.
/// Never falls back to the first open part when another part is active.
fn active_edit_shortcut_target(app: &App, redo: bool) -> Option<usize> {
    let idx = app.view.selection.active_index(&app.parts)?;
    let part = app.parts.get(idx)?;
    let in_edit =
        app.view.selection.workspace == app::Workspace::Edit || part.tab == app::PartTab::Editor;
    if !in_edit {
        return None;
    }
    let ed = part.editor.as_ref()?;
    let allowed = if redo { ed.can_redo } else { ed.can_undo };
    allowed.then_some(idx)
}

/// What the editor's keyboard and wheels play, applying the receiving/active
/// part's MIDI channel and fixed velocity override (`0` = Played, `1..=127` = fixed).
pub(crate) fn played_for_app(action: &Action, app: &App) -> Option<Event> {
    let part = match *action {
        Action::PartNote { part, .. } => app.parts.get(part),
        Action::Note(..) | Action::Pitch(_) | Action::Modulation(_) => app
            .view
            .selection
            .active_index(&app.parts)
            .and_then(|idx| app.parts.get(idx)),
        _ => return None,
    };
    let channel = part
        .map(|p| p.channel)
        .filter(|&ch| (1..=16).contains(&ch))
        .map_or(0, |ch| ch - 1);
    let fixed_velocity = part.map(|p| p.velocity).filter(|&v| v > 0);
    let resolve_vel = |played: u8| fixed_velocity.unwrap_or(played).clamp(1, 127);
    let note_on = |key: u8, vel: u8| Event::NoteOn {
        note: HostNote {
            port: EDITOR_PORT,
            channel,
            key,
            id: -1,
            clap: false,
        },
        velocity: f64::from(resolve_vel(vel)) / 127.0,
        tune: 0.0,
    };
    let note_off = |key: u8| {
        Event::NoteOff(HostPattern {
            port: i32::from(EDITOR_PORT),
            channel: i32::from(channel),
            key: i32::from(key),
            id: -1,
            clap: false,
        })
    };
    Some(match *action {
        Action::Note(key, true) => note_on(key, 100),
        Action::Note(key, false) | Action::PartNote { key, on: false, .. } => note_off(key),
        Action::PartNote {
            key,
            velocity,
            on: true,
            ..
        } => note_on(key, velocity),
        Action::Pitch(x) => {
            let x = x.clamp(-1.0, 1.0);
            let bend = (8192.0 + x * if x < 0.0 { 8192.0 } else { 8191.0 }).round() as u16;
            Event::midi1(
                0xE0 | (channel & 0x0F),
                (bend & 127) as u8,
                (bend >> 7) as u8,
            )
        }
        Action::Modulation(x) => Event::midi1(
            0xB0 | (channel & 0x0F),
            1,
            (x.clamp(0.0, 1.0) * 127.0).round() as u8,
        ),
        _ => return None,
    })
}

/// What the editor's keyboard and wheels play, on channel 1 of every part.
#[cfg(test)]
pub(crate) fn played(action: &Action) -> Option<Event> {
    let note_on = |key: u8, vel: u8| Event::NoteOn {
        note: HostNote {
            port: EDITOR_PORT,
            channel: 0,
            key,
            id: -1,
            clap: false,
        },
        velocity: f64::from(vel.clamp(1, 127)) / 127.0,
        tune: 0.0,
    };
    let note_off = |key: u8| {
        Event::NoteOff(HostPattern {
            port: i32::from(EDITOR_PORT),
            channel: 0,
            key: i32::from(key),
            id: -1,
            clap: false,
        })
    };
    Some(match *action {
        Action::Note(key, true) => note_on(key, 100),
        Action::Note(key, false) | Action::PartNote { key, on: false, .. } => note_off(key),
        Action::PartNote {
            key,
            velocity,
            on: true,
            ..
        } => note_on(key, velocity),
        Action::Pitch(x) => {
            let x = x.clamp(-1.0, 1.0);
            let bend = (8192.0 + x * if x < 0.0 { 8192.0 } else { 8191.0 }).round() as u16;
            Event::midi1(0xE0, (bend & 127) as u8, (bend >> 7) as u8)
        }
        Action::Modulation(x) => Event::midi1(0xB0, 1, (x.clamp(0.0, 1.0) * 127.0).round() as u8),
        _ => return None,
    })
}

/// Whether `path` is a preset of an instrument rather than one: a Kontakt
/// snapshot or the player's own preset.
fn is_preset(path: &std::path::Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str());
    ext.is_some_and(|e| {
        e.eq_ignore_ascii_case("nksn") || e.eq_ignore_ascii_case(kontra_host::presets::EXTENSION)
    })
}

/// Whether a dropped file is a UVI bank (`.ufs`).
fn is_bank(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("ufs"))
}

/// Whether a dropped file is an instrument the rack loads: a Kontakt
/// instrument or snapshot, a UVI program in its bank, an SFZ file, a
/// DecentSampler preset, or a SoundFont 2 bank.
fn is_instrument(path: &std::path::Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    matches!(
        ext.as_deref(),
        Some("nki" | "nksn" | "uvip" | "sfz" | "dspreset" | "sf2" | "kontra")
    )
}

#[cfg(test)]
mod drag_probe;
#[cfg(test)]
mod memo_probe;
#[cfg(all(test, feature = "compat"))]
mod proof;
#[cfg(all(test, feature = "compat"))]
mod views;

#[cfg(test)]
mod tests {
    use super::*;

    /// Closing the editor hands its state to the plugin and reopening takes
    /// it back: the face stays laid out, its pictures stay decoded, and no
    /// face is made again.
    #[test]
    fn the_editor_reopens_on_the_faces_it_closed_with() {
        let params = Arc::new(KontraParams::new());
        let tree = Interface::default();
        let faces = faces_count();
        {
            let mut kept = Kept::take(&params);
            kept.app.parts.push(Part {
                face: Some(face(&tree, None)),
                ..Part::default()
            });
            kept.shown.slots.push(0);
            kept.shown.parts.insert(0, (7, 3, None));
        }
        {
            let guard = lock(&params.shared.editor);
            let parked = guard.as_ref().expect("closing keeps it");
            assert!(
                parked.app.covers.is_none()
                    && parked.app.banners.is_none()
                    && parked.app.parts.iter().all(|p| p.face.is_none()),
                "closed Kept must release all Pictures worker thread pools"
            );
        }
        let mut kept = Kept::take(&params);
        assert!(lock(&params.shared.editor).is_none());
        assert!(
            kept.app.parts.first().is_some_and(|p| p.face.is_none()),
            "Kept::take must stay lazy and spawn 0 Pictures pools before Snapshot::fill_with"
        );
        assert_eq!(kept.shown.slots, [0]);
        assert_eq!(kept.shown.parts.get(&0), Some(&(7, 3, None)));
        let mut snap = Snapshot::default();
        snap.parts.push(Arc::new(PartView {
            slot: 0,
            generation: 7,
            revision: 3,
            tree: Some(Arc::new(tree)),
            tree_revision: 3,
            ..PartView::default()
        }));
        snap.fill(&mut kept.app, &mut kept.shown, &kept.mine);
        assert!(kept.app.parts.first().is_some_and(|p| p.face.is_some()));
        assert_eq!(faces_count(), faces + 1, "made once");
        assert_eq!(kept.app.build.version, crate::BUILD.version);
    }

    #[test]
    fn closing_editor_leaves_zero_picture_pools_and_drops_unused_parked_slots_without_spawning() {
        let params = Arc::new(KontraParams::new());
        let tree = Interface::default();
        let faces_before = faces_count();
        let pools_before = picture_pools_count();
        {
            let mut kept = Kept::take(&params);
            kept.app.parts.push(Part {
                face: Some(face(&tree, None)),
                ..Part::default()
            });
            kept.app.parts.push(Part {
                face: Some(face(&tree, None)),
                ..Part::default()
            });
            kept.shown.slots.extend([0, 1]);
            kept.shown.parts.insert(0, (1, 1, None));
            kept.shown.parts.insert(1, (2, 1, None));
            assert_eq!(faces_count(), faces_before + 2, "two faces created");
            assert_eq!(
                picture_pools_count(),
                pools_before + 2,
                "two active faces created two Pictures pools"
            );
            assert!(
                kontra_ui::Pictures::live_pool_count() >= 2,
                "two active faces own at least two live Pictures pools"
            );
        }
        {
            let guard = lock(&params.shared.editor);
            let parked = guard.as_ref().expect("closing keeps parked editor state");
            assert!(
                parked.app.covers.is_none()
                    && parked.app.banners.is_none()
                    && parked.app.parts.iter().all(|p| p.face.is_none()),
                "closing editor must release all owned Pictures pools"
            );
            assert_eq!(parked.shown.parked_faces.len(), 2);
        }

        let faces_after_close = faces_count();
        let pools_after_close = picture_pools_count();
        let mut kept = Kept::take(&params);
        assert_eq!(
            picture_pools_count(),
            pools_after_close,
            "Kept::take must not eagerly spawn Pictures pools before Snapshot::fill_with"
        );
        assert!(
            kept.app.covers.is_none()
                && kept.app.banners.is_none()
                && kept.app.parts.iter().all(|p| p.face.is_none()),
            "Kept::take must keep all Pictures pools unallocated until fill_with"
        );
        // Reopen when slot 1 was removed while the editor was closed: only slot 0 exists.
        let mut snap = Snapshot::default();
        snap.parts.push(Arc::new(PartView {
            slot: 0,
            generation: 1,
            revision: 1,
            tree: Some(Arc::new(tree)),
            tree_revision: 1,
            ..PartView::default()
        }));
        snap.fill(&mut kept.app, &mut kept.shown, &kept.mine);
        assert!(
            kept.shown.parked_faces.is_empty(),
            "stale ParkedFace for removed slot 1 must be pruned on first fill"
        );
        assert_eq!(
            faces_count(),
            faces_after_close,
            "rehydrating parked slot 0 reuses its laid-out tree without rebuilding a Face"
        );
        assert_eq!(
            picture_pools_count(),
            pools_after_close + 1,
            "only surviving slot 0 rehydrates a Pictures pool; removed slot 1 spawns zero"
        );
        assert!(
            kept.app.parts.len() == 1 && kept.app.parts[0].face.is_some(),
            "surviving slot 0 owns its rehydrated face"
        );
        assert!(kontra_ui::Pictures::live_pool_count() >= 1);
    }

    #[test]
    fn a_new_scale_zooms_and_asks_the_window_to_follow() {
        let zoom = AtomicU32::new(100);
        let mut asked = None;
        rescale(&zoom, 125, (1000., 700.), |w, h| {
            asked = Some((w, h));
            false
        });
        // Refused or not, the scale holds: the layout reflows instead.
        assert_eq!(
            (zoom.load(Ordering::Acquire), asked),
            (125, Some((1250, 875)))
        );
        let mut again = false;
        rescale(&zoom, 125, (800., 560.), |_, _| {
            again = true;
            true
        });
        assert!(!again, "the same scale asks for no resize");

        // Regression (Defect 4): scaling from an already-scaled 150% window (1770x1170)
        // down to 125% must scale by 125/150 -> (1475, 975), NOT double-scale to (2213, 1463).
        let zoom_150 = AtomicU32::new(150);
        let mut from_150 = None;
        rescale(&zoom_150, 125, (1770., 1170.), |w, h| {
            from_150 = Some((w, h));
            true
        });
        assert_eq!(
            (zoom_150.load(Ordering::Acquire), from_150),
            (125, Some((1475, 975)))
        );

        // Custom user reflow expansion (1400x900 unscaled -> 2100x1350 at 150%) is preserved
        // across 150% -> 125% (1750x1125) -> 100% (1400x900).
        let custom = AtomicU32::new(150);
        let mut step_125 = None;
        rescale(&custom, 125, (2100., 1350.), |w, h| {
            step_125 = Some((w, h));
            true
        });
        assert_eq!(step_125, Some((1750, 1125)));
        let mut step_100 = None;
        rescale(&custom, 100, (1750., 1125.), |w, h| {
            step_100 = Some((w, h));
            true
        });
        assert_eq!(step_100, Some((1400, 900)));

        assert_eq!((percent(0), percent(67), percent(7)), (100, 67, 100));
    }

    /// A drag's frames come faster than the rack's copy: a copy taken
    /// before the editor's last edit keeps the editor's value, and the
    /// rack's shows once the copy has carried that edit out.
    #[test]
    fn a_drag_never_springs_back_to_an_older_copy() {
        let part = |gain: f32| {
            Arc::new(PartView {
                slot: 0,
                generation: 1,
                mix: kontra_host::rack::Mix {
                    gain,
                    ..Mix::DEFAULT
                },
                ..PartView::default()
            })
        };
        let mut view = Snapshot {
            parts: vec![part(1.)],
            ..Snapshot::default()
        };
        let (mut app, mut shown) = (App::default(), Shown::default());
        view.fill(&mut app, &mut shown, &Mine::default());
        let drawn = |app: &App| app.parts.first().map(|p| p.volume.round());
        assert_eq!(drawn(&app), Some(0.));
        // The editor dragged to +6 dB and sent it as edit 1.
        if let Some(p) = app.parts.first_mut() {
            p.volume = 6.;
        }
        let mine = Mine {
            sent: HashMap::from([(0, 1)]),
            ..Mine::default()
        };
        view.fill(&mut app, &mut shown, &mine);
        assert_eq!(drawn(&app), Some(6.), "the copy predates the edit");
        view.applied = 1;
        view.parts = vec![part(db_to_linear(6.))];
        view.fill(&mut app, &mut shown, &mine);
        assert_eq!(drawn(&app), Some(6.));
        view.parts = vec![part(db_to_linear(-3.))];
        view.fill(&mut app, &mut shown, &mine);
        assert_eq!(drawn(&app), Some(-3.), "the rack's own change shows");
    }

    /// Rack slot 2 at load 7, its interface at `revision` and audio-acknowledged `applied_seq`.
    fn slot_two(revision: u64, applied_seq: u64) -> Vec<Arc<PartView>> {
        vec![Arc::new(PartView {
            slot: 2,
            generation: 7,
            revision,
            applied_seq,
            ..PartView::default()
        })]
    }

    /// A library control the player drags keeps its last move over every
    /// copy of the rack for as long as the press lasts, however late the
    /// script answers; let go, it holds until the audio thread echoes
    /// `applied_seq >= seq` (or falls back after `HOLD` if no reply arrives).
    #[test]
    fn a_dragged_control_holds_until_the_script_answers_its_release() {
        let (mut mine, t) = (Mine::default(), Instant::now());
        let moved = |value| Action::Control {
            part: 0,
            widget: 3,
            cell: None,
            value,
            keys: Default::default(),
        };
        let shows = |mine: &Mine| {
            mine.held(2, 7)
                .iter()
                .map(|e| e.to.clone())
                .collect::<Vec<_>>()
        };
        mine.note(2, 7, 1, 10, &moved(0.4));
        mine.note(2, 7, 2, 10, &moved(0.5));
        assert_eq!(shows(&mine), [Set::Value(0.5)], "one entry per control");
        // Pressed: late copies, and copies that carried the move out, never
        // take it back, long after any timer.
        for (k, applied_seq) in [1, 2, 2, 2].into_iter().enumerate() {
            mine.keep(2, 7);
            let late = t + Duration::from_secs(10 * k as u64);
            mine.prune(&slot_two(10 + k as u64, applied_seq), 2, 15, late);
            assert_eq!(shows(&mine), [Set::Value(0.5)], "copy {k} mid-drag");
        }
        // Let go, Tick enqueued seq=2, but audio has NOT executed seq=2 yet
        // (`applied_seq = 1 < 2`): hold stays active!
        mine.prune(&slot_two(13, 1), 2, 10, t);
        assert_eq!(
            shows(&mine),
            [Set::Value(0.5)],
            "must hold until audio thread echoes applied_seq >= seq"
        );
        // Audio executes seq=2 and echoes `applied_seq = 2` in LookFrame: releases immediately!
        let released = mine.prune(&slot_two(14, 2), 2, 11, t);
        assert!(shows(&mine).is_empty(), "audio ACK releases hold");
        assert_eq!(released, [(2, 3)]);
        // Suspended audio (`audio_epoch` stationary at 20, or < 2 blocks advanced):
        // holds past 500+ ms without snapping back, then starts the 250 ms fallback
        // timer only once `audio_epoch` advances by >= 2 blocks (22).
        mine.note(2, 7, 3, 20, &moved(0.6));
        mine.prune(&slot_two(14, 2), 2, 20, t + HOLD * 9);
        assert_eq!(
            shows(&mine),
            [Set::Value(0.6)],
            "not dispatched by Tick yet"
        );
        mine.prune(&slot_two(14, 2), 3, 20, t);
        mine.prune(&slot_two(14, 2), 3, 20, t + Duration::from_millis(600));
        mine.prune(&slot_two(14, 2), 3, 21, t + Duration::from_secs(2));
        assert_eq!(
            shows(&mine),
            [Set::Value(0.6)],
            "must retain optimistic control value while process() is suspended"
        );
        let resumed = t + Duration::from_secs(3);
        mine.prune(&slot_two(14, 2), 3, 22, resumed);
        mine.prune(&slot_two(14, 2), 3, 23, resumed + HOLD / 2);
        assert_eq!(shows(&mine), [Set::Value(0.6)]);
        mine.prune(&slot_two(14, 2), 3, 24, resumed + HOLD);
        assert!(
            shows(&mine).is_empty(),
            "fallback timeout releases hold once audio ran"
        );
        // Another load of the part drops what the last one held.
        mine.note(2, 7, 4, 30, &moved(0.7));
        assert!(mine.held(2, 8).is_empty() && mine.held(1, 7).is_empty());
        mine.prune(&[], 4, 30, t);
        assert!(shows(&mine).is_empty());
    }

    #[test]
    fn instruments_and_banks_can_be_dropped_into_the_player() {
        assert!(super::is_instrument(std::path::Path::new("instrument.SFZ")));
        assert!(super::is_instrument(std::path::Path::new("piano.dspreset")));
        assert!(super::is_instrument(std::path::Path::new("bank.SF2")));
        assert!(super::is_bank(std::path::Path::new("Falcon.UFS")));
    }

    #[test]
    fn the_keyboard_and_wheels_play_midi() {
        let on = played(&Action::Note(60, true));
        assert!(matches!(on, Some(Event::NoteOn { note, .. }) if note.key == 60));
        assert!(matches!(played(&Action::Note(60, false)), Some(Event::NoteOff(p)) if p.key == 60));
        // Centre, top and bottom of the bend.
        let bend = |x| match played(&Action::Pitch(x)) {
            Some(Event::Ump([w, _])) => (w >> 8 & 127) | (w & 127) << 7,
            other => panic!("{other:?}"),
        };
        assert_eq!((bend(0.0), bend(1.0), bend(-1.0)), (8192, 16383, 0));
        // The mod wheel is CC 1, 0..127.
        let cc1 = |x| match played(&Action::Modulation(x)) {
            Some(Event::Ump([w, _])) => (w >> 16 & 0xff, w >> 8 & 127, w & 127),
            other => panic!("{other:?}"),
        };
        assert_eq!(cc1(0.0), (0xB0, 1, 0));
        assert_eq!(cc1(1.0), (0xB0, 1, 127));
        assert!(played(&Action::Panic).is_none());
        assert!(is_instrument(std::path::Path::new("/a/B.NKI")));
        assert!(!is_instrument(std::path::Path::new("/a/b.wav")));
    }

    #[cfg(feature = "compat")]
    #[test]
    fn report_preserves_source_slots_and_failure_context_once() {
        use kontra_host::rack::{Rack, Store, StoreConfig, ir};
        let script = |slot, name: &str, source: &str| ir::Script {
            name: name.into(),
            slot,
            dialect: ir::Dialect::Ksp,
            source: source.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        };
        let mut rack = Rack::new(48_000, Store::new(StoreConfig::DEFAULT).unwrap(), 256);
        let inst = ir::Instrument {
            name: "Choir".into(),
            scripts: vec![
                script(
                    1,
                    "Tenors",
                    "{private library source}\r\n  85 {hidden context}",
                ),
                script(
                    3,
                    "Controls",
                    "on init\nmake_perfview\ndeclare ui_knob $a (0,100,1)\ndeclare $zero := 0\ndeclare $x\n$x := 1 / $zero\nend on",
                ),
                script(4, "Missing", "on init\ncall not_declared\nend on"),
                script(
                    5,
                    "Mixer",
                    "on init\nmake_perfview\ndeclare ui_knob $b (0,100,1)\nend on",
                ),
            ],
            ..ir::Instrument::DEFAULT
        };
        rack.0.load_ir(2, inst, None).unwrap();
        let mut snap = Snapshot::default();
        snap.refresh(
            &rack.0,
            &Browser::open(None, None),
            vec![
                "Exported diagnostics report to /mnt/private volume/older.txt".into(),
                "Saved diagnostics report to /home/name/success.txt".into(),
                "Could not load /run/media/name/Private Drive/Broken.nki: invalid chunk".into(),
            ],
        );
        let mut app = App::default();
        snap.fill(&mut app, &mut Shown::default(), &Mine::default());
        let txt = format_diagnostics_report(&app, None, None);
        assert!(txt.contains("[3] Choir"), "{txt}");
        assert!(txt.contains("PerfView 4 active of [4, 6]"), "{txt}");
        assert_eq!(
            app.parts[0].health_summary.as_ref().unwrap().perf_slots,
            [(0, "Controls".to_owned()), (1, "Mixer".to_owned())]
        );
        assert!(txt.contains("Slot 2 (Tenors, KSP): compile error"), "{txt}");
        assert!(
            txt.contains("parse failed at line 2, byte column 3"),
            "{txt}"
        );
        assert_eq!(
            txt.matches("expected a callback or function").count(),
            1,
            "{txt}"
        );
        assert!(
            txt.contains("Slot 4 (Controls, KSP): recovered [divide_by_zero=1]"),
            "{txt}"
        );
        assert!(
            txt.contains("zero divisor at PC") && txt.contains("first event in init"),
            "{txt}"
        );
        assert!(txt.contains("compile failed at line 2"), "{txt}");
        assert!(txt.contains("Broken.nki: invalid chunk"), "{txt}");
        assert!(app.report_notice.is_some());
        for private in [
            "private library source",
            "hidden context",
            "older.txt",
            "success.txt",
            "Private Drive",
        ] {
            assert!(!txt.contains(private), "{txt}");
        }
    }

    /// Feed host MIDI and exercise the same rack → snapshot → editor report path as a user.
    #[cfg(feature = "compat")]
    #[test]
    #[ignore = "requires KONTRA_REPORT_INSTRUMENTS with installed library paths"]
    fn export_real_instrument_reports() {
        use kontra_host::rack::{Rack, Store, StoreConfig};
        let paths = std::env::var_os("KONTRA_REPORT_INSTRUMENTS").expect("instrument paths");
        for path in std::env::split_paths(&paths) {
            let (mut rack, mut audio) =
                Rack::new(48_000, Store::new(StoreConfig::DEFAULT).unwrap(), 256);
            rack.show_interfaces(kontra_host::view::Interfaces::Shown);
            rack.load(0, &path).unwrap();
            let mut peak = 0.0_f32;
            for i in 0..96 {
                rack.tick();
                // The editor's private port bypasses normal MIDI routing only
                // on the command ring. RackAudio's input listens on port A.
                let event = match i {
                    1 => Some((
                        0,
                        Event::NoteOn {
                            note: HostNote {
                                port: 0,
                                channel: 0,
                                key: 60,
                                id: 1,
                                clap: false,
                            },
                            velocity: 100.0 / 127.0,
                            tune: 0.0,
                        },
                    )),
                    24 => Some((0, Event::midi1(0xb0, 1, 95))),
                    72 => Some((
                        0,
                        Event::NoteOff(HostPattern {
                            port: 0,
                            channel: 0,
                            key: 60,
                            id: 1,
                            clap: false,
                        }),
                    )),
                    _ => None,
                };
                audio.process(256, event.as_slice());
                for value in audio.output(0, 256).iter().flatten() {
                    assert!(value.is_finite());
                    peak = peak.max(value.abs());
                }
            }
            println!("MIDI probe key=60 peak={peak}");
            rack.tick();
            let mut snap = Snapshot::default();
            snap.refresh(&rack, &Browser::open(None, None), Vec::new());
            let mut app = App {
                build: crate::BUILD,
                ..App::default()
            };
            snap.fill(&mut app, &mut Shown::default(), &Mine::default());
            let report = format_diagnostics_report(&app, None, None);
            assert!(
                !app.parts.is_empty() && report.contains("translated"),
                "{report}"
            );
            assert!(!report.contains(path.to_string_lossy().as_ref()));
            for part in &app.parts {
                let h = part.health_summary.as_ref().unwrap();
                assert_eq!(
                    h.zones_translated,
                    h.zones_prepared
                        + h.zones_dormant
                        + h.unprepared_reasons.iter().map(|(_, n)| *n).sum::<usize>()
                );
            }
            println!("{report}");
        }
    }

    #[test]
    fn snapshot_wires_part_needs_and_splits_latent_diagnostics() {
        use kontra_host::rack::{Mix, Rack, Store, StoreConfig};
        let (mut rack, _audio) = Rack::new(48_000, Store::new(StoreConfig::DEFAULT).unwrap(), 256);
        let mut inst = kontra_host::rack::ir::Instrument {
            name: "DiagTest".into(),
            ..kontra_host::rack::ir::Instrument::DEFAULT
        };
        inst.diagnostics = vec![
            kontra_host::rack::ir::Diagnostic {
                impact: kontra_host::rack::ir::Impact::Broken,
                feature: "samples not found".into(),
                detail: "2 samples not found in /lib\nfirst: /lib/a.wav".into(),
            },
            kontra_host::rack::ir::Diagnostic {
                impact: kontra_host::rack::ir::Impact::Audible,
                feature: "unsupported effect".into(),
                detail: "magic_fx".into(),
            },
            kontra_host::rack::ir::Diagnostic {
                impact: kontra_host::rack::ir::Impact::Cosmetic,
                feature: "unused knob".into(),
                detail: "cc 122".into(),
            },
            kontra_host::rack::ir::Diagnostic {
                impact: kontra_host::rack::ir::Impact::Latent,
                feature: "ignored group.midi_channel".into(),
                detail: "1× (first: 3)".into(),
            },
        ];
        rack.load_ir(0, inst, None).unwrap();
        let _ = Mix::DEFAULT;
        let browser = Browser::open(None, None);
        let mut snap = Snapshot::default();
        snap.refresh(&rack, &browser, vec!["Startup notice".into()]);
        let mut app = App {
            build: crate::BUILD,
            ..App::default()
        };
        let mut shown = Shown::default();
        snap.fill(&mut app, &mut shown, &Mine::default());

        assert_eq!(app.parts.len(), 1);
        assert_eq!(
            app.parts[0].needs,
            vec![
                "samples not found: 2 samples not found in /lib".to_owned(),
                "unsupported effect: magic_fx".to_owned(),
            ]
        );
        assert!(
            app.report
                .iter()
                .any(|l| l.contains("[Broken]") && l.contains("samples not found")),
            "{:?}",
            app.report
        );
        assert!(
            app.report.iter().any(|l| l.contains("[Cosmetic]")),
            "{:?}",
            app.report
        );
        assert!(
            !app.report.iter().any(|l| l.contains("[Latent]")),
            "Latent diagnostics must stay out of default app.report: {:?}",
            app.report
        );
        assert_eq!(app.report_latent.len(), 1);
        assert!(app.report_latent[0].contains("ignored group.midi_channel"));

        let default_txt = format_diagnostics_report(&app, None, None);
        assert!(default_txt.contains("samples not found"));
        assert!(
            default_txt.contains("Skipped / Latent Diagnostics (1):"),
            "copied/saved report must always include skipped/latent diagnostics even when Developer toggle is off"
        );
        assert!(default_txt.contains("ignored group.midi_channel"));

        app.view.report_developer = true;
        let dev_txt = format_diagnostics_report(&app, None, None);
        assert!(dev_txt.contains("ignored group.midi_channel"));
    }

    /// A notice that repeats every tick used to push load failures out of the log.
    #[test]
    fn a_repeating_notice_is_counted_and_evicts_nothing() {
        let mut snap = Snapshot::default();
        snap.report(vec!["Broken.nki: invalid chunk".into()]);
        for _ in 0..500 {
            snap.report(vec!["block silenced".into()]);
        }
        let mut app = App::default();
        snap.fill(&mut app, &mut Shown::default(), &Mine::default());
        let txt = format_diagnostics_report(&app, None, None);
        assert!(txt.contains("Broken.nki: invalid chunk"), "{txt}");
        assert!(txt.contains("block silenced (×500)"), "{txt}");
        assert!(!txt.contains("older entries dropped"), "{txt}");

        snap.report((0..205).map(|n| format!("notice {n}")).collect());
        snap.fill(&mut app, &mut Shown::default(), &Mine::default());
        let txt = format_diagnostics_report(&app, None, None);
        assert!(txt.contains("7 older entries dropped"), "{txt}");
    }

    /// The exported report says how each library folder scanned, with its
    /// hint, and what could not be read.
    #[test]
    fn the_report_carries_the_library_scan() {
        let app = App {
            folders: vec![
                app::LibraryFolder {
                    path: "/mnt/hdd/Kontakt".into(),
                    auto: true,
                    status: "can't read: permission denied".into(),
                    hint: Some("flatpak override --user --filesystem=/mnt/hdd/Kontakt x".into()),
                    problem: true,
                    ..app::LibraryFolder::default()
                },
                app::LibraryFolder {
                    path: "/home/u/Libs".into(),
                    status: "2 libraries found".into(),
                    ..app::LibraryFolder::default()
                },
            ],
            scan_issues: vec!["/mnt/hdd/Kontakt: Permission denied (os error 13)".into()],
            scan_issues_omitted: 69,
            ..App::default()
        };
        let txt = format_diagnostics_report(&app, None, None);
        assert!(txt.contains("Library scan (2 folders):"), "{txt}");
        assert!(txt.contains("Folder 1 [auto]: can't read: permission denied"));
        assert!(txt.contains("flatpak override --user --filesystem=<path>/Kontakt x"));
        assert!(txt.contains("Folder 2: 2 libraries found"), "{txt}");
        assert!(!txt.contains("/home/u/Libs"), "{txt}");
        assert!(txt.contains("Could not read (70):"));
        let none = format_diagnostics_report(&App::default(), None, None);
        assert!(none.contains("No library folder: none added and none found."));
    }

    /// AC5(b): Removing part 0 must preserve part 1's `open`, `tab`, `look`,
    /// `face`, and `Mine` holds without positional Vec-index aliasing.
    #[test]
    fn lifecycle_removing_part_zero_preserves_part_one_state_and_holds() {
        let make_part = |slot: usize, generation: u64, name: &str| {
            let mut tree = Interface::default();
            tree.widgets.push(kontra_ui_model::Widget::new(
                name,
                kontra_ui_model::PageRef(0),
                kontra_ui_model::Rect::new(0, 0, 40, 40),
                kontra_ui_model::Kind::Slider {
                    range: kontra_ui_model::Range {
                        min: 0.,
                        max: 100.,
                        default: 0.,
                        step: Some(1.),
                    },
                    orientation: kontra_ui_model::Orientation::Vertical,
                },
            ));
            Arc::new(PartView {
                slot,
                generation,
                tree: Some(Arc::new(tree)),
                name: name.to_owned(),
                ..PartView::default()
            })
        };
        let mut snap = Snapshot {
            parts: vec![make_part(0, 10, "$a"), make_part(1, 20, "$b")],
            ..Snapshot::default()
        };
        let (mut app, mut shown, mut mine) = (App::default(), Shown::default(), Mine::default());
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(app.parts.len(), 2);
        app.parts[0].open = false;
        app.parts[0].tab = app::PartTab::Sound;
        app.parts[0].look = Some(kontra_ui_model::Presentation::Kontra);
        app.parts[1].open = true;
        app.parts[1].tab = app::PartTab::Mapping;
        app.parts[1].look = Some(kontra_ui_model::Presentation::Original);
        mine.note(
            0,
            10,
            1,
            0,
            &Action::Control {
                part: 0,
                widget: 0,
                cell: None,
                value: 25.,
                keys: Default::default(),
            },
        );
        mine.note(
            1,
            20,
            2,
            0,
            &Action::Control {
                part: 1,
                widget: 0,
                cell: None,
                value: 75.,
                keys: Default::default(),
            },
        );
        let part1_widgets_ptr = app.parts[1]
            .face
            .as_ref()
            .expect("part 1 face")
            .tree
            .widgets
            .as_ptr();
        // Remove part 0; part 1 shifts from Vec index 1 to Vec index 0.
        snap.parts.remove(0);
        let released = mine.prune(&snap.parts, 0, 0, Instant::now());
        snap.fill_with(&mut app, &mut shown, &mine, &released, None);
        assert_eq!(app.parts.len(), 1);
        assert_eq!(shown.slots, [1]);
        assert!(app.parts[0].open, "part 1 open state preserved");
        assert_eq!(
            app.parts[0].tab,
            app::PartTab::Mapping,
            "part 1 tab preserved (not overwritten by part 0's Sound tab)"
        );
        assert_eq!(
            app.parts[0].look,
            Some(kontra_ui_model::Presentation::Original),
            "part 1 look preserved"
        );
        assert_eq!(
            app.parts[0]
                .face
                .as_ref()
                .expect("part 1 face")
                .tree
                .widgets
                .as_ptr(),
            part1_widgets_ptr,
            "part 1 kept its existing face without rebuilding"
        );
        assert!(mine.held(0, 10).is_empty(), "removed part 0 hold pruned");
        assert_eq!(
            mine.held(1, 20).len(),
            1,
            "part 1 held drag edit preserved across part 0 removal"
        );
        assert_eq!(
            app.parts[0]
                .face
                .as_ref()
                .map(|f| f.tree.widgets[0].name.as_str()),
            Some("$b")
        );
    }

    /// AC4: Single-slider drags patch only the changed widgets in place with
    /// zero full-tree `layout::resolve(0..N)` passes (`RESOLVES` delta = 0).
    #[test]
    fn lifecycle_incremental_drag_performs_zero_full_resolves() {
        use kontra_host::rack::{Rack, Store, StoreConfig, ir};
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);
        let mut inst = ir::Instrument {
            name: "DragInc".into(),
            ..ir::Instrument::DEFAULT
        };
        inst.scripts.push(ir::Script {
            name: "main".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: "on init
                make_perfview
                declare ui_slider $s (0, 100)
                declare ui_label $lbl (1, 1)
                declare ui_knob $k1 (0, 100, 1)
                declare ui_knob $k2 (0, 100, 1)
                declare ui_knob $k3 (0, 100, 1)
                declare ui_knob $k4 (0, 100, 1)
                declare ui_knob $k5 (0, 100, 1)
                declare ui_knob $k6 (0, 100, 1)
                declare ui_knob $k7 (0, 100, 1)
                declare ui_knob $k8 (0, 100, 1)
                set_text($lbl, \"0\")
            end on
            on ui_control ($s)
                set_text($lbl, $s)
            end on"
                .into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        rack.load_ir(0, inst, None).unwrap();
        for _ in 0..2 {
            rack.tick();
            audio.process(64, &[]);
        }
        rack.tick();
        let browser = Browser::open(None, None);
        let (mut snap, mut app, mut shown, mine) = (
            Snapshot::default(),
            App::default(),
            Shown::default(),
            Mine::default(),
        );
        snap.refresh(&rack, &browser, Vec::new());
        snap.fill(&mut app, &mut shown, &mine);
        let resolves_before = resolves_count();
        let slider = app.parts[0]
            .face
            .as_ref()
            .unwrap()
            .tree
            .widgets
            .iter()
            .position(|w| w.name == "$s")
            .unwrap();
        let label = app.parts[0]
            .face
            .as_ref()
            .unwrap()
            .tree
            .widgets
            .iter()
            .position(|w| w.name == "$lbl")
            .unwrap();
        for step in 1..=5u64 {
            rack.control_with_seq(
                0,
                slider,
                None,
                (step * 15) as f64,
                Default::default(),
                step,
            );
            rack.tick();
            audio.process(64, &[]);
            assert!(
                audio.take_wake(),
                "audio must wake Tick on LookFrame return"
            );
            rack.tick();
            snap.refresh(&rack, &browser, Vec::new());
            snap.fill(&mut app, &mut shown, &mine);
            assert_eq!(snap.parts[0].applied_seq, step);
            let tree = &app.parts[0].face.as_ref().unwrap().tree;
            assert_eq!(tree.widgets[slider].number(), (step * 15) as f64);
            assert_eq!(tree.widgets[label].text, format!("{}", step * 15));
        }
        assert_eq!(
            resolves_count(),
            resolves_before,
            "single-slider drags must perform 0 full-tree layout::resolve passes"
        );
    }

    #[test]
    fn snapshot_wires_report_perf_and_detects_new_profiler_blocks() {
        let store = kontra_host::rack::Store::new(kontra_host::rack::StoreConfig::DEFAULT).unwrap();
        let (rack, mut audio) = kontra_host::rack::Rack::new(48_000, store, 128);
        let browser = Browser::open(None, None);
        let (mut snap, mut app, mut shown, mine) = (
            Snapshot::default(),
            App::default(),
            Shown::default(),
            Mine::default(),
        );

        // Initial refresh with profiling off: perf.blocks == 0.
        rack.set_perf_profiling(false);
        audio.process(128, &[]);
        snap.refresh(&rack, &browser, Vec::new());
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(app.perf.blocks, 0);

        // Enabling profiling (as opening the Report tab does) records blocks,
        // triggers Snapshot::refresh() -> true, and populates app.perf.
        rack.set_perf_profiling(true);
        audio.process(128, &[]);
        let changed = snap.refresh(&rack, &browser, Vec::new());
        assert!(
            changed,
            "new profiler blocks must mark Snapshot changed so Report tab redraws"
        );
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(
            app.perf.blocks, 1,
            "Snapshot::fill_with must copy stats.perf into app.perf"
        );
    }

    #[test]
    fn editor_snapshot_is_revision_gated_o_z_exact_and_lazy_until_editor_tab() {
        use kontra_host::rack::{Rack, Store, StoreConfig, ir};

        const GROUPS: usize = 64;
        const ZONES: usize = 4_096;
        let pcm_path =
            std::env::temp_dir().join(format!("kontra-perf-oracle-{}.raw", std::process::id()));
        std::fs::write(&pcm_path, vec![0u8; 256]).unwrap();

        let mut expected_counts = vec![0usize; GROUPS];
        let mut groups: Vec<ir::Group> = (0..GROUPS)
            .map(|g| ir::Group {
                name: format!("Grp {g}"),
                ..ir::Group::DEFAULT
            })
            .collect();
        for i in 0..ZONES {
            let g = (i * 7 + 3) % GROUPS;
            expected_counts[g] += 1;
            groups[g].zones.push(ir::Zone {
                id: i as u32,
                sample: 0,
                keys: 36..=72,
                velocities: 1..=127,
                velocity_fade: (0, 0),
                key_fade: (0, 0),
                crossfades: Vec::new(),
                root: 60,
                tune: 0.0,
                volume_db: 0.0,
                pan: 0.0,
                start: 0,
                end: 128,
                start_mod: 0,
                loops: Vec::new(),
                one_shot: false,
                reverse: false,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            });
        }
        let inst = ir::Instrument {
            name: "BigOrch".into(),
            samples: vec![ir::Sample {
                name: "s0".into(),
                file: pcm_path.clone(),
                offset: 0,
                len: Some(256),
                channels: 1,
                frames: 128,
                rate: 48_000,
                keystream: None,
                raw: Some(ir::RawPcm::I16Le),
            }],
            groups,
            ..ir::Instrument::DEFAULT
        };
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 128);
        rack.load_ir(0, inst, None).unwrap();
        let _ = std::fs::remove_file(&pcm_path);
        for _ in 0..2 {
            rack.tick();
            audio.process(128, &[]);
        }
        rack.tick();

        let browser = Browser::open(None, None);
        let (mut snap, mut app, mut shown, mine) = (
            Snapshot::default(),
            App::default(),
            Shown::default(),
            Mine::default(),
        );
        assert!(snap.refresh(&rack, &browser, Vec::new()));
        let first_arc = snap.parts[0]
            .editor
            .1
            .as_ref()
            .expect("editor snapshot built once")
            .clone();
        assert_eq!(first_arc.zones.len(), ZONES);
        for (g, &want) in expected_counts.iter().enumerate() {
            assert_eq!(
                first_arc.groups[g].zone_count, want,
                "O(Z) histogram group {g} must match brute-force oracle"
            );
        }

        // Second refresh with unchanged revision must reuse exact Arc and return false.
        let changed_again = snap.refresh(&rack, &browser, Vec::new());
        assert!(
            !changed_again,
            "unchanged tick must not flag Snapshot changed"
        );
        let second_arc = snap.parts[0].editor.1.as_ref().expect("reused arc");
        assert!(
            Arc::ptr_eq(&first_arc, second_arc),
            "unchanged tick must reuse Arc<EditorSnapshot> with 0 rebuilds"
        );

        // On Interface tab, fill() must not clone all ZONES into Part.editor.
        snap.fill(&mut app, &mut shown, &mine);
        assert!(
            app.parts[0].editor.is_none(),
            "Part.editor must stay None while on Interface tab"
        );

        // Switching to Editor tab lazily populates Part.editor on the next fill().
        app.parts[0].tab = app::PartTab::Editor;
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(
            app.parts[0]
                .editor
                .as_ref()
                .expect("populated on Editor tab")
                .zones
                .len(),
            ZONES
        );
    }

    #[test]
    fn shown_hash_quantizes_meters_and_cover_thumb_caps_dimensions() {
        let mut snap = Snapshot {
            perf_profiling: false,
            ..Snapshot::default()
        };
        let h0 = snap.shown_hash();

        // Incrementing perf.blocks with profiling off must not change shown_hash.
        snap.stats.perf.blocks = 999;
        assert_eq!(snap.shown_hash(), h0);

        // Sub-audible meter noise (-80 dB = 1e-4) must quantize to the same 0 bin as silence.
        snap.level = 1e-4;
        assert_eq!(snap.shown_hash(), h0);

        // Audible signal (-6 dB = 0.5) must change shown_hash.
        snap.level = 0.5;
        assert_ne!(snap.shown_hash(), h0);

        // Cover thumbnail downscales oversized artwork to <= 512 px and skips small artwork.
        let big =
            kontra_ui::pictures::Image::rgba(2048, 1024, vec![128u8; 2048 * 1024 * 4]).unwrap();
        let thumb = cover_thumb(&big).expect("2048x1024 must downscale");
        assert!(thumb.width <= COVER_MAX_SIDE && thumb.height <= COVER_MAX_SIDE);
        assert_eq!((thumb.width, thumb.height), (512, 256));

        let small = kontra_ui::pictures::Image::rgba(320, 180, vec![128u8; 320 * 180 * 4]).unwrap();
        assert!(cover_thumb(&small).is_none());
    }

    #[test]
    fn fill_with_skips_unchanged_snapshot_and_still_enables_idle_hover_skip() {
        use morf::host::View as _;

        // 1. Snapshot::fill_with() returns true on first/changed frame, false on identical frames.
        let mut snap = Snapshot {
            parts: vec![Arc::new(PartView {
                slot: 0,
                generation: 1,
                revision: 1,
                name: "Test".into(),
                library: "Lib".into(),
                ..PartView::default()
            })],
            report: Arc::new(vec!["line 1".into()]),
            snapshot_seq: 1,
            ..Snapshot::default()
        };
        let (mut app, mut shown, mine) = (App::default(), Shown::default(), Mine::default());
        assert!(
            snap.fill_with(&mut app, &mut shown, &mine, &[], None),
            "initial fill_with must populate app"
        );
        assert!(
            !snap.fill_with(&mut app, &mut shown, &mine, &[], None),
            "unchanged subsequent fill_with must hit fast-path without rebuilding"
        );
        snap.report(vec!["line 2".into()]);
        assert!(
            snap.fill_with(&mut app, &mut shown, &mine, &[], None),
            "new report line must bump snapshot_seq and trigger fill_with"
        );

        Arc::make_mut(&mut snap.parts[0]).sounds.0 = 1;
        assert!(
            snap.fill_with(&mut app, &mut shown, &mine, &[], None),
            "sounds revision bump must invalidate shown_hash and trigger fill_with"
        );
        snap.perf_profiling = true;
        assert!(
            snap.fill_with(&mut app, &mut shown, &mine, &[], None),
            "perf_profiling toggle must invalidate shown_hash and trigger fill_with"
        );

        // 2. When open & idle, `still()` stays false (preserving tooltips/cursors/card hover),
        //    while `hover_only_on_target_change()` returns true to skip intra-widget churn,
        //    and drops to false for open menus or hover-reactive faces.
        let params = Arc::new(KontraParams::new());
        params.shared.shown.store(true, Ordering::Release);
        let store: Arc<dyn moose::params::Params> = Arc::clone(&params) as _;
        let ctx = PluginContext::from_closures(
            moose::core::editor::ClosureBridge {
                begin_edit: Box::new(|_| {}),
                set_param: Box::new(|_, _| {}),
                end_edit: Box::new(|_| {}),
                request_resize: Box::new(|_, _| false),
                get_param: Box::new(|_| 0.),
                get_param_plain: Box::new(|_| 0.),
                format_param: Box::new(|_| String::new()),
                get_meter: Box::new(|_| 0.),
                get_state: Box::new(Vec::new),
                set_state: Box::new(|_| {}),
                transport: Box::new(|| None),
            },
            store,
        );
        let zoom = Arc::new(AtomicU32::new(100));
        let mut view = KontraView::new(&params, ctx, Arc::clone(&zoom));
        assert_eq!(view.host_bounds(), Some(morf::HostBounds::new(SIZE, MIN)));
        assert_eq!(view.user_scale_override(), Some(1.0));
        zoom.store(150, Ordering::Release);
        assert_eq!(view.user_scale_override(), Some(1.5));
        zoom.store(100, Ordering::Release);

        // Settings gives back what it changed, and nothing before it was ever open.
        view.kept.app.midi_thru = true;
        assert!(view.absorb_dialog().is_empty());
        assert!(view.kept.app.midi_thru);
        view.surfaces.pages().open = true;
        assert!(view.absorb_dialog().is_empty());
        assert!(!view.kept.app.midi_thru);

        let ui = kontra_ui::ui();
        assert!(
            !view.still(&ui),
            "open KontraView must keep still() == false so tooltips/cursors/card hover stay alive"
        );
        assert!(
            view.hover_only_on_target_change(&ui),
            "open idle KontraView must enable MORF target-change hover gating"
        );
        view.kept.app.view.menu = Some("part-0-preset".into());
        assert!(
            !view.hover_only_on_target_change(&ui),
            "open popup menu must disable target-change hover gating"
        );
        view.kept.app.view.menu = None;
        assert!(view.hover_only_on_target_change(&ui));

        // Open face with an alpha-hit drum widget needs hover -> still() returns false.
        let mut tree = Interface::default();
        let mut drum = kontra_ui_model::Widget::new(
            "drum",
            kontra_ui_model::PageRef(0),
            kontra_ui_model::Rect::new(0, 0, 50, 50),
            kontra_ui_model::Kind::Button { momentary: true },
        );
        drum.images.push(
            kontra_ui_model::ImageUse::new(
                kontra_ui_model::AssetRef(0),
                kontra_ui_model::Role::Background,
            )
            .with_hit_shape(kontra_ui_model::HitShape::Alpha { threshold: 10 }),
        );
        tree.widgets.push(drum);
        assert!(face_needs_hover(&tree));
        view.kept.app.parts.push(Part {
            open: true,
            tab: app::PartTab::Interface,
            face: Some(app::Face {
                tree,
                pictures: Pictures::new(Box::new(|_| None)),
                gesture: Default::default(),
                meters: Default::default(),
            }),
            ..Part::default()
        });
        assert!(
            !view.hover_only_on_target_change(&ui),
            "open alpha-hit face must disable target-change hover gating so live drum hover works"
        );
    }

    #[test]
    fn kontra_editor_forwards_timer_idle_and_host_lifecycle_methods_to_inner() {
        #[derive(Default)]
        struct SpyEditor {
            open: bool,
            timers: usize,
            idles: usize,
            fds: usize,
            state_changes: usize,
            floating_x11_opens: usize,
            floating_wayland_opens: usize,
            floating_title: Option<String>,
            wayland_sync: Option<bool>,
            wayland_transient: Option<String>,
            wayland_token: Option<String>,
            uses_system_scale: Option<bool>,
            screenshots: usize,
        }

        impl Editor for SpyEditor {
            fn has_ui(&self) -> bool {
                false
            }
            fn size(&self) -> (u32, u32) {
                (900, 600)
            }
            fn open(&mut self, _parent: RawWindowHandle, _context: PluginContext) {
                self.open = true;
            }
            fn is_open(&self) -> bool {
                self.open
            }
            fn supports_floating_x11(&self) -> bool {
                true
            }
            fn open_floating_x11(
                &mut self,
                _context: PluginContext,
                title: &str,
                _closed: Arc<dyn Fn() + Send + Sync>,
            ) -> bool {
                self.open = true;
                self.floating_x11_opens += 1;
                self.floating_title = Some(title.to_owned());
                true
            }
            fn supports_floating_wayland(&self) -> bool {
                true
            }
            fn open_floating_wayland(
                &mut self,
                _context: PluginContext,
                title: &str,
                _closed: Arc<dyn Fn() + Send + Sync>,
            ) -> bool {
                self.open = true;
                self.floating_wayland_opens += 1;
                self.floating_title = Some(title.to_owned());
                true
            }
            fn set_floating_title(&mut self, title: &str) {
                self.floating_title = Some(title.to_owned());
            }
            fn supports_wayland_embedding(&self) -> bool {
                true
            }
            #[cfg(unix)]
            fn event_fd(&self) -> Option<std::os::fd::RawFd> {
                Some(42)
            }
            fn on_fd(&mut self) {
                self.fds += 1;
            }
            fn wants_write(&self) -> bool {
                true
            }
            fn set_wayland_sync(&mut self, sync: bool) {
                self.wayland_sync = Some(sync);
            }
            fn set_wayland_transient(&mut self, handle: &str) -> bool {
                self.wayland_transient = Some(handle.to_owned());
                true
            }
            fn set_wayland_activation_token(&mut self, token: &str) -> bool {
                self.wayland_token = Some(token.to_owned());
                true
            }
            fn on_timer(&mut self) {
                self.timers += 1;
            }
            fn close(&mut self) {
                self.open = false;
            }
            fn idle(&mut self) {
                self.idles += 1;
            }
            fn can_resize(&self) -> bool {
                true
            }
            fn can_maximize(&self) -> bool {
                true
            }
            fn min_size(&self) -> (u32, u32) {
                MIN
            }
            fn max_size(&self) -> (u32, u32) {
                (2400, 1600)
            }
            fn size_increment(&self) -> Option<(u32, u32)> {
                Some((8, 8))
            }
            fn aspect_ratio(&self) -> Option<(u32, u32)> {
                Some((16, 10))
            }
            fn prefers_pow2(&self) -> bool {
                true
            }
            fn window_scale(&self) -> Option<f64> {
                Some(1.5)
            }
            fn set_uses_system_scale(&mut self, yes: bool) {
                self.uses_system_scale = Some(yes);
            }
            fn state_changed(&mut self) {
                self.state_changes += 1;
            }
            fn param_at(&self, x: i32, y: i32) -> Option<u32> {
                Some((x as u32) + (y as u32))
            }
            fn screenshot(&mut self, _params: Arc<dyn Params>) -> Option<(Vec<u8>, u32, u32)> {
                self.screenshots += 1;
                Some((vec![255, 0, 0, 255], 1, 1))
            }
        }

        let params = Arc::new(KontraParams::new());
        let store: Arc<dyn Params> = Arc::clone(&params) as _;
        let test_ctx = || {
            PluginContext::from_closures(
                moose::core::editor::ClosureBridge {
                    begin_edit: Box::new(|_| {}),
                    set_param: Box::new(|_, _| {}),
                    end_edit: Box::new(|_| {}),
                    request_resize: Box::new(|_, _| false),
                    get_param: Box::new(|_| 0.),
                    get_param_plain: Box::new(|_| 0.),
                    format_param: Box::new(|_| String::new()),
                    get_meter: Box::new(|_| 0.),
                    get_state: Box::new(Vec::new),
                    set_state: Box::new(|_| {}),
                    transport: Box::new(|| None),
                },
                Arc::clone(&store),
            )
        };

        let mut editor = KontraEditor {
            inner: SpyEditor::default(),
            params: Arc::clone(&params),
            last_progress: None,
        };
        {
            let dyn_ed: &mut dyn Editor = &mut editor;
            assert!(!dyn_ed.has_ui());
            assert_eq!(dyn_ed.size(), (900, 600));
            assert!(dyn_ed.can_resize());
            assert!(dyn_ed.can_maximize());
            assert_eq!(dyn_ed.min_size(), MIN);
            dyn_ed.open(RawWindowHandle::Win32(std::ptr::null_mut()), test_ctx());
            assert!(dyn_ed.is_open());
            dyn_ed.close();
            assert_eq!(dyn_ed.max_size(), (2400, 1600));
            assert_eq!(dyn_ed.size_increment(), Some((8, 8)));
            assert_eq!(dyn_ed.aspect_ratio(), Some((16, 10)));
            assert!(dyn_ed.prefers_pow2());
            assert_eq!(dyn_ed.window_scale(), Some(1.5));
            dyn_ed.set_uses_system_scale(true);
            assert!(dyn_ed.supports_floating_x11());
            assert!(dyn_ed.open_floating_x11(test_ctx(), "x11-title", Arc::new(|| {})));
            assert!(dyn_ed.supports_floating_wayland());
            assert!(dyn_ed.open_floating_wayland(test_ctx(), "wl-title", Arc::new(|| {})));
            dyn_ed.set_floating_title("updated-title");
            assert!(dyn_ed.supports_wayland_embedding());
            #[cfg(unix)]
            assert_eq!(dyn_ed.event_fd(), Some(42));
            dyn_ed.on_fd();
            assert!(dyn_ed.wants_write());
            dyn_ed.set_wayland_sync(true);
            assert!(dyn_ed.set_wayland_transient("transient-handle"));
            assert!(dyn_ed.set_wayland_activation_token("activation-token"));
            dyn_ed.on_timer();
            dyn_ed.on_timer();
            dyn_ed.idle();
            dyn_ed.state_changed();
            assert_eq!(dyn_ed.param_at(10, 20), Some(30));
            assert_eq!(
                dyn_ed.screenshot(Arc::clone(&store)),
                Some((vec![255, 0, 0, 255], 1, 1))
            );
            dyn_ed.close();
        }

        assert_eq!(
            editor.inner.timers, 2,
            "KontraEditor must forward on_timer()"
        );
        assert_eq!(editor.inner.idles, 1, "KontraEditor must forward idle()");
        assert_eq!(editor.inner.fds, 1, "KontraEditor must forward on_fd()");
        assert_eq!(editor.inner.state_changes, 1);
        assert_eq!(editor.inner.floating_x11_opens, 1);
        assert_eq!(editor.inner.floating_wayland_opens, 1);
        assert_eq!(
            editor.inner.floating_title.as_deref(),
            Some("updated-title")
        );
        assert_eq!(editor.inner.wayland_sync, Some(true));
        assert_eq!(
            editor.inner.wayland_transient.as_deref(),
            Some("transient-handle")
        );
        assert_eq!(
            editor.inner.wayland_token.as_deref(),
            Some("activation-token")
        );
        assert_eq!(editor.inner.uses_system_scale, Some(true));
        assert_eq!(editor.inner.screenshots, 1);
        assert!(!editor.inner.open);
    }

    #[test]
    fn host_bounds_for_scale_preserves_min_and_scales_default() {
        let b100 = host_bounds_for_scale(100);
        assert_eq!(b100.default, SIZE);
        assert_eq!(b100.min, MIN);

        let b150 = host_bounds_for_scale(150);
        assert_eq!(b150.default, (SIZE.0 * 150 / 100, SIZE.1 * 150 / 100));
        assert_eq!(b150.min, MIN);

        // Invalid scale falls back to 100 %.
        assert_eq!(host_bounds_for_scale(0).default, SIZE);
    }

    #[test]
    fn close_returns_promptly_while_rack_is_held_and_no_task_spawner_exists() {
        #[derive(Default)]
        struct MinimalEditor {
            open: bool,
        }
        impl Editor for MinimalEditor {
            fn has_ui(&self) -> bool {
                false
            }
            fn size(&self) -> (u32, u32) {
                (640, 480)
            }
            fn open(&mut self, _parent: RawWindowHandle, _context: PluginContext) {
                self.open = true;
            }
            fn is_open(&self) -> bool {
                self.open
            }
            fn close(&mut self) {
                self.open = false;
            }
        }

        let params = Arc::new(KontraParams::new());
        // No task spawner installed (`has_tasks == false`), plus pending work that
        // previously caused `kontra-editor-poll` to invoke `crate::Tick.run(&params)`
        // synchronously and stall `KontraEditor::close()` on `thread.join()`.
        let _rack_guard = lock(&params.shared.rack);
        params.shared.request(Request::Notice("pending".into()));
        assert!(!params.shared.has_tasks.load(Ordering::Acquire));

        let store: Arc<dyn Params> = Arc::clone(&params) as _;
        let ctx = PluginContext::from_closures(
            moose::core::editor::ClosureBridge {
                begin_edit: Box::new(|_| {}),
                set_param: Box::new(|_, _| {}),
                end_edit: Box::new(|_| {}),
                request_resize: Box::new(|_, _| false),
                get_param: Box::new(|_| 0.),
                get_param_plain: Box::new(|_| 0.),
                format_param: Box::new(|_| String::new()),
                get_meter: Box::new(|_| 0.),
                get_state: Box::new(Vec::new),
                set_state: Box::new(|_| {}),
                transport: Box::new(|| None),
            },
            store,
        );
        let mut editor = KontraEditor {
            inner: MinimalEditor::default(),
            params: Arc::clone(&params),
            last_progress: None,
        };
        editor.open(RawWindowHandle::Win32(std::ptr::null_mut()), ctx);
        editor.on_timer();

        let t0 = Instant::now();
        editor.close();
        let elapsed = t0.elapsed();
        assert!(
            elapsed < Duration::from_millis(200),
            "KontraEditor::close stalled for {elapsed:?} while rack was held"
        );
        assert!(!editor.inner.open);
        assert!(
            params.shared.pending_tick.load(Ordering::Acquire),
            "suspended-work pump must latch pending_tick instead of running Tick synchronously"
        );
    }

    #[test]
    fn part_view_incremental_patches_keep_tree_uncloned_and_classify_structural_vs_value() {
        use kontra_host::view::{TreePatch, WidgetPatch};
        use kontra_ui_model::{Kind, Page, PageRef, Rect, Size, Value, Widget, WidgetRef};

        let mut base = Interface::default();
        base.pages.push(Page {
            size: Size {
                width: 300.,
                height: 200.,
            },
            ..Default::default()
        });
        let mut panel = Widget::new("panel", PageRef(0), Rect::new(0, 0, 200, 200), Kind::Panel);
        panel.hidden = true;
        base.widgets.push(panel);
        let mut hover_child = Widget::new(
            "child_hover",
            PageRef(0),
            Rect::new(10, 10, 40, 20),
            Kind::Button { momentary: false },
        );
        hover_child.parent = Some(WidgetRef(0));
        hover_child.highlight_boost = 24;
        base.widgets.push(hover_child);
        let mut knob = Widget::new(
            "cutoff",
            PageRef(0),
            Rect::new(60, 10, 40, 40),
            Kind::Knob {
                range: kontra_ui_model::Range {
                    min: 0.,
                    max: 100.,
                    default: 0.,
                    step: Some(1.),
                },
                display: Default::default(),
            },
        );
        knob.value = Some(Value::Real(10.));
        base.widgets.push(knob);

        // `face_needs_hover` must ignore hover-reactive children inside hidden parents.
        assert!(
            !face_needs_hover(&base),
            "hidden parent panel's hover-reactive child must not force hover wakeups"
        );

        let base_arc = Arc::new(base.clone());
        let mut pv = PartView {
            slot: 0,
            generation: 1,
            tree: Some(Arc::clone(&base_arc)),
            tree_revision: 1,
            revision: 1,
            ..PartView::default()
        };

        // Append 70 value-only incremental patches (exceeding MAX_SNAPSHOT_PATCHES = 64).
        let mut live_tree = base.clone();
        for step in 1u64..=70 {
            let mut updated = base.widgets[2].clone();
            updated.value = Some(Value::Real(10. + step as f64));
            let patch = Arc::new(TreePatch {
                from_revision: step,
                to_revision: step + 1,
                page: None,
                paint_order: None,
                keys: None,
                assets: Vec::new(),
                styles: Vec::new(),
                widgets: WidgetPatch::InPlace(vec![(2, updated)]),
            });
            pv.patches.push(patch);
            pv.revision = step + 1;
            if step <= 64 {
                assert!(
                    Arc::ptr_eq(pv.tree.as_ref().unwrap(), &base_arc),
                    "incremental patches up to window limit must not clone base Interface"
                );
            }
            let upd = pv.update_tree(&mut live_tree, step, &mut Vec::new());
            assert_eq!(
                upd,
                TreeUpdate {
                    changed: true,
                    structural: false
                }
            );
        }
        assert_eq!(
            pv.widget_at(2).and_then(|w| w.value),
            Some(Value::Real(80.)),
            "widget_at must read latest uncompacted patch"
        );
        assert_eq!(
            pv.full_resolved().unwrap().widgets[2].value,
            Some(Value::Real(80.)),
            "full_resolved must replay uncompacted patches above tree_revision"
        );

        // Compaction folds older patches into `tree` outside the lock while keeping 16 trailing patches.
        pv.compact_tree();
        assert_eq!(pv.patches.len(), KEEP_TRAILING_PATCHES);
        assert_eq!(pv.tree_revision, 71 - KEEP_TRAILING_PATCHES as u64);
        assert_eq!(
            pv.widget_at(2).and_then(|w| w.value),
            Some(Value::Real(80.))
        );

        // A visibility flip must classify as structural so PageIndex rebuilds.
        let mut shown_panel = base.widgets[0].clone();
        shown_panel.hidden = false;
        pv.patches.push(Arc::new(TreePatch {
            from_revision: 71,
            to_revision: 72,
            page: None,
            paint_order: None,
            keys: None,
            assets: Vec::new(),
            styles: Vec::new(),
            widgets: WidgetPatch::InPlace(vec![(0, shown_panel)]),
        }));
        pv.revision = 72;
        let upd = pv.update_tree(&mut live_tree, 71, &mut Vec::new());
        assert_eq!(
            upd,
            TreeUpdate {
                changed: true,
                structural: true
            }
        );
        assert!(face_needs_hover(&live_tree));

        // Grid-placed / auto-sized widget receiving a raw (pre-resolve) value-only
        // patch must compare post-resolve and stay `structural: false`.
        let mut grid_widget = kontra_ui_model::Widget::new(
            "grid_knob",
            PageRef(0),
            kontra_ui_model::Rect::default(),
            kontra_ui_model::Kind::Knob {
                range: kontra_ui_model::Range {
                    min: 0.,
                    max: 100.,
                    default: 50.,
                    ..Default::default()
                },
                display: Default::default(),
            },
        );
        grid_widget.placement = kontra_ui_model::Placement::Grid { column: 2, row: 3 };
        grid_widget.auto_size = true;
        grid_widget.value = Some(Value::Real(25.));
        let mut grid_base = base.clone();
        grid_base.widgets.push(grid_widget.clone());
        let mut grid_resolved = grid_base.clone();
        let grid_len = grid_resolved.widgets.len();
        layout::resolve(&mut grid_resolved, 0..grid_len);
        let mut pv_grid = pv.clone();
        pv_grid.tree = Some(Arc::new(grid_base));
        pv_grid.tree_revision = 1;
        pv_grid.revision = 1;
        pv_grid.patches.clear();

        let mut grid_value_patch = grid_widget.clone();
        grid_value_patch.value = Some(Value::Real(75.));
        pv_grid.patches.push(Arc::new(TreePatch {
            from_revision: 1,
            to_revision: 2,
            page: None,
            paint_order: None,
            keys: None,
            assets: Vec::new(),
            styles: Vec::new(),
            widgets: WidgetPatch::InPlace(vec![(3, grid_value_patch)]),
        }));
        pv_grid.revision = 2;
        assert_eq!(
            pv_grid.update_tree(&mut grid_resolved, 1, &mut Vec::new()),
            TreeUpdate {
                changed: true,
                structural: false
            },
            "post-resolve comparison must not flag grid/auto-sized value edits as structural"
        );

        // A picture-only label paints behind its neighbours; words lift it.
        let mut label = kontra_ui_model::Widget::new(
            "label",
            kontra_ui_model::PageRef(0),
            kontra_ui_model::Rect::new(0, 0, 9, 9),
            kontra_ui_model::Kind::Label,
        );
        let wordless = label.clone();
        label.text = "a".into();
        assert!(!widgets_structurally_same(&wordless, &label));
        let named = label.clone();
        label.text = "b".into();
        assert!(widgets_structurally_same(&named, &label));

        // Flipping `enabled` or `intercepts_mouse` must classify as structural.
        let mut disabled = grid_widget.clone();
        disabled.enabled = false;
        pv_grid.patches.push(Arc::new(TreePatch {
            from_revision: 2,
            to_revision: 3,
            page: None,
            paint_order: None,
            keys: None,
            assets: Vec::new(),
            styles: Vec::new(),
            widgets: WidgetPatch::InPlace(vec![(3, disabled.clone())]),
        }));
        pv_grid.revision = 3;
        assert_eq!(
            pv_grid.update_tree(&mut grid_resolved, 2, &mut Vec::new()),
            TreeUpdate {
                changed: true,
                structural: true
            }
        );

        let mut pass_through = disabled;
        pass_through.intercepts_mouse = false;
        pv_grid.patches.push(Arc::new(TreePatch {
            from_revision: 3,
            to_revision: 4,
            page: None,
            paint_order: None,
            keys: None,
            assets: Vec::new(),
            styles: Vec::new(),
            widgets: WidgetPatch::InPlace(vec![(3, pass_through)]),
        }));
        pv_grid.revision = 4;
        assert_eq!(
            pv_grid.update_tree(&mut grid_resolved, 3, &mut Vec::new()),
            TreeUpdate {
                changed: true,
                structural: true
            }
        );
    }

    fn make_test_view(zoom_pct: u32) -> (Arc<KontraParams>, Arc<AtomicU32>, KontraView) {
        let params = Arc::new(KontraParams::new());
        let store: Arc<dyn Params> = Arc::clone(&params) as _;
        let ctx = PluginContext::from_closures(
            moose::core::editor::ClosureBridge {
                begin_edit: Box::new(|_| {}),
                set_param: Box::new(|_, _| {}),
                end_edit: Box::new(|_| {}),
                request_resize: Box::new(|_, _| false),
                get_param: Box::new(|_| 0.),
                get_param_plain: Box::new(|_| 0.),
                format_param: Box::new(|_| String::new()),
                get_meter: Box::new(|_| 0.),
                get_state: Box::new(Vec::new),
                set_state: Box::new(|_| {}),
                transport: Box::new(|| None),
            },
            store,
        );
        let zoom = Arc::new(AtomicU32::new(zoom_pct));
        let view = KontraView::new(&params, ctx, Arc::clone(&zoom));
        (params, zoom, view)
    }

    #[test]
    fn claims_key_claims_editor_shortcuts_and_passes_idle_space_to_daw() {
        use morf::host::View as _;

        let (_params, _zoom, mut view) = make_test_view(100);
        let plain = morf::Mods::default();
        let ctrl = morf::Mods {
            ctrl: true,
            ..morf::Mods::default()
        };
        let ctrl_shift = morf::Mods {
            ctrl: true,
            shift: true,
            ..morf::Mods::default()
        };

        // Editor shortcuts must be claimed.
        assert!(view.claims_key(&morf::Key::Escape, plain));
        assert!(view.claims_key(&morf::Key::Char('z'), ctrl));
        assert!(view.claims_key(&morf::Key::Char('z'), ctrl_shift));
        assert!(view.claims_key(&morf::Key::Char('y'), ctrl));
        assert!(view.claims_key(&morf::Key::Delete, plain));
        assert!(view.claims_key(&morf::Key::Backspace, plain));
        assert!(view.claims_key(&morf::Key::Up, plain));
        assert!(view.claims_key(&morf::Key::Down, plain));
        assert!(view.claims_key(&morf::Key::Left, plain));
        assert!(view.claims_key(&morf::Key::Right, plain));

        // Idle Spacebar MUST pass through to DAW transport.
        assert!(
            !view.claims_key(&morf::Key::Space, plain),
            "idle Spacebar must pass through to DAW transport"
        );
        assert!(
            !view.claims_key(&morf::Key::Char('a'), plain),
            "unfocused plain letter must not be stolen from DAW"
        );

        // Focused text input claims Space and printable characters.
        view.text_focused = true;
        assert!(view.claims_key(&morf::Key::Space, plain));
        assert!(view.claims_key(&morf::Key::Char('a'), plain));
    }

    #[test]
    fn on_close_requested_vetoes_when_standalone_dirty_and_allows_when_clean_or_confirmed() {
        use morf::host::View as _;

        let (params, _zoom, mut view) = make_test_view(100);

        // Clean standalone allows close immediately.
        params.shared.standalone.store(true, Ordering::Release);
        assert!(
            view.on_close_requested(),
            "clean standalone editor must allow close"
        );

        // Dirty patch (`part.modified = true`) vetoes close and arms confirmation prompt.
        view.kept.app.parts.push(Part {
            name: "Piano".into(),
            modified: true,
            ..Part::default()
        });
        assert!(
            !view.on_close_requested(),
            "dirty standalone patch must veto close"
        );
        assert!(view.confirm_close, "veto must show confirmation sheet");

        // Live Editor delta edits also count as dirty.
        view.kept.app.parts[0].modified = false;
        view.kept.app.parts[0].editor = Some(kontra_protocol::edit::EditorSnapshot {
            delta_count: 1,
            ..Default::default()
        });
        view.confirm_close = false;
        assert!(
            !view.on_close_requested(),
            "standalone Editor delta edits must veto close"
        );

        // Once SaveDelta persists the delta (`delta_saved = true`) and clears `modified`,
        // standalone close is allowed again without prompting.
        view.kept.app.parts[0].editor = Some(kontra_protocol::edit::EditorSnapshot {
            delta_count: 1,
            delta_saved: true,
            ..Default::default()
        });
        view.confirm_close = false;
        assert!(
            view.on_close_requested(),
            "saved delta overlay must clear standalone close prompt"
        );

        // Re-dirtying (another edit after SaveDelta) vetoes close again until confirmed.
        view.kept.app.parts[0].editor = Some(kontra_protocol::edit::EditorSnapshot {
            delta_count: 2,
            delta_saved: false,
            ..Default::default()
        });
        view.confirm_close = false;
        assert!(
            !view.on_close_requested(),
            "new unsaved edit after SaveDelta must veto close again"
        );

        // Confirming discard allows close.
        view.close_confirmed = true;
        assert!(
            view.on_close_requested(),
            "confirmed discard must allow close"
        );

        // DAW plugin mode (`standalone == false`) never vetoes GUI window close.
        view.close_confirmed = false;
        view.confirm_close = false;
        params.shared.standalone.store(false, Ordering::Release);
        assert!(
            view.on_close_requested(),
            "DAW plugin window close must not be vetoed"
        );
    }

    #[test]
    fn scaled_min_clamps_within_1080p_and_host_bounds_uses_active_scale() {
        use morf::host::View as _;

        let min_200 = scaled_min(200);
        assert!(
            min_200.1 < 1080 && min_200.0 <= MAX_SCALED_MIN.0 && min_200.1 <= MAX_SCALED_MIN.1,
            "scaled_min(200) must clamp within 1080p work area, got {min_200:?}"
        );
        assert_eq!(scaled_min_for(SINGLE_MIN, 100), SINGLE_MIN);
        assert!(
            scaled_min_for(SINGLE_MIN, 200).1 < 1080,
            "single-kit 200% min must fit within 1080p"
        );

        let (_params, zoom, view) = make_test_view(150);
        assert_eq!(
            view.host_bounds(),
            Some(host_bounds_for_scale(150)),
            "KontraView::host_bounds must use active scale pct"
        );
        zoom.store(125, Ordering::Release);
        assert_eq!(view.host_bounds(), Some(host_bounds_for_scale(125)));
    }

    #[test]
    fn idle_view_sits_at_zero_hz_and_absorb_dialog_only_dirties_on_real_changes() {
        use morf::host::View as _;

        let (params, _zoom, mut view) = make_test_view(100);
        // Idle open view must not spin `wants_frame()` or `changed()`.
        params.shared.dirty.store(false, Ordering::Release);
        assert!(!view.wants_frame(), "idle view must sit at 0 Hz");
        assert!(
            !view.changed(),
            "idle view must not report spurious changes"
        );
        let mut ui = kontra_ui::ui();
        view.after_frame(&mut ui);
        assert!(view.gate.is_resting(), "idle view must rest EditorGate");

        // Active scan requests frames only while scanning, then returns to 0 Hz.
        params.shared.scanning.store(true, Ordering::Release);
        assert!(view.wants_frame());
        params.shared.scanning.store(false, Ordering::Release);
        assert!(!view.wants_frame());

        // `absorb_dialog()` must NOT mark `look_dirty` on unchanged frames while open.
        view.look_dirty = false;
        {
            let mut dialog = view.surfaces.pages();
            dialog.open = true;
            dialog.app.view.face_scale = view.kept.app.view.face_scale;
            dialog.app.view.face_look = view.kept.app.view.face_look;
            dialog.app.midi_thru = view.kept.app.midi_thru;
            dialog.app.next_channel = view.kept.app.next_channel;
            dialog.app.own_output = view.kept.app.own_output;
        }
        let _ = view.absorb_dialog();
        assert!(
            !view.look_dirty,
            "unchanged open ShellWindows must not set look_dirty every frame"
        );
        {
            let mut dialog = view.surfaces.pages();
            dialog.app.midi_thru = !view.kept.app.midi_thru;
        }
        let _ = view.absorb_dialog();
        assert!(
            view.look_dirty,
            "actual Settings change must set look_dirty"
        );
    }

    #[test]
    fn open_retains_parent_handle_after_inner_pre_close_and_clears_on_close() {
        struct PreClosingEditor {
            params: Arc<KontraParams>,
            open: bool,
            allow_open: bool,
        }
        impl Editor for PreClosingEditor {
            fn has_ui(&self) -> bool {
                false
            }
            fn size(&self) -> (u32, u32) {
                SIZE
            }
            fn open(&mut self, _parent: RawWindowHandle, _context: PluginContext) {
                // Mirror `PluginEditor::open`, which closes any prior session
                // (running `on_close`) before opening the new window.
                self.close();
                self.open = self.allow_open;
            }
            fn close(&mut self) {
                self.open = false;
                self.params.shared.folder.set_x11_parent(None);
                self.params.shared.folder.set_owner(None);
            }
            fn is_open(&self) -> bool {
                self.open
            }
        }

        let params = Arc::new(KontraParams::new());
        let store: Arc<dyn Params> = Arc::clone(&params) as _;
        let test_ctx = || {
            PluginContext::from_closures(
                moose::core::editor::ClosureBridge {
                    begin_edit: Box::new(|_| {}),
                    set_param: Box::new(|_, _| {}),
                    end_edit: Box::new(|_| {}),
                    request_resize: Box::new(|_, _| false),
                    get_param: Box::new(|_| 0.),
                    get_param_plain: Box::new(|_| 0.),
                    format_param: Box::new(|_| String::new()),
                    get_meter: Box::new(|_| 0.),
                    get_state: Box::new(Vec::new),
                    set_state: Box::new(|_| {}),
                    transport: Box::new(|| None),
                },
                Arc::clone(&store),
            )
        };

        let mut editor = KontraEditor {
            inner: PreClosingEditor {
                params: Arc::clone(&params),
                open: false,
                allow_open: true,
            },
            params: Arc::clone(&params),
            last_progress: None,
        };

        // Win32 HWND survives `inner.open`'s pre-close and clears on `close`.
        let fake_hwnd = std::ptr::without_provenance_mut(0x1234_usize);
        editor.open(RawWindowHandle::Win32(fake_hwnd), test_ctx());
        assert_eq!(params.shared.folder.owner_for_test(), Some(0x1234));
        editor.close();
        assert_eq!(params.shared.folder.owner_for_test(), None);

        // Linux X11 window ID survives `inner.open`'s pre-close and clears on `close`.
        #[cfg(target_os = "linux")]
        {
            editor.open(RawWindowHandle::X11(0x0042_0001), test_ctx());
            assert_eq!(
                params.shared.folder.x11_parent_for_test(),
                Some(0x0042_0001)
            );
            editor.close();
            assert_eq!(params.shared.folder.x11_parent_for_test(), None);
        }

        // Failed open must not leave a dangling parent handle behind.
        editor.inner.allow_open = false;
        editor.open(RawWindowHandle::Win32(fake_hwnd), test_ctx());
        assert_eq!(params.shared.folder.owner_for_test(), None);
    }

    #[test]
    fn confirm_close_sheet_renders_discard_label_and_confirms_on_click() {
        use morf::host::View as _;

        let params = Arc::new(KontraParams::new());
        params.shared.standalone.store(true, Ordering::Release);
        let store: Arc<dyn Params> = Arc::clone(&params) as _;
        let ctx = PluginContext::from_closures(
            moose::core::editor::ClosureBridge {
                begin_edit: Box::new(|_| {}),
                set_param: Box::new(|_, _| {}),
                end_edit: Box::new(|_| {}),
                request_resize: Box::new(|_, _| false),
                get_param: Box::new(|_| 0.),
                get_param_plain: Box::new(|_| 0.),
                format_param: Box::new(|_| String::new()),
                get_meter: Box::new(|_| 0.),
                get_state: Box::new(Vec::new),
                set_state: Box::new(|_| {}),
                transport: Box::new(|| None),
            },
            store,
        );
        let mut view = KontraView::new(&params, ctx, Arc::new(AtomicU32::new(100)));
        view.kept.app.parts.push(Part {
            name: "Dirty Patch".into(),
            modified: true,
            ..Part::default()
        });
        assert!(!view.on_close_requested());
        assert!(view.confirm_close);

        let mut ui = kontra_ui::ui();
        // Frame 1: render the confirmation sheet and verify "Discard & Close" label is present
        // and the button has readable width (not an empty label-less pill).
        ui.begin_frame(
            morf::Input::default(),
            morf::Size::new(960.0, 640.0),
            1.0 / 60.0,
        );
        let el1 = view.confirm_close_sheet(&mut ui);
        let frame = ui.end_frame(el1);
        let painted = format!("{:?}", frame.scene.commands);
        assert!(
            painted.contains("Discard & Close"),
            "confirm_close_sheet must paint the visible 'Discard & Close' button label"
        );
        let rect = ui
            .rect("confirm-close-discard")
            .expect("confirm-close-discard button rect");
        assert!(
            rect.w > 60.0,
            "Discard & Close button must be wide enough for its text label, got w={}",
            rect.w
        );

        // Frame 2 + 3: press and release on "Discard & Close" -> sets close_confirmed & clears sheet.
        let center = morf::Vec2::new(rect.x + rect.w * 0.5, rect.y + rect.h * 0.5);
        for (down, pressed, released) in [
            (morf::Buttons::PRIMARY, Some(morf::Button::Primary), None),
            (morf::Buttons::default(), None, Some(morf::Button::Primary)),
        ] {
            ui.begin_frame(
                morf::Input {
                    pointer: morf::PointerInput {
                        pos: Some(center),
                        down,
                        pressed,
                        released,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                morf::Size::new(960.0, 640.0),
                1.0 / 60.0,
            );
            let el = view.confirm_close_sheet(&mut ui);
            let _ = ui.end_frame(el);
        }
        assert!(
            view.close_confirmed,
            "clicking Discard & Close must mark close_confirmed"
        );
        assert!(
            !view.confirm_close,
            "clicking Discard & Close must dismiss the confirmation sheet"
        );
        assert!(
            view.on_close_requested(),
            "subsequent close request must be allowed after confirmation"
        );
    }

    #[test]
    fn action_remove_cleans_dirty_edited_part() {
        let (mut rack, _audio) = Rack::new(
            48_000,
            kontra_host::rack::Store::new(kontra_host::rack::StoreConfig::DEFAULT).expect("store"),
            256,
        );
        rack.create_empty_instrument(0, "Dirty Synth")
            .expect("create empty instrument");
        // Apply a live Editor Mode edit and mark modified.
        let applied = rack.apply_editor_op(
            0,
            1,
            kontra_protocol::edit::EditOp::SetInstrumentMix {
                volume_db: -3.0,
                pan: 0.25,
                tune_semitones: 2.0,
            },
        );
        assert!(applied.is_some(), "live editor op must apply");
        assert!(
            rack.editor_snapshot(0).is_some_and(|s| s.delta_count > 0),
            "editor delta_count must be > 0 before removal"
        );
        assert_eq!(part_of(&Action::Remove(0)), Some(0));
        apply(
            &mut rack,
            Edit {
                slot: Some(0),
                action: Action::Remove(0),
                seq: 2,
            },
        );
        assert!(
            rack.parts()[0].is_none(),
            "Action::Remove must remove a dirty edited part cleanly"
        );
    }

    #[test]
    fn action_tune_survives_snapshot_shifts_engine_and_round_trips_saved_part() {
        let (mut rack, mut audio) = Rack::new(
            48_000,
            kontra_host::rack::Store::new(kontra_host::rack::StoreConfig::DEFAULT).expect("store"),
            256,
        );
        rack.create_empty_instrument(0, "Tunable")
            .expect("create empty instrument");
        // Install part and drain its initial EditFrame readback so `edit_spare` is ready.
        for _ in 0..2 {
            audio.process(64, &[]);
            rack.tick();
        }

        assert_eq!(part_of(&Action::Tune(0, 7.25)), Some(0));
        apply(
            &mut rack,
            Edit {
                slot: Some(0),
                action: Action::Tune(0, 7.25),
                seq: 1,
            },
        );
        audio.process(64, &[]);
        rack.tick();

        // 1. Engine & rack editor_state.instrument_mix.2 reflect the new tune.
        let p0 = rack.parts()[0].as_ref().expect("part 0");
        assert!((p0.editor_state.instrument_mix.2 - 7.25).abs() < 1e-4);
        assert!(
            (rack
                .editor_snapshot(0)
                .expect("editor snapshot")
                .instrument_tune_semitones
                - 7.25)
                .abs()
                < 1e-4
        );

        // 2. Snapshot extraction & fill_with preserve `Part::tune` (no reset to 0.0)
        //    and change the snapshot hash.
        let browser = Browser::open(None, None);
        let mut snap = Snapshot::default();
        assert!(snap.refresh(&rack, &browser, Vec::new()));
        let mut app = App::default();
        let mut shown = Shown::default();
        let mine = Mine::default();
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(app.parts.len(), 1);
        assert!(
            (app.parts[0].tune - 7.25).abs() < 1e-4,
            "Snapshot::fill_with must preserve Part::tune, got {}",
            app.parts[0].tune
        );
        let hash_at_7_25 = snap.shown_hash();

        apply(
            &mut rack,
            Edit {
                slot: Some(0),
                action: Action::Tune(0, -5.5),
                seq: 2,
            },
        );
        audio.process(64, &[]);
        rack.tick();
        assert!(snap.refresh(&rack, &browser, Vec::new()));
        assert_ne!(
            snap.shown_hash(),
            hash_at_7_25,
            "Snapshot hash must change when tune changes"
        );

        // 3. Round-trip through `Rack::save` -> JSON -> `Rack::restore`!
        let saved = rack.save();
        assert_eq!(saved.parts.len(), 1);
        assert!((saved.parts[0].tune - (-5.5)).abs() < 1e-4);
        let json = serde_json::to_string(&saved).expect("serialize Saved");
        let decoded: kontra_host::state::Saved =
            serde_json::from_str(&json).expect("deserialize Saved");
        assert!((decoded.parts[0].tune - (-5.5)).abs() < 1e-4);

        let (mut rack2, mut audio2) = Rack::new(
            48_000,
            kontra_host::rack::Store::new(kontra_host::rack::StoreConfig::DEFAULT).expect("store"),
            256,
        );
        rack2.restore(&decoded);
        for _ in 0..2 {
            audio2.process(64, &[]);
            rack2.tick();
        }
        let restored = rack2.parts()[0].as_ref().expect("restored part 0");
        assert!(
            (restored.editor_state.instrument_mix.2 - (-5.5)).abs() < 1e-4,
            "Rack::restore must restore SavedPart::tune, got {}",
            restored.editor_state.instrument_mix.2
        );
        assert!(
            (rack2
                .editor_snapshot(0)
                .expect("restored editor snapshot")
                .instrument_tune_semitones
                - (-5.5))
                .abs()
                < 1e-4,
            "restored engine instrument_tune_semitones must match SavedPart::tune"
        );
    }

    #[test]
    fn active_edit_shortcut_target_never_falls_back_to_first_open_part() {
        let ed_a = kontra_protocol::edit::EditorSnapshot {
            can_undo: true,
            can_redo: true,
            ..kontra_protocol::edit::EditorSnapshot::default()
        };
        let ed_b = kontra_protocol::edit::EditorSnapshot {
            can_undo: false,
            can_redo: true,
            ..kontra_protocol::edit::EditorSnapshot::default()
        };

        let mut app = App {
            parts: vec![
                app::Part {
                    slot: 0,
                    generation: 1,
                    open: true,
                    tab: app::PartTab::Editor,
                    editor: Some(ed_a),
                    ..app::Part::default()
                },
                app::Part {
                    slot: 1,
                    generation: 2,
                    open: true,
                    tab: app::PartTab::Editor,
                    editor: Some(ed_b),
                    ..app::Part::default()
                },
            ],
            ..App::default()
        };
        app.view.selection.workspace = app::Workspace::Edit;
        app.view.selection.select_slot(&app.parts, 1);

        // Active part B cannot undo -> Ctrl+Z MUST be a no-op (never steal part A!).
        assert_eq!(active_edit_shortcut_target(&app, false), None);
        // Active part B can redo -> Ctrl+Shift+Z targets part B (index 1).
        assert_eq!(active_edit_shortcut_target(&app, true), Some(1));
        // Switching back to Perform without part tab in Editor disables Edit undo/redo.
        app.view.selection.workspace = app::Workspace::Perform;
        app.parts[1].tab = app::PartTab::Interface;
        assert_eq!(active_edit_shortcut_target(&app, true), None);
    }

    #[test]
    fn stale_generation_and_perform_projection_without_edit_open() {
        let store =
            kontra_host::rack::Store::new(kontra_host::rack::StoreConfig::DEFAULT).expect("store");
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);
        rack.create_empty_instrument(0, "LivePad")
            .expect("create instrument");
        let _ = rack.apply_editor_op(
            0,
            1,
            kontra_protocol::edit::EditOp::AddMacro {
                name: "Brightness".into(),
                default_value: 0.65,
            },
        );
        audio.process(64, &[]);
        rack.tick();

        // Keep edit_open = false: Perform projection must still expose live macros and counts!
        rack.set_edit_open(false);
        let gen0 = rack.part_generation(0).expect("generation 0");
        let browser = Browser::open(None, None);
        let mut snap = Snapshot::default();
        snap.refresh(&rack, &browser, Vec::new());

        let (mut app, mut shown, mine) = (App::default(), Shown::default(), Mine::default());
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(app.parts.len(), 1);
        assert_eq!(app.parts[0].slot, 0);
        assert_eq!(app.parts[0].generation, gen0);
        assert!(
            app.parts[0].editor.is_none(),
            "Edit snapshot should not be hydrated in Perform"
        );
        assert_eq!(
            app.parts[0].macros.len(),
            1,
            "live macro projected without Edit"
        );
        assert_eq!(app.parts[0].macros[0].name, "Brightness");
        assert!((app.parts[0].macros[0].value - 0.65).abs() < 1e-4);

        // Stale generation check: replacing slot 0 invalidates queued commands for gen0.
        let params = Arc::new(KontraParams::new());
        params.shared.request_targeted(
            crate::Request::Ui(Edit {
                slot: Some(0),
                action: Action::Mute(0, true),
                seq: 0,
            }),
            Some(gen0),
        );
        rack.remove(0);
        rack.create_empty_instrument(0, "Replacement")
            .expect("replace instrument");
        let gen1 = rack.part_generation(0).expect("generation 1");
        assert_ne!(gen0, gen1);
        assert!(
            crate::is_stale_generation(
                &rack,
                &crate::Request::Ui(Edit {
                    slot: Some(0),
                    action: Action::Mute(0, true),
                    seq: 0,
                }),
                Some(gen0),
            ),
            "command stamped with old generation must be rejected"
        );
    }

    #[test]
    fn native_ui_actions_duplicate_velocity_midi_thru_and_articulations() {
        let store =
            kontra_host::rack::Store::new(kontra_host::rack::StoreConfig::DEFAULT).expect("store");
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);
        rack.create_empty_instrument(0, "Lead")
            .expect("create instrument");
        audio.process(64, &[]);
        rack.tick();

        let params = Arc::new(KontraParams::new());
        let mut report = Vec::new();

        // 1. Velocity override persists across snapshot refresh and changes played NoteOn velocity.
        crate::dispatch_native_ui_action(
            &params,
            &mut rack,
            Edit {
                slot: Some(0),
                action: Action::Velocity(0, 64),
                seq: 1,
            },
            &mut report,
        );
        let browser = Browser::open(None, None);
        let mut snap = Snapshot::default();
        let vel_map = crate::lock(&params.shared.part_velocity).clone();
        let art_map = crate::lock(&params.shared.part_articulations).clone();
        let mut ext = Snapshot::extract(
            &snap,
            &rack,
            rack.meters(),
            browser.generation,
            &vel_map,
            &art_map,
        );
        Snapshot::resolve_part_libraries_readonly(&mut ext, &browser);
        let be = BrowserExtract::from_browser(&snap, &browser);
        snap.apply_extract(ext, be, Vec::new(), None);

        let (mut app, mut shown, mine) = (App::default(), Shown::default(), Mine::default());
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(app.parts[0].velocity, 64);
        let ev64 = played_for_app(&Action::Note(60, true), &app).expect("note on");
        let v64 = match ev64 {
            Event::NoteOn { velocity, .. } => velocity,
            other => panic!("expected NoteOn, got {other:?}"),
        };
        assert!((v64 - (64.0 / 127.0)).abs() < 1e-5, "fixed vel 64: {v64}");

        crate::dispatch_native_ui_action(
            &params,
            &mut rack,
            Edit {
                slot: Some(0),
                action: Action::Velocity(0, 127),
                seq: 2,
            },
            &mut report,
        );
        let vel_map = crate::lock(&params.shared.part_velocity).clone();
        let mut ext = Snapshot::extract(
            &snap,
            &rack,
            rack.meters(),
            browser.generation,
            &vel_map,
            &art_map,
        );
        Snapshot::resolve_part_libraries_readonly(&mut ext, &browser);
        let be = BrowserExtract::from_browser(&snap, &browser);
        snap.apply_extract(ext, be, Vec::new(), None);
        snap.fill(&mut app, &mut shown, &mine);
        assert_eq!(app.parts[0].velocity, 127);
        let v127 = match played_for_app(&Action::Note(60, true), &app).expect("note on") {
            Event::NoteOn { velocity, .. } => velocity,
            other => panic!("expected NoteOn, got {other:?}"),
        };
        assert!((v127 - 1.0).abs() < 1e-5, "fixed vel 127: {v127}");

        // 2. Duplicate creates an independent part in the next free slot.
        crate::dispatch_native_ui_action(
            &params,
            &mut rack,
            Edit {
                slot: Some(0),
                action: Action::Duplicate(0),
                seq: 3,
            },
            &mut report,
        );
        audio.process(64, &[]);
        rack.tick();
        assert!(rack.parts()[0].is_some() && rack.parts()[1].is_some());
        // Mutating original's velocity does not mutate the duplicate.
        crate::dispatch_native_ui_action(
            &params,
            &mut rack,
            Edit {
                slot: Some(0),
                action: Action::Velocity(0, 40),
                seq: 4,
            },
            &mut report,
        );
        let vmap = crate::lock(&params.shared.part_velocity);
        assert_eq!(vmap.get(&0).map(|&(_, v)| v), Some(40));
        assert_eq!(vmap.get(&1).map(|&(_, v)| v), Some(127));
        drop(vmap);

        // 3. MIDI Thru is honestly rejected when plugin build has midi_output = false.
        report.clear();
        crate::dispatch_native_ui_action(
            &params,
            &mut rack,
            Edit {
                slot: None,
                action: Action::MidiThru(true),
                seq: 5,
            },
            &mut report,
        );
        assert!(!params.shared.midi_thru.load(Ordering::Acquire));
        assert!(
            report.iter().any(|m| m.contains("MIDI Thru")),
            "expected honest capability report: {report:?}"
        );

        // 4. Articulation resolution: playable keyswitches reorder & resolve defaults;
        //    filter-only projections stay non-editable.
        let playable_proj = kontra_host::state::PerformProjection {
            articulations: vec![
                ("Legato".into(), Some(24)),
                ("Staccato".into(), Some(25)),
                ("Pizz".into(), Some(26)),
            ],
            articulations_playable: true,
            default_articulation: 0,
            ..Default::default()
        };
        let state = crate::PartArticulationState {
            generation: 1,
            active: Some(26),
            default_key: Some(25),
            order: vec![26, 24, 25],
        };
        let (ordered, active, default) = crate::resolve_articulations(&playable_proj, Some(&state));
        assert_eq!(
            ordered,
            vec![
                ("Pizz".into(), Some(26)),
                ("Legato".into(), Some(24)),
                ("Staccato".into(), Some(25)),
            ]
        );
        assert_eq!(active, 0);
        assert_eq!(default, 2);

        let filter_only = kontra_host::state::PerformProjection {
            articulations: vec![("Group A".into(), None), ("Group B".into(), None)],
            articulations_playable: false,
            default_articulation: 0,
            ..Default::default()
        };
        let (f_ord, f_act, f_def) = crate::resolve_articulations(&filter_only, Some(&state));
        assert_eq!(f_ord, filter_only.articulations);
        assert_eq!((f_act, f_def), (0, 0));
    }

    #[test]
    fn snapshot_reuses_part_view_arc_on_idle_and_meter_only_ticks() {
        let store =
            kontra_host::rack::Store::new(kontra_host::rack::StoreConfig::DEFAULT).expect("store");
        let (mut rack, mut audio) = Rack::new(48_000, store, 256);
        rack.create_empty_instrument(0, "TestPart")
            .expect("create instrument");
        audio.process(64, &[]);
        rack.tick();

        let browser = Browser::open(None, None);
        let empty_vel = HashMap::new();
        let empty_art = HashMap::new();
        let mut snap = Snapshot::default();
        let mut ext = Snapshot::extract(
            &snap,
            &rack,
            rack.meters(),
            browser.generation,
            &empty_vel,
            &empty_art,
        );
        Snapshot::resolve_part_libraries_readonly(&mut ext, &browser);
        let be = BrowserExtract::from_browser(&snap, &browser);
        snap.apply_extract(ext, be, Vec::new(), None);
        let first_pv = Arc::clone(&snap.parts[0]);

        let (mut app, mut shown, mine) = (App::default(), Shown::default(), Mine::default());
        assert!(snap.fill_with(&mut app, &mut shown, &mine, &[], None));
        assert_eq!(app.parts.len(), 1);
        assert_eq!(app.parts[0].level[0], [0.0, 0.0]);

        // 1. Completely idle tick: `has_extract_changes` is false and `Arc<PartView>` is reused.
        let ext_idle = Snapshot::extract(
            &snap,
            &rack,
            rack.meters(),
            browser.generation,
            &empty_vel,
            &empty_art,
        );
        let be_idle = BrowserExtract::from_browser(&snap, &browser);
        assert!(Arc::ptr_eq(&first_pv, &ext_idle.parts[0].0));
        assert!(
            !snap.has_extract_changes(&ext_idle, &be_idle, &snap.readout),
            "idle tick must not report spurious snapshot changes"
        );
        assert!(!snap.fill_with(&mut app, &mut shown, &mine, &[], None));

        // A key pressed or let go counts, though no level or voice moved.
        let mut key_meters = rack.meters();
        key_meters.active_notes[0] = 1 << 60;
        key_meters.active_notes[1] = 1 << 62;
        let ext_key = Snapshot::extract(
            &snap,
            &rack,
            key_meters,
            browser.generation,
            &empty_vel,
            &empty_art,
        );
        assert!(snap.has_extract_changes(&ext_key, &be_idle, &snap.readout));
        assert_eq!(
            ext_key.held_keys,
            1 << 60,
            "a slot without a part has no keys"
        );

        // 2. Active audio playback (meters move only): `Arc<PartView>` is still reused
        //    with zero allocations, while `fill_with` updates `app.parts[0].level` in place.
        let mut active_meters = rack.meters();
        active_meters.parts[0] = [0.5, 0.25];
        active_meters.master = [0.5, 0.25];
        let ext_play = Snapshot::extract(
            &snap,
            &rack,
            active_meters,
            browser.generation,
            &empty_vel,
            &empty_art,
        );
        let be_play = BrowserExtract::from_browser(&snap, &browser);
        assert!(
            Arc::ptr_eq(&first_pv, &ext_play.parts[0].0),
            "meter-only playback tick must reuse immutable Arc<PartView>"
        );
        assert!(snap.has_extract_changes(&ext_play, &be_play, &snap.readout));
        assert!(snap.apply_extract(ext_play, be_play, Vec::new(), None));
        assert!(Arc::ptr_eq(&first_pv, &snap.parts[0]));
        let level_ptr_before = app.parts[0].level.as_ptr();
        assert!(snap.fill_with(&mut app, &mut shown, &mine, &[], None));
        assert_eq!(app.parts[0].level.as_ptr(), level_ptr_before);
        assert!((app.parts[0].level[0][0] - 0.5).abs() < 1e-6);
        assert!((app.parts[0].level[0][1] - 0.25).abs() < 1e-6);
    }

    moose_morf::ui_contract!(|| {
        let params = Arc::new(KontraParams::new());
        params.shared.open_editor();
        crate::Tick.run(&params);
        (build_plugin_editor(Arc::clone(&params)), params)
    });
}
