//! The editor, laid out as v2 laid it out: a header with the engine's load,
//! the master and the performance switches; the browser; the Rack, Mixer
//! and Report tabs; the keyboard along the foot. Built from [`crate::kit`]
//! each frame from the [`App`] the host fills; what the user does comes
//! back as [`Action`]s. Long words are cut to one line with the rest in a
//! tooltip, choices are dropdowns, menus and panels float.

mod browser;
mod find;
mod mapping;
mod mixer;
mod part;
mod pick;
mod preset;
pub use preset::{PresetEdit, USER};
pub use settings::{Release, changelog};
mod rack;
mod report;
mod settings;
mod sound;
mod tidy;

pub use sound::{Envelope, Filter, Lower, Param, Pass, Sound};

use kontra_ui_model::Interface;
pub use kontra_ui_model::Presentation;
use morf::prelude::*;

use crate::Pictures;
use crate::keyboard::{self, Keys, note_name};
use crate::kit::{self, Icon, button, icon_button, rule, section, strip, tab, vrule};
use crate::theme::{CONTROL, HAIR, INSET, MARK, SIDEBAR, SPACE, TEXT, TIGHT, quick, secondary};

/// What About says about the build: all stamped when it was compiled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Build {
    /// The release version, `0.MINOR.PATCH`.
    pub version: &'static str,
    /// The source's short commit SHA.
    pub revision: &'static str,
    /// When it was built, `YYYY-MM-DD HH:MM UTC`.
    pub built: &'static str,
    /// The target triple.
    pub target: &'static str,
    /// The formats compiled in, `CLAP · VST3`.
    pub formats: &'static str,
    /// CHANGELOG.md as it was.
    pub changelog: &'static str,
}

/// Everything the editor shows. The host fills the data; `view` is the
/// editor's own state and survives a reload of the rest.
#[derive(Debug, Default)]
pub struct App {
    pub libraries: Vec<Library>,
    /// Instruments loaded lately, newest first, as (library, preset).
    pub recent: Vec<(usize, usize)>,
    pub parts: Vec<Part>,
    pub stats: Stats,
    /// Master gain in dB, and the master's level from 0 to 1.
    pub master: f64,
    pub level: f64,
    /// What did not load or play as the source meant, one entry each: its
    /// first line is its summary.
    pub report: Vec<String>,
    /// Developer-only (`Impact::Latent`) diagnostics, hidden behind the Report
    /// tab's Developer toggle by default.
    pub report_latent: Vec<String>,
    pub midi_thru: bool,
    /// Where new parts listen and play ([`Action::NewParts`]).
    pub next_channel: bool,
    pub own_output: bool,
    /// The build, for About.
    pub build: Build,
    /// The folders the browser scans, and how each scan went.
    pub folders: Vec<LibraryFolder>,
    /// A running library scan's progress; `None` when idle.
    pub scan: Option<ScanProgress>,
    /// What the last scan could not read, one line each (for the report).
    pub scan_issues: Vec<String>,
    /// Kontakt's user snapshot folder, and whether it is there: `None`
    /// while none is set (the path is then empty).
    pub snapshot_folder: (String, Option<bool>),
    /// The editor's width in points, as the host frames it: a library's
    /// view fits what the rack has of it. 0 while unknown.
    pub width: f64,
    pub view: View,
    /// A file a part's script asks the player to pick, to save or open.
    pub pick: Option<FilePick>,
    /// The libraries' cover pictures; the host gives a store whose worker
    /// reads [`Library::art`] and replaces it when the list changes.
    pub covers: Option<Pictures>,
    /// The same art as the rack header's banners ([`crate::artwork::banner`]).
    pub banners: Option<Pictures>,
    /// A load the host has been asked for and not finished.
    // ponytail: one load shown at a time; a list if loads queue up.
    pub loading: Option<Loading>,
    /// Latest loader counters, independent of the rack lock.
    pub load_progress: kontra_protocol::LoadSnapshot,
}

/// Where a load lands: a new part, or part `n` it replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Loading {
    New,
    Part(usize),
}

