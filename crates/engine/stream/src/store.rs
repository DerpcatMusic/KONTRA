//! The process-wide store: content-keyed pinned pages, one streamed page cache,
//! and the I/O thread that fills it earliest deadline first (05-STREAM.md §2).

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::io;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::thread::JoinHandle;
use std::thread::Thread;
use std::time::Duration;

use crossbeam_queue::ArrayQueue;

use crate::cache::{Cache, tag};
use crate::fmt::{MAX_CHANNELS, SampleFmt};
use crate::sample::{ABSENT, Page, REQUESTED, RESIDENT, Sample, SampleId, page_of, page_shift};
use crate::source::{BLOCK_FRAMES, Source};

/// Upper bound on pages per sample (~2M pages = >12 hours at 48 kHz stereo),
/// preventing hostile or corrupt audio headers (e.g. `frames = u64::MAX`) from
/// triggering an unbounded page-table allocation / OOM abort.
pub const MAX_PAGES: usize = 1 << 21;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreConfig {
    pub cache_bytes: usize,
    pub max_frame_bytes: usize,
    pub request_capacity: usize,
}

impl StoreConfig {
    pub const DEFAULT: Self = Self {
        cache_bytes: 128 << 20,
        max_frame_bytes: 8,
        request_capacity: 4096,
    };
}

/// Content identity of a sample: two loads with equal keys share pinned pages.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct BlobKey {
    pub file: Arc<str>,
    pub offset: u64,
    pub fmt: SampleFmt,
}

pub(crate) struct Request {
    pub(crate) sample: SampleId,
    pub(crate) page: u32,
    pub(crate) due: u64,
}

/// Counters since the store handle was created.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    pub pages_read: u64,
    pub read_errors: u64,
    pub requests_refused: u64,
    pub bytes_read: u64,
    pub cache_bytes: u64,
}

#[derive(Default)]
pub(crate) struct InstanceStats {
    pages_read: AtomicU64,
    read_errors: AtomicU64,
    requests_refused: AtomicU64,
    bytes_read: AtomicU64,
    pinned_bytes_read: AtomicU64,
}

/// Audio-thread request queue & refusal counter, padded to avoid false sharing
/// with I/O-thread counters and waker state.
#[repr(align(128))]
struct AudioQueue {
    requests: ArrayQueue<Request>,
    requests_refused: AtomicU64,
}

/// I/O-thread counters, stop flag, and waker state, isolated on its own cache line pair.
#[repr(align(128))]
struct IoState {
    stop: AtomicBool,
    pages_read: AtomicU64,
    read_errors: AtomicU64,
    bytes_read: AtomicU64,
    outstanding: AtomicU64,
    /// Wakes the I/O scheduler: on a request, and when a read completes.
    wake: Waker,
}

struct Shared {
    cache: Cache,
    audio: AudioQueue,
    io: IoState,
}

/// The audio side's handle: reads the cache and queues requests.
#[derive(Clone)]
pub struct StreamClient {
    shared: Arc<Shared>,
    stats: Arc<InstanceStats>,
    ahead_pages: usize,
}

impl StreamClient {
    /// Share the speculative half of the cache among this engine's readers.
    /// Called once between spans before the client is lent to voice workers.
    pub fn set_voice_count(&mut self, voices: usize) {
        self.ahead_pages = (self.shared.cache.len() / 2 / voices.max(1)).max(1);
    }

    #[inline]
    #[must_use]
    pub fn lookahead_limit(&self, sample: &Sample) -> usize {
        self.ahead_pages
            .saturating_mul(sample.page_frames() as usize)
    }

    pub(crate) fn cache(&self) -> &Cache {
        &self.shared.cache
    }

    #[inline]
    pub(crate) fn push_no_wake(&self, request: Request) -> bool {
        let pushed = self.shared.audio.requests.push(request).is_ok();
        if pushed {
            self.shared.io.outstanding.fetch_add(1, Ordering::AcqRel);
        } else {
            self.shared
                .audio
                .requests_refused
                .fetch_add(1, Ordering::Relaxed);
            self.stats.requests_refused.fetch_add(1, Ordering::Relaxed);
        }
        pushed
    }

    #[inline]
    pub(crate) fn wake(&self) {
        self.shared.io.wake.wake();
    }

    /// Offline rendering only: waits until every page asked for so far is read.
    pub fn settle(&self, timeout: Duration) -> bool {
        let start = std::time::Instant::now();
        while self.shared.io.outstanding.load(Ordering::Acquire) > 0 {
            if start.elapsed() > timeout {
                return false;
            }
            std::thread::sleep(Duration::from_micros(50));
        }
        true
    }

    #[must_use]
    pub fn stats(&self) -> StreamStats {
        StreamStats {
            pages_read: self.stats.pages_read.load(Ordering::Relaxed),
            read_errors: self.stats.read_errors.load(Ordering::Relaxed),
            requests_refused: self.stats.requests_refused.load(Ordering::Relaxed),
            bytes_read: self.stats.bytes_read.load(Ordering::Relaxed),
            cache_bytes: self.shared.cache.size() as u64,
        }
    }
}

// Two-level pinned-page table keyed once per `BlobKey` so lookups hash the path
// once per sample instead of once per page and clone zero `Arc<str>` on cache hits.
// The inner `(frames, page)` key keeps short views from satisfying longer views.
type SamplePinnedPages = HashMap<(u64, usize), (Weak<[u8]>, bool)>;
type PinnedPages = HashMap<BlobKey, SamplePinnedPages>;
type SharedPages = Arc<Mutex<PinnedPages>>;
type HeadJob = (Arc<Sample>, Arc<dyn Source>, Range<usize>, BlobKey);
type Registration = (SampleId, Weak<Sample>, Arc<InstanceStats>);

/// Hexagonal progress-reporting port for streaming sample loads.
pub trait LoadObserver: Send + Sync {
    fn begin(&self) {}
    fn set_stage(&self, _stage: u8) {}
    fn sample_total(&self, bytes: u64);
    fn samples(&self, bytes: u64);
}

