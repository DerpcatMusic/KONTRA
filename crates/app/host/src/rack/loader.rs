//! Off-thread instrument, preset, multi, and state-restore loading: the latest
//! load per part wins and [`Rack::finish_loads`] installs it without holding
//! the rack mutex across filesystem I/O or format parsing.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use super::load_journal::LoadJournal;
use super::recall::PresetHint;
#[cfg(feature = "compat")]
use super::{Bank, BankEntry};
use super::{Built, Rack, ir};
use crate::instrument::Preset;
use crate::state::{LiveSlots, Saved, SavedId, SavedPart};

#[cfg(feature = "compat")]
pub(crate) struct BuiltMultiSlot {
    pub at: usize,
    pub own: PathBuf,
    pub built: Built,
    pub bank: Option<Bank>,
    pub channel: u8,
    pub output: u8,
}

#[cfg(feature = "compat")]
pub(crate) struct PreparedMulti {
    pub path: PathBuf,
    pub outputs: Vec<kontra_format_kontakt::OutputStrip>,
    pub midi_ports: Option<[Vec<u32>; 4]>,
    pub multi_engine: Option<Box<kontra_engine::Engine>>,
    pub multi_notices: Vec<String>,
    pub failed: Vec<String>,
    pub slots: Vec<BuiltMultiSlot>,
}

pub(crate) struct PreparedRestore {
    pub restore_gen: u64,
    pub saved: Saved,
    pub multi_changed: bool,
    pub multi_path: Option<PathBuf>,
    pub multi_engine: Option<Box<kontra_engine::Engine>>,
    pub multi_notices: Vec<String>,
}

pub(crate) type MissingOffers = Vec<(String, Option<(PathBuf, PathBuf)>)>;

pub(crate) enum JobKind {
    Load {
        restore: Option<Box<(SavedPart, Vec<SavedId>)>>,
        #[cfg(feature = "compat")]
        bases: Vec<Arc<kontra_format_kontakt::SnapshotBase>>,
        preset_hint: Option<Box<PresetHint>>,
    },
    LoadSaved {
        scripts: Vec<Vec<String>>,
        slots: LiveSlots,
        overrides: BTreeMap<String, String>,
    },
    Restore {
        restore_gen: u64,
        saved: Saved,
        current_multi: Option<PathBuf>,
    },
    #[cfg(feature = "compat")]
    MultiScripts { multi_gen: u64 },
    ResolvePending {
        awaiting: Vec<(SavedPart, Vec<SavedId>)>,
    },
}

pub(crate) struct Job {
    pub part: usize,
    generation: u64,
    pub path: PathBuf,
    pub kind: JobKind,
    known: Arc<Vec<PathBuf>>,
    roots: Arc<Vec<PathBuf>>,
    moved: Vec<(PathBuf, PathBuf)>,
    saves: Option<PathBuf>,
    libraries: Vec<(String, PathBuf, bool)>,
    #[cfg(feature = "compat")]
    snapshot: Option<Arc<kontra_format_kontakt::SnapshotBase>>,
    /// Saved slots/overrides discovered on the loader thread (e.g. non-recall user preset).
    resolved_slots: Option<LiveSlots>,
    resolved_overrides: BTreeMap<String, String>,
}

impl Job {
    pub fn new(part: usize, path: PathBuf) -> Self {
        Self {
            part,
            generation: 0,
            path,
            kind: JobKind::Load {
                restore: None,
                #[cfg(feature = "compat")]
                bases: Vec::new(),
                preset_hint: None,
            },
            known: Arc::default(),
            roots: Arc::default(),
            moved: Vec::new(),
            saves: None,
            libraries: Vec::new(),
            #[cfg(feature = "compat")]
            snapshot: None,
            resolved_slots: None,
            resolved_overrides: BTreeMap::new(),
        }
    }
}

pub(crate) enum Outcome {
    Built(Box<Result<Built, crate::Error>>),
    Recall {
        path: PathBuf,
        preset: Preset,
        hint_generation: Option<u64>,
    },
    #[cfg(feature = "compat")]
    Multi(Result<PreparedMulti, crate::Error>),
    Restore(PreparedRestore),
    #[cfg(feature = "compat")]
    MultiScripts {
        multi_gen: u64,
        path: PathBuf,
        engine: Option<Box<kontra_engine::Engine>>,
        notices: Vec<String>,
    },
    ResolvePending {
        ready: Vec<(SavedPart, Vec<SavedId>)>,
        still_awaiting: Vec<(SavedPart, Vec<SavedId>)>,
        notices: Vec<String>,
    },
}

/// What a job still owes the rack when its load panics, kept from before it ran.
enum Rescue {
    Load(Option<Box<(SavedPart, Vec<SavedId>)>>),
    Restore {
        restore_gen: u64,
        saved: Saved,
    },
    #[cfg(feature = "compat")]
    MultiScripts(u64),
    Resolve(Vec<(SavedPart, Vec<SavedId>)>),
}

impl Rescue {
    fn of(kind: &JobKind) -> Self {
        match kind {
            JobKind::Load { restore, .. } => Self::Load(restore.clone()),
            JobKind::LoadSaved { .. } => Self::Load(None),
            JobKind::Restore {
                restore_gen, saved, ..
            } => Self::Restore {
                restore_gen: *restore_gen,
                saved: saved.clone(),
            },
            #[cfg(feature = "compat")]
            JobKind::MultiScripts { multi_gen } => Self::MultiScripts(*multi_gen),
            JobKind::ResolvePending { awaiting } => Self::Resolve(awaiting.clone()),
        }
    }