/// A library in the browser.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub name: String,
    pub format: Format,
    /// Whether the library is readable or guarded by DRM (PACE/iLok, Native Access, etc.).
    pub protection: Protection,
    /// Its instruments by path inside the library: `Folder/Name`.
    pub presets: Vec<String>,
    /// Which of `presets` (sorted) are presets of an instrument, recalled
    /// into the focused part on a double-click: snapshots, the player's own.
    pub recalls: Vec<usize>,
    pub starred: bool,
    /// Its presets the player starred, as indices into `presets`.
    pub favorites: Vec<usize>,
    /// Pictures that may be its cover, best first, as the host's cover
    /// store reads them; the first that decodes is shown.
    pub art: Vec<String>,
    /// Why it is not where it was ("not found"…): listed dimmed, with
    /// Locate….
    pub offline: Option<String>,
}

/// DRM protection status surfaced on a browser library.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Protection {
    /// Open / readable library.
    #[default]
    Open,
    /// Locked by third-party DRM.
    Protected {
        /// Human-readable DRM system name (e.g. `"PACE / iLok"`, `"Native Access / NICNT"`).
        system: String,
        /// Explanation shown in tooltips and detail notices.
        detail: String,
    },
}

impl Protection {
    #[must_use]
    pub const fn is_protected(&self) -> bool {
        matches!(self, Self::Protected { .. })
    }
}

/// Which family of libraries the browser lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Format {
    #[default]
    Kontakt,
    Uvi,
}

/// One loaded instrument.
#[derive(Debug, Default)]
pub struct Part {
    pub name: String,
    pub library: String,
    /// The preset it plays, as an index into its library's presets.
    pub preset: Option<usize>,
    /// Changed since the preset loaded: the header marks it.
    pub modified: bool,
    /// MIDI channel 1..=16, or 0 for every channel.
    pub channel: u8,
    /// Stereo output 1..=16, or 0 to let the host pick.
    pub output: u8,
    /// Gain in dB, pan from -1 (left) to 1, tune in semitones.
    pub volume: f64,
    pub pan: f64,
    pub tune: f64,
    /// Its left and right peaks from 0 to 1, for the meters: its output's,
    /// then each instrument bus's.
    pub level: Vec<[f64; 2]>,
    pub solo: bool,
    pub mute: bool,
    /// Velocity it plays at: 0 as played, or a fixed one.
    pub velocity: u8,
    /// The articulations and the key that switches to each.
    pub articulations: Vec<(String, Option<u8>)>,
    pub articulation: usize,
    /// The one it starts on.
    pub default_articulation: usize,
    /// The keys its zones play, as sorted, disjoint inclusive ranges.
    pub keys: Vec<(u8, u8)>,
    /// What it needs to play fully (a missing file, a host feature).
    pub needs: Vec<String>,
    /// What the Info tab lists, as (label, value).
    pub info: Vec<(String, String)>,
    /// Its scripts' names.
    pub scripts: Vec<String>,
    /// Its groups' names, and its zones.
    pub groups: Vec<String>,
    pub zones: Vec<Zone>,
    /// Each group's sound, by group.
    pub sounds: Vec<Sound>,
    /// The library's own interface, when it has one.
    pub face: Option<Face>,
    /// Shown below its header.
    pub open: bool,
    pub tab: PartTab,
    /// How its interface is drawn; `None` follows [`View::face_look`].
    pub look: Option<Presentation>,
}

/// One zone of a part's mapping.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    /// Index into the part's groups.
    pub group: usize,
    pub sample: String,
    /// The keys and velocities it plays, inclusive, and its root key.
    pub keys: (u8, u8),
    pub velocities: (u8, u8),
    pub root: u8,
    /// Tune in cents, volume in dB, pan from -1 to 1.
    pub tune: f64,
    pub volume: f64,
    pub pan: f64,
}

/// A library's interface, its decoded pictures and the gesture on it.
pub struct Face {
    pub tree: Interface,
    pub pictures: Pictures,
    pub gesture: crate::input::Gesture,
    /// Its level meters as they fall and hold.
    pub meters: crate::meter::Meters,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face")
            .field("widgets", &self.tree.widgets.len())
            .finish_non_exhaustive()
    }
}

/// A part's views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PartTab {
    #[default]
    Interface,
    Articulations,
    Mapping,
    Sound,
    Info,
    Scripts,
}

