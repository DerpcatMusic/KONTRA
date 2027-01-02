//! A preset of the instrument a part already plays (a Kontakt snapshot)
//! recalls into the part instead of loading the instrument again: its
//! plan, samples and effects stay; only the scripts' saved values change,
//! the way the scripts asked ([`Recall`]).

use std::path::Path;
use std::sync::Arc;

use crate::instrument::Preset;
use kontra_engine::{Engine, Plan, Recall, Saved, ir};

use super::command::Recalling;
use super::{Command, Part, Rack, ScriptState};

/// Puts the effect types and responses scripts loaded after `on init` into
/// `plan`'s slots, before its `on init` runs (a load and a restart alike);
/// those the plan took.
pub(crate) fn put_slots(
    plan: &mut Plan,
    slots: &crate::state::LiveSlots,
    rate: u32,
) -> crate::state::LiveSlots {
    let types = (slots.types.iter().copied())
        .filter(|&(at, slot, ty)| plan.load_type(at, slot, ty))
        .collect();
    let responses = (slots.responses.iter())
        .filter(|(at, slot, name)| plan.load_response(*at, *slot, name, rate))
        .cloned()
        .collect();
    // The player's mixer edits go over what the scripts loaded.
    let mixer = crate::mixer::put(plan, &slots.mixer);
    crate::state::LiveSlots {
        types,
        responses,
        mixer,
    }
}

/// `a` and `b` hold the same entries, in any order.
fn same<T: PartialEq>(a: &[T], b: &[T]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.contains(x))
}

/// Lightweight snapshot of the currently loaded part used by the background
/// loader thread to decide whether a preset can recall in place without
/// holding the rack lock during filesystem reads.
#[derive(Clone, Debug)]
pub(crate) struct PresetHint {
    pub(crate) generation: u64,
    pub(crate) source: Option<std::path::PathBuf>,
    pub(crate) has_plan: bool,
    pub(crate) ksp_only: bool,
    pub(crate) slots: Vec<usize>,
    pub(crate) scripts_with_vars: Vec<usize>,
    pub(crate) current_slots: crate::state::LiveSlots,
    pub(crate) load_overrides: std::collections::BTreeMap<String, String>,
}

impl PresetHint {
    pub(crate) fn can_recall(&self, preset: &Preset) -> bool {
        let same_base = self.source.as_deref() == Some(preset.base.as_path());
        let of = |n: usize| {
            let slot = self.slots.get(n)?;
            preset.saved.get(*slot).filter(|v| !v.is_empty())
        };
        let complete = self
            .scripts_with_vars
            .iter()
            .all(|&script| of(script).is_some());
        self.has_plan && same_base && self.ksp_only && complete
    }

    pub(crate) fn user_preset(
        &self,
        user: &crate::presets::UserPreset,
        path: &Path,
    ) -> Option<Preset> {
        let slots = crate::state::live_slots(&user.slot_types, &user.slot_responses, &user.mixer);
        let now = &self.current_slots;
        if !(same(&slots.types, &now.types)
            && same(&slots.responses, &now.responses)
            && same(&slots.mixer, &now.mixer)
            && user.load_overrides == self.load_overrides)
        {
            return None;
        }
        let mut saved = vec![Vec::new(); self.slots.iter().max().map_or(0, |m| m + 1)];
        for (slot, values) in self.slots.iter().zip(&user.scripts) {
            if let Some(s) = saved.get_mut(*slot) {
                s.clone_from(values);
            }
        }
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        Some(Preset {
            name: name.unwrap_or_default(),
            base: user.base.clone(),
            saved,
            effects: false,
        })
    }
}

impl Rack {
    pub(super) fn preset_hint(&self, part: usize) -> Option<PresetHint> {
        let p = self.parts.get(part)?.as_ref()?;
        let has_plan =
            self.base_plans.get(part).and_then(Option::as_ref).is_some() || p.plan.is_some();
        let ksp_only = p
            .script
            .vars
            .iter()
            .all(|v| v.widgets.is_empty() && !v.state);
        let scripts_with_vars = p
            .script
            .vars
            .iter()
            .filter(|v| !v.vars.is_empty())
            .map(|v| v.script)
            .collect();
        Some(PresetHint {
            generation: p.script.generation,
            source: p.source.clone(),
            has_plan,
            ksp_only,
            slots: p.script.slots.clone(),
            scripts_with_vars,
            current_slots: p.slots(),
            load_overrides: p.load_overrides.clone(),
        })
    }