struct StoreCore {
    shared: Arc<Shared>,
    process_pinned: SharedPages,
    registered: Sender<Registration>,
    next_id: Arc<AtomicU32>,
    max_frame_bytes: usize,
    io: Option<JoinHandle<()>>,
}

impl StoreCore {
    fn new(config: StoreConfig, track_default: bool) -> io::Result<Self> {
        let slot_bytes = crate::sample::PAGE_FRAMES as usize * config.max_frame_bytes;
        let slots = (config.cache_bytes / slot_bytes.max(1)).max(1);
        let shared = Arc::new(Shared {
            cache: Cache::new(slots, slot_bytes),
            audio: AudioQueue {
                requests: ArrayQueue::new(config.request_capacity.max(1)),
                requests_refused: AtomicU64::new(0),
            },
            io: IoState {
                stop: AtomicBool::new(false),
                pages_read: AtomicU64::new(0),
                read_errors: AtomicU64::new(0),
                bytes_read: AtomicU64::new(0),
                outstanding: AtomicU64::new(0),
                wake: Waker::new(),
            },
        });
        let (registered, registrations) = channel();
        let io = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("kontra-stream-io".into())
                .spawn(move || serve(&shared, &registrations, slot_bytes, track_default))?
        };
        Ok(Self {
            shared,
            process_pinned: Arc::default(),
            registered,
            next_id: Arc::default(),
            max_frame_bytes: config.max_frame_bytes,
            io: Some(io),
        })
    }
}

impl Drop for StoreCore {
    fn drop(&mut self) {
        if let Some(io) = self.io.take() {
            self.shared.io.stop.store(true, Ordering::SeqCst);
            io.thread().unpark();
            let _ = io.join();
        }
    }
}

static DEFAULT_CORE: Mutex<Weak<StoreCore>> = Mutex::new(Weak::new());
static DEFAULT_IO_THREADS: AtomicUsize = AtomicUsize::new(0);

