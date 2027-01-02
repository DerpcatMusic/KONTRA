//! What a project saves of the rack (07-APP.md §4): one versioned serde
//! struct. A reload loads each part's instrument again and puts back how it
//! sat in the rack. No v1 or v2 compatibility.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use kontra_engine::ir::RackAt;

use kontra_protocol::MAX_PARTS;

use crate::rack::{Delays, Mix, Rack};

/// Bumped when a field changes meaning; a state of another version loads
/// nothing rather than something wrong.
pub const VERSION: u32 = 1;

/// Virtual path prefix identifying an in-memory scratch instrument built via
/// [`Rack::create_empty_instrument`] so DAW state saves and restores it cleanly
/// without requiring an external file on disk.
pub const SCRATCH_PATH_PREFIX: &str = "kontra-scratch://";

/// Returns the scratch instrument name when `path` encodes an in-memory scratch part.
#[must_use]
pub fn scratch_name(path: &std::path::Path) -> Option<&str> {
    path.to_str()?.strip_prefix(SCRATCH_PATH_PREFIX)
}

/// Returns `true` when `path` encodes an in-memory scratch part.
#[must_use]
pub fn is_scratch_path(path: &std::path::Path) -> bool {
    scratch_name(path).is_some()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub version: u32,
    pub parts: Vec<SavedPart>,
    /// The multi whose multi script hears the rack's MIDI first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multi: Option<PathBuf>,
    /// The files above by library identity, so a state finds a library
    /// that moved. A state saved before has none, and loads by path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<SavedId>,
    /// MIDI CC Learn bindings saved with the plugin state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cc_bindings: Vec<crate::rack::CcBinding>,
    /// Non-default rack mixer channels (`Ch 1`..`Ch 16`) and their FX inserts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub console_channels: Vec<SavedConsoleChannel>,
    /// Master channel FX inserts (when non-default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_channel: Option<SavedConsoleChannel>,
}

/// One saved insert slot on a rack mixer channel or Master channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedConsoleSlot {
    pub slot: u8,
    pub kind: String,
    #[serde(default)]
    pub bypassed: bool,
    /// Saved `(param_id, norm)` values (`0.0..=1.0`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<(u16, f32)>,
}

/// One saved rack mixer channel (`Ch 1`..`Ch 16`) or Master channel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedConsoleChannel {
    pub index: u8,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub visible: bool,
    #[serde(default)]
    pub volume_db: f32,
    #[serde(default)]
    pub pan: f32,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default)]
    pub route: kontra_protocol::mixer::ChannelRoute,
    #[serde(default)]
    pub mode: kontra_protocol::mixer::ChannelMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<SavedConsoleSlot>,
}

/// A file a state names, by its library's identity
/// ([`kontra_library::identity`]) and its place inside that library.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedId {
    /// The file as the state names it.
    pub path: PathBuf,
    pub library: String,
    pub relative: PathBuf,
}

/// One Sound-tab parameter edit (`Attack`/`Hold`/`Decay`/`Sustain`/`Release`
/// or filter/EQ band `Hz`/`Q`/`Gain`) saved per part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedSoundEdit {
    /// `None` applies to every group in the part; `Some(g)` targets group `g`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<usize>,
    pub param: crate::sound::Param,
    pub value: f64,
}

/// One touched direct-bound face widget (`Binding::Param` / `Cc` / `Macro`,
/// e.g. DecentSampler, SFZ, UVI macro pages) saved per part.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedDirectControl {
    /// Stable widget name (preferred lookup on restore).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub widget: String,
    /// Fallback widget index when the widget has no name.
    #[serde(default)]
    pub index: usize,
    /// UI control value passed to [`Rack::control_with_seq`].
    pub value: f64,
}