    /// Recalls `preset` into `part` when the part plays the preset's base
    /// file and only KSP scripts; false (nothing done) when it must load. A
    /// Lua script's saved state may pick other samples, so a part with one
    /// always loads; so does a preset with no values for a slot that keeps
    /// some (the base's own apply, which only a load reads).
    pub fn recall(&mut self, part: usize, preset: &Preset, path: Option<&Path>) -> bool {
        // Every recall is newer than a snapshot's still being made: that
        // one never lands (a load moves the part's generation instead).
        self.native.retain(|n| n.part != part);
        let clean_base = self
            .base_plans
            .get(part)
            .and_then(Option::as_ref)
            .map(|(_, plan)| Arc::clone(plan));
        // Values a snapshot does not save (e.g. `make_instr_persistent` view
        // state) keep the part's saved values: a native recall starts a fresh
        // engine from the base plan, so those must be carried with the
        // snapshot's persistent values rather than lost.
        let base_saved = self.saved_scripts(part);
        let Some(Some(p)) = self.parts.get_mut(part) else {
            return false;
        };
        let same = p.source.as_deref() == Some(preset.base.as_path());
        let ksp = (p.script.vars.iter()).all(|v| v.widgets.is_empty() && !v.state);
        let s = &p.script;
        // The preset's values for instrument script `n`, by its slot.
        let of = |n: usize| {
            let slot = s.slots.get(n)?;
            preset.saved.get(*slot).filter(|v| !v.is_empty())
        };
        let complete = (s.vars.iter()).all(|v| v.vars.is_empty() || of(v.script).is_some());
        let Some(plan) = clean_base
            .or_else(|| p.plan.clone())
            .filter(|_| same && ksp && complete)
        else {
            return false;
        };
        let merged: Vec<Vec<String>> = (s.loaded.iter().enumerate())
            .map(|(n, _old)| {
                let base = base_saved.get(n).map_or(&[][..], Vec::as_slice);
                merge_saved(base, of(n).map_or(&[][..], Vec::as_slice))
            })
            .collect();
        let saved_in_place: Vec<Saved> = (s.vars.iter())
            .map(|v| v.recall(of(v.script).map_or(&[], Vec::as_slice)))
            .collect();
        let mut saved_native: Vec<Saved> = (s.vars.iter())
            .map(|v| v.recall(merged.get(v.script).map_or(&[][..], Vec::as_slice)))
            .collect();
        // Type 1 keeps the script's runtime state; a rebuilt engine runs init
        // again, so put the non-snapshot scalars (GGD's `$KitLock`) back too.
        if p.recall.keeps_state()
            && let Some(capture) = p.script.latest.as_deref()
        {
            let kept = crate::persist::transient_saved(&p.script.vars, capture);
            for (dst, src) in saved_native.iter_mut().zip(kept) {
                dst.ints.extend(src.ints);
                dst.texts.extend(src.texts);
                dst.ints.sort_by_key(|&(cell, _)| cell);
                dst.texts.sort_by_key(|&(cell, _)| cell);
            }
        }
        // What a save writes: the snapshot's values over the loaded ones (the
        // base's own persisted values where the snapshot has none).
        let loaded = merged;
        p.name.clone_from(&preset.name);
        p.path = path.map(Path::to_owned);
        p.modified = false;
        p.delays = None;
        p.named.settle();
        if let Some(path) = path.filter(|_| preset.effects && !p.recall.ksp_only()) {
            self.recall_native(part, plan, path, (saved_native, loaded));
            return true;
        }
        match p.recall {
            Recall::Keep | Recall::KeepKspOnly => {
                p.script.loaded = loaded;
                p.script.latest = None;
                let generation = p.script.generation;
                self.send(Command::Recall(Box::new(Recalling {
                    part,
                    generation,
                    saved: saved_in_place.into_boxed_slice(),
                    engine: None,
                })));
            }
            Recall::Restart | Recall::RestartKspOnly => {
                self.restart(part, &plan, saved_native, loaded)
            }
        }
        true
    }