struct DefaultThreadGuard(bool);
impl DefaultThreadGuard {
    fn new(track: bool) -> Self {
        if track {
            DEFAULT_IO_THREADS.fetch_add(1, Ordering::AcqRel);
        }
        Self(track)
    }
}
impl Drop for DefaultThreadGuard {
    fn drop(&mut self) {
        if self.0 {
            DEFAULT_IO_THREADS.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

pub struct Store {
    core: Arc<StoreCore>,
    pinned: SharedPages,
    stats: Arc<InstanceStats>,
    defer: bool,
    deferred: Vec<HeadJob>,
    progress: Option<Arc<dyn LoadObserver>>,
}

impl Store {
    pub fn new(config: StoreConfig) -> io::Result<Self> {
        let core = if config == StoreConfig::DEFAULT {
            let mut slot = DEFAULT_CORE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(existing) = slot.upgrade() {
                existing
            } else {
                let fresh = Arc::new(StoreCore::new(config, true)?);
                *slot = Arc::downgrade(&fresh);
                fresh
            }
        } else {
            Arc::new(StoreCore::new(config, false)?)
        };
        Ok(Self {
            core,
            pinned: Arc::default(),
            stats: Arc::default(),
            defer: false,
            deferred: Vec::new(),
            progress: None,
        })
    }

    /// Number of active [`Store`] handles sharing this store's worker pool and cache.
    #[must_use]
    pub fn shared_pool_strong_count(&self) -> usize {
        Arc::strong_count(&self.core)
    }

    /// Number of active [`Store`] handles currently keeping the default process-wide pool alive.
    #[must_use]
    pub fn default_pool_strong_count() -> usize {
        DEFAULT_CORE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .strong_count()
    }

    /// Number of live background I/O threads (coordinator + reader pool) owned by the default pool.
    #[must_use]
    pub fn default_pool_live_threads() -> usize {
        DEFAULT_IO_THREADS.load(Ordering::Acquire)
    }

    pub fn share_pages_in_process(&mut self) {
        self.pinned = Arc::clone(&self.core.process_pinned);
    }

    #[must_use]
    pub fn loader(&self) -> Self {
        Self {
            core: Arc::clone(&self.core),
            pinned: Arc::clone(&self.pinned),
            stats: Arc::clone(&self.stats),
            defer: self.defer,
            deferred: Vec::new(),
            progress: self.progress.clone(),
        }
    }

    pub fn set_progress(&mut self, progress: Arc<dyn LoadObserver>) {
        self.progress = Some(progress);
    }

    #[must_use]
    pub fn progress(&self) -> Option<&dyn LoadObserver> {
        self.progress.as_deref()
    }

    fn shift(&self, fmt: &SampleFmt) -> u32 {
        page_shift(fmt.bytes_per_frame(), self.core.max_frame_bytes)
    }

    #[must_use]
    pub fn pinned_bytes(&self) -> u64 {
        lock(&self.pinned)
            .values()
            .flat_map(HashMap::values)
            .filter_map(|(page, _)| page.upgrade())
            .map(|page| page.len() as u64)
            .sum()
    }

    #[must_use]
    pub fn pinned_bytes_read(&self) -> u64 {
        self.stats.pinned_bytes_read.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn stats(&self) -> StreamStats {
        self.client().stats()
    }

    #[must_use]
    pub fn client(&self) -> StreamClient {
        StreamClient {
            shared: Arc::clone(&self.core.shared),
            stats: Arc::clone(&self.stats),
            ahead_pages: usize::MAX,
        }
    }

    pub fn load(
        &mut self,
        key: &BlobKey,
        source: Arc<dyn Source>,
        frames: u64,
        pin: &[Range<u64>],
    ) -> io::Result<Arc<Sample>> {
        let req = LoadRequest {
            key: key.clone(),
            source,
            frames,
            pin: pin.to_vec(),
        };
        self.load_many(vec![req])
            .pop()
            .unwrap_or_else(|| Err(io::ErrorKind::InvalidInput.into()))
    }

    pub fn load_many(&mut self, requests: Vec<LoadRequest>) -> Vec<io::Result<Arc<Sample>>> {
        if requests.len() <= 1 {
            return self.load_unique(requests);
        }
        let mut unique: Vec<LoadRequest> = Vec::with_capacity(requests.len());
        let mut first = HashMap::with_capacity(requests.len());
        let mut slots = Vec::with_capacity(requests.len());
        for request in requests {
            let index = *first
                .entry((request.key.clone(), request.frames))
                .or_insert(unique.len());
            if let Some(existing) = unique.get_mut(index) {
                existing.pin.extend(request.pin);
            } else {
                unique.push(request);
            }
            slots.push(index);
        }
        drop(first);
        let loaded = self.load_unique(unique);
        if loaded.len() == slots.len() {
            return loaded;
        }
        slots
            .iter()
            .map(|&i| match loaded.get(i) {
                Some(Ok(sample)) => Ok(Arc::clone(sample)),
                Some(Err(e)) => Err(io::Error::new(e.kind(), e.to_string())),
                None => Err(io::ErrorKind::InvalidInput.into()),
            })
            .collect()
    }

    fn load_unique(&mut self, requests: Vec<LoadRequest>) -> Vec<io::Result<Arc<Sample>>> {
        let shared = Arc::clone(&self.pinned);
        // Hold the pinned map lock once across pruning, planning all requests,
        // and reserving capacity (avoids N lock acquisitions + N*P BlobKey clones).
        let mut plans: Vec<_> = {
            let mut pinned = lock(&shared);
            pinned.retain(|_, pages| {
                pages.retain(|_, (page, _)| page.strong_count() > 0);
                !pages.is_empty()
            });
            let lookup = (!pinned.is_empty()).then_some(&*pinned);
            let plans: Vec<_> = requests
                .iter()
                .map(|r| plan_request(r, self.shift(&r.key.fmt), lookup))
                .collect();
            let new_samples = plans
                .iter()
                .filter(|p| p.as_ref().is_ok_and(|(_, runs)| !runs.is_empty()))
                .count();
            pinned.reserve(new_samples);
            plans
        };
        if self.defer {
            return plans
                .into_iter()
                .zip(requests)
                .map(|(plan, r)| {
                    let (pages, runs) = plan?;
                    let last_present = pages.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
                    let last_deferred = runs.iter().map(|run| run.end).max().unwrap_or(0);
                    let pinned_len = last_present.max(last_deferred);
                    let sample = self.new_sample(&r, pages, pinned_len);
                    sample.heads_due.store(runs.len() as u32, Ordering::Release);
                    for run in runs {
                        self.deferred.push((
                            Arc::clone(&sample),
                            Arc::clone(&r.source),
                            run,
                            r.key.clone(),
                        ));
                    }
                    Ok(sample)
                })
                .collect();
        }

        let max_frame_bytes = self.core.max_frame_bytes;
        let jobs: Vec<(usize, Range<usize>)> = plans
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().ok().map(|(_, runs)| (i, runs)))
            .flat_map(|(i, runs)| runs.iter().map(move |run| (i, run.clone())))
            .collect();
        if let Some(progress) = self.progress.as_deref() {
            let reused: u64 = plans
                .iter()
                .filter_map(|p| p.as_ref().ok())
                .flat_map(|(pages, _)| pages.iter().flatten())
                .map(|page| page.bytes().len() as u64)
                .sum();
            let planned: u64 = jobs
                .iter()
                .filter_map(|(i, run)| estimate_run_bytes(requests.get(*i)?, run, max_frame_bytes))
                .sum();
            progress.sample_total(reused + planned);
            progress.samples(reused);
        }

        let lanes = std::thread::available_parallelism().map_or(4, |n| n.get() * 3);
        let progress = self.progress.as_deref();
        let stats = self.stats.as_ref();
        let read = parallel_for(&jobs, lanes, |(i, run)| {
            let result = requests.get(*i).map_or_else(
                || Err(io::ErrorKind::InvalidInput.into()),
                |r| read_run(&*r.source, r.key.fmt, r.frames, run, max_frame_bytes, stats),
            );
            if let (Some(progress), Ok(pages)) = (progress, &result) {
                progress.samples(pages.iter().map(|p| p.bytes().len() as u64).sum());
            }
            (*i, run.clone(), result)
        });
        if !read.is_empty() {
            let mut pinned = lock(&self.pinned);
            for (i, run, result) in read {
                let (Some(Ok((pages, _))), Some(r)) = (plans.get_mut(i), requests.get(i)) else {
                    continue;
                };
                match result {
                    Ok(read_pages) => {
                        let entry = pinned.entry(r.key.clone()).or_default();
                        entry.reserve(run.len());
                        for (page, shared_page) in run.zip(read_pages) {
                            let blocks = matches!(shared_page, Page::Blocks(_));
                            entry.insert(
                                (r.frames, page),
                                (Arc::downgrade(shared_page.bytes()), blocks),
                            );
                            if let Some(cell) = pages.get_mut(page) {
                                *cell = Some(shared_page);
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(plan) = plans.get_mut(i) {
                            *plan = Err(e);
                        }
                    }
                }
            }
        }
        plans
            .into_iter()
            .zip(requests)
            .map(|(plan, r)| {
                let (pages, _) = plan?;
                let pinned_len = pages.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
                r.source.loaded();
                Ok(self.new_sample(&r, pages, pinned_len))
            })
            .collect()
    }

    fn new_sample(
        &self,
        r: &LoadRequest,
        pages: Vec<Option<Page>>,
        pinned_len: usize,
    ) -> Arc<Sample> {
        let id = SampleId(self.core.next_id.fetch_add(1, Ordering::Relaxed));
        let total_pages = pages.len();
        let all_pinned = !self.defer && pages.iter().all(Option::is_some);
        let packing = r.source.packing().cloned();
        let sample = Arc::new(Sample {
            id,
            fmt: r.key.fmt,
            frames: r.frames,
            shift: self.shift(&r.key.fmt),
            all_pinned,
            packing,
            source: Arc::clone(&r.source),
            streamed: if all_pinned {
                Box::new([])
            } else {
                (0..total_pages).map(|_| AtomicU32::new(ABSENT)).collect()
            },
            heads_due: AtomicU32::new(0),
            pinned: pages
                .into_iter()
                .take(pinned_len)
                .map(|p| p.map_or_else(OnceLock::new, OnceLock::from))
                .collect(),
        });
        let _ = self
            .core
            .registered
            .send((id, Arc::downgrade(&sample), Arc::clone(&self.stats)));
        sample
    }

    pub fn defer_heads(&mut self, on: bool) {
        self.defer = on;
    }

    pub fn load_many_now(&mut self, requests: Vec<LoadRequest>) -> Vec<io::Result<Arc<Sample>>> {
        let deferred = std::mem::replace(&mut self.defer, false);
        let loaded = self.load_many(requests);
        self.defer = deferred;
        loaded
    }

    pub fn take_heads(&mut self) -> Option<Heads> {
        let jobs = std::mem::take(&mut self.deferred);
        (!jobs.is_empty()).then_some(Heads {
            jobs,
            max_frame_bytes: self.core.max_frame_bytes,
            shared: Arc::clone(&self.pinned),
            stats: Arc::clone(&self.stats),
        })
    }
}

fn parallel_for<T: Sync, R: Send>(items: &[T], lanes: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if items.is_empty() {
        return Vec::new();
    }
    if items.len() == 1 || lanes <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicU32::new(0);
    let workers = lanes.clamp(1, items.len());
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut out = Vec::new();
                    while let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed) as usize)
                    {
                        out.push(f(item));
                    }
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .flatten()
            .collect()
    })
}

#[allow(
    clippy::type_complexity,
    reason = "pages with the frame ranges they cover"
)]
fn plan_request(
    r: &LoadRequest,
    shift: u32,
    shared: Option<&PinnedPages>,
) -> io::Result<(Vec<Option<Page>>, Vec<Range<usize>>)> {
    let channels = usize::from(r.key.fmt.channels);
    if channels == 0 || channels > MAX_CHANNELS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("unsupported sample layout {:?}", r.key.fmt),
        ));
    }
    let count_u64 = r.frames.div_ceil(1u64 << shift);
    let Some(count) = usize::try_from(count_u64).ok().filter(|&n| n <= MAX_PAGES) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "sample frame count {} ({count_u64} pages) exceeds maximum {MAX_PAGES} pages",
                r.frames
            ),
        ));
    };
    let mut pages: Vec<Option<Page>> = vec![None; count];
    let mut wanted = vec![false; pages.len()];
    for range in &r.pin {
        let end = range.end.min(r.frames);
        if range.start < end {
            for page in page_of(range.start, shift)..=page_of(end - 1, shift) {
                if let Some(w) = wanted.get_mut(page) {
                    *w = true;
                }
            }
        }
    }
    if let Some(sample_map) = shared.and_then(|map| map.get(&r.key)) {
        for (page, cell) in pages.iter_mut().enumerate() {
            if wanted.get(page).copied().unwrap_or(false) {
                *cell = sample_map.get(&(r.frames, page)).and_then(|(b, blocks)| {
                    let b = b.upgrade()?;
                    Some(if *blocks {
                        Page::Blocks(b)
                    } else {
                        Page::Pcm(b)
                    })
                });
            }
        }
    }
    let mut runs = Vec::new();
    let mut page = 0;
    while page < pages.len() {
        let missing = |p: usize| {
            wanted.get(p).copied().unwrap_or(false) && pages.get(p).is_some_and(Option::is_none)
        };
        if missing(page) {
            let start = page;
            while missing(page) {
                page += 1;
            }
            runs.push(start..page);
        } else {
            page += 1;
        }
    }
    Ok((pages, runs))
}

