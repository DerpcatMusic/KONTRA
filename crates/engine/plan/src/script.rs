//! A compiled script as the engine runs it: its immutable [`Executable`],
//! where its callbacks start, and where its controls' values live.

pub use kontra_vm::Executable;
use kontra_vm::{Text, Vm};

use crate::{EnginePar, EnginePars, Plan};

/// A compiled script and where its callbacks start.
#[derive(Clone, Debug)]
pub struct ScriptPlan {
    /// Compiled executable code for this slot (bytecode or foreign machine).
    pub executable: Executable,
    pub callbacks: Callbacks,
    /// Callbacks that may run or wait at once.
    pub coroutines: usize,
    /// Library data arrays `load_array(%x, 2)` reads: (first cell, values).
    pub data: Vec<(u32, Vec<i64>)>,
    /// Text array data prepared from library resources.
    pub text_data: Vec<(u32, Vec<Text>)>,
    /// Absolute folder of the instrument file, when known.
    pub source_folder: Option<Text>,
    /// Absolute library folder, when known.
    pub library_folder: Option<Text>,
    /// The folder of the library's resource container (`$GET_FOLDER_RC_DIR`);
    /// none reads as an empty path, as the manual says.
    pub rc_folder: Option<Text>,
    /// The installed sampler's factory data folder, when one was found.
    pub factory_folder: Option<Text>,
    /// Saved values written after `on init`, before `on persistence_changed`;
    /// sorted by cell (`read_persistent_var` binary-searches a range).
    pub restore: Vec<(u32, i64)>,
    pub restore_texts: Vec<(u32, Text)>,
    pub controls: Controls,
    /// The module parameters its script names, and what each takes.
    pub module_pars: EnginePars,
    /// The performance view the host prepared for it, by file stem: the
    /// one name `load_performance_view` loads.
    pub view: Option<Box<str>>,
    /// The translator's law for each reverb control, keyed by its control identity.
    pub reverb_laws: kontra_ir::ReverbControls<kontra_ir::Law>,
    /// The networks [`EnginePar::ReverbNetwork`] picks from, in order.
    pub reverb_networks: Vec<kontra_ir::Network>,
    /// The rate kind each [`EnginePar::LfoUnit`] value picks, by value: a
    /// free [`kontra_ir::Rate::Hz`] or one-count [`kontra_ir::Rate::Steps`].
    pub lfo_units: Vec<Option<kontra_ir::Rate>>,
    /// The phase warp and shaper each [`EnginePar::WarpMode`] value picks,
    /// by value.
    pub warp_modes: Vec<Option<(kontra_voice::Shape, kontra_voice::Shaper)>>,
    /// The mod oscillator kind each [`EnginePar::ModOscKind`] value picks,
    /// by value.
    pub mod_kinds: Vec<Option<kontra_voice::ModOscKind>>,
    /// What each [`EnginePar::Knob`] sets, through the translator's law.
    pub knobs: Vec<(kontra_ir::KnobTarget, kontra_ir::Law)>,
    /// Reads the array files the script names by path while it initialises.
    pub files: Option<std::sync::Arc<dyn crate::files::Files>>,
    /// The script's arrays: first cell, whether they are text cells, and
    /// name. An array file holds the name of the array it fills.
    pub arrays: Vec<(u32, bool, Box<str>)>,
    /// The release of a note this script played runs its own release
    /// callback, as a key-up would (KSP: `note_off` triggers `on release`);
    /// otherwise only the slots after it see the release.
    pub hears_own_releases: bool,
    /// A key-up this script holds back still ends the notes it played for
    /// the key's length (KSP `play_note(.., -1)`); otherwise they play on
    /// until the script ends them (UVI `postEvent`).
    pub held_release_ends_children: bool,
    /// MIDI controllers that move this script's controls.
    pub links: Vec<CcLink>,
    /// Optional 0-based MIDI channel filter (`None` = omni).
    pub midi_channel: Option<u8>,
}

impl Plan {
    /// Replacing one script must not change any sibling's executable or the
    /// storage allocated to the slot. Checked again at audio-thread delivery.
    #[must_use]
    pub fn accepts_script_swap(
        &self,
        old: &Self,
        slot: usize,
        vms: &[Option<Vm>],
        next: Option<&Vm>,
    ) -> bool {
        if self.scripts.len() != vms.len() || !self.same_slot_layout(old, slot) {
            return false;
        }
        self.scripts
            .iter()
            .zip(vms)
            .enumerate()
            .all(|(i, (script, current))| {
                let candidate = if i == slot { next } else { current.as_ref() };
                candidate.is_none_or(|vm| {
                    vm.is_bound_to(&script.executable)
                        && vm.coroutine_capacity() == script.coroutine_capacity()
                })
            })
    }