    /// The preset at `path` played by `part`: recalled into it when it plays
    /// its base, else a user preset loads with its values and its scripts'
    /// effect types and responses. None for any other file.
    pub(super) fn load_preset(
        &mut self,
        part: usize,
        path: &Path,
    ) -> Option<Result<(), crate::Error>> {
        if self.parts.get(part).and_then(Option::as_ref).is_some() {
            let preset = crate::instrument::preset(path, &self.known.1)
                .or_else(|| self.user_preset(part, path));
            if let Some(preset) = preset
                && self.recall(part, &preset, Some(path))
            {
                return Some(Ok(()));
            }
        }
        let user = crate::presets::read(path)?;
        let slots = crate::state::live_slots(&user.slot_types, &user.slot_responses, &user.mixer);
        Some(self.load_saved_with_overrides(part, path, &user.scripts, &slots, user.load_overrides))
    }

    /// The user preset at `path` as a [`Preset`] for `part`: its values by
    /// the slot each of the part's scripts sits in. None for other files,
    /// and when its effect types, responses, mixer edits or load options
    /// (drum swaps) differ from the part's (those only a load puts in).
    pub(crate) fn user_preset(&self, part: usize, path: &Path) -> Option<Preset> {
        let user = crate::presets::read(path)?;
        let p = self.parts.get(part)?.as_ref()?;
        let slots = crate::state::live_slots(&user.slot_types, &user.slot_responses, &user.mixer);
        let now = p.slots();
        if !(same(&slots.types, &now.types)
            && same(&slots.responses, &now.responses)
            && same(&slots.mixer, &now.mixer)
            && user.load_overrides == p.load_overrides)
        {
            return None;
        }
        let slots = &p.script.slots;
        let mut saved = vec![Vec::new(); slots.iter().max().map_or(0, |m| m + 1)];
        for (slot, values) in slots.iter().zip(user.scripts) {
            if let Some(s) = saved.get_mut(*slot) {
                *s = values;
            }
        }
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        Some(Preset {
            name: name.unwrap_or_default(),
            base: user.base,
            saved,
            effects: false,
        })
    }

    /// Saves what `part` plays as user preset `name` of `library` under
    /// `folder` (over one of that name only with [`Overwrite::Replace`]),
    /// which it then plays; the file's path.
    ///
    /// [`Overwrite::Replace`]: crate::presets::Overwrite::Replace
    ///
    /// # Errors
    /// As [`crate::presets::save`], and when the part plays nothing.
    pub fn save_preset(
        &mut self,
        part: usize,
        folder: &Path,
        library: &str,
        name: &str,
        overwrite: crate::presets::Overwrite,
    ) -> std::io::Result<std::path::PathBuf> {
        let scripts = self.saved_scripts(part);
        let p = self.parts.get(part).and_then(Option::as_ref);
        let p = p.ok_or_else(|| std::io::Error::other("no instrument in this part"))?;
        let base = p.source.clone();
        let base = base.ok_or_else(|| std::io::Error::other("no instrument in this part"))?;
        let (slot_types, slot_responses, mixer) = crate::state::saved_slots(&p.slots());
        let preset = crate::presets::UserPreset {
            version: crate::presets::VERSION,
            base,
            scripts,
            slot_types,
            slot_responses,
            mixer,
            load_overrides: p.load_overrides.clone(),
        };
        let path = crate::presets::save(folder, library, name, &preset, overwrite)?;
        self.set_preset(part, &path);
        Ok(path)
    }