fn estimate_run_bytes(r: &LoadRequest, run: &Range<usize>, max_frame_bytes: usize) -> Option<u64> {
    let size = 1u64 << page_shift(r.key.fmt.bytes_per_frame(), max_frame_bytes);
    if let Some(per) = blocks_per_page(&*r.source, size) {
        let total = r.frames.div_ceil(BLOCK_FRAMES as u64) as usize;
        let (start, end) = (run.start * per, (run.end * per).min(total));
        let blocks = end.saturating_sub(start);
        let table = 4 * (blocks + 2 * blocks.div_ceil(per));
        r.source
            .block_bytes(start..end)
            .map(|bytes| bytes + table as u64)
    } else {
        let (first, end) = (
            run.start as u64 * size,
            (run.end as u64 * size).min(r.frames),
        );
        Some((end - first) * r.key.fmt.bytes_per_frame() as u64)
    }
}

static PINNED_READ: AtomicU64 = AtomicU64::new(0);

#[must_use]
pub fn pinned_bytes_read() -> u64 {
    PINNED_READ.load(Ordering::Relaxed)
}

fn read_run(
    source: &dyn Source,
    fmt: SampleFmt,
    frames: u64,
    run: &Range<usize>,
    max_frame_bytes: usize,
    stats: &InstanceStats,
) -> io::Result<Vec<Page>> {
    let size = 1u64 << page_shift(fmt.bytes_per_frame(), max_frame_bytes);
    let (first, end) = (run.start as u64 * size, (run.end as u64 * size).min(frames));
    let read = if let Some(per) = blocks_per_page(source, size) {
        read_blocks(source, frames, run, per)
    } else {
        read_pcm(source, first, end, fmt.bytes_per_frame(), size)
    };
    if let Ok(pages) = &read {
        let bytes = pages.iter().map(|p| p.bytes().len() as u64).sum();
        stats.pinned_bytes_read.fetch_add(bytes, Ordering::Relaxed);
        PINNED_READ.fetch_add(bytes, Ordering::Relaxed);
    }
    read
}

fn read_pcm(
    source: &dyn Source,
    first: u64,
    end: u64,
    frame_bytes: usize,
    size: u64,
) -> io::Result<Vec<Page>> {
    let mut buf = vec![0; end.saturating_sub(first) as usize * frame_bytes];
    let page_bytes = (size as usize * frame_bytes).max(1);
    source.read(first, &mut buf).map(|()| {
        buf.chunks(page_bytes)
            .map(|c| Page::Pcm(c.into()))
            .collect()
    })
}