/// One part: where it sits, the instrument it plays and how it sounds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedPart {
    pub part: usize,
    /// The instrument file it loads: for a user preset, its base, so the
    /// project never needs the preset's file.
    pub path: PathBuf,
    pub channel: u8,
    pub output: u8,
    pub gain: f32,
    pub pan: f32,
    /// Instrument-level header tune offset in semitones (`-36.0..=36.0`).
    #[serde(default)]
    pub tune: f32,
    pub solo: bool,
    pub mute: bool,
    /// By instrument script, its saved values (Kontakt's `"<name> <value…>"`);
    /// empty for a part saved before scripts were.
    #[serde(default)]
    pub scripts: Vec<Vec<String>>,
    /// Its attack delays as auto-align measured them, so a reload need not
    /// measure again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delays: Option<Delays>,
    /// Effect types its scripts loaded into slots after `on init`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slot_types: Vec<SlotType>,
    /// Library responses its scripts loaded into convolutions after
    /// `on init`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slot_responses: Vec<SlotResponse>,
    /// The player's mixer edits ([`MixerEdit`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mixer: Vec<MixerEdit>,
    /// Format-defined load-time options (`Binding::Rebuild`), e.g. swapped drums.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub load_overrides: BTreeMap<String, String>,
    /// The preset it plays (the player's, or an instrument's snapshot),
    /// only to name it: a file that is gone leaves the part its base
    /// instrument, changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<PathBuf>,
    /// The player changed its preset after it loaded ([`crate::rack::Part::modified`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub modified: bool,
    /// Play only for the MIDI note length (force a click-free 0 release).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub note_length: bool,
    /// Sound-tab envelope and filter/EQ edits made by the player.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sound_edits: Vec<SavedSoundEdit>,
    /// Instrument Editor Mode operations (`EditOp`) active on this part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub editor_ops: Vec<kontra_protocol::edit::EditOp>,
    /// Touched direct-bound face controls (`Binding::Param` / `Cc` / `Macro`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub direct_controls: Vec<SavedDirectControl>,
    /// Each group's purge state as the part's scripts left it, by group
    /// index; `None` keeps the instrument's own. Kontakt saves it with the
    /// instrument, so a mic a script loaded stays loaded on reopen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups_purged: Option<Vec<bool>>,
    /// Each group's `[gain, pan, tune]` as the part's scripts left it, kept
    /// as [`Self::groups_purged`] is: a script that sets a microphone's
    /// volume from its knob does not set it again on reopen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_levels: Option<Vec<[f64; 3]>>,
    /// Whether each group takes its round robin place, when the part's
    /// scripts switched one on ([`kontra_engine::ir::Group::cycling`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_cycles: Option<Vec<bool>>,
    /// Engine parameters the part's scripts set after `on init`, such as an
    /// effect a button switched on, kept as [`Self::groups_purged`] is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub engine_pars: Vec<SavedEnginePar>,
}

/// One engine parameter as a script left it. It goes by name: a script's
/// parameter ids are numbered anew each time it compiles.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedEnginePar {
    /// The script's place among the part's scripts.
    pub script: u8,
    pub name: String,
    /// Group, slot and generic.
    pub at: [i32; 3],
    pub value: i32,
}

impl SavedPart {
    /// Part `part` playing `path`, as `mix` sets it, nothing else changed.
    #[must_use]
    pub fn new(part: usize, path: PathBuf, mix: Mix) -> Self {
        Self {
            part,
            path,
            channel: mix.channel,
            output: mix.output,
            gain: mix.gain,
            pan: mix.pan,
            tune: 0.0,
            solo: false,
            mute: false,
            scripts: Vec::new(),
            delays: None,
            slot_types: Vec::new(),
            slot_responses: Vec::new(),
            mixer: Vec::new(),
            load_overrides: BTreeMap::new(),
            preset: None,
            modified: false,
            note_length: false,
            sound_edits: Vec::new(),
            editor_ops: Vec::new(),
            direct_controls: Vec::new(),
            groups_purged: None,
            group_levels: None,
            group_cycles: None,
            engine_pars: Vec::new(),
        }
    }
}

pub use kontra_library::presets::{MixerEdit, SavedRack, SlotResponse, SlotType};

/// What the player and the scripts changed in a part's effect slots and
/// mixer after `on init`: put into its plan before every engine is built
/// on it, so a reload or a restart plays as the part did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveSlots {
    /// Effect types loaded into slots, by rack.
    pub types: Vec<(RackAt, u8, u16)>,
    /// Library responses loaded into convolutions, by rack.
    pub responses: Vec<(RackAt, u8, String)>,
    /// The player's mixer edits.
    pub mixer: Vec<MixerEdit>,
}