/// A folder the browser scans, and how its last scan went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LibraryFolder {
    pub path: String,
    /// Found by discovery: removing it hides it.
    pub auto: bool,
    /// "3 libraries found", "not found"…; empty before the first scan.
    pub status: String,
    /// What to do about it, such as the Flatpak override command.
    pub hint: Option<String>,
    /// It could not be read, or held no library.
    pub problem: bool,
}

impl From<&str> for LibraryFolder {
    fn from(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            ..Self::default()
        }
    }
}

/// A running library scan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanProgress {
    /// The folder it is in now; empty before the first.
    pub folder: String,
    pub files: usize,
    pub found: usize,
    /// It walks the whole machine ("Scan my machine").
    pub machine: bool,
}

/// The engine's load, for the header.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    pub cpu: f64,
    /// The slowest recent block, in percent of its real time.
    pub peak: f64,
    pub voices: u32,
    /// The whole process; 0 where the host cannot read it.
    pub ram_mb: u32,
    /// The samples' preloaded pages.
    pub samples_mb: u32,
    pub disk_mbs: f64,
    /// The streamed page cache's size.
    pub cache_mb: u32,
}

/// The main area's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    Rack,
    Mixer,
    Report,
}

/// How the browser lays its libraries out: two to a row, small, so a
/// dozen show at once, or one to a row, their pictures large.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tiles {
    #[default]
    Grid,
    Cards,
}

/// Whether the browser shows all formats in one unified view or separated by
/// format tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibraryView {
    #[default]
    Unified,
    Separated,
}

/// How the browser orders libraries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibrarySort {
    #[default]
    NameAsc,
    NameDesc,
    MostPresets,
    FavoritesFirst,
}

/// Which libraries the browser's attribute filter keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LibraryFilter {
    #[default]
    All,
    Playable,
    HasSnapshots,
    Locked,
}

/// Which libraries the browser lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Shelf {
    #[default]
    All,
    Favorites,
    Recent,
}

/// The editor's own state; its default is a fresh editor.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub tab: Tab,
    pub browser_hidden: bool,
    /// The library list's share of the browser's height; 0 is the default.
    pub split: f64,
    /// The browser's width, dragged at its edge; 0 is the default.
    pub browser_width: f64,
    pub library_view: LibraryView,
    pub format: Format,
    pub shelf: Shelf,
    pub tiles: Tiles,
    pub sort: LibrarySort,
    pub library_filter: LibraryFilter,
    pub search: String,
    /// The library whose presets the browser lists, and their search.
    pub library: Option<usize>,
    pub preset_search: String,
    /// Each library's preset last picked, as (library, preset): opening the
    /// library again shows it, scrolled into view once (`reveal`).
    pub last: Vec<(usize, usize)>,
    pub reveal: bool,
    /// The folder the preset list is in, outermost first; empty is the
    /// library's top.
    pub folder: Vec<String>,
    pub sheet: Option<Sheet>,
    /// The name typed in a preset sheet.
    pub preset_name: String,
    /// The name still waits to be selected, once its field is on screen.
    pub select_name: bool,
    /// The name typed in a file pick, and the pick it is for (a new one
    /// starts empty).
    pub pick_name: String,
    pub picking: Option<FilePick>,
    /// The id of the open popup menu.
    pub menu: Option<String>,
    /// Files the window has dragged over it this frame.
    pub files: Option<crate::input::FileDrag>,
    /// The pointer of the input this frame answers, when the host knows it:
    /// a library control's drag follows it in this frame, not the next.
    pub pointer: Option<Point>,
    pub mixer_wide: bool,
    pub report_search: String,
    /// The report entry shown whole.
    pub report_open: Option<usize>,
    /// Show developer-only (`Impact::Latent`) diagnostics in the Report tab.
    pub report_developer: bool,
    /// The articulation grip being dragged, and the row it started on.
    pub grip: Option<(String, usize)>,
    /// The browser row a click selected, as (library, preset): a click
    /// selects, a double-click or a drag loads.
    pub picked: Option<(usize, usize)>,
    /// When that row was clicked, for the second click of a double-click.
    pub clicked: Option<std::time::Instant>,
    /// The Mapping tab: the group shown (all when none), the group filter,
    /// the cell last picked on the grid (key, velocity) and the zone picked.
    // ponytail: one mapping state for the editor; per part if two open at once matters.
    pub mapping_group: Option<usize>,
    pub mapping_search: String,
    pub mapping_cell: Option<(u8, u8)>,
    pub mapping_zone: Option<usize>,
    /// The Sound tab: the group shown, whether edits set it alone, what
    /// shows under the graphs, the handle held (graph, handle, the axis
    /// it was pressed on) and each graph's last handle.
    pub sound_group: usize,
    pub sound_one: bool,
    pub sound_lower: Lower,
    pub sound_grab: Option<(usize, usize, f64)>,
    pub sound_focus: [usize; 2],
    /// Articulations listed without their keys.
    pub keys_hidden: bool,
    pub keyboard_hidden: bool,
    /// Octaves the keybed is moved from C-2 to B4.
    pub octave: i8,
    pub playing: Option<u8>,
    /// The pitch wheel (springs back to 0) and the mod wheel, -1..1 and 0..1.
    pub pitch: f64,
    pub modulation: f64,
    /// The interface scale: text and controls at this percent of their
    /// size, one of [`SCALES`]; 0 is 100 (the host's display scale).
    pub scale: u32,
    /// Which of [`FACE_SCALES`] a library's own view is drawn at.
    pub face_scale: usize,
    /// How a part that chose none draws its interface.
    pub face_look: Presentation,
}