pub struct Heads {
    jobs: Vec<HeadJob>,
    max_frame_bytes: usize,
    shared: SharedPages,
    stats: Arc<InstanceStats>,
}

impl Heads {
    pub fn load(self, lanes: usize) {
        parallel_for(&self.jobs, lanes, |(sample, source, run, key)| {
            let read = read_run(
                &**source,
                sample.fmt,
                sample.frames,
                run,
                self.max_frame_bytes,
                self.stats.as_ref(),
            );
            let mut installed = Vec::new();
            for (page, data) in run.clone().zip(read.into_iter().flatten()) {
                let blocks = matches!(data, Page::Blocks(_));
                let weak = Arc::downgrade(data.bytes());
                if let Some(cell) = sample.pinned.get(page)
                    && cell.set(data).is_ok()
                {
                    installed.push((page, weak, blocks));
                }
            }
            if !installed.is_empty() {
                let mut map = lock(&self.shared);
                let entry = map.entry(key.clone()).or_default();
                entry.reserve(installed.len());
                for (page, weak, blocks) in installed {
                    entry.insert((sample.frames, page), (weak, blocks));
                }
            }
            sample.heads_due.fetch_sub(1, Ordering::Release);
        });
        for (_, source, ..) in &self.jobs {
            source.loaded();
        }
    }
}

fn blocks_per_page(source: &dyn Source, size: u64) -> Option<usize> {
    source.packing()?;
    let block = BLOCK_FRAMES as u64;
    (size >= block && size.is_multiple_of(block)).then_some((size / block) as usize)
}

fn read_blocks(
    source: &dyn Source,
    frames: u64,
    run: &Range<usize>,
    per: usize,
) -> io::Result<Vec<Page>> {
    let total = frames.div_ceil(BLOCK_FRAMES as u64) as usize;
    let (bytes, starts) = source.read_blocks(run.start * per..(run.end * per).min(total))?;
    let blocks = starts.len().saturating_sub(1);
    Ok((0..blocks.div_ceil(per))
        .map(|p| {
            let (lo, hi) = (p * per, ((p + 1) * per).min(blocks));
            let from = starts.get(lo).copied().unwrap_or(0);
            let to = starts.get(hi).copied().unwrap_or(from);
            let rebased: Vec<u32> = starts
                .get(lo..=hi)
                .unwrap_or_default()
                .iter()
                .map(|s| s - from)
                .collect();
            Page::blocks(
                bytes.get(from as usize..to as usize).unwrap_or_default(),
                &rebased,
            )
        })
        .collect())
}

pub struct LoadRequest {
    pub key: BlobKey,
    pub source: Arc<dyn Source>,
    pub frames: u64,
    pub pin: Vec<Range<u64>>,
}

const READERS: usize = 8;
const RUN: usize = 16;

struct Read {
    reader: usize,
    sample: Arc<Sample>,
    stats: Arc<InstanceStats>,
    id: u32,
    page: usize,
    buf: Vec<u8>,
    len: usize,
    ok: bool,
}

/// Wakes a thread parked in [`Waker::sleep`]. The waker pays a syscall only
/// when the sleeper has announced it is about to park; an awake (busy) thread
/// costs one fence and one load, so the audio thread may call [`Waker::wake`].
pub(crate) struct Waker {
    thread: OnceLock<Thread>,
    sleeping: AtomicBool,
}

/// Longest a sleeper parks unwoken: a backstop, never the wake path.
const BACKSTOP: Duration = Duration::from_millis(100);

impl Waker {
    const fn new() -> Self {
        Self {
            thread: OnceLock::new(),
            sleeping: AtomicBool::new(false),
        }
    }

    /// The sleeping thread, once, before its first [`Self::sleep`].
    fn bind(&self) {
        let _ = self.thread.set(std::thread::current());
    }

    /// Any thread, after publishing work the sleeper's `ready` sees.
    #[inline]
    pub(crate) fn wake(&self) {
        // Pairs with the fence in `sleep` (Dekker): either the sleeper sees
        // the work, or this sees `sleeping` and unparks it.
        fence(Ordering::SeqCst);
        if self.sleeping.load(Ordering::Relaxed)
            && self.sleeping.swap(false, Ordering::AcqRel)
            && let Some(thread) = self.thread.get()
        {
            thread.unpark();
        }
    }

    /// The bound thread: parks unless `ready()` already sees work.
    fn sleep(&self, ready: impl Fn() -> bool) {
        self.sleeping.store(true, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        if !ready() {
            std::thread::park_timeout(BACKSTOP);
        }
        self.sleeping.store(false, Ordering::Relaxed);
    }
}

/// One reader thread's mailbox: a job at a time, handed over without allocating.
struct Lane {
    job: ArrayQueue<Read>,
    waker: Waker,
}

fn serve(
    shared: &Shared,
    registrations: &Receiver<Registration>,
    slot_bytes: usize,
    track_default: bool,
) {
    let _coord_guard = DefaultThreadGuard::new(track_default);
    shared.io.wake.bind();
    // At most READERS reads are in flight, so neither queue ever refuses one.
    let done = ArrayQueue::<Read>::new(READERS);
    let lanes: Vec<Lane> = (0..READERS)
        .map(|_| Lane {
            job: ArrayQueue::new(1),
            waker: Waker::new(),
        })
        .collect();
    std::thread::scope(|scope| {
        let mut idle = Vec::with_capacity(READERS);
        for (reader, lane) in lanes.iter().enumerate() {
            let done = &done;
            scope.spawn(move || {
                let _worker_guard = DefaultThreadGuard::new(track_default);
                lane.waker.bind();
                loop {
                    if let Some(mut read) = lane.job.pop() {
                        let data = read.buf.get_mut(..read.len).unwrap_or_default();
                        read.ok = read
                            .sample
                            .source
                            .read(read.page as u64 * read.sample.page_frames(), data)
                            .is_ok();
                        // Never full: one read in flight per lane.
                        let _ = done.push(read);
                        shared.io.wake.wake();
                        continue;
                    }
                    if shared.io.stop.load(Ordering::Acquire) {
                        break;
                    }
                    lane.waker
                        .sleep(|| !lane.job.is_empty() || shared.io.stop.load(Ordering::Acquire));
                }
            });
            idle.push((reader, vec![0u8; RUN * slot_bytes]));
        }
        Scheduler::new(shared, idle).run(registrations, &lanes, &done);
        for lane in &lanes {
            lane.waker.wake();
        }
    });
}

/// The scheduler's table of live samples by id. Registrations arrive in
/// batches as instruments load; dead entries are pruned only when the table
/// has doubled since the last prune, so registering N samples costs O(N)
/// in total rather than O(N) per batch (a 28,000-sample load arrives in
/// thousands of batches, each of which used to walk the whole table).
pub(crate) struct Registry {
    samples: HashMap<SampleId, (Weak<Sample>, Arc<InstanceStats>)>,
    prune_at: usize,
    /// Full passes over the table so far.
    pub(crate) prunes: usize,
}

const PRUNE_MIN: usize = 1024;

impl Registry {
    pub(crate) fn new() -> Self {
        Self {
            samples: HashMap::new(),
            prune_at: PRUNE_MIN,
            prunes: 0,
        }
    }