    fn same_slot_layout(&self, old: &Self, slot: usize) -> bool {
        self.scripts.len() == old.scripts.len()
            && self
                .scripts
                .get(slot)
                .zip(old.scripts.get(slot))
                .is_some_and(|(a, b)| a.can_replace_in_place(b))
    }

    /// Checks prepared slot storage and output routing before a live edit.
    /// The routing check scans bytecode, so call this on the control thread.
    #[must_use]
    pub fn can_swap_script(&self, old: &Self, slot: usize) -> bool {
        self.same_slot_layout(old, slot) && self.redirects_output() == old.redirects_output()
    }

    #[must_use]
    pub fn redirects_output(&self) -> bool {
        self.scripts.iter().any(ScriptPlan::redirects_output)
    }
}

impl ScriptPlan {
    /// Builds a runtime [`kontra_vm::Vm`] permanently bound to this slot's
    /// immutable [`Executable`]. Not real-time.
    #[must_use]
    pub fn build_vm(&self) -> kontra_vm::Vm {
        kontra_vm::Vm::new(&self.executable, self.coroutines)
    }

    /// Coroutine frame capacity required for this slot's [`Executable`].
    #[must_use]
    pub fn coroutine_capacity(&self) -> usize {
        self.executable.coroutine_capacity(self.coroutines)
    }

    /// The rack builder needs redirect-capable output chains for this slot.
    /// Scan bytecode only on the control thread.
    #[must_use]
    fn redirects_output(&self) -> bool {
        self.executable.as_program().is_some_and(|program| {
            program.code.iter().any(|op| {
                matches!(
                    op,
                    kontra_vm::Op::Host {
                        action: kontra_vm::Action::RedirectOutput,
                        ..
                    }
                )
            })
        })
    }

    /// In-place replacement keeps the existing callback storage and UI store.
    /// A new initializer or a change to controls needs an off-thread rebuild.
    #[must_use]
    fn can_replace_in_place(&self, old: &Self) -> bool {
        self.coroutine_capacity() == old.coroutine_capacity()
            && self.callbacks.init.is_none()
            && self.callbacks.persistence_changed.is_none()
            && self.controls.cells.is_empty()
            && self.controls.entries.is_empty()
            && old.controls.cells.is_empty()
            && old.controls.entries.is_empty()
    }

    /// Whether this slot executes a foreign-language [`kontra_vm::Machine`].
    #[must_use]
    pub fn is_foreign(&self) -> bool {
        self.executable.is_foreign()
    }

    /// A prepared folder by script path kind. Unset library/patch/factory/rc
    /// folders answer an empty path.
    #[must_use]
    pub fn folder(&self, kind: i32) -> Option<Text> {
        match kind {
            // `$GET_FOLDER_INSTALL_DIR` (0): installation root (same as factory dir when known).
            0 | 3 => Some(self.factory_folder.unwrap_or(Text::EMPTY)),
            1 => Some(self.library_folder.unwrap_or(Text::EMPTY)),
            2 => Some(self.source_folder.unwrap_or(Text::EMPTY)),
            4 => Some(self.rc_folder.unwrap_or(Text::EMPTY)),
            _ => None,
        }
    }

    /// Copies a prepared numeric array into its cells.
    pub fn load_number_data(&self, base: u32, len: usize, cells: &mut [i64]) {
        if let Some((_, values)) = self.data.iter().find(|(b, _)| *b == base) {
            let cells = cells.get_mut(base as usize..).unwrap_or_default();
            for (cell, value) in cells.iter_mut().zip(values).take(len) {
                *cell = *value;
            }
        }
    }