/// `slots` as a file saves them: types, responses, mixer edits.
pub(crate) fn saved_slots(slots: &LiveSlots) -> (Vec<SlotType>, Vec<SlotResponse>, Vec<MixerEdit>) {
    let types = (slots.types.iter())
        .map(|&(at, slot, ty)| SlotType {
            rack: saved(at),
            slot,
            ty,
        })
        .collect();
    let responses = (slots.responses.iter())
        .map(|(at, slot, name)| SlotResponse {
            rack: saved(*at),
            slot: *slot,
            name: name.clone(),
        })
        .collect();
    (types, responses, slots.mixer.clone())
}

/// [`saved_slots`] back as a part keeps them.
pub(crate) fn live_slots(
    types: &[SlotType],
    responses: &[SlotResponse],
    mixer: &[MixerEdit],
) -> LiveSlots {
    LiveSlots {
        types: (types.iter())
            .map(|t| (live(t.rack), t.slot, t.ty))
            .collect(),
        responses: (responses.iter())
            .map(|r| (live(r.rack), r.slot, r.name.clone()))
            .collect(),
        mixer: mixer.to_vec(),
    }
}

/// `at` as a file names it.
pub(crate) fn saved(at: RackAt) -> SavedRack {
    match at {
        RackAt::Group(g) => SavedRack::Group(g),
        RackAt::Inserts => SavedRack::Inserts,
        RackAt::Sends => SavedRack::Sends,
        RackAt::Main => SavedRack::Main,
        RackAt::Bus(b) => SavedRack::Bus(b),
        RackAt::MainBus => SavedRack::MainBus,
    }
}

/// [`saved`] back as the engine names it.
pub(crate) fn live(at: SavedRack) -> RackAt {
    match at {
        SavedRack::Group(g) => RackAt::Group(g),
        SavedRack::Inserts => RackAt::Inserts,
        SavedRack::Sends => RackAt::Sends,
        SavedRack::Main => RackAt::Main,
        SavedRack::Bus(b) => RackAt::Bus(b),
        SavedRack::MainBus => RackAt::MainBus,
    }
}

/// Lightweight live Perform projection for one rack part (macros, playable range,
/// counts, group names, and keyswitch-backed articulations) built without hydrating
/// or cloning the full [`kontra_protocol::edit::EditorSnapshot`] zone table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PerformProjection {
    /// Authorable / live performance macros on this part.
    pub macros: Vec<kontra_protocol::edit::EditorMacro>,
    /// Inclusive playable MIDI key range `(lo, hi)` across prepared zones, if any.
    pub key_range: Option<(u8, u8)>,
    /// Total zone count in the loaded plan.
    pub zone_count: usize,
    /// Total group count in the loaded plan.
    pub group_count: usize,
    /// Group display names in plan order.
    pub group_names: Vec<String>,
    /// Part articulations `(label, keyswitch_midi_note)`.
    pub articulations: Vec<(String, Option<u8>)>,
    /// Index of the instrument's default articulation.
    pub default_articulation: usize,
    /// `true` when articulations have real engine keyswitch triggers;
    /// `false` when derived only for filtering/inspection.
    pub articulations_playable: bool,
}

/// The editor's view as a project keeps it: its tab, panels and sizes,
/// and how each part sits. The numbers index the editor's own lists.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedView {
    pub tab: u8,
    pub browser_hidden: bool,
    pub keyboard_hidden: bool,
    pub keys_hidden: bool,
    pub mixer_open: bool,
    /// The docked mixer's height in points; 0 is content-derived.
    pub mixer_height: f32,
    pub mixer_wide: bool,
    pub octave: i8,
    pub scale: u8,
    pub face_scale: u8,
    pub format: u8,
    pub shelf: u8,
    pub descending: bool,
    /// Whether libraries are separated by format (`false` = unified view).
    pub separated: bool,
    /// Browser library card layout: 0 = grid, 1 = cards.
    pub tiles: u8,
    /// Browser library sort order: 0 = A–Z (or legacy `descending`), 1 = Z–A,
    /// 2 = most presets, 3 = favorites first.
    pub sort: u8,
    /// Browser library attribute filter: 0 = all, 1 = playable,
    /// 2 = has snapshots, 3 = locked.
    pub library_filter: u8,
    /// The browser's library list's share of its height; 0 is the default.
    pub split: f32,
    /// The browser's width in points; 0 is the default.
    pub browser_width: f32,
    /// How a library's view is drawn: 0 Original, 2 KONTRA; 1 was the
    /// retired Vector look and loads as KONTRA.
    pub look: u8,
    /// Whether the structure tree's buses are folded away.
    #[serde(default)]
    pub buses_collapsed: bool,
    /// Whether the structure tree's groups are folded away.
    #[serde(default)]
    pub groups_collapsed: bool,
    /// Validated active host rack slot, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_slot: Option<usize>,
    /// User display order of stable host slots (presentation only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub display_order: Vec<usize>,
    /// Active top-level workspace: 0 Perform, 1 Edit, 2 Mix, 3 Health.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<u8>,
    /// Active left rail: 0 None, 1 Browse, 2 Parts, 3 Structure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_rail: Option<u8>,
    /// Explicit Perform-only multi-part comparison mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub compare_parts: bool,
    pub parts: Vec<SavedPartView>,
}