    fn outcome(self, job: &mut Job, why: String) -> Outcome {
        let error = crate::Error::Crashed(why);
        match self {
            Self::Load(restore) => {
                job.kind = JobKind::Load {
                    restore,
                    #[cfg(feature = "compat")]
                    bases: Vec::new(),
                    preset_hint: None,
                };
                Outcome::Built(Box::new(Err(error)))
            }
            // The parts still load one by one; only the multi script is lost.
            Self::Restore { restore_gen, saved } => Outcome::Restore(PreparedRestore {
                restore_gen,
                multi_changed: true,
                multi_path: saved.multi.clone(),
                multi_engine: None,
                multi_notices: vec![format!("project restore: {error}")],
                saved,
            }),
            #[cfg(feature = "compat")]
            Self::MultiScripts(multi_gen) => Outcome::MultiScripts {
                multi_gen,
                path: job.path.clone(),
                engine: None,
                notices: vec![format!("multi script: {}: {error}", job.path.display())],
            },
            Self::Resolve(awaiting) => Outcome::ResolvePending {
                ready: Vec::new(),
                still_awaiting: awaiting,
                notices: vec![format!("finding moved instruments: {error}")],
            },
        }
    }
}

/// Runs `job` so that a panic in a reader costs that load and nothing else:
/// the loader thread and the loads queued behind it go on.
fn run_guarded(
    job: &mut Job,
    rate: u32,
    store: &mut super::Store,
    journal: Option<&LoadJournal>,
) -> Outcome {
    let rescue = Rescue::of(&job.kind);
    let subject = match &rescue {
        Rescue::Restore { saved, .. } => saved.multi.clone(),
        _ => Some(job.path.clone()),
    }
    .filter(|p| !p.as_os_str().is_empty());
    let running = journal
        .zip(subject)
        .and_then(|(journal, path)| Some((journal, journal.begin(&path)?)));
    let mut why = String::new();
    let outcome = moose_core::diagnostics::capture_panic_boundary_with(
        "kontra_load",
        None,
        || Some(run_job(job, rate, store)),
        |message| message.clone_into(&mut why),
    );
    if let Some((journal, running)) = running {
        journal.end(running);
    }
    outcome.unwrap_or_else(|| {
        // Leave behind whatever this load had half queued.
        *store = store.loader();
        rescue.outcome(job, why)
    })
}

/// Aux sends of an instrument that a multi's aux strips can fill.
#[cfg(feature = "compat")]
const AUX_SENDS: usize = 8;

type Done = (Job, Outcome);

#[derive(Default)]
pub(crate) struct Loads {
    thread: Option<(mpsc::Sender<Job>, mpsc::Receiver<Done>)>,
    latest: Vec<u64>,
    running: Vec<(usize, u64, SavedPart, bool)>,
    restore_gen: u64,
    restores_in_flight: usize,
    pending_restore: Option<(u64, Saved)>,
    multi_gen: u64,
    pending_ops: usize,
    journal: Option<Arc<LoadJournal>>,
}

/// What a multi holds that the rack cannot: its loader drops each of these.
#[cfg(feature = "compat")]
pub(super) fn multi_losses(
    outputs: &[kontra_format_kontakt::OutputStrip],
    slots: &[kontra_format_kontakt::Slot],
    first_part: usize,
) -> Vec<String> {
    let mut lost = Vec::new();
    let room = super::MAX_PARTS.saturating_sub(first_part);
    for slot in slots.iter().skip(room) {
        lost.push(format!(
            "slot {} ({}): not loaded, the rack has no part left for it",
            slot.index + 1,
            slot.instrument.name
        ));
    }
    let mains: Vec<_> = outputs.iter().filter(|o| o.routing < 0).collect();
    for slot in slots.iter().take(room) {
        let name = format!("slot {} ({})", slot.index + 1, slot.instrument.name);
        let wanted = usize::from(slot.output);
        let output = (mains.iter().position(|s| s.index == wanted)).unwrap_or(wanted);
        if output >= super::OUTPUTS {
            lost.push(format!(
                "{name}: plays into output {} because output {} does not exist here",
                super::OUTPUTS,
                output + 1
            ));
        }
        for (program, instrument) in slot.bank.iter().filter(|(p, _)| *p > 127) {
            lost.push(format!(
                "{name}: bank program {program} ({}) is past MIDI program 127 and was dropped",
                instrument.name
            ));
        }
    }
    let mut taken = [false; AUX_SENDS];
    for aux in outputs.iter().filter(|o| o.routing >= 0) {
        let effects = aux.fx.iter().flatten().count();
        if effects == 0 {
            continue;
        }
        let name = format!("aux {} ({})", i32::from(aux.routing) + 1, aux.name);
        let at = usize::try_from(aux.routing).unwrap_or(usize::MAX);
        let Some(taken) = taken.get_mut(at) else {
            lost.push(format!(
                "{name}: {effects} effect(s) dropped, past the {AUX_SENDS} aux sends"
            ));
            continue;
        };
        if std::mem::replace(taken, true) {
            lost.push(format!(
                "{name}: {effects} effect(s) dropped, another aux uses this send"
            ));
            continue;
        }
        if effects > 1 {
            lost.push(format!(
                "{name}: only the first of {effects} effects is used"
            ));
        }
        let own = (slots.iter().take(room))
            .filter(|s| s.instrument.sends.get(at).is_some_and(Option::is_some))
            .count();
        if own > 0 {
            lost.push(format!(
                "{name}: not applied to {own} slot(s) whose instrument has its own effect on this send"
            ));
        }
    }
    lost
}