    pub(crate) fn register(&mut self, fresh: impl IntoIterator<Item = Registration>) {
        let mut fresh = fresh.into_iter().peekable();
        if fresh.peek().is_none() {
            return;
        }
        self.samples
            .extend(fresh.map(|(id, sample, stats)| (id, (sample, stats))));
        if self.samples.len() >= self.prune_at {
            self.samples.retain(|_, (s, _)| s.strong_count() > 0);
            self.prunes += 1;
            self.prune_at = (self.samples.len().saturating_mul(2)).max(PRUNE_MIN);
        }
    }

    pub(crate) fn get(&self, id: SampleId) -> Option<(Arc<Sample>, Arc<InstanceStats>)> {
        let (sample, stats) = self.samples.get(&id)?;
        Some((sample.upgrade()?, Arc::clone(stats)))
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.samples.len()
    }
}

struct Scheduler<'a> {
    shared: &'a Shared,
    samples: Registry,
    queue: BinaryHeap<Reverse<(u64, u32, u32)>>,
    owners: Vec<Option<(Weak<Sample>, usize)>>,
    hand: usize,
    flying: HashMap<(u32, usize), u64>,
    idle: Vec<(usize, Vec<u8>)>,
}

impl<'a> Scheduler<'a> {
    fn new(shared: &'a Shared, idle: Vec<(usize, Vec<u8>)>) -> Self {
        Self {
            shared,
            samples: Registry::new(),
            queue: BinaryHeap::new(),
            owners: vec![None; shared.cache.len()],
            hand: 0,
            flying: HashMap::new(),
            idle,
        }
    }

    fn run(
        mut self,
        registrations: &Receiver<Registration>,
        lanes: &[Lane],
        done: &ArrayQueue<Read>,
    ) {
        while !self.shared.io.stop.load(Ordering::Acquire) {
            while let Some(r) = self.shared.audio.requests.pop() {
                self.queue.push(Reverse((r.due, r.sample.0, r.page)));
            }
            self.samples.register(registrations.try_iter());
            while let Some(read) = done.pop() {
                self.finish(read);
            }
            while let Some((reader, buf)) = self.idle.pop() {
                match self.next_run(reader, buf) {
                    Ok(read) => match lanes.get(read.reader) {
                        Some(lane) => match lane.job.push(read) {
                            Ok(()) => lane.waker.wake(),
                            Err(read) => self.land(&Read { ok: false, ..read }),
                        },
                        None => self.land(&Read { ok: false, ..read }),
                    },
                    Err(buf) => {
                        self.idle.push((reader, buf));
                        break;
                    }
                }
            }
            // Park until a request is pushed or a read completes: both wake
            // this thread at once, with no polling period.
            let shared = self.shared;
            shared.io.wake.sleep(|| {
                !shared.audio.requests.is_empty()
                    || !done.is_empty()
                    || shared.io.stop.load(Ordering::Acquire)
            });
        }
    }

    fn finish(&mut self, read: Read) {
        self.land(&read);
        self.idle.push((read.reader, read.buf));
    }

    fn next_run(&mut self, reader: usize, buf: Vec<u8>) -> Result<Read, Vec<u8>> {
        while let Some(Reverse((_, id, page))) = self.queue.pop() {
            let page = page as usize;
            if let Some(waiting) = self.flying.get_mut(&(id, page)) {
                *waiting += 1;
                continue;
            }
            let entry = self.samples.get(SampleId(id));
            let requested = |p: usize| {
                entry
                    .as_ref()
                    .and_then(|(s, _)| s.streamed.get(p))
                    .is_some_and(|e| e.load(Ordering::Relaxed) == REQUESTED)
            };
            let Some((sample, stats)) = entry.as_ref().filter(|_| requested(page)) else {
                self.shared.io.outstanding.fetch_sub(1, Ordering::AcqRel);
                continue;
            };
            let pages = 1
                + (1..RUN)
                    .take_while(|&k| {
                        requested(page + k) && !self.flying.contains_key(&(id, page + k))
                    })
                    .count();
            let size = sample.page_frames();
            let frames = (size * pages as u64).min(sample.frames - page as u64 * size);
            let len = frames as usize * sample.fmt.bytes_per_frame();
            if len > buf.len() {
                self.shared.io.outstanding.fetch_sub(1, Ordering::AcqRel);
                continue;
            }
            self.flying.insert((id, page), 1);
            for p in page + 1..page + pages {
                self.flying.insert((id, p), 0);
            }
            return Ok(Read {
                reader,
                sample: Arc::clone(sample),
                stats: Arc::clone(stats),
                id,
                page,
                buf,
                len,
                ok: false,
            });
        }
        Err(buf)
    }