    /// `part` plays the preset at `path` as saved there (named by its file,
    /// not modified): a script reached it, or it was saved or renamed.
    pub fn set_preset(&mut self, part: usize, path: &Path) {
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.name = named(path);
            p.path = Some(path.to_owned());
            p.modified = false;
            // The player's last move stays live: a later press's name,
            // queued behind this one's, is still followed.
        }
    }

    /// The user preset file `from` was renamed to `to`, or deleted (None):
    /// every part playing it follows, keeping its changed mark; a part
    /// whose file is gone plays on as its base instrument, changed, and is
    /// named by it.
    pub fn preset_moved(&mut self, from: &Path, to: Option<&Path>) {
        for p in self.parts.iter_mut().flatten() {
            if p.path.as_deref() != Some(from) {
                continue;
            }
            match to {
                Some(to) => {
                    p.path = Some(to.to_owned());
                    p.name = named(to);
                }
                None => {
                    p.path.clone_from(&p.source);
                    p.name = p.source.as_deref().map(named).unwrap_or_default();
                    p.modified = true;
                }
            }
        }
    }

    /// Marks `part`'s preset as changed by the player ([`Part::modified`]),
    /// as a project saved it.
    pub fn set_modified(&mut self, part: usize) {
        if let Some(Some(p)) = self.parts.get_mut(part) {
            p.modified = true;
        }
    }

    /// Starts a new engine for `part` on a copy of `plan` with `saved` as its
    /// restored values: `on init` runs again, nothing is read or prepared.
    pub(super) fn restart(
        &mut self,
        part: usize,
        plan: &Plan,
        saved: Vec<Saved>,
        loaded: Vec<Vec<String>>,
    ) {
        let Some(Some(p)) = self.parts.get(part) else {
            return;
        };
        // The part's plan is as it loaded: what its scripts loaded since
        // goes in as a load puts it.
        let slots = p.slots();
        let engine = (self.store.client(), self.rate);
        // Its library's resources are found near the instrument file.
        #[cfg(feature = "compat")]
        let face = (
            p.faces.as_slice(),
            p.source.as_deref().or(p.path.as_deref()),
        );
        #[cfg(not(feature = "compat"))]
        let face = p.source.as_deref().or(p.path.as_deref());
        let started = started(plan.clone(), &slots, saved, engine, face);
        self.restarted(part, started, loaded);
    }

    /// Recalls into the engine the audio side lent, here, and installs it
    /// again with the plan its zone edits left; one whose part moved on
    /// is dropped.
    pub(super) fn recalled(&mut self, mut recalling: Recalling) {
        let Some(mut engine) = recalling.engine.take() else {
            return;
        };
        let part = recalling.part;
        let ours = |p: &Part| p.script.generation == recalling.generation;
        let Some(mut info) = self
            .parts
            .get_mut(part)
            .filter(|p| p.as_ref().is_some_and(ours))
            .and_then(Option::take)
        else {
            return;
        };
        engine.recall(std::mem::take(&mut recalling.saved));
        super::requests::init_tables(&mut engine, &self.store.client());
        info.plan = Some(Arc::clone(engine.plan()));
        // The Sound tab edits from what the recall left, not from before it.
        let revision = info.sounds.revision + 1;
        info.sounds = crate::sound::Sounds::new(self.rate, engine.group_sounds());
        info.sounds.revision = revision;
        info.editor_state.clear_for_recall();
        info.script.level_overrides.clear();
        // The old values may have been read once more while the part faded.
        info.script.controllers.clear();
        info.script.latest = None;
        let mixer_rev = info.mixer.revision + 1;
        // The recalled plan holds what the part loaded with: the player's
        // mixer edits since go over it again.
        let edits = info.mixer.edits().to_vec();
        info.mixer = crate::mixer::Mixer::with_edits(engine.plan(), edits);
        info.mixer.revision = mixer_rev;
        // A capture still out answers the old load: ask the new one afresh.
        info.script.asked = false;
        info.delays = None;
        self.install(part, engine, info);
        self.set_hold(part, super::Hold::flat(0));
    }

    /// `part` plays `started`, its scripts' values saved as `loaded`.
    pub(super) fn restarted(&mut self, part: usize, started: Started, loaded: Vec<Vec<String>>) {
        let Some(mut old) = self.parts.get_mut(part).and_then(Option::take) else {
            return;
        };
        let Started {
            mut engine,
            slots:
                crate::state::LiveSlots {
                    types: slot_types,
                    responses: slot_responses,
                    mixer: edits,
                },
            view,
            diagnostics,
            #[cfg(feature = "compat")]
            snapshot_base,
        } = started;
        #[cfg(feature = "compat")]
        if let Some(base) = snapshot_base
            && let Some(slot) = self.snapshot_bases.get_mut(part)
        {
            *slot = Some(base);
        }
        // What it reports replaces the load's report of the same.
        let same = |d: &ir::Diagnostic, n: &ir::Diagnostic| {
            (d.impact, &d.feature) == (n.impact, &n.feature)
        };
        // Its interface was built anew: an earlier failure no longer stands.
        old.diagnostics.retain(|d| {
            d.feature != crate::view::NOT_BUILT && !diagnostics.iter().any(|n| same(d, n))
        });
        old.diagnostics.extend(diagnostics);
        // Its waveform displays keep the zone samples they show.
        #[cfg(feature = "compat")]
        let view = {
            let waves = &mut old.editor_state.detached_waves;
            if let Some(previous) = old.view.as_mut() {
                *waves = std::mem::take(&mut previous.waves);
            }
            view.map(|v| v.with_waves(std::mem::take(waves)))
        };
        old.editor_state.clear_for_recall();
        old.script.restore_controls(&mut engine);
        let info = Part {
            recall: engine.recall_law(),
            sounds: crate::sound::Sounds::new(self.rate, engine.group_sounds()),
            mixer: {
                let mut mixer = crate::mixer::Mixer::with_edits(engine.plan(), edits);
                mixer.revision = old.mixer.revision + 1;
                mixer
            },
            view,
            plan: Some(Arc::clone(engine.plan())),
            delays: None,
            slot_types,
            slot_responses,
            script: ScriptState {
                tuning: old.script.tuning,
                direct_macros: old.script.direct_macros,
                vars: old.script.vars,
                loaded,
                slots: old.script.slots,
                symbols: old.script.symbols,
                statuses: old.script.statuses,
                load_summary: old.script.load_summary,
                missing_files: old.script.missing_files,
                #[cfg(feature = "compat")]
                resources: old.script.resources,
                ..ScriptState::default()
            },
            ..old
        };
        self.install(part, engine, info);
        self.set_hold(part, super::Hold::flat(0));
    }
}