fn compute_offers(diagnostics: &[ir::Diagnostic], roots: &[PathBuf]) -> MissingOffers {
    crate::relink::missing(diagnostics)
        .into_iter()
        .map(|(summary, first)| {
            let found = crate::relink::find(roots, &first);
            (summary, found)
        })
        .collect()
}

#[cfg(feature = "compat")]
fn snapshot(
    job: &mut Job,
    resolved: &std::path::Path,
    bases: &mut Vec<Arc<kontra_format_kontakt::SnapshotBase>>,
    has_restore: bool,
) -> Option<Result<kontra_engine::ir::Instrument, crate::Error>> {
    if !resolved
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
        || has_restore
    {
        return None;
    }
    let preset = crate::instrument::preset(resolved, &job.known)?;
    let held = std::mem::take(bases)
        .into_iter()
        .find(|b| b.path() == preset.base);
    let key = crate::instrument::read_key(resolved, &[], &job.known);
    if let Some(hit) = key.as_ref().and_then(crate::instrument::recalled) {
        job.snapshot = held;
        return Some(Ok(hit));
    }
    let base = held.or_else(|| {
        Some(Arc::new(
            kontra_format_kontakt::open_snapshot_base(&preset.base).ok()?,
        ))
    })?;
    let read = kontra_format_kontakt::load_snapshot_onto(&base, resolved, &job.known);
    job.snapshot = Some(base);
    if let (Some(key), Ok(read)) = (key, &read) {
        crate::instrument::remember(key, read);
    }
    Some(read.map_err(Into::into))
}

struct ReadSpec<'a> {
    resolved: &'a std::path::Path,
    restore: Option<&'a (SavedPart, Vec<SavedId>)>,
    scripts_override: Option<&'a [Vec<String>]>,
    overrides_override: Option<&'a BTreeMap<String, String>>,
}

fn read_instrument(
    job: &mut Job,
    spec: ReadSpec<'_>,
    #[cfg(feature = "compat")] bases: &mut Vec<Arc<kontra_format_kontakt::SnapshotBase>>,
    rate: u32,
    store: &mut super::Store,
) -> Result<Built, crate::Error> {
    let ReadSpec {
        resolved,
        restore,
        scripts_override,
        overrides_override,
    } = spec;
    #[cfg(feature = "compat")]
    let snap = if scripts_override.is_none() {
        snapshot(job, resolved, bases, restore.is_some())
    } else {
        None
    };
    #[cfg(not(feature = "compat"))]
    let snap: Option<Result<kontra_engine::ir::Instrument, crate::Error>> = None;
    let scripts =
        scripts_override.unwrap_or_else(|| restore.map_or(&[][..], |(p, _)| &p.scripts[..]));
    let overrides = overrides_override
        .cloned()
        .or_else(|| restore.map(|(p, _)| p.load_overrides.clone()))
        .unwrap_or_default();
    let mut instrument = match snap {
        Some(read) => read?,
        None => crate::instrument::read_saved_with_roots(
            resolved, scripts, &job.known, &job.roots, &overrides,
        )?,
    };
    let mut restored = Vec::new();
    if scripts_override.is_some() {
        for (script, saved) in instrument.scripts.iter_mut().zip(scripts) {
            script.saved.clone_from(saved);
        }
        instrument.recalled = false;
    } else if let Some((p, _)) = restore {
        for (script, saved) in instrument.scripts.iter_mut().zip(scripts) {
            script.saved.clone_from(saved);
        }
        instrument.recalled = false;
        // The groups the part's scripts had loaded or purged come back so,
        // as Kontakt restores them: a script that purges only from its
        // controls never runs that again on reopen.
        if let Some(purged) = p
            .groups_purged
            .as_ref()
            .filter(|v| v.len() == instrument.groups.len())
        {
            for (group, &purged) in instrument.groups.iter_mut().zip(purged) {
                group.purged = purged;
            }
        }
        if let Some(cycles) = &p.group_cycles {
            for (group, &on) in instrument.groups.iter_mut().zip(cycles) {
                group.cycling = group.cycling.map(|_| on);
            }
        }
        if let Some(levels) = p
            .group_levels
            .as_ref()
            .filter(|v| v.len() == instrument.groups.len())
        {
            for (group, &[gain, pan, tune]) in instrument.groups.iter_mut().zip(levels) {
                // Silence is no number of decibels; this low it is inaudible.
                group.volume_db = (20.0 * gain.max(1e-15).log10()) as f32;
                group.pan = pan.clamp(-1.0, 1.0) as f32;
                group.tune = tune;
                restored.push(kontra_engine::Level {
                    gain: gain.max(0.0) as f32,
                    pan: group.pan,
                    tune,
                });
            }
        }
    }
    let mut built = Rack::build_part(
        instrument,
        rate,
        store,
        &job.moved,
        job.saves.as_deref(),
        &overrides,
    );
    built.offers = Some(compute_offers(&built.loaded.diagnostics, &job.roots));
    built.levels = restored;
    Ok(built)
}