    /// What `par` lives on, so the engine can tell a target the
    /// instrument lacks.
    #[must_use]
    pub fn holder(&self, par: EnginePar) -> Holder {
        use kontra_ir::KnobTarget as K;
        match par {
            EnginePar::Knob(n) => match self.knobs.get(usize::from(n)).map(|k| k.0) {
                Some(K::Effect(_) | K::Slot(_) | K::Impulse(_)) => Holder::Slot,
                Some(K::LfoRate | K::LfoSteps | K::LfoWidth | K::LfoPhase | K::LfoWeight(_)) => {
                    Holder::Lfo
                }
                _ => Holder::Group,
            },
            EnginePar::EffectBypass
            | EnginePar::EffectOutput
            | EnginePar::EffectDry
            | EnginePar::SendLevel(_)
            | EnginePar::Reverb(_)
            | EnginePar::ReverbNetwork
            | EnginePar::GainerGain
            | EnginePar::StereoWidth
            | EnginePar::StereoPan
            | EnginePar::Opaque(_) => Holder::Slot,
            EnginePar::SlotKind | EnginePar::EffectSubtype => Holder::SlotKind,
            EnginePar::LfoFade
            | EnginePar::LfoRetrigger
            | EnginePar::LfoUnit
            | EnginePar::LfoDelayUnit
            | EnginePar::LfoNormalize => Holder::Lfo,
            EnginePar::RouteDepth | EnginePar::RouteIntensity => Holder::Route,
            // An envelope's stages live on its modulator: a group without
            // one is a missing target, as for its bypass.
            EnginePar::ModBypass
            | EnginePar::Attack
            | EnginePar::Hold
            | EnginePar::Decay
            | EnginePar::Sustain
            | EnginePar::Release
            | EnginePar::AttackCurve
            | EnginePar::EnvAhd
            | EnginePar::AttackUnit
            | EnginePar::HoldUnit
            | EnginePar::DecayUnit
            | EnginePar::ReleaseUnit
            | EnginePar::Decay1Unit
            | EnginePar::Decay2Unit
            | EnginePar::Decay1
            | EnginePar::BreakLevel
            | EnginePar::Decay2
            | EnginePar::DbdEasy
            | EnginePar::FlexNumStages
            | EnginePar::FlexOneshot
            | EnginePar::FlexLoop
            | EnginePar::FlexLoopStart
            | EnginePar::FlexLoopEnd
            | EnginePar::FlexStageTime
            | EnginePar::FlexStageLevel
            | EnginePar::FlexStageSlope
            | EnginePar::StepSeqNumSteps
            | EnginePar::StepSeqOneshot
            | EnginePar::StepSeqStepValue
            | EnginePar::GlideCoef
            | EnginePar::GlideCoefUnit
            | EnginePar::IntModType
            | EnginePar::IntModSubtype
            | EnginePar::FollowerAttack
            | EnginePar::FollowerRelease
            | EnginePar::FollowerGainBoost
            | EnginePar::FollowerAdaption => Holder::Mod,
            EnginePar::Volume
            | EnginePar::Pan
            | EnginePar::Tune
            | EnginePar::OutputChannel
            | EnginePar::AuxLevel(_) => Holder::Level,
            _ => Holder::Group,
        }
    }

    /// Copies a prepared text array into its cells. Returns false when the resource was not found.
    pub fn load_text_data(&self, base: u32, len: usize, cells: &mut [Text]) -> bool {
        let Some((_, values)) = self.text_data.iter().find(|(b, _)| *b == base) else {
            return false;
        };
        let cells = cells.get_mut(base as usize..).unwrap_or_default();
        for (cell, value) in cells.iter_mut().zip(values).take(len) {
            *cell = *value;
        }
        true
    }
}

/// What an engine parameter lives on ([`ScriptPlan::holder`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    /// The group or the instrument itself.
    Group,
    /// The module in an effect slot.
    Slot,
    /// The slot: its type and subtype answer even when it is empty.
    SlotKind,
    /// One of the group's LFOs.
    Lfo,
    /// One of the group's modulation routes.
    Route,
    /// One of the group's modulators.
    Mod,
    /// A level or output, of a group, the instrument or a bus.
    Level,
}

/// A MIDI controller tied to control `id` (a UI id): its value `v` sets
/// the control to `lo + (from + (to − from)·v/127)·(hi − lo)`, rounded.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CcLink {
    pub cc: u8,
    pub id: i32,
    pub lo: i64,
    pub hi: i64,
    pub from: f32,
    pub to: f32,
}

impl CcLink {
    /// The control's value at controller value `v`.
    #[must_use]
    pub fn value(&self, v: u8) -> i64 {
        let t = f64::from(self.from) + f64::from(self.to - self.from) * f64::from(v) / 127.0;
        self.lo + (t * (self.hi - self.lo) as f64).round() as i64
    }
}

/// A controller that moves a foreign script's control `id` (see
/// [`ir::KnobMod`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnobModPlan {
    pub slot: u8,
    pub id: i32,
    pub source: kontra_ir::Source,
    pub scale: bool,
}

pub use kontra_script_ui::{Controls, LookPars, ParLaw, ParRead, ParWrite};