    fn land(&mut self, read: &Read) {
        let (cache, sample) = (&self.shared.cache, &read.sample);
        let size = (sample.page_frames() as usize * sample.fmt.bytes_per_frame()).max(1);
        let data = read.buf.get(..read.len).unwrap_or_default();
        if read.ok {
            let bytes = data.len() as u64;
            self.shared
                .io
                .bytes_read
                .fetch_add(bytes, Ordering::Relaxed);
            read.stats.bytes_read.fetch_add(bytes, Ordering::Relaxed);
        }
        for (p, chunk) in (read.page..read.page + data.len().div_ceil(size)).zip(data.chunks(size))
        {
            let waiting = self.flying.remove(&(read.id, p)).unwrap_or(0);
            if let Some(entry) = sample.streamed.get(p) {
                if !read.ok {
                    let err = u64::from(p == read.page);
                    self.shared.io.read_errors.fetch_add(err, Ordering::Relaxed);
                    read.stats.read_errors.fetch_add(err, Ordering::Relaxed);
                    entry.store(ABSENT, Ordering::Release);
                } else {
                    let victim = clock(cache, &mut self.hand);
                    if let Some(Some((old, old_page))) =
                        self.owners.get_mut(victim as usize).map(Option::take)
                        && let Some(old_entry) = old
                            .upgrade()
                            .as_ref()
                            .and_then(|s| s.streamed.get(old_page))
                    {
                        let _ = old_entry.compare_exchange(
                            victim + RESIDENT,
                            ABSENT,
                            Ordering::Release,
                            Ordering::Relaxed,
                        );
                    }
                    cache.write(victim, tag(read.id, p as u32), chunk);
                    entry.store(victim + RESIDENT, Ordering::Release);
                    if let Some(owner) = self.owners.get_mut(victim as usize) {
                        *owner = Some((Arc::downgrade(sample), p));
                    }
                    self.shared.io.pages_read.fetch_add(1, Ordering::Relaxed);
                    read.stats.pages_read.fetch_add(1, Ordering::Relaxed);
                }
            }
            // Publish completion only after the page is resident and stats are updated so
            // `StreamClient::settle` observes both the cache write and the updated entry.
            self.shared
                .io
                .outstanding
                .fetch_sub(waiting, Ordering::AcqRel);
        }
    }
}

fn clock(cache: &Cache, hand: &mut usize) -> u32 {
    let len = cache.len();
    let mut step = || {
        let slot = *hand % len;
        // Spread aging across fills. A full cache of freshly loaded pages
        // otherwise loses every reference bit in one burst on first eviction.
        cache.age((slot + len / 2) % len);
        *hand = hand.wrapping_add(1);
        slot as u32
    };
    (0..2 * len)
        .find_map(|_| {
            let slot = step();
            (!cache.take_touched(slot)).then_some(slot)
        })
        .unwrap_or_else(step)
}