#[cfg(feature = "compat")]
fn read_multi(
    job: &Job,
    resolved: PathBuf,
    rate: u32,
    store: &mut super::Store,
) -> Result<PreparedMulti, crate::Error> {
    let mut loaded =
        kontra_format_kontakt::multi_load(&resolved, None, &kontra_library::kontakt::candidates())?;
    loaded
        .failed
        .extend(Rack::multi_script_notices(loaded.script_diagnostics));
    if loaded.slots.is_empty() {
        return Err(crate::Error::Multi(loaded.failed.join("; ")));
    }
    if loaded.slots.iter().any(|s| s.sounds) {
        for s in loaded.slots.iter().filter(|s| !s.sounds) {
            loaded.failed.push(format!(
                "slot {} ({}): sounds nothing itself and no part is on its channel, so its notes reach nothing",
                s.index + 1,
                s.instrument.name
            ));
        }
        loaded.slots.retain(|s| s.sounds);
    }
    loaded
        .failed
        .extend(multi_losses(&loaded.outputs, &loaded.slots, job.part));
    if let ([slot], Some(name)) = (loaded.slots.as_mut_slice(), resolved.file_stem()) {
        slot.instrument.name = name.to_string_lossy().into_owned();
    }
    let (multi_engine, multi_notices) = Rack::build_multi_engine(rate, store, loaded.scripts);
    let main_strips: Vec<&kontra_format_kontakt::OutputStrip> =
        loaded.outputs.iter().filter(|o| o.routing < 0).collect();
    let aux_strips: Vec<&kontra_format_kontakt::OutputStrip> =
        loaded.outputs.iter().filter(|o| o.routing >= 0).collect();
    let failed: Vec<String> = loaded
        .failed
        .iter()
        .map(|f| format!("{}: {f}", resolved.display()))
        .collect();
    let mut slots = Vec::new();
    for (at, slot) in (job.part..super::MAX_PARTS).zip(loaded.slots) {
        let own = resolved.join(slot.index.to_string());
        let apply_strip_fx = |inst: &mut ir::Instrument, out_slot: u16| {
            if let Some(strip) = main_strips
                .iter()
                .find(|s| s.index == usize::from(out_slot))
                .or_else(|| main_strips.get(usize::from(out_slot)))
            {
                for fx in strip.fx.iter().flatten() {
                    inst.main.push(Some(fx.clone()));
                }
            }
            for aux in &aux_strips {
                let Ok(aux_idx) = usize::try_from(aux.routing) else {
                    continue;
                };
                if aux_idx >= AUX_SENDS {
                    continue;
                }
                if let Some(first_fx) = aux.fx.iter().flatten().next() {
                    if inst.sends.len() <= aux_idx {
                        inst.sends.resize(aux_idx + 1, None);
                    }
                    if let Some(slot_ref) = inst.sends.get_mut(aux_idx)
                        && slot_ref.is_none()
                    {
                        *slot_ref = Some(first_fx.clone());
                    }
                }
            }
        };
        let mut instrument = slot.instrument;
        instrument.source_path = Some(own.clone());
        apply_strip_fx(&mut instrument, slot.output);
        let initial_prog = u8::try_from(slot.program).unwrap_or(0).min(127);
        let bank = if !slot.bank.is_empty() {
            let mut programs = BTreeMap::new();
            programs.insert(
                initial_prog,
                BankEntry {
                    program: initial_prog,
                    name: instrument.name.clone(),
                    instrument: Arc::new(instrument.clone()),
                    source_path: Some(own.clone()),
                },
            );
            for (prog_id, mut bank_inst) in slot.bank {
                if let Ok(prog) = u8::try_from(prog_id)
                    && prog <= 127
                {
                    let prog_path = own.join(format!("p{prog}"));
                    bank_inst.source_path = Some(prog_path.clone());
                    apply_strip_fx(&mut bank_inst, slot.output);
                    programs.insert(
                        prog,
                        BankEntry {
                            program: prog,
                            name: bank_inst.name.clone(),
                            instrument: Arc::new(bank_inst),
                            source_path: Some(prog_path),
                        },
                    );
                }
            }
            Some(Bank {
                active: initial_prog,
                programs,
            })
        } else {
            None
        };
        let mut built = Rack::build_part(
            instrument,
            rate,
            store,
            &job.moved,
            job.saves.as_deref(),
            &BTreeMap::new(),
        );
        built.offers = Some(compute_offers(&built.loaded.diagnostics, &job.roots));
        let channel = u8::try_from(slot.channel)
            .ok()
            .filter(|&c| c <= 64)
            .unwrap_or(0);
        let resolved_out = main_strips
            .iter()
            .position(|s| s.index == usize::from(slot.output))
            .unwrap_or(usize::from(slot.output));
        let output = u8::try_from(resolved_out.min(super::OUTPUTS - 1)).unwrap_or(0);
        slots.push(BuiltMultiSlot {
            at,
            own,
            built,
            bank,
            channel,
            output,
        });
    }
    Ok(PreparedMulti {
        path: resolved,
        outputs: loaded.outputs,
        midi_ports: loaded.midi_ports,
        multi_engine,
        multi_notices,
        failed,
        slots,
    })
}

fn resolve_saved(libraries: &[(String, PathBuf, bool)], saved: &Saved) -> Saved {
    let at = |p: &PathBuf| crate::relink::resolve(libraries, p, &saved.ids);
    let mut out = saved.clone();
    for p in &mut out.parts {
        p.path = at(&p.path);
        p.preset = p.preset.as_ref().map(at);
    }
    out.multi = out.multi.as_ref().map(at);
    out
}