/// Entry points; a missing callback lets events through unchanged.
#[derive(Clone, Debug, Default)]
pub struct Callbacks {
    pub init: Option<u32>,
    pub note: Option<u32>,
    pub release: Option<u32>,
    pub controller: Option<u32>,
    /// `on rpn` and `on nrpn`, run when a data entry LSB (CC 38) arrives
    /// after an RPN (CC 101/100) or NRPN (CC 99/98) address
    /// (the rpn_audio probe).
    pub rpn: Option<u32>,
    pub nrpn: Option<u32>,
    /// `on poly_at`, run for each polyphonic aftertouch message.
    pub poly_at: Option<u32>,
    /// `on note_controller` and `on midi_in`.
    pub note_controller: Option<u32>,
    pub midi_in: Option<u32>,
    pub persistence_changed: Option<u32>,
    pub listener: Option<u32>,
    pub pgs_changed: Option<u32>,
    /// `on ui_controls`, run first when any control moves.
    pub ui_controls: Option<u32>,
    /// `on ui_update`, run after a control moved.
    pub ui_update: Option<u32>,
    pub async_complete: Option<u32>,
    /// Every control by UI id, with its own `on ui_control` if it has one.
    pub ui_control: Vec<(i32, Option<u32>)>,
    /// A front end's own widget moved ([`kontra_vm::Machine::stage_widget`]).
    pub widget: Option<u32>,
}

impl Callbacks {
    /// Resolve a captured callback entry off the audio thread.
    #[must_use]
    pub fn entry_name(&self, entry: u32) -> String {
        for (at, name) in [
            (self.init, "init"),
            (self.note, "note"),
            (self.release, "release"),
            (self.controller, "controller"),
            (self.rpn, "rpn"),
            (self.nrpn, "nrpn"),
            (self.poly_at, "poly_at"),
            (self.note_controller, "note_controller"),
            (self.midi_in, "midi_in"),
            (self.persistence_changed, "persistence_changed"),
            (self.listener, "listener"),
            (self.pgs_changed, "pgs_changed"),
            (self.ui_controls, "ui_controls"),
            (self.ui_update, "ui_update"),
            (self.async_complete, "async_complete"),
            (self.widget, "widget"),
        ] {
            if at == Some(entry) {
                return name.into();
            }
        }
        self.ui_control
            .iter()
            .find(|(_, at)| *at == Some(entry))
            .map_or_else(
                || format!("entry {entry}"),
                |(id, _)| format!("ui_control {id}"),
            )
    }
}

/// What recalling saved values (a preset of the loaded instrument) does to
/// its scripts (KSP `set_snapshot_type(0..=3)`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recall {
    /// Type 0: `init` runs again on a fresh state, then values land, then
    /// `on persistence_changed` runs; saves/recalls full instrument + KSP state.
    #[default]
    Restart,
    /// Type 1: scripts keep their state (`on init` skipped), values land, then
    /// `on persistence_changed` runs; saves/recalls full instrument + KSP state.
    Keep,
    /// Type 2: `init` runs again; KSP persistent variables only (engine state untouched).
    RestartKspOnly,
    /// Type 3: scripts keep their state (`on init` skipped); KSP persistent variables only.
    KeepKspOnly,
}

impl Recall {
    /// Maps a KSP `set_snapshot_type` value (`0..=3`) while preserving the
    /// KSP-only distinction for types 2 and 3.
    #[must_use]
    pub fn of_type(kind: i64) -> Self {
        match kind {
            1 => Self::Keep,
            2 => Self::RestartKspOnly,
            3 => Self::KeepKspOnly,
            _ => Self::Restart,
        }
    }

    /// The KSP snapshot type number (`0..=3`).
    #[must_use]
    pub const fn snapshot_type(self) -> i32 {
        match self {
            Self::Restart => 0,
            Self::Keep => 1,
            Self::RestartKspOnly => 2,
            Self::KeepKspOnly => 3,
        }
    }

    /// Whether recall keeps script state (skips `on init`): types 1 and 3.
    #[must_use]
    pub const fn keeps_state(self) -> bool {
        matches!(self, Self::Keep | Self::KeepKspOnly)
    }

    /// Whether recall is KSP-only (does not overwrite engine/FX parameters): types 2 and 3.
    #[must_use]
    pub const fn ksp_only(self) -> bool {
        matches!(self, Self::RestartKspOnly | Self::KeepKspOnly)
    }
}

/// One script slot's saved values, as cell writes, each sorted by cell
/// (`read_persistent_var` binary-searches a range).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub ints: Vec<(u32, i64)>,
    pub texts: Vec<(u32, Text)>,
}

#[cfg(test)]
mod tests {
    use super::Controls;

    #[test]
    fn a_cell_finds_the_first_control_on_it() {
        let c = Controls {
            by_cell: vec![(3, 0), (7, 2), (9, 1)],
            ..Controls::default()
        };
        assert_eq!(
            [3, 7, 9, 4].map(|cell| c.of_cell(cell)),
            [Some(0), Some(2), Some(1), None]
        );
    }
}
