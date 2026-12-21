//! Off-thread instrument loading: the latest load per part wins and [`Rack::finish_loads`] installs it.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use super::{Built, Rack};
use crate::state::{SavedId, SavedPart};

#[derive(Default)]
pub(crate) struct Job {
    pub part: usize,
    generation: u64,
    pub path: PathBuf,
    pub restore: Option<(SavedPart, Vec<SavedId>)>,
    known: Arc<Vec<PathBuf>>,
    roots: Arc<Vec<PathBuf>>,
    moved: Vec<(PathBuf, PathBuf)>,
    saves: Option<PathBuf>,
    pub bases: Vec<Arc<kontra_format_kontakt::SnapshotBase>>,
    snapshot: Option<Arc<kontra_format_kontakt::SnapshotBase>>,
}

impl Job {
    pub fn new(part: usize, path: PathBuf) -> Self {
        Self {
            part,
            path,
            ..Self::default()
        }
    }
}

type Done = (Job, Result<Built, crate::Error>);

#[derive(Default)]
pub(crate) struct Loads {
    thread: Option<(mpsc::Sender<Job>, mpsc::Receiver<Done>)>,
    latest: Vec<u64>,
    /// `(part, generation, saved part, place_later, restoring)`.
    running: Vec<(usize, u64, SavedPart, bool, bool)>,
}

fn snapshot(job: &mut Job) -> Option<Result<kontra_engine::ir::Instrument, crate::Error>> {
    if !job
        .path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
        || job.restore.is_some()
    {
        return None;
    }
    let preset = crate::instrument::preset(&job.path, &job.known)?;
    let held = std::mem::take(&mut job.bases)
        .into_iter()
        .find(|b| b.path() == preset.base);
    let key = crate::instrument::read_key(&job.path, &[], &job.known);
    if let Some(hit) = key.as_ref().and_then(crate::instrument::recalled) {
        job.snapshot = held;
        return Some(Ok(hit));
    }
    let base = held.or_else(|| {
        Some(Arc::new(
            kontra_format_kontakt::open_snapshot_base(&preset.base).ok()?,
        ))
    })?;
    let read = kontra_format_kontakt::load_snapshot_onto(&base, &job.path, &job.known);
    job.snapshot = Some(base);
    if let (Some(key), Ok(read)) = (key, &read) {
        crate::instrument::remember(key, read);
    }
    Some(read.map_err(Into::into))
}