fn run_job(job: &mut Job, rate: u32, store: &mut super::Store) -> Outcome {
    #[cfg(test)]
    match job.path.file_name().and_then(|n| n.to_str()) {
        Some("injected-panic.sfz") => panic!("injected reader panic"),
        Some("injected-abort.sfz") => std::process::abort(),
        _ => {}
    }
    let kind = std::mem::replace(
        &mut job.kind,
        JobKind::Load {
            restore: None,
            #[cfg(feature = "compat")]
            bases: Vec::new(),
            preset_hint: None,
        },
    );
    match kind {
        JobKind::Load {
            restore,
            #[cfg(feature = "compat")]
            mut bases,
            preset_hint,
        } => {
            let resolved = if let Some(ref pair) = restore {
                crate::relink::resolve(&job.libraries, &job.path, &pair.1)
            } else {
                crate::relink::resolve(&job.libraries, &job.path, &[])
            };
            job.path.clone_from(&resolved);
            if restore.is_none() {
                // Check in-place preset recall (`.nksn` or `.kontra`) and user preset load off-lock.
                if let Some(hint) = preset_hint.as_deref()
                    && let Some(preset) = crate::instrument::preset(&resolved, &job.known)
                    && hint.can_recall(&preset)
                {
                    return Outcome::Recall {
                        path: resolved,
                        preset,
                        hint_generation: Some(hint.generation),
                    };
                }
                if let Some(user) = crate::presets::read(&resolved) {
                    if let Some(hint) = preset_hint.as_deref()
                        && let Some(preset) = hint.user_preset(&user, &resolved)
                        && hint.can_recall(&preset)
                    {
                        return Outcome::Recall {
                            path: resolved,
                            preset,
                            hint_generation: Some(hint.generation),
                        };
                    }
                    let slots = crate::state::live_slots(
                        &user.slot_types,
                        &user.slot_responses,
                        &user.mixer,
                    );
                    let overrides = user.load_overrides;
                    let built = read_instrument(
                        job,
                        ReadSpec {
                            resolved: &resolved,
                            restore: None,
                            scripts_override: Some(&user.scripts),
                            overrides_override: Some(&overrides),
                        },
                        #[cfg(feature = "compat")]
                        &mut bases,
                        rate,
                        store,
                    );
                    job.resolved_slots = Some(slots);
                    job.resolved_overrides = overrides;
                    return Outcome::Built(Box::new(built));
                }
                #[cfg(feature = "compat")]
                if kontra_format_kontakt::is_multi(&resolved) {
                    return Outcome::Multi(read_multi(job, resolved, rate, store));
                }
            }
            let built = read_instrument(
                job,
                ReadSpec {
                    resolved: &resolved,
                    restore: restore.as_deref(),
                    scripts_override: None,
                    overrides_override: None,
                },
                #[cfg(feature = "compat")]
                &mut bases,
                rate,
                store,
            );
            job.kind = JobKind::Load {
                restore,
                #[cfg(feature = "compat")]
                bases: Vec::new(),
                preset_hint: None,
            };
            Outcome::Built(Box::new(built))
        }
        JobKind::LoadSaved {
            scripts,
            slots,
            overrides,
        } => {
            let resolved = crate::relink::resolve(&job.libraries, &job.path, &[]);
            job.path.clone_from(&resolved);
            #[cfg(feature = "compat")]
            let mut no_bases = Vec::new();
            let built = read_instrument(
                job,
                ReadSpec {
                    resolved: &resolved,
                    restore: None,
                    scripts_override: Some(&scripts),
                    overrides_override: Some(&overrides),
                },
                #[cfg(feature = "compat")]
                &mut no_bases,
                rate,
                store,
            );
            job.resolved_slots = Some(slots);
            job.resolved_overrides = overrides;
            Outcome::Built(Box::new(built))
        }
        JobKind::Restore {
            restore_gen,
            saved,
            current_multi,
        } => {
            let resolved = resolve_saved(&job.libraries, &saved);
            let multi_changed = resolved.multi.as_deref() != current_multi.as_deref();
            #[cfg(feature = "compat")]
            let (multi_engine, multi_notices) = if multi_changed {
                if let Some(ref mp) = resolved.multi {
                    Rack::read_multi_engine(rate, store, mp)
                } else {
                    (None, Vec::new())
                }
            } else {
                (None, Vec::new())
            };
            #[cfg(not(feature = "compat"))]
            let (multi_engine, multi_notices) = (None, Vec::new());
            let multi_path = resolved.multi.clone();
            Outcome::Restore(PreparedRestore {
                restore_gen,
                saved: resolved,
                multi_changed,
                multi_path,
                multi_engine,
                multi_notices,
            })
        }
        #[cfg(feature = "compat")]
        JobKind::MultiScripts { multi_gen } => {
            let resolved = crate::relink::resolve(&job.libraries, &job.path, &[]);
            let (engine, notices) = Rack::read_multi_engine(rate, store, &resolved);
            Outcome::MultiScripts {
                multi_gen,
                path: resolved,
                engine,
                notices,
            }
        }
        JobKind::ResolvePending { awaiting } => {
            let mut ready = Vec::new();
            let mut still_awaiting = Vec::new();
            for (p, ids) in awaiting {
                let single = Saved {
                    ids,
                    ..Saved::new(vec![p])
                };
                let resolved = resolve_saved(&job.libraries, &single);
                let Some(part) = resolved.parts.into_iter().next() else {
                    continue;
                };
                if crate::relink::present(&part.path) {
                    ready.push((part, resolved.ids));
                } else {
                    still_awaiting.push((part, resolved.ids));
                }
            }
            Outcome::ResolvePending {
                ready,
                still_awaiting,
                notices: Vec::new(),
            }
        }
    }
}