impl View {
    /// Escape: closes the open menu, else the open sheet. A plugin window
    /// hands unclaimed keys to its host, so the host's editor calls this
    /// itself rather than waiting for the key in the frame's input.
    pub fn dismiss(&mut self) -> bool {
        self.menu.take().is_some() || self.sheet.take().is_some()
    }
}

/// The interface scales on offer, in percent. The layout reflows into the
/// window at any of them; below 100 suits small screens (Kontakt 8 offers
/// 60 to 200 %, Serum 75 to 200 %; 50 % is the smallest whose text reads).
pub const SCALES: [u32; 7] = [50, 67, 75, 100, 125, 150, 200];

/// A library's view sizes on offer: as wide as the rack (0, the default),
/// or a fixed scale that scrolls when it is wider.
pub const FACE_SCALES: [f64; 4] = [0., 1., 1.5, 2.];

/// A panel opened on demand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sheet {
    Settings,
    About,
    /// Name what a part plays as a user preset.
    SavePreset(usize),
    /// Name the user preset a part plays anew.
    RenamePreset(usize),
    /// Confirm deleting the user preset a part plays.
    DeletePreset(usize),
}

/// A file a part's script asks for: to save under a name, or to open one
/// of `names`, those saved for its instrument.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FilePick {
    pub part: usize,
    pub save: bool,
    pub names: Vec<String>,
}