/// One rack part in the editor: unfolded, and its tab.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedPartView {
    pub part: usize,
    pub open: bool,
    pub tab: u8,
    /// Its own look, 1 + the view's index; 0 follows the view's.
    #[serde(default)]
    pub look: u8,
    /// Per-part audition velocity override: 0 = Auto (as played), 1..=127 = fixed.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub velocity: u8,
    /// Persisted default articulation keyswitch note (`0..=127`), if user-assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_articulation: Option<u8>,
    /// Persisted display order of keyswitch MIDI notes for this part.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub articulation_order: Vec<u8>,
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

impl SavedView {
    /// The view in `json`; anything unreadable is a fresh editor.
    #[must_use]
    pub fn read(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_default()
    }

    #[must_use]
    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

impl Saved {
    /// The state of a rack holding `parts`.
    #[must_use]
    pub fn new(parts: Vec<SavedPart>) -> Self {
        Self {
            version: VERSION,
            parts,
            multi: None,
            ids: Vec::new(),
            cc_bindings: Vec::new(),
            console_channels: Vec::new(),
            master_channel: None,
        }
    }

    /// The state in `json`; an empty or foreign state is an empty rack.
    #[must_use]
    pub fn read(json: &str) -> Self {
        Self::parse(json).unwrap_or_else(|_| Self::new(Vec::new()))
    }