/// A restarted part: its engine, the slots its plan took, its interface
/// on that engine and what the restart reports.
pub(super) struct Started {
    pub(super) engine: Box<Engine>,
    slots: crate::state::LiveSlots,
    view: Option<crate::view::View>,
    pub(super) diagnostics: Vec<ir::Diagnostic>,
    #[cfg(feature = "compat")]
    pub(super) snapshot_base: Option<Arc<kontra_format_kontakt::SnapshotBase>>,
}

/// `plan` with `slots` (types, responses) put in and `saved` as its
/// restored values, an engine started on it (`on init` runs) and the
/// part's interface (`faces`, of the library at the path) on it. It needs
/// no rack, so it runs on any thread.
pub(super) fn started(
    mut plan: Plan,
    slots: &crate::state::LiveSlots,
    saved: Vec<Saved>,
    (client, rate): (kontra_stream::StreamClient, u32),
    #[cfg(feature = "compat")] (faces, path): (&[Option<crate::ui::Face>], Option<&Path>),
    #[cfg(not(feature = "compat"))] path: Option<&Path>,
) -> Started {
    let slots = put_slots(&mut plan, slots, rate);
    for (script, saved) in plan.scripts.iter_mut().zip(saved) {
        (script.restore, script.restore_texts) = (saved.ints, saved.texts);
    }
    let mut engine = Box::new(Engine::new(Arc::new(plan), client.clone(), rate));
    super::requests::init_tables(&mut engine, &client);
    #[cfg(feature = "compat")]
    let (view, diagnostics) = {
        let pages: Vec<Option<kontra_lua::Ui>> = faces.iter().map(|_| None).collect();
        crate::view::View::of_with_diagnostics(faces, &pages, &engine, path)
    };
    #[cfg(not(feature = "compat"))]
    let (view, diagnostics) = crate::view::View::of_with_diagnostics(&[], &engine, path);
    Started {
        engine,
        slots,
        view,
        diagnostics,
        #[cfg(feature = "compat")]
        snapshot_base: None,
    }
}

/// `base`'s saved values with `snapshot`'s entries replacing the matching
/// variable names (ignoring a variable's sigil and case, as Kontakt does).
fn merge_saved(base: &[String], snapshot: &[String]) -> Vec<String> {
    fn key(v: &str) -> (&str, &str) {
        let name = v.split_once(' ').map_or(v, |(n, _)| n);
        (
            name,
            name.trim_start_matches(['$', '%', '~', '?', '@', '!']),
        )
    }
    let matches = |a: &str, b: &str| {
        let (ka, ba) = key(a);
        let (kb, bb) = key(b);
        ka.eq_ignore_ascii_case(kb) || ba.eq_ignore_ascii_case(bb)
    };
    base.iter()
        .filter(|v| !snapshot.iter().any(|s| matches(s, v)))
        .cloned()
        .chain(snapshot.iter().cloned())
        .collect()
}

/// A part's name when it plays the file at `path`: the file's name.
fn named(path: &Path) -> String {
    (path.file_stem()).map_or_else(String::new, |s| s.to_string_lossy().into_owned())
}