/// What the user asked for this frame, for the host to carry out.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// The colour tokens changed ([`crate::theme::Look::tokens`]): save them.
    Theme(std::collections::BTreeMap<String, String>),
    /// A browser preset to play, in a new part unless it is a preset of an
    /// instrument and `into` names the focused part (Kontakt's browser
    /// replaces the selected slot's snapshot).
    Load {
        library: usize,
        preset: usize,
        into: Option<usize>,
    },
    /// A browser preset dropped on a part: it plays that instead.
    Replace {
        part: usize,
        library: usize,
        preset: usize,
    },
    /// Replace a part's instrument with another of its library's.
    Switch {
        part: usize,
        preset: usize,
    },
    /// The previous (-1) or next (1) preset of a part's library.
    Step {
        part: usize,
        by: i32,
    },
    /// The player's own preset of a part, saved, renamed or deleted.
    Preset {
        part: usize,
        edit: PresetEdit,
    },
    Volume(usize, f64),
    Pan(usize, f64),
    Tune(usize, f64),
    Solo(usize, bool),
    Mute(usize, bool),
    Channel(usize, u8),
    Output(usize, u8),
    Velocity(usize, u8),
    Articulation(usize, usize),
    /// A library's own control set by the user: the widget of the part's
    /// interface, its value and the keys held at the click, for the host to
    /// write into the engine.
    Control {
        part: usize,
        widget: usize,
        /// The cell of a table set; `None` for any other control.
        cell: Option<u32>,
        value: f64,
        keys: kontra_ui_model::UiModifiers,
    },
    /// Text the user typed into a library's text edit.
    ControlText {
        part: usize,
        widget: usize,
        text: String,
    },
    /// Files dropped on, or dragged over, a library's mouse area
    /// ([`crate::input::Set::Drop`]).
    ControlDrop {
        part: usize,
        widget: usize,
        drop: bool,
        over: bool,
        items: Vec<(u8, String)>,
    },
    /// A value of a part's sound, for one group or all of them.
    Sound {
        part: usize,
        group: Option<usize>,
        param: Param,
        value: f64,
    },
    /// Play a zone of a part's mapping.
    Audition {
        part: usize,
        zone: usize,
    },
    DefaultArticulation(usize, usize),
    /// Move an articulation from one place in the list to another.
    MoveArticulation {
        part: usize,
        from: usize,
        to: usize,
    },
    Duplicate(usize),
    Remove(usize),
    /// The answer to [`App::pick`]: a name, or none (cancelled).
    Picked(Option<String>),
    Master(f64),
    Note(u8, bool),
    Pitch(f64),
    Modulation(f64),
    Panic,
    MidiThru(bool),
    Star(usize, bool),
    /// Star or unstar preset (library, preset).
    StarPreset(usize, usize, bool),
    AddFolder,
    /// Choose Kontakt's user snapshot folder.
    ChooseSnapshotFolder,
    /// New parts take the next free MIDI channel; their own output pair.
    NewParts {
        next_channel: bool,
        own_output: bool,
    },
    /// Stop scanning the browser's folder `n` (an auto one is hidden).
    RemoveFolder(usize),
    /// Walk the whole machine for libraries.
    ScanMachine,
    /// Stop the running scan.
    CancelScan,
    /// Draw text and controls at this percent (the interface scale).
    Scale(u32),
    CopyDiagnostics,
    ExportReport,
    LogFolder,
    Refresh,
    /// Use the folder a report line offered for missing samples.
    Relink(String),
    /// Pick the folder offline library `n` moved to.
    Locate(usize),
}

/// The editor for `app`, and what the user did.
pub fn view(ui: &mut Ui, app: &mut App) -> Response<Vec<Action>> {
    let mut out = Vec::new();
    // Another editor, or the host's saved prefs, may have changed the colours.
    crate::theme::sync(ui);
    // The window's width as last laid out: what a library's view fits.
    // The browser, its grid and the keyboard reflow to it: a new width, or
    // none laid out yet, asks for one more frame, laid out at it.
    match ui.scene().map(|s| s.layout.size.width) {
        Some(w) if (w - app.width).abs() <= 0.5 => {}
        Some(w) => {
            app.width = w;
            ui.repaint_in(0.);
        }
        None => ui.repaint_in(0.),
    }
    let header = header(ui, app, &mut out);
    let shown = ui.tween(
        "browser-shown",
        if app.view.browser_hidden { 0. } else { 1. },
    );
    let width = shown * browser_edge(ui, app);
    let mut middle = Vec::new();
    if width > 0.5 {
        middle.push(
            browser::view(ui, app, &mut out)
                .w(width)
                .shrink(0)
                .fill(Role::Surface)
                .clip(),
        );
        middle.push(edge(ui));
    }
    let modal = app.pick.is_some() || app.view.sheet.is_some();
    // The browser runs the window's full height; the keyboard sits under
    // the rack only, as in Kontakt.
    let rack_w = app.width - width;
    let work = main(ui, app, &mut out).grow(1).min_w(0).min_h(0);
    let keyboard = keys(ui, app, rack_w, &mut out);
    middle.push(
        col![work, rule(), keyboard.shrink(0).fill(Role::Surface)]
            .grow(1)
            .min_w(0)
            .min_h(0),
    );
    // v2's two tones: the frame around the work (header, browser, tab
    // rows, keyboard) one step up on Surface, the work on Background.
    // Only the middle gives way to a short window: the header and the
    // keyboard keep their height, as v2's dock did.
    let base = col![
        header.shrink(0).fill(Role::Surface),
        loading_bar(app),
        row(middle).grow(1).min_h(0).align(Align::Stretch),
    ]
    .w(Len::Pct(100.))
    .h(Len::Pct(100.))
    .fill(Role::Background)
    .when(modal, |e| e.disabled());
    let scrim = |panel: El| {
        row![panel]
            .center()
            .pad(INSET)
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
            .fill(Role::Background.alpha(0.6))
    };
    let el = if let Some(pick) = app.pick.clone() {
        stack![base, scrim(pick::sheet(ui, app, pick, &mut out))]
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
    } else if let Some(s) = app.view.sheet {
        stack![base, scrim(settings::sheet(ui, app, s, &mut out))]
            .w(Len::Pct(100.))
            .h(Len::Pct(100.))
    } else {
        base
    };
    Response { el, changed: out }
}