impl Rack {
    /// Records each load in `dir` while it runs, and reports the loads that an
    /// earlier process did not survive. Call before [`Self::load_in_background`].
    pub fn journal_loads(&mut self, dir: PathBuf) {
        let (journal, interrupted) = LoadJournal::open(dir);
        self.notices.extend(interrupted);
        self.loads.journal = Some(Arc::new(journal));
    }

    pub fn load_in_background(&mut self, ready: impl Fn() + Send + 'static) {
        let (jobs, take) = mpsc::channel::<Job>();
        let (give, done) = mpsc::channel();
        let (rate, mut store) = (self.rate, self.store.loader());
        let journal = self.loads.journal.clone();
        let started = std::thread::Builder::new()
            .name("kontra-loader".into())
            .spawn(move || {
                for mut job in take {
                    let outcome = run_guarded(&mut job, rate, &mut store, journal.as_deref());
                    if give.send((job, outcome)).is_err() {
                        return;
                    }
                    ready();
                }
            });
        match started {
            Ok(_) => self.loads.thread = Some((jobs, done)),
            Err(e) => self.notices.push(format!(
                "could not start the loading thread: {e}; loading blocks the rack instead"
            )),
        }
    }

    pub(crate) fn background_loads(&self) -> bool {
        self.loads.thread.is_some()
    }

    #[must_use]
    pub fn has_pending_restore(&self) -> bool {
        self.loads.restores_in_flight > 0
    }

    pub(crate) fn pending_restore(&self) -> Option<&Saved> {
        self.loads.pending_restore.as_ref().map(|(_, s)| s)
    }

    pub(crate) fn next_multi_gen(&mut self) -> u64 {
        self.loads.multi_gen = self.loads.multi_gen.wrapping_add(1);
        self.loads.multi_gen
    }

    fn fill_context(&self, job: &mut Job) {
        job.known = Arc::clone(&self.known.1);
        job.roots = Arc::clone(&self.roots);
        job.moved.clone_from(&self.moved);
        job.saves.clone_from(&self.saves);
        job.libraries.clone_from(&self.libraries);
    }

    pub(crate) fn post_restore(&mut self, saved: Saved) -> bool {
        let Some((jobs, _)) = &self.loads.thread else {
            return false;
        };
        self.loads.restore_gen = self.loads.restore_gen.wrapping_add(1);
        let restore_gen = self.loads.restore_gen;
        // Supersede any older queued multi-script job immediately.
        self.loads.multi_gen = self.loads.multi_gen.wrapping_add(1);
        let mut job = Job::new(0, PathBuf::new());
        job.kind = JobKind::Restore {
            restore_gen,
            saved: saved.clone(),
            current_multi: self.multi.clone(),
        };
        self.fill_context(&mut job);
        if jobs.send(job).is_ok() {
            self.loads.restores_in_flight += 1;
            self.loads.pending_ops += 1;
            self.loads.pending_restore = Some((restore_gen, saved));
            true
        } else {
            false
        }
    }

    #[cfg(feature = "compat")]
    pub(crate) fn post_multi_scripts(&mut self, path: PathBuf) -> bool {
        if self.loads.thread.is_none() {
            return false;
        }
        let multi_gen = self.next_multi_gen();
        let mut job = Job::new(0, path);
        job.kind = JobKind::MultiScripts { multi_gen };
        self.fill_context(&mut job);
        let Some((jobs, _)) = &self.loads.thread else {
            return false;
        };
        if jobs.send(job).is_ok() {
            self.loads.pending_ops += 1;
            true
        } else {
            false
        }
    }

    pub(crate) fn post_resolve_pending(
        &mut self,
        awaiting: Vec<(SavedPart, Vec<SavedId>)>,
    ) -> Result<(), Vec<(SavedPart, Vec<SavedId>)>> {
        let Some((jobs, _)) = &self.loads.thread else {
            return Err(awaiting);
        };
        let mut job = Job::new(0, PathBuf::new());
        job.kind = JobKind::ResolvePending { awaiting };
        self.fill_context(&mut job);
        match jobs.send(job) {
            Ok(()) => {
                self.loads.pending_ops += 1;
                Ok(())
            }
            Err(mpsc::SendError(job)) => match job.kind {
                JobKind::ResolvePending { awaiting } => Err(awaiting),
                _ => Ok(()),
            },
        }
    }