fn read(job: &mut Job, rate: u32, store: &mut super::Store) -> Result<Built, crate::Error> {
    let snapshot = snapshot(job);
    let scripts = job
        .restore
        .as_ref()
        .map_or(&[][..], |(p, _)| &p.scripts[..]);
    let overrides = job
        .restore
        .as_ref()
        .map(|(p, _)| &p.load_overrides)
        .cloned()
        .unwrap_or_default();
    let mut instrument = match snapshot {
        Some(read) => read?,
        None => crate::instrument::read_saved_with_roots(
            &job.path, scripts, &job.known, &job.roots, &overrides,
        )?,
    };
    let mut restored = Vec::new();
    if let Some((p, _)) = &job.restore {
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
    built.levels = restored;
    Ok(built)
}

impl Rack {
    pub fn load_in_background(&mut self, ready: impl Fn() + Send + 'static) {
        let (jobs, take) = mpsc::channel::<Job>();
        let (give, done) = mpsc::channel();
        let (rate, mut store) = (self.rate, self.store.loader());
        if std::thread::Builder::new()
            .name("kontra-loader".into())
            .spawn(move || {
                let mut pending: VecDeque<Job> = VecDeque::new();
                loop {
                    // A fast run of preset clicks can queue many full loads
                    // faster than they finish. Keep only the newest load per
                    // part so stale snapshots/instruments are never read and
                    // the rack does not crawl through a long backlog.
                    let coalesce = |pending: &mut VecDeque<Job>, job: Job| {
                        if let Some(existing) = pending.iter_mut().find(|p| p.part == job.part) {
                            *existing = job;
                        } else {
                            pending.push_back(job);
                        }
                    };
                    while let Ok(job) = take.try_recv() {
                        coalesce(&mut pending, job);
                    }
                    while pending.is_empty() {
                        match take.recv() {
                            Ok(job) => coalesce(&mut pending, job),
                            Err(_) => return,
                        }
                        while let Ok(job) = take.try_recv() {
                            coalesce(&mut pending, job);
                        }
                    }
                    let mut job = pending.pop_front().expect("pending not empty");
                    if pending.iter().any(|p| p.part == job.part) {
                        // A newer load for the same part is already queued.
                        continue;
                    }
                    let built = read(&mut job, rate, &mut store);
                    if give.send((job, built)).is_err() {
                        return;
                    }
                    ready();
                }
            })
            .is_ok()
        {
            self.loads.thread = Some((jobs, done));
        }
    }

    /// Whether `part` already has an equivalent plain load of `path` in flight.
    /// A restoration of the same path is not equivalent and may be superseded.
    pub(super) fn duplicate_plain_load(&self, part: usize, path: &Path) -> bool {
        self.loads
            .running
            .iter()
            .any(|r| r.0 == part && !r.4 && r.2.path == path)
    }

    pub(crate) fn post(&mut self, mut job: Job) -> Result<(), crate::Error> {
        // Clicking a base instrument/snapshot again while the same file is
        // still loading should not start a second full parse (and restart
        // the wait or reset its progress); the running load already has the
        // newest values.
        if job.restore.is_none() && self.duplicate_plain_load(job.part, &job.path) {
            return Ok(());
        }
        // A full load replaces any snapshot recall still being built.
        self.cancel_native(job.part);
        if let Some(progress) = self.store.progress() {
            progress.begin();
        }
        let loads = &mut self.loads;
        loads.latest.resize(loads.latest.len().max(job.part + 1), 0);
        if let Some(latest) = loads.latest.get_mut(job.part) {
            *latest += 1;
            job.generation = *latest;
        }
        (job.known, job.roots, job.moved) = (
            Arc::clone(&self.known.1),
            Arc::clone(&self.roots),
            self.moved.clone(),
        );
        job.saves.clone_from(&self.saves);
        let saved = job.restore.as_ref().map_or_else(
            || SavedPart::new(job.part, job.path.clone(), self.mix_of(job.part)),
            |(p, _)| p.clone(),
        );
        let loads = &mut self.loads;
        let restoring = job.restore.is_some();
        loads.running.retain(|r| r.0 != job.part);
        loads
            .running
            .push((job.part, job.generation, saved, false, restoring));
        let mut job = match &loads.thread {
            Some((jobs, _)) => match jobs.send(job) {
                Ok(()) => return Ok(()),
                Err(mpsc::SendError(job)) => job,
            },
            None => job,
        };
        let built = read(&mut job, self.rate, &mut self.store);
        self.land(job, built)
    }

    fn land(&mut self, job: Job, built: Result<Built, crate::Error>) -> Result<(), crate::Error> {
        self.loads
            .running
            .retain(|r| (r.0, r.1) != (job.part, job.generation));
        if self.loads.latest.get(job.part) != Some(&job.generation) {
            return Ok(());
        }
        let slots = job
            .restore
            .as_ref()
            .map_or_else(Default::default, |(p, _)| {
                crate::state::live_slots(&p.slot_types, &p.slot_responses, &p.mixer)
            });
        let overrides = job
            .restore
            .as_ref()
            .map(|(p, _)| p.load_overrides.clone())
            .unwrap_or_default();
        // Async `Rack::load` of a standalone instrument clears any previous `.nkb` bank on this part.
        if let Some(slot_bank) = self.banks.get_mut(job.part) {
            *slot_bank = None;
        }
        if let Some(flag) = self.channels.has_bank.get(job.part) {
            flag.store(false, std::sync::atomic::Ordering::Release);
        }
        self.install_built(job.part, built?, Some(job.path), &slots, overrides)?;
        if let (Some(base), Some(slot)) = (job.snapshot, self.snapshot_bases.get_mut(job.part)) {
            *slot = Some(base);
        }
        if let Some((p, _)) = &job.restore {
            self.restored(p);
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
        for (job, built) in done {
            let (part, path, restore) = (job.part, job.path.clone(), job.restore.clone());
            let place = self
                .loads
                .running
                .iter()
                .any(|r| (r.0, r.1, r.3) == (part, job.generation, true));
            match (self.land(job, built), restore) {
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
        self.loads.running.len()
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