fn lock(map: &Mutex<PinnedPages>) -> std::sync::MutexGuard<'_, PinnedPages> {
    map.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::fmt::Encoding;
    use crate::sample::PAGE_FRAMES;
    use crate::source::MemSource;

    #[test]
    fn renewed_page_survives_first_cache_wrap() {
        let cache = Cache::new(8, 8);
        let mut hand = 0;
        for i in 0..8 {
            let slot = clock(&cache, &mut hand);
            assert_eq!(slot, i);
            cache.write(slot, u64::from(i), &[0; 8]);
        }
        cache.renew(0);
        assert_eq!(clock(&cache, &mut hand), 1);
        assert_eq!(hand, 10);
    }

    #[test]
    fn lookahead_shares_are_local_to_each_engine_and_recover_after_release() {
        let store = Store::new(StoreConfig {
            cache_bytes: 96 * PAGE_FRAMES as usize * 8,
            ..StoreConfig::DEFAULT
        })
        .unwrap();
        let mut client = store.client();
        let other = client.clone();
        for (voices, pages) in [(0, 48), (16, 3), (1024, 1), (1, 48)] {
            client.set_voice_count(voices);
            assert_eq!(client.ahead_pages, pages);
            assert_eq!(other.ahead_pages, usize::MAX);
        }
    }

    /// Registering samples one batch at a time must not walk the whole table
    /// per batch, yet dead entries must still be reclaimed.
    #[test]
    fn registering_many_batches_prunes_rarely_but_reclaims_the_dead() {
        let mut registry = Registry::new();
        let stats = Arc::new(InstanceStats::default());
        let batches = 28_000u32;
        let mut peak = 0;
        for id in 0..batches {
            // Each batch one sample, dropped at once (a dead weak).
            registry.register([(SampleId(id), Weak::new(), Arc::clone(&stats))]);
            peak = peak.max(registry.len());
        }
        // Amortized: the number of full passes grows like log(N), not N.
        assert!(
            registry.prunes <= 64,
            "{} full passes for {batches} batches",
            registry.prunes
        );
        // Yet dead entries never pile up beyond twice the prune floor.
        assert!(peak <= 2 * PRUNE_MIN, "peak table size {peak}");
    }

    /// The scheduler's wake handshake loses no wakeup: a waker racing a
    /// sleeper either finds it parked (and unparks it) or the sleeper sees
    /// the published work and does not park. A lost wakeup would stall the
    /// sleeper for the whole backstop.
    #[test]
    fn a_wake_racing_a_sleep_is_never_lost() {
        let waker = Arc::new(Waker::new());
        let work = Arc::new(AtomicU64::new(0));
        let rounds = 2_000u64;
        let sleeper = {
            let (waker, work) = (Arc::clone(&waker), Arc::clone(&work));
            std::thread::spawn(move || {
                waker.bind();
                let mut seen = 0;
                let mut slow = 0;
                while seen < rounds {
                    let start = std::time::Instant::now();
                    waker.sleep(|| work.load(Ordering::Acquire) > seen);
                    if start.elapsed() >= BACKSTOP {
                        slow += 1;
                    }
                    seen = work.load(Ordering::Acquire);
                }
                slow
            })
        };
        for _ in 0..rounds {
            work.fetch_add(1, Ordering::Release);
            waker.wake();
            std::hint::spin_loop();
        }
        assert_eq!(sleeper.join().unwrap(), 0, "a wakeup was lost");
    }

    fn wait_default_threads(expected: usize) -> usize {
        for _ in 0..100 {
            let cur = Store::default_pool_live_threads();
            if cur == expected {
                return cur;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Store::default_pool_live_threads()
    }

    /// Multiple `Store::new(StoreConfig::DEFAULT)` instances share one `StoreCore`
    /// worker pool and 128 MiB cache while keeping per-instance `defer`, `deferred`,
    /// `progress`, and `stats` isolated; dropping the last instance joins all worker
    /// threads (`strong_count == 0`), and a later `Store::new(StoreConfig::DEFAULT)`
    /// cleanly spins up a fresh pool.
    #[test]
    fn default_stores_share_pool_join_on_last_drop_and_recreate_cleanly() {
        let fmt = SampleFmt {
            encoding: Encoding::I16,
            channels: 1,
        };
        let make_sample = |tag_name: &str| {
            let frames = 4 * PAGE_FRAMES;
            let bytes: Vec<u8> = (0..frames)
                .flat_map(|n| ((n % 16_384) as i16).to_le_bytes())
                .collect();
            let key = BlobKey {
                file: tag_name.into(),
                offset: 0,
                fmt,
            };
            (key, Arc::new(MemSource::new(fmt, bytes)), frames)
        };

        assert_eq!(Store::default_pool_strong_count(), 0);
        assert_eq!(Store::default_pool_live_threads(), 0);

        {
            let mut stores: Vec<Store> = (0..8)
                .map(|_| Store::new(StoreConfig::DEFAULT).expect("default store"))
                .collect();
            assert_eq!(Store::default_pool_strong_count(), 8);
            for s in &stores {
                assert_eq!(s.shared_pool_strong_count(), 8);
            }
            assert_eq!(
                wait_default_threads(1 + READERS),
                1 + READERS,
                "8 default Store instances must share a single StoreCore worker pool (1 + READERS)"
            );

            // Custom config gets its own isolated StoreCore without bumping DEFAULT_CORE.
            let custom = Store::new(StoreConfig {
                cache_bytes: 2 * PAGE_FRAMES as usize * 8,
                ..StoreConfig::DEFAULT
            })
            .expect("custom store");
            assert_eq!(custom.shared_pool_strong_count(), 1);
            assert_eq!(Store::default_pool_strong_count(), 8);
            drop(custom);

            // Per-instance defer_heads & stats stay isolated across instances sharing StoreCore.
            stores[0].defer_heads(true);
            assert!(stores[1].take_heads().is_none());
            let (k0, src0, frames0) = make_sample("inst0");
            let s0 = stores[0]
                .load(&k0, src0, frames0, std::slice::from_ref(&(0..PAGE_FRAMES)))
                .expect("deferred load");
            assert!(!s0.is_pinned(0));
            assert!(stores[0].take_heads().is_some());

            let (k1, src1, frames1) = make_sample("inst1");
            let s1 = stores[1]
                .load(&k1, src1, frames1, &[])
                .expect("stream load");
            let c1 = stores[1].client();
            s1.prefetch(&c1, 2 * PAGE_FRAMES, 64, 0, 1.0, false);
            assert!(c1.settle(Duration::from_secs(5)));
            let mut out = vec![[0.0; 2]; 64];
            assert_eq!(s1.read(&c1, 2 * PAGE_FRAMES, &mut out).missing, 0);
            assert!(stores[1].stats().pages_read >= 1);
            assert_eq!(
                stores[2].stats().pages_read,
                0,
                "peer instance stats stay isolated"
            );
        }

        // Dropping the last Store handle must drop StoreCore and join all 1 + READERS threads synchronously.
        assert_eq!(Store::default_pool_strong_count(), 0);
        assert_eq!(
            Store::default_pool_live_threads(),
            0,
            "all StoreCore threads must join synchronously on last Store drop (DLL unload safe)"
        );

        // Re-creating after full teardown spins up a fresh StoreCore and streams cleanly.
        let mut reopened = Store::new(StoreConfig::DEFAULT).expect("reopened store");
        assert_eq!(reopened.shared_pool_strong_count(), 1);
        assert_eq!(Store::default_pool_strong_count(), 1);
        let (k2, src2, frames2) = make_sample("reopened");
        let s2 = reopened.load(&k2, src2, frames2, &[]).expect("load");
        let c2 = reopened.client();
        s2.prefetch(&c2, PAGE_FRAMES, 32, 0, 1.0, false);
        assert!(c2.settle(Duration::from_secs(5)));
        let mut out = vec![[0.0; 2]; 32];
        assert_eq!(s2.read(&c2, PAGE_FRAMES, &mut out).missing, 0);
        drop(reopened);
        assert_eq!(Store::default_pool_strong_count(), 0);
    }

    #[test]
    fn hostile_huge_frame_count_returns_err_without_oom() {
        // Use an isolated StoreConfig so running `cargo test` in parallel never races
        // against `default_stores_share_pool_join_on_last_drop_and_recreate_cleanly`.
        let mut store = Store::new(StoreConfig {
            cache_bytes: 2 * PAGE_FRAMES as usize * 8,
            ..StoreConfig::DEFAULT
        })
        .expect("store");
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 2,
        };
        let key = BlobKey {
            file: "hostile-oom".into(),
            offset: 0,
            fmt,
        };
        let src: Arc<dyn Source> = Arc::new(MemSource::new(fmt, vec![0u8; 32]));
        let err = store
            .load(&key, Arc::clone(&src), u64::MAX, &[])
            .err()
            .expect("u64::MAX frames must return Err, not OOM");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        let err2 = store
            .load(&key, src, ((MAX_PAGES as u64) + 1) * PAGE_FRAMES, &[])
            .err()
            .expect("frame count above MAX_PAGES must return Err");
        assert_eq!(err2.kind(), io::ErrorKind::InvalidData);
    }
}