    /// The state in `json`, made safe to load: parts past the rack, repeated
    /// parts and values that are not numbers are dropped or reset. A blank
    /// state is a new instance's: an empty rack, no error.
    ///
    /// # Errors
    /// A message for the player when the state is corrupt or of another
    /// version; the rack then starts empty.
    pub fn parse(json: &str) -> Result<Self, String> {
        if json.trim().is_empty() {
            return Ok(Self::new(Vec::new()));
        }
        let mut saved: Self = serde_json::from_str(json).map_err(|e| {
            format!("the project's saved state is damaged ({e}); the rack starts empty")
        })?;
        if saved.version != VERSION {
            return Err(format!(
                "the project's saved state is version {}, this KONTRA reads version {VERSION}; the rack starts empty",
                saved.version
            ));
        }
        let mut seen = Vec::new();
        saved.parts.retain(|p| {
            p.part < MAX_PARTS && !seen.contains(&p.part) && {
                seen.push(p.part);
                true
            }
        });
        for p in &mut saved.parts {
            p.gain = if p.gain.is_finite() {
                p.gain.clamp(0.0, 16.0)
            } else {
                1.0
            };
            p.pan = if p.pan.is_finite() {
                p.pan.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            if p.channel > 64 {
                p.channel = 0;
            }
            p.output = p.output.min(crate::rack::OUTPUTS as u8 - 1);
            p.sound_edits.retain(|e| e.value.is_finite());
            p.direct_controls.retain(|c| c.value.is_finite());
        }
        saved.cc_bindings.retain(|b| {
            b.cc <= 127
                && b.channel.is_none_or(|c| c < 16)
                && b.part < MAX_PARTS
                && !b.widget.is_empty()
                && b.min.is_finite()
                && b.max.is_finite()
        });
        let sanitize_ch = |c: &mut SavedConsoleChannel| {
            c.volume_db = if c.volume_db.is_finite() {
                c.volume_db.clamp(-60.0, 12.0)
            } else {
                0.0
            };
            c.pan = if c.pan.is_finite() {
                c.pan.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            c.slots
                .retain(|s| usize::from(s.slot) < crate::mixer::MAX_INSERTS);
            for s in &mut c.slots {
                s.params.retain(|&(_, v)| v.is_finite());
                for (_, v) in &mut s.params {
                    *v = v.clamp(0.0, 1.0);
                }
            }
        };
        saved
            .console_channels
            .retain(|c| usize::from(c.index) < kontra_protocol::MIXER_CHANNELS);
        for c in &mut saved.console_channels {
            sanitize_ch(c);
        }
        if let Some(m) = saved.master_channel.as_mut() {
            sanitize_ch(m);
        }
        Ok(saved)
    }

    #[must_use]
    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

struct PrebuiltMulti {
    path: Option<PathBuf>,
    engine: Option<Box<kontra_engine::Engine>>,
    notices: Vec<String>,
}

impl Rack {
    /// The rack as a project saves it. In-memory scratch instruments are saved
    /// under [`SCRATCH_PATH_PREFIX`] with their full `editor_ops` so they reload
    /// losslessly.
    /// Captures one loaded part as a [`SavedPart`] (shared by [`Self::save`] and
    /// [`Self::duplicate_part`]).
    #[must_use]
    pub(crate) fn save_part(&self, part: usize) -> Option<SavedPart> {
        let p = self.parts().get(part)?.as_ref()?;
        // A preset (the player's, or an instrument's snapshot) saves
        // its base as the part's file: a reopen loads that by path,
        // with no library scan to find it, and names the preset.
        let user =
            (p.path.as_deref()).filter(|f| p.source.is_some() && crate::instrument::is_preset(f));
        let file_path = if user.is_some() { &p.source } else { &p.path }.clone();
        let path = match file_path {
            Some(path) => path,
            None if p.editor_state.format_tag == "KONTRA"
                || !p.editor_state.history.committed_ops().is_empty() =>
            {
                PathBuf::from(format!("{SCRATCH_PATH_PREFIX}{}", p.name))
            }
            None => return None,
        };
        Some(SavedPart {
            part,
            path,
            preset: user.map(std::path::Path::to_owned),
            channel: p.mix.channel,
            output: p.mix.output,
            gain: p.mix.gain,
            pan: p.mix.pan,
            tune: p.editor_state.instrument_mix.2,
            solo: p.solo,
            mute: p.mute,
            scripts: self.saved_scripts(part),
            delays: p.delays.clone(),
            slot_types: saved_slots(&p.slots()).0,
            slot_responses: saved_slots(&p.slots()).1,
            mixer: p.mixer.edits().to_vec(),
            load_overrides: p.load_overrides.clone(),
            modified: p.modified,
            note_length: p.note_length,
            sound_edits: p.editor_state.sound_edits.clone(),
            editor_ops: p.editor_state.history.committed_ops(),
            direct_controls: p.editor_state.direct_controls.clone(),
            groups_purged: self.saved_purges(part),
            group_levels: self.saved_levels(part),
            group_cycles: self.saved_cycles(part),
            engine_pars: self.saved_engine_pars(part),
        })
    }

    #[must_use]
    pub fn save(&self) -> Saved {
        if let Some(pending) = self.pending_restore() {
            return pending.clone();
        }
        let parts = (0..self.parts().len())
            .filter_map(|part| self.save_part(part))
            // A part still loading saves as what it loads.
            .filter(|p: &SavedPart| !self.running().any(|r| r.part == p.part))
            .chain(self.running().cloned())
            .collect();
        let (console_channels, master_channel) = self.save_console();
        let mut saved = Saved {
            multi: self.multi().map(std::path::Path::to_owned),
            cc_bindings: self.cc_bindings().to_vec(),
            console_channels,
            master_channel,
            ..Saved::new(parts)
        };
        let named = (saved.parts.iter())
            .flat_map(|p| std::iter::once(&p.path).chain(&p.preset))
            .chain(&saved.multi)
            .filter(|p| !is_scratch_path(p));
        saved.ids = named
            .filter_map(|p| crate::relink::identify(&self.libraries, p))
            .collect();
        saved
    }

    /// `saved` with each file it names where it is now: a library that
    /// moved is found by its identity ([`crate::relink::resolve`]).
    fn resolved(&self, saved: &Saved) -> Saved {
        let at = |p: &PathBuf| {
            if is_scratch_path(p) {
                p.clone()
            } else {
                crate::relink::resolve(&self.libraries, p, &saved.ids)
            }
        };
        let mut out = saved.clone();
        for p in &mut out.parts {
            p.path = at(&p.path);
            p.preset = p.preset.as_ref().map(at);
        }
        out.multi = out.multi.as_ref().map(at);
        out
    }

    /// Loads the saved parts whose library was missing, once it is found.
    pub(crate) fn load_pending(&mut self) {
        let awaiting = std::mem::take(&mut self.awaiting);
        if awaiting.is_empty() {
            return;
        }
        let awaiting = match self.post_resolve_pending(awaiting) {
            Ok(()) => return,
            Err(awaiting) => awaiting,
        };
        for (p, ids) in awaiting {
            let saved = Saved {
                ids,
                ..Saved::new(vec![p])
            };
            let saved = self.resolved(&saved);
            let Some(p) = saved.parts.first() else {
                continue;
            };
            if !crate::relink::present(&p.path) {
                self.awaiting.push((p.clone(), saved.ids));
                continue;
            }
            if let Err(e) = self.restore_part(p, &saved.ids) {
                self.notices.push(format!("part {}: {e}", p.part + 1));
            }
        }
    }

    /// Makes the rack `saved`, part by part. A part already as saved stays
    /// as it is, so a host that hands over the same state again (at
    /// creation, then again on activation) loads nothing twice. A part that
    /// fails to load is left empty; its error is returned.
    pub fn restore(&mut self, saved: &Saved) -> Vec<(usize, String)> {
        if self.background_loads() && self.post_restore(saved.clone()) {
            return Vec::new();
        }
        let saved = self.resolved(saved);
        self.apply_restore_common(&saved, None)
    }

    pub(crate) fn apply_restore_prepared(
        &mut self,
        prepared: crate::rack::loader::PreparedRestore,
    ) {
        let multi = prepared.multi_changed.then_some(PrebuiltMulti {
            path: prepared.multi_path,
            engine: prepared.multi_engine,
            notices: prepared.multi_notices,
        });
        let failed = self.apply_restore_common(&prepared.saved, multi);
        for (part, e) in failed {
            self.notices.push(format!("part {}: {e}", part + 1));
        }
    }

    fn apply_restore_common(
        &mut self,
        saved: &Saved,
        prebuilt_multi: Option<PrebuiltMulti>,
    ) -> Vec<(usize, String)> {
        self.awaiting.clear();
        let now = self.save().parts;
        // A state saved before auto-align measured a part still matches it.
        let same = |p: &SavedPart| {
            now.iter().any(|n| {
                n.part == p.part
                    && *n
                        == SavedPart {
                            delays: p.delays.clone().or_else(|| n.delays.clone()),
                            ..p.clone()
                        }
            })
        };
        let kept: Vec<usize> = (saved.parts.iter())
            .filter(|p| same(p))
            .map(|p| p.part)
            .collect();
        // A load still running that the state does not keep is of the rack
        // this replaces.
        let stale: Vec<usize> = (self.running().map(|r| r.part))
            .filter(|n| !kept.contains(n))
            .collect();
        for part in stale {
            self.supersede(Some(part));
        }
        let loaded: Vec<usize> = (self.parts().iter().enumerate())
            .filter_map(|(n, p)| p.as_ref().map(|_| n))
            .filter(|n| !kept.contains(n))
            .collect();
        for part in loaded {
            self.remove(part);
        }
        match prebuilt_multi {
            Some(PrebuiltMulti {
                path,
                engine,
                notices,
            }) => {
                self.install_built_multi_scripts(path.as_deref(), engine, notices);
            }
            None => self.set_multi(saved.multi.as_deref()),
        }
        self.restore_cc_bindings(saved.cc_bindings.clone());
        self.restore_console(&saved.console_channels, saved.master_channel.as_ref());
        let mut failed = Vec::new();
        for p in saved.parts.iter().filter(|p| !kept.contains(&p.part)) {
            if let Err(e) = self.restore_part(p, &saved.ids) {
                if !crate::relink::present(&p.path) {
                    self.awaiting.push((p.clone(), saved.ids.clone()));
                    failed.push((
                        p.part,
                        format!(
                            "{e}; its library moved or is missing: it loads once found (Locate\u{2026} in the browser)"
                        ),
                    ));
                } else {
                    failed.push((p.part, e.to_string()));
                }
            }
        }
        failed
    }

    /// Loads saved part `p` (now, or on the loader thread); how it sat in
    /// the rack comes back once it is in ([`Rack::restored`]).
    pub(crate) fn restore_part(
        &mut self,
        p: &SavedPart,
        ids: &[SavedId],
    ) -> Result<(), crate::Error> {
        if let Some(name) = scratch_name(&p.path) {
            self.create_empty_instrument(p.part, name)?;
            self.restored(p);
            return Ok(());
        }
        let mut job = crate::rack::loader::Job::new(p.part, p.path.clone());
        job.kind = crate::rack::loader::JobKind::Load {
            restore: Some(Box::new((p.clone(), ids.to_vec()))),
            #[cfg(feature = "compat")]
            bases: Vec::new(),
            preset_hint: None,
        };
        self.post(job)
    }

    /// Puts back how saved part `p` sat in the rack, once it is loaded.
    pub(crate) fn restored(&mut self, p: &SavedPart) {
        self.set_mix(
            p.part,
            Mix {
                channel: p.channel,
                output: p.output,
                gain: p.gain,
                pan: p.pan,
                silent: false,
            },
        );
        self.set_solo_mute(p.part, p.solo, p.mute);
        self.set_note_length(p.part, p.note_length);
        if p.tune.is_finite() && p.tune != 0.0 {
            self.set_instrument_tune(p.part, p.tune);
        }
        if let Some(delays) = p.delays.clone() {
            self.set_delays(p.part, delays);
        }
        // Replay order: direct face controls -> Editor Mode ops -> Sound-tab edits.
        // Editor Mode `SetGroupEnvelope` prunes older group Sound edits, and Face
        // envelope writes also record into `sound_edits`, so the newest edit wins
        // across all three views.
        for c in &p.direct_controls {
            let idx = self
                .parts()
                .get(p.part)
                .and_then(Option::as_ref)
                .and_then(|part| part.view.as_ref())
                .and_then(|view| {
                    let widgets = &view.tree().widgets;
                    if !c.widget.is_empty() {
                        widgets
                            .iter()
                            .position(|w| w.name == c.widget)
                            .or_else(|| (c.index < widgets.len()).then_some(c.index))
                    } else {
                        (c.index < widgets.len()).then_some(c.index)
                    }
                });
            if let Some(idx) = idx {
                self.control_with_seq(
                    p.part,
                    idx,
                    None,
                    c.value,
                    kontra_ui_model::UiModifiers::default(),
                    0,
                );
            }
        }
        // The serialized rows belong to the final compilation of each slot.
        // Earlier programs can have a different dialect or widget layout.
        use kontra_protocol::edit::EditOp;
        let mut last = std::collections::HashMap::new();
        for (i, op) in p.editor_ops.iter().enumerate() {
            if let EditOp::RecompileScript { slot } = op {
                last.insert(*slot, i);
            }
        }
        for (i, op) in p.editor_ops.iter().enumerate() {
            let saved = matches!(op, EditOp::RecompileScript {slot} if last.get(slot) == Some(&i))
                .then_some(p.scripts.as_slice());
            let _ = self.apply_editor_op_with_saved(p.part, 0, op.clone(), saved);
        }
        for edit in &p.sound_edits {
            self.set_sound(p.part, edit.group, edit.param, edit.value);
        }
        match &p.preset {
            Some(preset) if preset.is_file() => self.set_preset(p.part, preset),
            Some(_) => self.set_modified(p.part),
            None => {}
        }
        if p.modified {
            self.set_modified(p.part);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parts_group_purges_save_and_an_older_project_reads_without_them() {
        let mut part = SavedPart::new(0, PathBuf::from("piano.nki"), Mix::DEFAULT);
        part.groups_purged = Some(vec![false, true, false]);
        let saved = Saved::new(vec![part.clone()]);
        let back = Saved::read(&saved.write());
        assert_eq!(
            back.parts.first().map(|p| &p.groups_purged),
            Some(&part.groups_purged)
        );
        // A project saved before purges were kept leaves the instrument's own.
        let old = saved
            .write()
            .replace(",\"groups_purged\":[false,true,false]", "");
        assert!(!old.contains("groups_purged"));
        assert_eq!(
            Saved::read(&old)
                .parts
                .first()
                .map(|p| p.groups_purged.clone()),
            Some(None)
        );
    }
}