    pub(crate) fn post(&mut self, mut job: Job) -> Result<(), crate::Error> {
        if let Some(progress) = self.store.progress() {
            progress.begin();
        }
        let loads = &mut self.loads;
        loads.latest.resize(loads.latest.len().max(job.part + 1), 0);
        if let Some(latest) = loads.latest.get_mut(job.part) {
            *latest += 1;
            job.generation = *latest;
        }
        self.fill_context(&mut job);
        let saved = match &job.kind {
            JobKind::Load {
                restore: Some(pair),
                ..
            } => pair.0.clone(),
            _ => SavedPart::new(job.part, job.path.clone(), self.mix_of(job.part)),
        };
        let loads = &mut self.loads;
        loads.running.retain(|r| r.0 != job.part);
        loads.running.push((job.part, job.generation, saved, false));
        let mut job = match &loads.thread {
            Some((jobs, _)) => match jobs.send(job) {
                Ok(()) => return Ok(()),
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        let journal = self.loads.journal.clone();
        let outcome = run_guarded(&mut job, self.rate, &mut self.store, journal.as_deref());
        self.land_outcome(job, outcome)
    }

    fn land_outcome(&mut self, job: Job, outcome: Outcome) -> Result<(), crate::Error> {
        match outcome {
            Outcome::Restore(prepared) => {
                self.loads.restores_in_flight = self.loads.restores_in_flight.saturating_sub(1);
                self.loads.pending_ops = self.loads.pending_ops.saturating_sub(1);
                if self
                    .loads
                    .pending_restore
                    .as_ref()
                    .is_some_and(|(gen_id, _)| *gen_id == prepared.restore_gen)
                {
                    self.loads.pending_restore = None;
                }
                if prepared.restore_gen == self.loads.restore_gen {
                    self.apply_restore_prepared(prepared);
                }
                Ok(())
            }
            #[cfg(feature = "compat")]
            Outcome::MultiScripts {
                multi_gen,
                path,
                engine,
                notices,
            } => {
                self.loads.pending_ops = self.loads.pending_ops.saturating_sub(1);
                if multi_gen == self.loads.multi_gen {
                    self.install_built_multi_scripts(Some(&path), engine, notices);
                }
                Ok(())
            }
            Outcome::ResolvePending {
                ready,
                still_awaiting,
                notices,
            } => {
                self.loads.pending_ops = self.loads.pending_ops.saturating_sub(1);
                self.notices.extend(notices);
                self.awaiting.extend(still_awaiting);
                for (p, ids) in ready {
                    if let Err(e) = self.restore_part(&p, &ids) {
                        self.notices.push(format!("part {}: {e}", p.part + 1));
                    }
                }
                Ok(())
            }
            Outcome::Recall {
                path,
                preset,
                hint_generation,
            } => {
                self.loads
                    .running
                    .retain(|r| (r.0, r.1) != (job.part, job.generation));
                if self.loads.latest.get(job.part) != Some(&job.generation) {
                    return Ok(());
                }
                let same_gen = hint_generation.is_none_or(|expected_gen| {
                    self.parts
                        .get(job.part)
                        .and_then(Option::as_ref)
                        .is_some_and(|p| p.script.generation() == expected_gen)
                });
                if !same_gen || !self.recall(job.part, &preset, Some(&path)) {
                    // Concurrent part state change invalidated the recall hint; reload in full.
                    let mut fallback = Job::new(job.part, path);
                    fallback.kind = JobKind::Load {
                        restore: None,
                        #[cfg(feature = "compat")]
                        bases: Vec::new(),
                        preset_hint: None,
                    };
                    self.post(fallback)?;
                }
                Ok(())
            }
            #[cfg(feature = "compat")]
            Outcome::Multi(prepared) => {
                self.loads
                    .running
                    .retain(|r| (r.0, r.1) != (job.part, job.generation));
                if self.loads.latest.get(job.part) != Some(&job.generation) {
                    return Ok(());
                }
                self.install_prepared_multi(prepared?)
            }
            Outcome::Built(built) => self.land_built(job, *built),
        }
    }

    fn land_built(
        &mut self,
        job: Job,
        built: Result<Built, crate::Error>,
    ) -> Result<(), crate::Error> {
        self.loads
            .running
            .retain(|r| (r.0, r.1) != (job.part, job.generation));
        if self.loads.latest.get(job.part) != Some(&job.generation) {
            return Ok(());
        }
        let restore = match &job.kind {
            JobKind::Load { restore, .. } => restore.as_deref(),
            _ => None,
        };
        let slots = job
            .resolved_slots
            .clone()
            .or_else(|| {
                restore.map(|(p, _)| {
                    crate::state::live_slots(&p.slot_types, &p.slot_responses, &p.mixer)
                })
            })
            .unwrap_or_default();
        let overrides = if !job.resolved_overrides.is_empty() {
            job.resolved_overrides.clone()
        } else {
            restore
                .map(|(p, _)| p.load_overrides.clone())
                .unwrap_or_default()
        };
        // Async `Rack::load` of a standalone instrument clears any previous `.nkb` bank on this part.
        if let Some(slot_bank) = self.banks.get_mut(job.part) {
            *slot_bank = None;
        }
        if let Some(flag) = self.channels.has_bank.get(job.part) {
            flag.store(false, std::sync::atomic::Ordering::Release);
        }
        self.install_built(job.part, built?, Some(job.path), &slots, overrides)?;
        #[cfg(feature = "compat")]
        if let (Some(base), Some(slot)) = (job.snapshot, self.snapshot_bases.get_mut(job.part)) {
            *slot = Some(base);
        }
        if let Some((p, _)) = restore {
            self.restored(p);
        } else {
            let _ = self.load_companion_delta(job.part);
        }
        Ok(())
    }

    pub fn finish_loads(&mut self) -> (Vec<usize>, Vec<String>) {
        let (mut placed, mut failed) = (Vec::new(), Vec::new());
        let Some(done) = self
            .loads
            .thread
            .as_ref()
            .map(|t| t.1.try_iter().collect::<Vec<_>>())
        else {
            return (placed, failed);
        };
        for (job, outcome) in done {
            let (part, path) = (job.part, job.path.clone());
            let restore = match &job.kind {
                JobKind::Load { restore, .. } => restore.as_deref().cloned(),
                _ => None,
            };
            let place = self
                .loads
                .running
                .iter()
                .any(|r| (r.0, r.1, r.3) == (part, job.generation, true));
            match (self.land_outcome(job, outcome), restore) {
                (Ok(()), _) if place && self.parts.get(part).is_some_and(Option::is_some) => {
                    placed.push(part)
                }
                (Ok(()), _) => {}
                (Err(e), Some((p, ids))) if !crate::relink::present(&p.path) => {
                    self.awaiting.push((p, ids));
                    failed.push(format!(
                        "part {}: {e}; its library moved or is missing: it loads once found (Locate\u{2026} in the browser)",
                        part + 1
                    ));
                }
                (Err(e), Some(_)) => failed.push(format!("part {}: {e}", part + 1)),
                (Err(e), None) => failed.push(format!("{}: {e}", path.display())),
            }
        }
        (placed, failed)
    }

    pub fn place_later(&mut self, part: usize) -> bool {
        self.loads
            .running
            .iter_mut()
            .find(|r| r.0 == part)
            .map(|r| r.3 = true)
            .is_some()
    }

    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.loads.running.len() + self.loads.pending_ops
    }

    pub(crate) fn supersede(&mut self, part: Option<usize>) {
        for (n, g) in self.loads.latest.iter_mut().enumerate() {
            if part.is_none_or(|p| p == n) {
                *g += 1;
            }
        }
        self.loads
            .running
            .retain(|r| part.is_some_and(|p| p != r.0));
    }

    pub(crate) fn running(&self) -> impl Iterator<Item = &SavedPart> {
        self.loads.running.iter().map(|r| &r.2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn settle(rack: &mut Rack, woken: &mpsc::Receiver<()>) -> Vec<String> {
        let mut failed = Vec::new();
        for _ in 0..200 {
            if rack.in_flight() == 0 {
                break;
            }
            let _ = woken.recv_timeout(Duration::from_millis(50));
            failed.extend(rack.finish_loads().1);
        }
        assert_eq!(rack.in_flight(), 0, "a load never landed");
        failed
    }

    /// The load queued behind the crashed one, and a restored part, still land.
    #[test]
    fn a_crashing_load_fails_with_its_reason_and_the_loader_goes_on() {
        let dir = std::env::temp_dir().join(format!("kontra-load-panic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (good, bad) = (dir.join("good.sfz"), dir.join("injected-panic.sfz"));
        for path in [&good, &bad] {
            std::fs::write(path, "<region> sample=*sine key=60\n").unwrap();
        }
        let (tx, woken) = mpsc::channel();
        let mut rack = crate::rack::tests::rack();
        rack.load_in_background(move || {
            let _ = tx.send(());
        });
        rack.load(0, &bad).unwrap();
        rack.load(1, &good).unwrap();
        let failed = settle(&mut rack, &woken);
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(failed[0].contains("injected-panic.sfz"), "{failed:?}");
        assert!(failed[0].contains("injected reader panic"), "{failed:?}");
        assert!(rack.parts()[0].is_none() && rack.parts()[1].is_some());

        let saved = Saved::new(vec![
            SavedPart::new(0, bad, super::super::Mix::DEFAULT),
            SavedPart::new(2, good, super::super::Mix::DEFAULT),
        ]);
        assert!(rack.restore(&saved).is_empty());
        let failed = settle(&mut rack, &woken);
        assert!(failed.iter().any(|f| f.contains("part 1: loading crashed")));
        assert!(rack.parts()[2].is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn every_multi_slot_program_and_aux_effect_the_rack_drops_is_named() {
        use kontra_format_kontakt::{OutputStrip, Slot};
        let effect = || crate::kinds::unit("Gain", ir::RackAt::Inserts);
        let slot = |index: u16| Slot {
            index,
            instrument: ir::Instrument {
                name: format!("I{index}"),
                ..ir::Instrument::DEFAULT
            },
            program: 0,
            bank: Vec::new(),
            channel: 0,
            midi_flag: 0,
            slot_values: Vec::new(),
            output: 0,
            sounds: true,
            uninstalled_tool: None,
        };
        let aux = |routing, effects: usize| OutputStrip {
            index: 0,
            name: format!("A{routing}"),
            channels: 2,
            routing,
            level: 1.0,
            fx: (0..effects).map(|_| effect()).collect(),
        };
        let last = super::super::MAX_PARTS - 1;
        let fits = multi_losses(&[aux(0, 1)], &[slot(0)], last);
        assert!(fits.is_empty(), "{fits:?}");

        let mut first = slot(0);
        first.bank = vec![(127, slot(7).instrument), (128, slot(8).instrument)];
        first.output = super::super::OUTPUTS as u16;
        first.instrument.sends = vec![effect()];
        let lost = multi_losses(
            &[aux(0, 2), aux(0, 1), aux(AUX_SENDS as i16, 3)],
            &[first, slot(1)],
            last,
        );
        for part in [
            "slot 2 (I1): not loaded",
            "slot 1 (I0): plays into output",
            "bank program 128 (I8)",
            "only the first of 2 effects",
            "another aux uses this send",
            "3 effect(s) dropped, past the",
            "not applied to 1 slot(s)",
        ] {
            assert!(lost.iter().any(|l| l.contains(part)), "{part}: {lost:?}");
        }
        assert_eq!(lost.len(), 7, "{lost:?}");
    }
}