/// The browser's width: what the player dragged it to, else the sidebar
/// plus a share of the room a window has beyond its design width. Never
/// narrower than the sidebar, nor wider than half the window.
pub fn browser_width(view: &View, window: f64) -> f64 {
    let max = (window * 0.5).max(SIDEBAR);
    let wanted = if view.browser_width > 0. {
        view.browser_width
    } else {
        SIDEBAR + BROWSER_SHARE * (window - DESIGN_WIDTH).max(0.)
    };
    wanted.clamp(SIDEBAR, max)
}

/// The window width the editor was drawn for; past it the browser takes
/// [`BROWSER_SHARE`] of the extra room and the rack the rest.
const DESIGN_WIDTH: f64 = 1180.;
const BROWSER_SHARE: f64 = 0.25;

/// The browser's width this frame, after a drag of its edge.
fn browser_edge(ui: &mut Ui, app: &mut App) -> f64 {
    let r = ui.get("browser-edge");
    let now = browser_width(&app.view, app.width);
    if r.dragged {
        app.view.browser_width = browser_width(
            &View {
                browser_width: now + r.drag_delta.x,
                ..View::default()
            },
            app.width,
        );
    }
    if r.double_clicked {
        app.view.browser_width = 0.;
    }
    browser_width(&app.view, app.width)
}

/// The edge between the browser and the rack: a drag sets the browser's
/// width, a double click resets it. A hairline at rest, lit under the hand.
fn edge(ui: &mut Ui) -> El {
    let r = ui.get("browser-edge");
    let lit = r.hovered || r.held;
    row![block(HAIR, Len::Pct(100.)).fill(if lit {
        Fill::from(crate::theme::accent())
    } else {
        Role::Ink.alpha(0.08)
    })]
    .justify(Justify::Center)
    .w(2. * TIGHT + 1.)
    .h(Len::Pct(100.))
    .shrink(0)
    .cursor(Cursor::ResizeH)
    .tip("Drag to widen the browser, double-click to reset")
    .named("Resize the browser")
    .id("browser-edge")
}

/// The line under the header, lit while a load is under way; the load's
/// row in the rack shows how far it is.
fn loading_bar(app: &App) -> El {
    if app.loading.is_none() {
        return rule();
    }
    block(Len::Pct(100.), HAIR)
        .fill(Role::Ink.alpha(0.7))
        .shrink(0)
        .named("Loading")
}

fn main(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let mut tabs = vec![block(SPACE, HAIR).shrink(0)];
    for (which, label) in [
        (Tab::Rack, "Rack"),
        (Tab::Mixer, "Mixer"),
        (Tab::Report, "Report"),
    ] {
        let t = tab(ui, format!("tab-{label}"), label, app.view.tab == which);
        if t.changed {
            app.view.tab = which;
        }
        tabs.push(t.el);
    }
    let shown = match app.view.tab {
        Tab::Rack => rack::view(ui, app, out),
        Tab::Mixer => mixer::view(ui, app, out),
        Tab::Report => report::view(ui, app, out),
    };
    col![
        row(tabs).gap(TIGHT).shrink(0).fill(Role::Surface),
        shown.grow(1).min_h(0).w(Len::Pct(100.))
    ]
    .w(Len::Pct(100.))
    .h(Len::Pct(100.))
}

fn header(ui: &mut Ui, app: &mut App, out: &mut Vec<Action>) -> El {
    let side = icon_button(
        ui,
        "browser",
        Icon::Sidebar,
        "Browser",
        !app.view.browser_hidden,
    );
    if side.changed {
        app.view.browser_hidden = !app.view.browser_hidden;
    }
    let s = app.stats;
    let stat = |label: &str, value: String, widest: &str, tip: String| {
        row![section(label), caption(value).reserve(widest)]
            .gap(TIGHT)
            .align(Align::Center)
            .shrink(0)
            .tip(tip)
            .id(format!("stat-{label}"))
    };
    let ram = if s.ram_mb > 0 { s.ram_mb } else { s.samples_mb };
    let cpu = || {
        stat(
            "CPU",
            format!("{:.0}%", s.cpu),
            "100%",
            "The audio thread's time spent rendering".into(),
        )
    };
    let voices = || {
        stat(
            "Voices",
            s.voices.to_string(),
            "000",
            "Voices playing".into(),
        )
    };
    let memory = || {
        stat(
            "RAM",
            format!("{ram} MB"),
            "00000 MB",
            format!(
                "{} MB of samples in memory, of {ram} MB in all",
                s.samples_mb
            ),
        )
    };
    let full = row![
        cpu(),
        stat(
            "Peak",
            format!("{:.0}%", s.peak),
            "100%",
            "The slowest block of the last half second, in percent of its real time: past 100% the host hears a dropout".into()
        ),
        voices(),
        memory(),
        stat(
            "Disk",
            format!("{:.1} MB/s", s.disk_mbs),
            "000.0 MB/s",
            format!("Streamed from disk, through a {} MB cache", s.cache_mb)
        ),
    ];
    // A narrow window keeps the three that matter most, then none, so the
    // master, MIDI and the menu always stay on the bar.
    let load = fits![
        full.gap(SPACE * 1.5).center_x(),
        row![
            cpu().id("stat-CPU-short"),
            voices().id("stat-Voices-short"),
            memory().id("stat-RAM-short"),
        ]
        .gap(SPACE * 1.5)
        .center_x(),
        spacer(),
    ]
    .grow(1)
    .min_w(0)
    .id("load");
    let mut master = app.master;
    let gain = kit::wedge(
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
    let thru = button(ui, "midi-thru", "MIDI Thru", app.midi_thru);
    if thru.changed {
        app.midi_thru = !app.midi_thru;
        out.push(Action::MidiThru(app.midi_thru));
    }
    let panic = button(ui, "panic", "Panic", false);
    if panic.changed {
        out.push(Action::Panic);
    }
    let mut items = vec![
        side.el,
        body("KONTRA").text_weight(Weight::SEMIBOLD),
        load,
        vrule().h(CONTROL * 0.6),
        section("Master").shrink(0),
        gain.el,
        caption(kit::wedge_text(app.master))
            .reserve("188% · -88.8 dB")
            .lines(1)
            .shrink(0),
        meter(ui, "master-level", app.level)
            .w(TEXT * 4.)
            .h(MARK)
            .el(),
        vrule().h(CONTROL * 0.6),
        keyboard.el,
        thru.el.tip("Pass MIDI through to the host"),
        panic.el.tip("Stop every note"),
    ];
    if !app.report.is_empty() {
        let n = app.report.len();
        let warn = icon_button(
            ui,
            "warnings",
            Icon::Warning,
            &format!("{n} things did not load as written: open the report"),
            false,
        );
        if warn.changed {
            app.view.tab = Tab::Report;
        }
        items.push(warn.el);
    }
    // Open or shut before the button is built: no tip while its menu is
    // open, from the frame it opens, or the tip covers the menu.
    let hit = ui.get("app-menu").activated();
    let open = kit::toggle(ui, &mut app.view.menu, "app-menu", hit);
    let name = if open { "" } else { "Menu" };
    let more = icon_button(ui, "app-menu", Icon::Menu, name, open);
    let mut header = vec![strip(items).grow(1).shrink(1).min_w(0), more.el];
    if open {
        let picked = kit::menu(ui, "app-menu", &["Settings", "About"], 1, None);
        if let Some(n) = picked.changed {
            app.view.sheet = [Sheet::Settings, Sheet::About].get(n).copied();
            app.view.menu = None;
        }
        header.push(picked.el);
    }
    row(header)
        .align(Align::Center)
        .pad(kit::edges(0., SPACE, 0., 0.))
        .shrink(0)
}

fn keys(ui: &mut Ui, app: &mut App, width: f64, out: &mut Vec<Action>) -> El {
    // One octave per ~132 points of the rack's width (the sidebar's half):
    // seven at the design width, more keys as the window widens, never past
    // MIDI's top note.
    let octaves = (width / (SIDEBAR / 2.)).round().clamp(3., 10.) as u8;
    let v = &mut app.view;
    let down = icon_button(ui, "octave-down", Icon::Left, "Octave down", false);
    let up = icon_button(ui, "octave-up", Icon::Right, "Octave up", false);
    let fold = icon_button(ui, "keys-fold", Icon::Down, "Hide the keyboard", false);
    if down.changed {
        v.octave = (v.octave - 1).max(0);
    }
    if up.changed {
        v.octave = (v.octave + 1).min(5);
    }
    if fold.changed {
        v.keyboard_hidden = true;
    }
    if v.keyboard_hidden {
        return spacer().h(0);
    }
    let low = 12 * v.octave.clamp(0, 5) as u8;
    let range = (low, (low + 12 * octaves - 1).min(127));
    let span = format!("{} – {}", note_name(range.0), note_name(range.1));
    let focused = browser::focused(&app.parts).and_then(|n| app.parts.get(n));
    // Its script's last `message`, where Kontakt's status bar shows it.
    // The keys' range, or its script's last `message` where Kontakt's
    // status bar shows it, under the octave buttons.
    let message = (focused.and_then(|p| p.face.as_ref()))
        .map(|f| f.tree.message.clone())
        .filter(|m| !m.is_empty());
    let tip =
        format!("{span} · every part · the keys play channel 1 or Omni · click a part to focus it");
    let note = match message {
        Some(m) => caption(m.clone()).tip(m),
        None => caption(span).tip(tip),
    };
    let side = col![
        row![down.el, up.el, fold.el],
        note.fill(secondary()).lines(1).min_w(0).id("keys-range"),
    ]
    .w(CONTROL * 3.)
    .shrink(0);
    let keybed = (focused.and_then(|p| p.face.as_ref())).map_or(&[][..], |f| &f.tree.keybed[..]);
    // A transparent colour says only whether the key plays: a light one
    // that it does.
    let (coloured, declared): (Vec<_>, Vec<_>) = keybed.iter().partition(|(_, c)| c.a > 0);
    let script: Vec<_> = (coloured.into_iter())
        .map(|&(n, c)| (n, crate::view::color(c)))
        .collect();
    let declared = (declared.into_iter())
        .map(|&(n, c)| {
            (
                n,
                u16::from(c.r) + u16::from(c.g) + u16::from(c.b) > 3 * 127,
            )
        })
        .collect();
    let shown = Keys {
        range,
        held: match focused.and_then(|p| p.face.as_ref()?.tree.key_pressed.as_ref()) {
            Some(pressed) => pressed.clone(),
            None => v.playing.into_iter().collect(),
        },
        spans: app
            .parts
            .iter()
            .enumerate()
            .map(|(n, p)| (p.keys.clone(), crate::theme::part_color(n)))
            .collect(),
        // A script that colours its keys shows its own keyswitches.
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
        names: focused
            .and_then(|p| p.face.as_ref())
            .map(|f| f.tree.key_names.clone())
            .unwrap_or_default(),
    };
    // A thin strip: Kontakt's keys, not a piano.
    let height = CONTROL * 1.75;
    let mut pitch = v.pitch;
    let bend = kit::slider(
        ui,
        "pitch",
        "Pitch bend",
        &mut pitch,
        -1.0..=1.0,
        0.,
        (TEXT * 1.5, height),
    );
    if !ui.get("pitch").held {
        pitch = 0.;
    }
    if pitch != v.pitch {
        v.pitch = pitch;
        out.push(Action::Pitch(pitch));
    }
    let mut modulation = v.modulation;
    let wheel = kit::slider(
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
    let bed = keyboard::keyboard(ui, "keybed", &shown, &mut app.view.playing, height);
    out.extend(bed.changed.into_iter().map(|(n, on)| Action::Note(n, on)));
    row![bend.el, wheel.el, bed.el, side]
        .gap(TIGHT)
        .align(Align::Center)
        .pad((SPACE, TIGHT))
        .animate_layout_with(quick())
}

/// A gain for a readout.
fn db(v: f64) -> String {
    if v <= -60. {
        "-inf dB".into()
    } else {
        format!("{v:.1} dB")
    }
}
