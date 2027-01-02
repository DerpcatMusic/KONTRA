//! A tree's pictures, decoded on a worker thread: only the frames the view
//! draws, each once per file content, at quarter-stepped device scale.

use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};

use kontra_ui_model::{AssetRef, ImageMeta, Orientation};

mod cache;
mod discovery;
mod face_atlas;
mod media;
mod metrics;
mod outline;
mod squash;
pub mod stock;
mod upscale;
mod vector;
pub use media::{Font, Image};
pub use metrics::em_per_height;
pub use squash::{MIN_SQUASH, has_width_axis, line_width};
pub use upscale::{SMALL_SPRITE_MAX_DIM, upscale_glyph};
pub use vector::VectorSvg;

/// Async parse state of a native GPU vector `.svg` asset.
#[derive(Clone, Debug)]
pub enum VectorSvgState {
    /// Worker parse is currently in flight.
    Pending,
    /// Pure GPU-renderable vector drawing is ready.
    Ready(Arc<VectorSvg>),
    /// SVG uses features requiring `resvg` rasterization (or failed to parse).
    Fallback,
}

/// Reads a library-relative path; `None` when there is no such file.
pub type Read = dyn Fn(&str) -> Option<Vec<u8>> + Send;

struct Job {
    asset: AssetRef,
    frame: u32,
    path: String,
    meta: ImageMeta,
    scale: f32,
    target_size: Option<(u32, u32)>,
    /// Exact `begin_page` device-scale bits for sized SVG jobs so smooth resize
    /// changes can supersede stale queued rasterizations without touching tray work.
    page_device_bits: Option<u64>,
    font: bool,
    whole: Option<Whole>,
}

#[derive(Clone, Copy)]
enum Whole {
    Outline,
    VectorSvg,
}

enum Done {
    Image(
        AssetRef,
        u32,
        f32,
        Option<(u32, u32)>,
        bool,
        Option<(Arc<Image>, f32)>,
        Option<String>,
    ),
    Outline(AssetRef, Option<Font>),
    VectorSvg(AssetRef, Option<Arc<VectorSvg>>),
}

/// Recorded image decode failure (oversized strip, corrupt payload, etc.).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeFailure {
    pub path: String,
    pub reason: String,
}

/// A picture font's 256 glyphs, in Windows-1252 order.
pub type Glyphs = Arc<[Arc<Image>]>;

static ARRIVED: AtomicBool = AtomicBool::new(false);
static DECODES: AtomicUsize = AtomicUsize::new(0);
static PNG_DECODES: AtomicUsize = AtomicUsize::new(0);
static DECODE_FAILURES: AtomicUsize = AtomicUsize::new(0);

/// Maximum number of distinct decode failures retained per [`Pictures`] store.
pub const MAX_FAILURES: usize = 256;

/// Whether a picture arrived since the last call.
pub fn arrived() -> bool {
    ARRIVED.swap(false, Ordering::AcqRel)
}

/// How many decodes ran in this process.
#[must_use]
pub fn decodes() -> usize {
    DECODES.load(Ordering::Relaxed)
}

/// How many full PNG decode passes ran in this process (excludes cached strip slices).
#[must_use]
pub fn png_decodes() -> usize {
    PNG_DECODES.load(Ordering::Relaxed)
}

/// How many image decodes failed or were skipped (e.g. oversized/corrupt) in this process.
#[must_use]
pub fn decode_failures() -> usize {
    DECODE_FAILURES.load(Ordering::Relaxed)
}

/// Process-wide content-keyed decode cache so reopened faces reuse pixels/textures.
mod shared {
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};
    use std::sync::{Arc, LazyLock, Mutex, PoisonError};

    use super::{DECODES, Font, Image, Ordering, VectorSvg, Whole};

    const BUDGET: usize = 256 << 20;
    const SHEET_BUDGET: usize = 256 << 20;

    #[derive(Clone)]
    pub(super) enum Parsed {
        Outline(Option<Font>),
        VectorSvg(Option<Arc<VectorSvg>>),
    }

    pub(super) struct RawSheet {
        pub(super) width: usize,
        pub(super) height: usize,
        pub(super) rgba: Arc<[u8]>,
    }

    #[derive(Default)]
    struct Store {
        images: HashMap<u64, Option<(Arc<Image>, f32)>>,
        bytes: usize,
        parsed: HashMap<u64, Parsed>,
        sheets: HashMap<u64, (u64, Arc<RawSheet>)>,
        sheet_bytes: usize,
        sheet_clock: u64,
    }

    static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

    fn store() -> std::sync::MutexGuard<'static, Store> {
        STORE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn hash_bytes(bytes: &[u8]) -> u64 {
        let mut h = std::hash::DefaultHasher::new();
        (bytes.len(), bytes).hash(&mut h);
        h.finish()
    }

    pub(super) fn raw_sheet_hashed(
        key: u64,
        decode: impl FnOnce() -> Option<RawSheet>,
    ) -> Option<Arc<RawSheet>> {
        {
            let mut s = store();
            let tick = s.sheet_clock.wrapping_add(1);
            if let Some((used, hit)) = s.sheets.get_mut(&key) {
                *used = tick;
                let hit = Arc::clone(hit);
                s.sheet_clock = tick;
                return Some(hit);
            }
        }
        let sheet = Arc::new(decode()?);
        let mut s = store();
        let tick = s.sheet_clock.wrapping_add(1);
        s.sheet_clock = tick;
        if let Some((used, existing)) = s.sheets.get_mut(&key) {
            *used = tick;
            return Some(Arc::clone(existing));
        }
        s.sheet_bytes += sheet.rgba.len();
        s.sheets.insert(key, (tick, Arc::clone(&sheet)));
        while s.sheet_bytes > SHEET_BUDGET && s.sheets.len() > 1 {
            let Some((&oldest_key, _)) = s.sheets.iter().min_by_key(|(_, (t, _))| *t) else {
                break;
            };
            if let Some((_, dropped)) = s.sheets.remove(&oldest_key) {
                s.sheet_bytes = s.sheet_bytes.saturating_sub(dropped.rgba.len());
            }
        }
        Some(sheet)
    }

    pub(super) fn raw_sheet(
        bytes: &[u8],
        decode: impl FnOnce() -> Option<RawSheet>,
    ) -> Option<Arc<RawSheet>> {
        raw_sheet_hashed(hash_bytes(bytes), decode)
    }

    pub(super) fn image(
        key: u64,
        decode: impl FnOnce() -> Option<(Arc<Image>, f32)>,
    ) -> Option<(Arc<Image>, f32)> {
        if let Some(hit) = store().images.get(&key) {
            return hit.clone();
        }
        DECODES.fetch_add(1, Ordering::Relaxed);
        let image = decode();
        let mut s = store();
        let kept = s.images.entry(key).or_insert(image).clone();
        s.bytes += kept.as_ref().map_or(0, |(i, _)| i.rgba.len());
        if s.bytes > BUDGET {
            s.images
                .retain(|_, i| i.as_ref().is_some_and(|(i, _)| Arc::strong_count(i) > 1));
            s.bytes = s.images.values().flatten().map(|(i, _)| i.rgba.len()).sum();
        }
        kept
    }

    pub(super) fn parsed(bytes: &[u8], whole: Whole, parse: impl FnOnce() -> Parsed) -> Parsed {
        let mut h = std::hash::DefaultHasher::new();
        (bytes, whole as u8).hash(&mut h);
        let key = h.finish();
        if let Some(hit) = store().parsed.get(&key) {
            return hit.clone();
        }
        DECODES.fetch_add(1, Ordering::Relaxed);
        let parsed = parse();
        store().parsed.entry(key).or_insert(parsed).clone()
    }
}

type ReadyKey = (AssetRef, u32, u32);
type SizedKey = (AssetRef, u32, u32, u32, u32);
type CropKey = (u64, u32, u32, u32, u32);

/// Quantization granularity for [`Pictures::rotated`] (0.5° steps -> 720 buckets).
const ROTATION_STEPS_PER_DEG: f64 = 2.0;
const ROTATION_BUCKETS: u16 = 720;
const BOOSTED_CAP: usize = 128;
const CROPPED_CAP: usize = 1024;
const ROTATED_CAP: usize = 256;
const PATH_SHEET_CAP: usize = 64;

/// Bounded LRU cache of derived `Arc<Image>` copies that evicts the
/// least-recently-used entry (preferring unreferenced entries) instead of
/// wiping the entire cache on overflow.
struct ImageLru<K> {
    entries: HashMap<K, (u64, Arc<Image>)>,
    clock: u64,
    cap: usize,
}

impl<K: Eq + Hash + Clone> ImageLru<K> {
    fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
            cap: cap.max(1),
        }
    }

    fn get(&mut self, key: &K) -> Option<Arc<Image>> {
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.wrapping_add(1);
        entry.0 = self.clock;
        Some(Arc::clone(&entry.1))
    }

    fn insert(&mut self, key: K, img: Arc<Image>) {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some(entry) = self.entries.get_mut(&key) {
            *entry = (tick, img);
            return;
        }
        while self.entries.len() >= self.cap {
            let victim = self
                .entries
                .iter()
                .filter(|(_, (_, v))| Arc::strong_count(v) == 1)
                .min_by_key(|(_, (t, _))| *t)
                .or_else(|| self.entries.iter().min_by_key(|(_, (t, _))| *t))
                .map(|(k, _)| k.clone());
            match victim {
                Some(k) => {
                    self.entries.remove(&k);
                }
                None => break,
            }
        }
        self.entries.insert(key, (tick, img));
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

#[derive(Clone)]
struct CachedPathSheet {
    sheet: Arc<shared::RawSheet>,
    density: f32,
    content_hash: u64,
}

/// Per-`Pictures` pre-read strip sheet cache keyed by `(path, want_2x)` so
/// subsequent strip frames slice directly from RAM without calling `read()`
/// or re-hashing raw compressed bytes.
#[derive(Default)]
struct PathSheetCache {
    entries_1x: HashMap<String, (u64, CachedPathSheet)>,
    entries_2x: HashMap<String, (u64, CachedPathSheet)>,
    clock: u64,
}

impl PathSheetCache {
    fn bucket_mut(&mut self, want_2x: bool) -> &mut HashMap<String, (u64, CachedPathSheet)> {
        if want_2x {
            &mut self.entries_2x
        } else {
            &mut self.entries_1x
        }
    }

    fn get(&mut self, path: &str, want_2x: bool) -> Option<CachedPathSheet> {
        let map = if want_2x {
            &mut self.entries_2x
        } else {
            &mut self.entries_1x
        };
        let entry = map.get_mut(path)?;
        self.clock = self.clock.wrapping_add(1);
        entry.0 = self.clock;
        Some(entry.1.clone())
    }

    fn insert(&mut self, path: String, want_2x: bool, item: CachedPathSheet) {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some(entry) = self.bucket_mut(want_2x).get_mut(&path) {
            *entry = (tick, item);
            return;
        }
        while self.entries_1x.len() + self.entries_2x.len() >= PATH_SHEET_CAP {
            let oldest = self
                .entries_1x
                .iter()
                .map(|(k, (t, _))| (*t, false, k))
                .chain(self.entries_2x.iter().map(|(k, (t, _))| (*t, true, k)))
                .min_by_key(|(t, _, _)| *t)
                .map(|(_, is_2x, k)| (is_2x, k.clone()));
            match oldest {
                Some((is_2x, k)) => {
                    self.bucket_mut(is_2x).remove(&k);
                }
                None => break,
            }
        }
        self.bucket_mut(want_2x).insert(path, (tick, item));
    }

    fn invalidate_path(&mut self, path: &str) {
        self.entries_1x.remove(path);
        self.entries_2x.remove(path);
    }
}

#[derive(Default)]
struct DecodeQueue {
    pending: VecDeque<Job>,
    closed: bool,
}

/// The decoded frames of one tree's pictures, by asset, frame, and device scale.
pub struct Pictures {
    queue: Arc<(Mutex<DecodeQueue>, Condvar)>,
    path_sheets: Arc<Mutex<PathSheetCache>>,
    done: mpsc::Receiver<(String, Done)>,
    /// The path each asset was last asked for: an asset index the tree
    /// points at another file (a swapped drum) drops what it decoded.
    paths: HashMap<AssetRef, String>,
    /// Decoded frames keyed by `(asset, frame, scale_bits)` with their actual applied density.
    ready: HashMap<ReadyKey, Option<(Arc<Image>, f32)>>,
    /// Target-size rasterized vector frames (e.g. scaled SVGs) keyed by
    /// `(asset, frame, scale_bits, target_w, target_h)`.
    sized: HashMap<SizedKey, Option<Arc<Image>>>,
    /// Last decoded frame per `(asset, scale_bits)` for single-owner fallback while pending.
    last: HashMap<(AssetRef, u32), (Arc<Image>, f32)>,
    /// Per-widget last decoded frame keyed by `(widget_key, asset, scale_bits)`, preventing
    /// cross-widget flashing when multiple controls share one strip `AssetRef`.
    widget_last: HashMap<(u64, AssetRef, u32), (Arc<Image>, f32)>,
    /// Brightened copies keyed by `(source_image_id, boost)` (bounded LRU).
    boosted: ImageLru<(u64, u8)>,
    /// Cropped sub-rectangles keyed by `(source_image_id, x, y, w, h)` (bounded LRU).
    cropped: ImageLru<CropKey>,
    /// Rotated copies keyed by `(source_image_id, quantized_half_deg_step)` (bounded LRU).
    rotated: ImageLru<(u64, u16)>,
    fonts: HashMap<AssetRef, Option<Glyphs>>,
    outlines: HashMap<AssetRef, Option<Font>>,
    /// Async native vector SVG parses: `None` = pending, `Some(Some(v))` = ready,
    /// `Some(None)` = unsupported/fallback to `resvg`.
    vectors: HashMap<AssetRef, Option<Option<Arc<VectorSvg>>>>,
    pending: usize,
    scale: f32,
    small_scale: f32,
    /// Exact `begin_page` device-scale bits for superseding stale sized SVG jobs.
    device_bits: u64,
    /// Monotonic counter incremented whenever any decoded picture/font/vector arrives.
    arrivals: u64,
    /// Skipped or failed image decodes recorded by the worker (bounded & deduplicated).
    failures: Vec<DecodeFailure>,
}

static LIVE_POOLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Drop for Pictures {
    fn drop(&mut self) {
        LIVE_POOLS.fetch_sub(1, Ordering::AcqRel);
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
        q.closed = true;
        q.pending.clear();
        cv.notify_all();
    }
}

impl Pictures {
    /// A store whose worker reads files through `read`.
    #[must_use]
    pub fn new(read: Box<Read>) -> Self {
        Self::spawn(read, |_| None, None)
    }

    /// Like [`Self::new`], waking `on_arrive` whenever a picture finishes.
    #[must_use]
    pub fn with_wake(read: Box<Read>, on_arrive: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::spawn(read, |_| None, Some(on_arrive))
    }

    /// Like [`Self::new`], transforming each decoded image via `look`.
    #[must_use]
    pub fn with_look(read: Box<Read>, look: fn(&Image) -> Option<Image>) -> Self {
        Self::spawn(read, look, None)
    }

    /// Like [`Self::with_look`], also waking `on_arrive` on arrival.
    #[must_use]
    pub fn with_look_and_wake(
        read: Box<Read>,
        look: fn(&Image) -> Option<Image>,
        on_arrive: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self::spawn(read, look, Some(on_arrive))
    }

    /// Active `Pictures` worker thread pools currently alive in this process.
    #[must_use]
    pub fn live_pool_count() -> usize {
        LIVE_POOLS.load(Ordering::Acquire)
    }

    fn spawn(
        read: Box<Read>,
        look: fn(&Image) -> Option<Image>,
        on_arrive: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        LIVE_POOLS.fetch_add(1, Ordering::AcqRel);
        let queue = Arc::new((Mutex::new(DecodeQueue::default()), Condvar::new()));
        let path_sheets = Arc::new(Mutex::new(PathSheetCache::default()));
        let reader = Arc::new(Mutex::new(read));
        let (outbox, done) = mpsc::channel::<(String, Done)>();
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 4));
        for worker_idx in 0..workers {
            let queue = Arc::clone(&queue);
            let path_sheets = Arc::clone(&path_sheets);
            let reader = Arc::clone(&reader);
            let outbox = outbox.clone();
            let on_arrive = on_arrive.clone();
            let _ = std::thread::Builder::new()
                .name(format!("kontra-pic-{worker_idx}"))
                .spawn(move || {
                    let (lock, cv) = &*queue;
                    loop {
                        let job = {
                            let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
                            while q.pending.is_empty() && !q.closed {
                                q = cv.wait(q).unwrap_or_else(PoisonError::into_inner);
                            }
                            if q.closed && q.pending.is_empty() {
                                break;
                            }
                            let Some(job) = q.pending.pop_front() else {
                                continue;
                            };
                            job
                        };
                        let path = job.path.clone();
                        let result = run_job(job, &reader, &path_sheets, look);
                        if outbox.send((path, result)).is_err() {
                            break;
                        }
                        ARRIVED.store(true, Ordering::Release);
                        if let Some(wake) = &on_arrive {
                            wake();
                        }
                    }
                });
        }
        Self {
            queue,
            path_sheets,
            done,
            paths: HashMap::new(),
            ready: HashMap::new(),
            sized: HashMap::new(),
            last: HashMap::new(),
            widget_last: HashMap::new(),
            boosted: ImageLru::new(BOOSTED_CAP),
            cropped: ImageLru::new(CROPPED_CAP),
            rotated: ImageLru::new(ROTATED_CAP),
            fonts: HashMap::new(),
            outlines: HashMap::new(),
            vectors: HashMap::new(),
            pending: 0,
            scale: 1.,
            small_scale: 1.,
            device_bits: 1.0_f64.to_bits(),
            arrivals: 0,
            failures: Vec::new(),
        }
    }

    /// Binds `asset` to `path`, forgetting what it decoded from another file.
    fn bind(&mut self, asset: AssetRef, path: &str) {
        match self.paths.get(&asset) {
            Some(p) if p == path => {}
            had => {
                if let Some(old_path) = had {
                    self.path_sheets
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .invalidate_path(old_path);
                    self.ready.retain(|(a, _, _), _| *a != asset);
                    self.sized.retain(|(a, _, _, _, _), _| *a != asset);
                    self.last.retain(|(a, _), _| *a != asset);
                    self.widget_last.retain(|(_, a, _), _| *a != asset);
                    self.fonts.remove(&asset);
                    self.outlines.remove(&asset);
                    self.vectors.remove(&asset);
                    self.failures.retain(|f| f.path != *old_path);
                }
                self.paths.insert(asset, path.to_owned());
            }
        }
    }

    /// Supersede queued artwork only when the page itself changes density.
    /// Auxiliary requests (e.g. tray thumbnails) cannot change the page scale.
    pub fn begin_page(&mut self, device: f64) {
        let scale = quarter(device);
        let small_scale = quarter_small(device);
        let next_bits = device.to_bits();
        if self.scale == scale && self.small_scale == small_scale && self.device_bits == next_bits {
            return;
        }
        let old_scale = std::mem::replace(&mut self.scale, scale);
        let old_small = std::mem::replace(&mut self.small_scale, small_scale);
        let old_bits = std::mem::replace(&mut self.device_bits, next_bits);
        let mut queue = self.queue.0.lock().unwrap_or_else(PoisonError::into_inner);
        queue.pending.retain(|job| {
            if job.font || job.whole.is_some() {
                return true;
            }
            let drop_unsized = job.target_size.is_none()
                && ((old_scale != scale && job.scale == old_scale)
                    || (old_small != small_scale && job.scale == old_small));
            let drop_sized = job.target_size.is_some() && job.page_device_bits == Some(old_bits);
            if !drop_unsized && !drop_sized {
                return true;
            }
            let key = (job.asset, job.frame, job.scale.to_bits());
            if let Some((w, h)) = job.target_size {
                self.sized.remove(&(key.0, key.1, key.2, w, h));
            } else {
                self.ready.remove(&key);
            }
            self.pending = self.pending.saturating_sub(1);
            false
        });
    }

    /// Monotonic counter incremented each time `poll()` receives new decoded art.
    #[must_use]
    pub fn arrivals(&self) -> u64 {
        self.arrivals
    }

    /// Image assets whose decode failed or was skipped (e.g. exceeding [`LIMIT`]).
    #[must_use]
    pub fn failures(&self) -> &[DecodeFailure] {
        &self.failures
    }

    fn record_failure(&mut self, path: String, reason: String) {
        DECODE_FAILURES.fetch_add(1, Ordering::Relaxed);
        if self.failures.len() < MAX_FAILURES
            && !self
                .failures
                .iter()
                .any(|f| f.path == path && f.reason == reason)
        {
            self.failures.push(DecodeFailure { path, reason });
        }
    }

    fn enqueue(&mut self, job: Job) {
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if !q.closed {
            q.pending.push_back(job);
            self.pending += 1;
            cv.notify_one();
        }
    }

    /// Frame `n` of `asset` at `path` for `scale` device pixels per picture pixel.
    pub fn frame(
        &mut self,
        asset: AssetRef,
        path: &str,
        meta: ImageMeta,
        n: usize,
        scale: f64,
    ) -> Option<Arc<Image>> {
        self.frame_at_size(asset, path, meta, n, scale, None)
    }

    /// Frame `n` of `asset` at `path`, optionally rasterizing vector formats
    /// (such as `.svg`) directly at `target_size` device pixels `(w, h)`.
    pub fn frame_at_size(
        &mut self,
        asset: AssetRef,
        path: &str,
        meta: ImageMeta,
        n: usize,
        scale: f64,
        target_size: Option<(u32, u32)>,
    ) -> Option<Arc<Image>> {
        self.frame_at_size_for(None, asset, path, meta, n, scale, target_size)
    }

    /// Like [`Self::frame_at_size`], isolating the pending-frame fallback to `widget_key`
    /// so widgets sharing one strip `AssetRef` never flash each other's frames.
    #[allow(clippy::too_many_arguments)]
    pub fn frame_at_size_for(
        &mut self,
        widget_key: Option<u64>,
        asset: AssetRef,
        path: &str,
        meta: ImageMeta,
        n: usize,
        scale: f64,
        target_size: Option<(u32, u32)>,
    ) -> Option<Arc<Image>> {
        self.frame_density_at_size_for(widget_key, asset, path, meta, n, scale, target_size)
            .map(|(image, _)| image)
    }

    /// Like [`Self::frame`], also reporting the density of the image actually
    /// returned when a pending decode falls back to another cached scale.
    pub fn frame_with_density(
        &mut self,
        asset: AssetRef,
        path: &str,
        meta: ImageMeta,
        n: usize,
        scale: f64,
    ) -> Option<(Arc<Image>, f32)> {
        self.frame_density_at_size_for(None, asset, path, meta, n, scale, None)
    }

    #[allow(clippy::too_many_arguments)]
    fn frame_density_at_size_for(
        &mut self,
        widget_key: Option<u64>,
        asset: AssetRef,
        path: &str,
        meta: ImageMeta,
        n: usize,
        scale: f64,
        target_size: Option<(u32, u32)>,
    ) -> Option<(Arc<Image>, f32)> {
        self.bind(asset, path);
        let scale = quarter_for_meta(scale, meta);
        let sb = scale.to_bits();
        let n = u32::try_from(n)
            .unwrap_or(u32::MAX)
            .min(meta.frames.saturating_sub(1));
        if let Some((tw, th)) = target_size {
            let (tw, th) = (tw.max(1), th.max(1));
            match self.sized.get(&(asset, n, sb, tw, th)) {
                Some(Some(image)) => {
                    let hit = Arc::clone(image);
                    self.remember_widget(widget_key, asset, sb, &hit, scale);
                    return Some((hit, scale));
                }
                Some(None) => {}
                None => {
                    if self.sized.len() >= 512 {
                        self.sized.retain(|(_, _, s, _, _), _| *s == sb);
                        if self.sized.len() >= 512 {
                            self.sized.clear();
                        }
                    }
                    self.sized.insert((asset, n, sb, tw, th), None);
                    self.enqueue(Job {
                        asset,
                        frame: n,
                        path: path.to_owned(),
                        meta,
                        scale,
                        target_size: Some((tw, th)),
                        page_device_bits: Some(self.device_bits),
                        font: false,
                        whole: None,
                    });
                }
            }
            if let Some((hit, density)) = self.ready.get(&(asset, n, sb)).and_then(Option::as_ref) {
                return Some((Arc::clone(hit), *density));
            }
            return self.pending_fallback(widget_key, asset, n, sb);
        }
        match self.ready.get(&(asset, n, sb)) {
            Some(Some((image, density))) => {
                let hit = Arc::clone(image);
                let density = *density;
                self.remember_widget(widget_key, asset, sb, &hit, density);
                return Some((hit, density));
            }
            Some(None) => {}
            None => {
                if self.ready.len() >= 4096 {
                    self.ready.retain(|(_, _, s), _| *s == sb);
                    if self.ready.len() >= 4096 {
                        self.ready.clear();
                    }
                }
                self.ready.insert((asset, n, sb), None);
                self.enqueue(Job {
                    asset,
                    frame: n,
                    path: path.to_owned(),
                    meta,
                    scale,
                    target_size: None,
                    page_device_bits: None,
                    font: false,
                    whole: None,
                });
            }
        }
        self.pending_fallback(widget_key, asset, n, sb)
    }

    fn remember_widget(
        &mut self,
        widget_key: Option<u64>,
        asset: AssetRef,
        sb: u32,
        img: &Arc<Image>,
        density: f32,
    ) {
        if let Some(wk) = widget_key {
            let key = (wk, asset, sb);
            if let Some((prev, prev_density)) = self.widget_last.get(&key)
                && prev.id() == img.id()
                && prev_density.to_bits() == density.to_bits()
            {
                return;
            }
            if self.widget_last.len() >= 2048 {
                self.widget_last.retain(|(_, _, s), _| *s == sb);
                if self.widget_last.len() >= 2048 {
                    self.widget_last.clear();
                }
            }
            self.widget_last.insert(key, (Arc::clone(img), density));
        }
    }

    fn pending_fallback(
        &self,
        widget_key: Option<u64>,
        asset: AssetRef,
        frame: u32,
        sb: u32,
    ) -> Option<(Arc<Image>, f32)> {
        let wanted = f32::from_bits(sb);
        // Only twelve quarter steps exist (up to 3× for small sprites). Probe
        // those keys, even for a cold miss on a page with thousands of cached frames.
        let nearest = |same_frame: bool| {
            (1..=MAX_SMALL_QUARTERS)
                .filter_map(|step| {
                    let key_density = f32::from(step) * 0.25;
                    let bits = key_density.to_bits();
                    let (img, actual_density) = if same_frame {
                        self.ready.get(&(asset, frame, bits))?.as_ref()?
                    } else if let Some(wk) = widget_key {
                        self.widget_last.get(&(wk, asset, bits))?
                    } else {
                        self.last.get(&(asset, bits))?
                    };
                    Some((img, *actual_density))
                })
                .min_by(|(_, a), (_, b)| (a - wanted).abs().total_cmp(&(b - wanted).abs()))
        };
        nearest(true)
            .or_else(|| nearest(false))
            .map(|(img, density)| (Arc::clone(img), density))
    }

    /// Takes what the worker finished; `true` when something arrived to redraw.
    pub fn poll(&mut self) -> bool {
        let mut arrived = false;
        while let Ok((path, done)) = self.done.try_recv() {
            self.pending = self.pending.saturating_sub(1);
            let asset = match &done {
                Done::Image(a, ..) | Done::Outline(a, _) | Done::VectorSvg(a, _) => *a,
            };
            // A decode of the file the asset named before a swap.
            if self.paths.get(&asset).is_some_and(|p| *p != path) {
                continue;
            }
            match done {
                Done::Outline(asset, font) => {
                    if font.is_none() {
                        self.record_failure(path, "outline font missing or invalid".into());
                    }
                    arrived |= font.is_some();
                    self.outlines.insert(asset, font);
                }
                Done::VectorSvg(asset, vector) => {
                    // Always mark arrived (even on `None`) so widgets immediately
                    // switch from Pending to the exact-pixel `resvg` fallback.
                    arrived = true;
                    self.vectors.insert(asset, Some(vector));
                }
                Done::Image(asset, _, scale, _, true, image, failure) => {
                    let g = image
                        .as_ref()
                        .and_then(|(img, _)| glyphs_at_scale(img, scale));
                    if g.is_none() {
                        self.record_failure(
                            path,
                            failure.unwrap_or_else(|| {
                                "bitmap font missing or invalid glyph markers".into()
                            }),
                        );
                    }
                    arrived |= g.is_some();
                    self.fonts.insert(asset, g);
                }
                Done::Image(asset, n, scale, target_size, false, image, failure) => {
                    if image.is_none() {
                        self.record_failure(
                            path,
                            failure.unwrap_or_else(|| "image missing or frame unavailable".into()),
                        );
                    }
                    let sb = scale.to_bits();
                    if let Some((img, density)) = &image {
                        self.last.insert((asset, sb), (Arc::clone(img), *density));
                        arrived = true;
                    }
                    if let Some((tw, th)) = target_size {
                        self.sized
                            .insert((asset, n, sb, tw, th), image.map(|(i, _)| i));
                    } else {
                        self.ready.insert((asset, n, sb), image);
                    }
                }
            }
        }
        if arrived {
            self.arrivals = self.arrivals.wrapping_add(1);
        }
        arrived
    }

    fn fetch_once<T: Clone>(
        slot: &mut HashMap<AssetRef, Option<T>>,
        queue: &(Mutex<DecodeQueue>, Condvar),
        pending: &mut usize,
        asset: AssetRef,
        path: &str,
        font: bool,
        whole: Option<Whole>,
    ) -> Option<T> {
        if let Some(hit) = slot.get(&asset) {
            return hit.clone();
        }
        slot.insert(asset, None);
        let job = Job {
            asset,
            frame: 0,
            path: path.to_owned(),
            meta: ImageMeta::default(),
            scale: 1.,
            target_size: None,
            page_device_bits: None,
            font,
            whole,
        };
        let (lock, cv) = queue;
        let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if !q.closed {
            q.pending.push_back(job);
            *pending += 1;
            cv.notify_one();
        }
        None
    }

    /// The glyphs of the picture font `asset` at `path`, once decoded.
    pub fn font(&mut self, asset: AssetRef, path: &str) -> Option<Glyphs> {
        self.bind(asset, path);
        Self::fetch_once(
            &mut self.fonts,
            &self.queue,
            &mut self.pending,
            asset,
            path,
            true,
            None,
        )
    }

    /// A library outline face, read and parsed on the worker.
    pub fn outline_font(&mut self, asset: AssetRef, path: &str) -> Option<Font> {
        self.bind(asset, path);
        Self::fetch_once(
            &mut self.outlines,
            &self.queue,
            &mut self.pending,
            asset,
            path,
            false,
            Some(Whole::Outline),
        )
    }

    /// Requests native GPU vector draws for an `.svg` asset, parsed off the UI
    /// thread on the worker and cached process-wide by content hash.
    pub fn vector_svg(&mut self, asset: AssetRef, path: &str) -> VectorSvgState {
        self.bind(asset, path);
        match self.vectors.get(&asset) {
            Some(Some(Some(vec_svg))) => VectorSvgState::Ready(Arc::clone(vec_svg)),
            Some(Some(None)) => VectorSvgState::Fallback,
            Some(None) => VectorSvgState::Pending,
            None => {
                self.vectors.insert(asset, None);
                self.enqueue(Job {
                    asset,
                    frame: 0,
                    path: path.to_owned(),
                    meta: ImageMeta::default(),
                    scale: 1.,
                    target_size: None,
                    page_device_bits: None,
                    font: false,
                    whole: Some(Whole::VectorSvg),
                });
                VectorSvgState::Pending
            }
        }
    }

    /// Samples the alpha channel (`0..=255`) of decoded `asset` frame `n` at
    /// normalized coordinates `(u, v)` in `0.0..=1.0`, or `None` if not decoded yet.
    #[must_use]
    pub fn alpha_at(&self, asset: AssetRef, frame: u32, u: f64, v: f64) -> Option<u8> {
        let sb = self.small_scale.to_bits();
        let sb_large = self.scale.to_bits();
        let img = self
            .ready
            .get(&(asset, frame, sb))
            .and_then(Option::as_ref)
            .or_else(|| {
                self.ready
                    .get(&(asset, frame, sb_large))
                    .and_then(Option::as_ref)
            })
            .map(|(img, _)| img)
            .or_else(|| {
                (1..=MAX_SMALL_QUARTERS).find_map(|step| {
                    let bits = (f32::from(step) * 0.25).to_bits();
                    self.ready
                        .get(&(asset, frame, bits))
                        .and_then(Option::as_ref)
                        .map(|(i, _)| i)
                })
            })
            .or_else(|| {
                self.sized
                    .iter()
                    .find(|((a, f, _, _, _), img)| *a == asset && *f == frame && img.is_some())
                    .and_then(|(_, img)| img.as_ref())
            })
            .or_else(|| {
                self.last
                    .get(&(asset, sb))
                    .or_else(|| self.last.get(&(asset, sb_large)))
                    .map(|(img, _)| img)
            })?;
        image_alpha_at(img, u, v)
    }

    /// Returns a cached brightened copy of `img` (`rgb += boost`, alpha unchanged)
    /// for hover/hit highlights on alpha-masked artwork.
    pub fn boosted(&mut self, img: &Arc<Image>, boost: u8) -> Arc<Image> {
        if boost == 0 {
            return Arc::clone(img);
        }
        let key = (img.id(), boost);
        if let Some(hit) = self.boosted.get(&key) {
            return hit;
        }
        let mut rgba = img.rgba.to_vec();
        let (pixels, _) = rgba.as_chunks_mut::<4>();
        for [r, g, b, a] in pixels {
            if *a > 0 {
                *r = r.saturating_add(boost);
                *g = g.saturating_add(boost);
                *b = b.saturating_add(boost);
            }
        }
        let out = Image::rgba(img.width, img.height, rgba)
            .map(Arc::new)
            .unwrap_or_else(|| Arc::clone(img));
        self.boosted.insert(key, Arc::clone(&out));
        out
    }

    /// Returns a cached sub-rectangle of `img`, preserving a stable MORF image ID.
    pub fn cropped(
        &mut self,
        img: &Arc<Image>,
        (x, y): (u32, u32),
        (w, h): (u32, u32),
    ) -> Option<Arc<Image>> {
        if x == 0 && y == 0 && w == img.width && h == img.height {
            return Some(Arc::clone(img));
        }
        let key = (img.id(), x, y, w, h);
        if let Some(hit) = self.cropped.get(&key) {
            return Some(hit);
        }
        let out = crop(img, (x, y), (w, h))?;
        self.cropped.insert(key, Arc::clone(&out));
        Some(out)
    }

    /// Returns a cached clockwise-rotated copy of `img` (quantized to 0.5° steps),
    /// preserving a stable MORF image ID under bounded LRU eviction.
    pub fn rotated(&mut self, img: &Arc<Image>, degrees: f64) -> Option<Arc<Image>> {
        if !degrees.is_finite() {
            return Some(Arc::clone(img));
        }
        let norm = degrees.rem_euclid(360.0);
        let step = ((norm * ROTATION_STEPS_PER_DEG).round() as u16) % ROTATION_BUCKETS;
        if step == 0 {
            return Some(Arc::clone(img));
        }
        let key = (img.id(), step);
        if let Some(hit) = self.rotated.get(&key) {
            return Some(hit);
        }
        let snapped_deg = f64::from(step) / ROTATION_STEPS_PER_DEG;
        let out = rotate(img, snapped_deg)?;
        self.rotated.insert(key, Arc::clone(&out));
        Some(out)
    }
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// The decoded bytes held, each shared frame once.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let mut seen = std::collections::HashSet::new();
        self.ready
            .values()
            .flatten()
            .map(|(i, _)| i)
            .chain(self.sized.values().flatten())
            .filter(|i| seen.insert(Arc::as_ptr(i)))
            .map(|i| i.rgba.len())
            .sum()
    }
}

fn frame_cache_key(
    content_hash: u64,
    job: &Job,
    density: f32,
    look: fn(&Image) -> Option<Image>,
) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    content_hash.hash(&mut h);
    let axis = job.meta.axis == Orientation::Vertical;
    (job.frame, job.meta.frames, axis, job.meta.alpha, job.font).hash(&mut h);
    if !job.font || job.scale > 1. {
        (
            job.scale.to_bits(),
            job.target_size,
            density.to_bits(),
            look as usize,
        )
            .hash(&mut h);
    }
    h.finish()
}

fn run_job(
    job: Job,
    reader: &Mutex<Box<Read>>,
    path_sheets: &Mutex<PathSheetCache>,
    look: fn(&Image) -> Option<Image>,
) -> Done {
    let read_path = |path: &str| {
        let guard = reader.lock().unwrap_or_else(PoisonError::into_inner);
        (guard)(path)
    };
    if let Some(whole) = job.whole {
        let bytes = match job.path.as_str() {
            "@stock/raldo" => stock::outline(),
            "@stock/stock-face" => stock::stock_face(),
            _ => read_path(&job.path),
        };
        return match whole {
            Whole::Outline => Done::Outline(
                job.asset,
                bytes.and_then(|b| {
                    match shared::parsed(&b, whole, || {
                        shared::Parsed::Outline(Font::new(b.clone()).ok())
                    }) {
                        shared::Parsed::Outline(f) => f,
                        shared::Parsed::VectorSvg(_) => None,
                    }
                }),
            ),
            Whole::VectorSvg => Done::VectorSvg(
                job.asset,
                bytes.and_then(|b| {
                    let hash = shared::hash_bytes(&b);
                    match shared::parsed(&b, whole, || {
                        shared::Parsed::VectorSvg(vector::parse_svg(&b, hash).map(Arc::new))
                    }) {
                        shared::Parsed::VectorSvg(v) => v,
                        shared::Parsed::Outline(_) => None,
                    }
                }),
            ),
        };
    }
    let finish = |(image, got): (Image, f32)| -> Option<(Arc<Image>, f32)> {
        if job.font {
            if job.scale <= 1. {
                return Some((Arc::new(image), 1.));
            }
            // Keep the raw 1× strip intact here so `glyphs_at_scale()` can slice
            // exact 1px top-row red markers first and then upscale each glyph
            // cell through Path 1 (`upscale_glyph`) with zero marker corruption
            // or cross-glyph bleed.
            return Some((Arc::new(image), job.scale));
        }
        let logical_max = ((f64::from(image.width) / f64::from(got)).round() as u32)
            .max((f64::from(image.height) / f64::from(got)).round() as u32);
        let eff_scale = if logical_max <= upscale::SMALL_SPRITE_MAX_DIM {
            job.scale
        } else {
            job.scale.min(f32::from(MAX_QUARTERS) * 0.25)
        };
        let image = look(&image).unwrap_or(image);
        if let Some((tw, th)) = job.target_size {
            return resize_to(image, tw, th).map(|img| (Arc::new(img), eff_scale));
        }
        at(image, eff_scale / got).map(|img| (Arc::new(img), eff_scale))
    };
    let mut failure: Option<String> = None;
    let image = if job.path.starts_with("@stock/") {
        stock::frame(&job.path, job.meta, job.frame).and_then(|i| finish((i, 1.)))
    } else {
        let want_2x = job.scale > 1. && !job.font;
        // Pre-read cache check for multi-frame strips: avoids re-reading disk/UFS/NKR
        // and avoids hashing raw file bytes on every strip frame.
        let cached_sheet = if job.meta.frames > 1 && !job.font {
            path_sheets
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&job.path, want_2x)
        } else {
            None
        };
        if let Some(cached) = cached_sheet {
            let key = frame_cache_key(cached.content_hash, &job, cached.density, look);
            shared::image(key, || {
                let raw = slice_raw_sheet(&cached.sheet, job.meta, job.frame)?;
                let image = apply_alpha_policy(raw, job.meta.alpha);
                finish((image, cached.density))
            })
        } else {
            let double = want_2x
                .then(|| doubled(&job.path).and_then(|p| read_path(&p)))
                .flatten();
            let (bytes, density) = match double {
                Some(bytes) => (Some(bytes), 2_f32),
                None => (
                    read_path(&job.path).or_else(|| {
                        if !job.font {
                            return None;
                        }
                        let at = job.path.len().checked_sub(4)?;
                        let (stem, ext) = (job.path.get(..at)?, job.path.get(at..)?);
                        ext.eq_ignore_ascii_case(".png")
                            .then(|| read_path(&format!("{stem}.tga")))
                            .flatten()
                    }),
                    1.,
                ),
            };
            bytes.and_then(|bytes| {
                let content_hash = shared::hash_bytes(&bytes);
                // Populate pre-read strip sheet cache once per (path, want_2x) for PNG strips.
                if job.meta.frames > 1
                    && !job.font
                    && bytes.get(..8) == Some(b"\x89PNG\r\n\x1a\n")
                    && let Some(sheet) =
                        shared::raw_sheet_hashed(content_hash, || decode_png_full_rgba(&bytes))
                {
                    path_sheets
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(
                            job.path.clone(),
                            want_2x,
                            CachedPathSheet {
                                sheet: Arc::clone(&sheet),
                                density,
                                content_hash,
                            },
                        );
                    let key = frame_cache_key(content_hash, &job, density, look);
                    let out = shared::image(key, || {
                        let raw = slice_raw_sheet(&sheet, job.meta, job.frame)?;
                        let image = apply_alpha_policy(raw, job.meta.alpha);
                        finish((image, density))
                    });
                    if out.is_none() {
                        failure = Some(describe_decode_failure(&bytes, job.meta, job.frame));
                    }
                    return out;
                }
                let key = frame_cache_key(content_hash, &job, density, look);
                let out = shared::image(key, || {
                    let want = if job.font { 1. } else { job.scale / density };
                    let (image, got) =
                        decode_sized(&bytes, job.meta, job.frame, want, job.target_size)?;
                    finish((image, got * density))
                });
                if out.is_none() {
                    failure = Some(describe_decode_failure(&bytes, job.meta, job.frame));
                }
                out
            })
        }
    };
    Done::Image(
        job.asset,
        job.frame,
        job.scale,
        job.target_size,
        job.font,
        image,
        failure,
    )
}

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pictures")
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

/// Whether `p` is a Kontakt sprite-font top-row red glyph delimiter pixel,
/// tolerating minor exporter / colour-profile quantization around `#ff0000`.
fn is_red_glyph_marker(p: &[u8; 4]) -> bool {
    p[3] >= 128 && p[0] >= 248 && p[1] <= 8 && p[2] <= 8
}

/// Cuts a Kontakt 256-glyph picture font by top-row red markers.
#[cfg(test)]
fn glyphs(image: &Image) -> Option<Glyphs> {
    glyphs_at_scale(image, 1.0)
}

/// Cuts a Kontakt 256-glyph picture font by top-row red markers and, when
/// `scale > 1.0`, upscales each glyph cell independently via Path 1
/// (`upscale_glyph`) so top-row delimiters never distort and neighbors never bleed.
fn glyphs_at_scale(image: &Image, scale: f32) -> Option<Glyphs> {
    let (w, h) = (image.width as usize, image.height as usize);
    if h < 2 {
        return None;
    }
    let top = image.rgba.get(..w * 4)?.as_chunks::<4>().0;
    let starts: Vec<usize> = top
        .iter()
        .enumerate()
        .filter(|(_, p)| is_red_glyph_marker(p))
        .map(|(x, _)| x)
        .collect();
    if starts.len() != 256 || starts.first() != Some(&0) {
        return None;
    }
    let ends = starts.iter().skip(1).copied().chain([w]);
    starts
        .iter()
        .zip(ends)
        .map(|(&x0, x1)| {
            let gw = (x1 - x0) as u32;
            let gh = (h - 1) as u32;
            let mut rgba = Vec::with_capacity((x1 - x0) * (h - 1) * 4);
            for y in 1..h {
                rgba.extend_from_slice(image.rgba.get((y * w + x0) * 4..(y * w + x1) * 4)?);
            }
            let glyph = Image::rgba(gw, gh, rgba)?;
            let glyph = if scale > 1.0 {
                let tw = ((f64::from(gw) * f64::from(scale)).round() as u32).max(1);
                let th = ((f64::from(gh) * f64::from(scale)).round() as u32).max(1);
                upscale::upscale_glyph(&glyph, tw, th)?
            } else {
                glyph
            };
            Some(Arc::new(glyph))
        })
        .collect()
}

const EXTENDED: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// Windows-1252 glyph index for `c`, falling back to `'?'`.
#[must_use]
pub fn glyph(c: char) -> usize {
    match c as u32 {
        0..=127 | 160..=255 => c as usize,
        _ => EXTENDED
            .iter()
            .position(|&g| g == c)
            .map_or(usize::from(b'?'), |n| n + 128),
    }
}

/// Ceiling for a single decoded RGBA8 sheet or frame (128 MiB): accommodates
/// large Kontakt animated sprite strips while guarding against OOM on hostile
/// image dimensions.
const LIMIT: usize = 128 << 20;

/// Diagnostic explanation when decoding non-empty asset bytes returned `None`.
fn describe_decode_failure(bytes: &[u8], meta: ImageMeta, frame: u32) -> String {
    if bytes.get(..8) == Some(b"\x89PNG\r\n\x1a\n")
        && bytes.get(12..16) == Some(b"IHDR")
        && let (Some(wb), Some(hb)) = (
            bytes.get(16..20).and_then(|s| <[u8; 4]>::try_from(s).ok()),
            bytes.get(20..24).and_then(|s| <[u8; 4]>::try_from(s).ok()),
        )
    {
        let w = u32::from_be_bytes(wb) as usize;
        let h = u32::from_be_bytes(hb) as usize;
        if let Some(rgba) = w.checked_mul(h).and_then(|p| p.checked_mul(4))
            && rgba > LIMIT
        {
            return format!(
                "oversized PNG ({w}x{h}, {rgba} bytes > {} MiB limit, frames={}, frame={frame})",
                LIMIT >> 20,
                meta.frames
            );
        }
        return format!(
            "PNG decode failed ({w}x{h}, frames={}, frame={frame})",
            meta.frames
        );
    }
    if bytes.get(..2) == Some(b"BM")
        && let (Some(wb), Some(hb)) = (
            bytes.get(18..22).and_then(|s| <[u8; 4]>::try_from(s).ok()),
            bytes.get(22..26).and_then(|s| <[u8; 4]>::try_from(s).ok()),
        )
    {
        let w = i32::from_le_bytes(wb);
        let h = i32::from_le_bytes(hb).unsigned_abs();
        return format!(
            "BMP decode failed or exceeds {} MiB limit ({w}x{h})",
            LIMIT >> 20
        );
    }
    if let Some(hdr) = bytes.get(..18).and_then(|s| <[u8; 18]>::try_from(s).ok())
        && hdr[1] <= 1
        && matches!(hdr[2], 1 | 2 | 3 | 9 | 10 | 11)
    {
        let w = usize::from(u16::from_le_bytes([hdr[12], hdr[13]]));
        let h = usize::from(u16::from_le_bytes([hdr[14], hdr[15]]));
        if let Some(rgba) = w.checked_mul(h).and_then(|p| p.checked_mul(4))
            && rgba > LIMIT
        {
            return format!(
                "oversized TGA ({w}x{h}, {rgba} bytes > {} MiB limit)",
                LIMIT >> 20
            );
        }
    }
    format!(
        "image decode failed ({} bytes, frames={}, frame={frame})",
        bytes.len(),
        meta.frames
    )
}

fn expand_rgb(px: &[u8]) -> impl Iterator<Item = u8> + '_ {
    px.as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
}

/// Forces every pixel's alpha byte to 255 when a sidecar declares `Has Alpha Channel: no`.
fn apply_alpha_policy(mut img: Image, alpha: bool) -> Image {
    if !alpha {
        let mut rgba = img.rgba.to_vec();
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        if let Some(opaque) = Image::rgba(img.width, img.height, rgba) {
            img = opaque;
        }
    }
    img
}

/// Decodes frame `n` of a PNG/TGA strip (or JPEG/WebP/SVG) as RGBA8 plus pixel density.
fn decode(bytes: &[u8], meta: ImageMeta, n: u32, scale: f32) -> Option<(Image, f32)> {
    decode_sized(bytes, meta, n, scale, None)
}

/// Like [`decode`], rasterizing SVG payloads directly at `target_size` pixels when requested.
fn decode_sized(
    bytes: &[u8],
    meta: ImageMeta,
    n: u32,
    scale: f32,
    target_size: Option<(u32, u32)>,
) -> Option<(Image, f32)> {
    let (img, density) = decode_raw(bytes, meta, n, scale, target_size)?;
    // A static, transparent-white PNG is a blank interaction layer in
    // some Kontakt libraries, despite a sidecar declaring no alpha (#1641).
    // Check before forcing opacity, never on a frame cut from a strip.
    let blank_layer = !meta.alpha
        && meta.frames == 1
        && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && img
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| *px == [255, 255, 255, 0]);
    Some((apply_alpha_policy(img, meta.alpha || blank_layer), density))
}

/// Slices frame `n` out of a decoded RGBA8 sheet according to `meta.frames` and `meta.axis`.
fn slice_frame(img: Image, meta: ImageMeta, n: u32) -> Option<Image> {
    let frames = meta.frames.max(1) as usize;
    if frames == 1 {
        return Some(img);
    }
    let (w, h, n) = (img.width as usize, img.height as usize, n as usize);
    let [fx, fy, fw, fh] = match meta.axis {
        Orientation::Vertical => [0, n * (h / frames), w, h / frames],
        Orientation::Horizontal => [n * (w / frames), 0, w / frames, h],
    };
    if fw == 0 || fh == 0 || fx + fw > w || fy + fh > h {
        return None;
    }
    let stride = w * 4;
    let mut out = Vec::with_capacity(fw * fh * 4);
    for row in fy..fy + fh {
        let at = row * stride + fx * 4;
        out.extend_from_slice(img.rgba.get(at..at + fw * 4)?);
    }
    Image::rgba(fw as u32, fh as u32, out)
}

fn slice_raw_sheet(sheet: &shared::RawSheet, meta: ImageMeta, n: u32) -> Option<Image> {
    let frames = meta.frames.max(1) as usize;
    let (w, h, n) = (sheet.width, sheet.height, n as usize);
    let [fx, fy, fw, fh] = match meta.axis {
        Orientation::Vertical => [0, n * (h / frames), w, h / frames],
        Orientation::Horizontal => [n * (w / frames), 0, w / frames, h],
    };
    if fw == 0 || fh == 0 || fx + fw > w || fy + fh > h {
        return None;
    }
    let stride = w * 4;
    let mut out = Vec::with_capacity(fw * fh * 4);
    for row in fy..fy + fh {
        let at = row * stride + fx * 4;
        out.extend_from_slice(sheet.rgba.get(at..at + fw * 4)?);
    }
    Image::rgba(fw as u32, fh as u32, out)
}

fn decode_png_full_rgba(bytes: &[u8]) -> Option<shared::RawSheet> {
    let mut decoder =
        png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: LIMIT });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width as usize, reader.info().height as usize);
    if w == 0 || h == 0 || w.checked_mul(h)?.checked_mul(4)? > LIMIT {
        return None;
    }
    let channels = match reader.output_color_type().0 {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return None,
    };
    PNG_DECODES.fetch_add(1, Ordering::Relaxed);
    let mut raw = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut raw).ok()?;
    let raw = raw.get(..info.buffer_size())?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in raw.chunks_exact(w * channels).take(h) {
        match channels {
            4 => rgba.extend_from_slice(row),
            3 => rgba.extend(expand_rgb(row)),
            2 => rgba.extend(
                row.as_chunks::<2>()
                    .0
                    .iter()
                    .flat_map(|&[l, a]| [l, l, l, a]),
            ),
            _ => rgba.extend(row.iter().flat_map(|&l| [l, l, l, 255])),
        }
    }
    Some(shared::RawSheet {
        width: w,
        height: h,
        rgba: Arc::from(rgba),
    })
}

fn decode_raw(
    bytes: &[u8],
    meta: ImageMeta,
    n: u32,
    scale: f32,
    target_size: Option<(u32, u32)>,
) -> Option<(Image, f32)> {
    if bytes.starts_with(&[0xff, 0xd8]) {
        return jpeg(bytes)
            .and_then(|i| slice_frame(i, meta, n))
            .map(|i| (i, 1.));
    }
    if bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return webp(bytes)
            .and_then(|i| slice_frame(i, meta, n))
            .map(|i| (i, 1.));
    }
    let head = bytes.get(..bytes.len().min(256)).unwrap_or_default();
    if head.windows(4).any(|w| w == b"<svg") {
        let frames = meta.frames.max(1);
        let rastered = match target_size {
            Some((tw, th)) => {
                let (rw, rh) = match meta.axis {
                    Orientation::Vertical => (tw, th.saturating_mul(frames)),
                    Orientation::Horizontal => (tw.saturating_mul(frames), th),
                };
                svg_at_size(bytes, rw, rh)
            }
            None => svg(bytes, scale),
        };
        return rastered
            .and_then(|i| slice_frame(i, meta, n))
            .map(|i| (i, scale));
    }
    if bytes.get(..2) == Some(b"BM") {
        return bmp(bytes)
            .and_then(|i| slice_frame(i, meta, n))
            .map(|i| (i, 1.));
    }
    if bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n") {
        return tga(bytes, meta, n).map(|i| (i, 1.));
    }
    // For multi-frame PNG strips, decode the raw full sheet once into the shared
    // cache so every frame slices in O(frame) instead of re-inflating from row 0.
    if meta.frames > 1
        && let Some(sheet) = shared::raw_sheet(bytes, || decode_png_full_rgba(bytes))
    {
        return slice_raw_sheet(&sheet, meta, n).map(|i| (i, 1.));
    }
    let mut decoder =
        png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits { bytes: LIMIT });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width as usize, reader.info().height as usize);
    let channels = match reader.output_color_type().0 {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return None,
    };
    let (frames, n) = (meta.frames.max(1) as usize, n as usize);
    let [x, y, fw, fh] = match meta.axis {
        Orientation::Vertical => [0, n * (h / frames), w, h / frames],
        Orientation::Horizontal => [n * (w / frames), 0, w / frames, h],
    };
    if fw == 0 || fh == 0 || x + fw > w || y + fh > h {
        return None;
    }
    if fw.checked_mul(fh)?.checked_mul(4)? > LIMIT {
        return None;
    }
    PNG_DECODES.fetch_add(1, Ordering::Relaxed);
    let mut out = Vec::with_capacity(fw * fh * 4);
    let mut take = |row: &[u8]| -> Option<()> {
        let px = row.get(x * channels..(x + fw) * channels)?;
        match channels {
            4 => out.extend_from_slice(px),
            3 => out.extend(expand_rgb(px)),
            2 => out.extend(
                px.as_chunks::<2>()
                    .0
                    .iter()
                    .flat_map(|&[l, a]| [l, l, l, a]),
            ),
            _ => out.extend(px.iter().flat_map(|&l| [l, l, l, 255])),
        }
        Some(())
    };
    if reader.info().interlaced {
        if w.checked_mul(h)?.checked_mul(4)? > LIMIT {
            return None;
        }
        let mut all = vec![0; reader.output_buffer_size()?];
        reader.next_frame(&mut all).ok()?;
        for row in all.chunks_exact(w * channels).skip(y).take(fh) {
            take(row)?;
        }
    } else {
        for sy in 0..y + fh {
            let row = reader.next_row().ok()??;
            if sy >= y {
                take(row.data())?;
            }
        }
    }
    Image::rgba(fw as u32, fh as u32, out).map(|i| (i, 1.))
}

/// Decodes a Windows/OS2 BMP image (1/4/8/16/24/32-bit, uncompressed `BI_RGB`
/// or `BI_BITFIELDS`, bottom-up or top-down) into RGBA8.
fn bmp(bytes: &[u8]) -> Option<Image> {
    if bytes.len() < 26 || bytes.get(..2) != Some(b"BM") {
        return None;
    }
    let pixel_offset = u32::from_le_bytes(bytes.get(10..14)?.try_into().ok()?) as usize;
    let dib_size = u32::from_le_bytes(bytes.get(14..18)?.try_into().ok()?) as usize;
    if pixel_offset > bytes.len() || 14usize.checked_add(dib_size)? > bytes.len() {
        return None;
    }

    let (w, h, top_down, bpp, compression, palette_entries, palette_stride) = if dib_size == 12 {
        // OS/2 BITMAPCOREHEADER (RGBTRIPLE palette entries)
        let w = u16::from_le_bytes(bytes.get(18..20)?.try_into().ok()?) as usize;
        let h = u16::from_le_bytes(bytes.get(20..22)?.try_into().ok()?) as usize;
        let planes = u16::from_le_bytes(bytes.get(22..24)?.try_into().ok()?);
        let bpp = u16::from_le_bytes(bytes.get(24..26)?.try_into().ok()?);
        if planes != 1 {
            return None;
        }
        (w, h, false, bpp, 0u32, 0usize, 3usize)
    } else if dib_size >= 40 {
        let w_i = i32::from_le_bytes(bytes.get(18..22)?.try_into().ok()?);
        let h_i = i32::from_le_bytes(bytes.get(22..26)?.try_into().ok()?);
        let planes = u16::from_le_bytes(bytes.get(26..28)?.try_into().ok()?);
        let bpp = u16::from_le_bytes(bytes.get(28..30)?.try_into().ok()?);
        let compression = u32::from_le_bytes(bytes.get(30..34)?.try_into().ok()?);
        let colors_used = u32::from_le_bytes(bytes.get(46..50)?.try_into().ok()?) as usize;
        if planes != 1 || w_i <= 0 || h_i == 0 {
            return None;
        }
        (
            w_i as usize,
            h_i.unsigned_abs() as usize,
            h_i < 0,
            bpp,
            compression,
            colors_used,
            4usize,
        )
    } else {
        return None;
    };

    if w == 0 || h == 0 || w > 16_384 || h > 16_384 {
        return None;
    }
    let out_len = w.checked_mul(h)?.checked_mul(4)?;
    if out_len > LIMIT {
        return None;
    }
    // Only uncompressed BI_RGB (0) and BI_BITFIELDS (3) are supported.
    if compression != 0 && compression != 3 {
        return None;
    }

    let palette_offset = 14usize.checked_add(dib_size)?;
    let read_palette = |idx: usize| -> Option<[u8; 4]> {
        let max_entries = if palette_entries > 0 {
            palette_entries
        } else {
            1usize << bpp.min(8)
        };
        if idx >= max_entries {
            return None;
        }
        let at = palette_offset.checked_add(idx.checked_mul(palette_stride)?)?;
        let b = *bytes.get(at)?;
        let g = *bytes.get(at + 1)?;
        let r = *bytes.get(at + 2)?;
        Some([r, g, b, 255])
    };

    // Bitfield masks for 16-bit and 32-bit BI_BITFIELDS.
    let (r_mask, g_mask, b_mask, a_mask) = if compression == 3 && (bpp == 16 || bpp == 32) {
        let mask_off = if dib_size >= 52 { 54 } else { palette_offset };
        let r = u32::from_le_bytes(bytes.get(mask_off..mask_off + 4)?.try_into().ok()?);
        let g = u32::from_le_bytes(bytes.get(mask_off + 4..mask_off + 8)?.try_into().ok()?);
        let b = u32::from_le_bytes(bytes.get(mask_off + 8..mask_off + 12)?.try_into().ok()?);
        let a = if dib_size >= 56 {
            u32::from_le_bytes(bytes.get(mask_off + 12..mask_off + 16)?.try_into().ok()?)
        } else {
            0
        };
        (r, g, b, a)
    } else if bpp == 16 {
        (0x7C00u32, 0x03E0u32, 0x001Fu32, 0u32)
    } else {
        (
            0x00FF_0000u32,
            0x0000_FF00u32,
            0x0000_00FFu32,
            0xFF00_0000u32,
        )
    };
    let extract = |pixel: u32, mask: u32| -> u8 {
        if mask == 0 {
            return 0;
        }
        let shift = mask.trailing_zeros();
        let shifted = mask >> shift;
        // Reject non-contiguous bitfield masks cleanly rather than overflowing.
        if shifted & shifted.wrapping_add(1) != 0 {
            return 0;
        }
        let bits = shifted.count_ones();
        if bits == 0 || bits > 32 {
            return 0;
        }
        let max = (1u64 << bits) - 1;
        let raw = u64::from((pixel & mask) >> shift).min(max);
        ((raw * 255 + max / 2) / max).min(255) as u8
    };

    let row_bits = w.checked_mul(usize::from(bpp))?;
    let row_stride = row_bits.div_ceil(32).checked_mul(4)?;
    let src_needed = row_stride.checked_mul(h)?;
    let data = bytes.get(pixel_offset..pixel_offset.checked_add(src_needed)?)?;

    let mut rgba = vec![0u8; out_len];
    let mut any_alpha = false;
    for row in 0..h {
        let dst_y = if top_down { row } else { h - 1 - row };
        let src_row = data.get(row * row_stride..(row + 1) * row_stride)?;
        let dst_row = rgba.get_mut(dst_y * w * 4..(dst_y + 1) * w * 4)?;
        let (dst_px, _) = dst_row.as_chunks_mut::<4>();
        match bpp {
            32 => {
                for (x, out) in dst_px.iter_mut().enumerate() {
                    let px = u32::from_le_bytes(src_row.get(x * 4..x * 4 + 4)?.try_into().ok()?);
                    let r = extract(px, r_mask);
                    let g = extract(px, g_mask);
                    let b = extract(px, b_mask);
                    let a = if a_mask != 0 {
                        extract(px, a_mask)
                    } else {
                        255
                    };
                    if a != 0 {
                        any_alpha = true;
                    }
                    *out = [r, g, b, a];
                }
            }
            24 => {
                any_alpha = true;
                for (x, out) in dst_px.iter_mut().enumerate() {
                    let [b, g, r]: [u8; 3] = src_row.get(x * 3..x * 3 + 3)?.try_into().ok()?;
                    *out = [r, g, b, 255];
                }
            }
            16 => {
                for (x, out) in dst_px.iter_mut().enumerate() {
                    let px = u32::from(u16::from_le_bytes(
                        src_row.get(x * 2..x * 2 + 2)?.try_into().ok()?,
                    ));
                    let r = extract(px, r_mask);
                    let g = extract(px, g_mask);
                    let b = extract(px, b_mask);
                    let a = if a_mask != 0 {
                        extract(px, a_mask)
                    } else {
                        255
                    };
                    if a != 0 {
                        any_alpha = true;
                    }
                    *out = [r, g, b, a];
                }
            }
            8 => {
                any_alpha = true;
                for (x, out) in dst_px.iter_mut().enumerate() {
                    let c = read_palette(usize::from(*src_row.get(x)?))?;
                    *out = c;
                }
            }
            4 => {
                any_alpha = true;
                for (x, out) in dst_px.iter_mut().enumerate() {
                    let byte = *src_row.get(x / 2)?;
                    let idx = if x.is_multiple_of(2) {
                        usize::from(byte >> 4)
                    } else {
                        usize::from(byte & 0x0F)
                    };
                    *out = read_palette(idx)?;
                }
            }
            1 => {
                any_alpha = true;
                for (x, out) in dst_px.iter_mut().enumerate() {
                    let byte = *src_row.get(x / 8)?;
                    let idx = usize::from((byte >> (7 - (x % 8))) & 1);
                    *out = read_palette(idx)?;
                }
            }
            _ => return None,
        }
    }
    // Many 32-bit RGBX BMPs store 0 in the unused 4th byte: treat all-zero alpha as opaque.
    if (bpp == 32 || bpp == 16) && !any_alpha {
        let (pixels, _) = rgba.as_chunks_mut::<4>();
        for px in pixels {
            px[3] = 255;
        }
    }
    Image::rgba(w as u32, h as u32, rgba)
}

/// Decodes an uncompressed (type 1/2/3) or RLE (type 9/10/11) 8/16/24/32-bit Targa (`.tga`)
/// sprite or bitmap font, slicing frame `n` according to `meta`.
fn tga(bytes: &[u8], meta: ImageMeta, n: u32) -> Option<Image> {
    let hdr: [u8; 18] = bytes.get(..18)?.try_into().ok()?;
    let id_len = usize::from(hdr[0]);
    let color_map_type = hdr[1];
    let image_type = hdr[2];
    let color_map_origin = usize::from(u16::from_le_bytes([hdr[3], hdr[4]]));
    let color_map_len = usize::from(u16::from_le_bytes([hdr[5], hdr[6]]));
    let color_map_depth = usize::from(hdr[7]);
    let w = usize::from(u16::from_le_bytes([hdr[12], hdr[13]]));
    let h = usize::from(u16::from_le_bytes([hdr[14], hdr[15]]));
    let bpp = hdr[16];
    let descriptor = hdr[17];

    if color_map_type > 1 || w == 0 || h == 0 {
        return None;
    }
    let is_rle = match image_type {
        1..=3 => false,
        9..=11 => true,
        _ => return None,
    };
    let is_indexed = matches!(image_type, 1 | 9);
    let is_gray = matches!(image_type, 3 | 11);
    let bytes_per_pixel: usize = match (is_indexed, is_gray, bpp) {
        (true, false, 8) => 1,
        (true, false, 16) => 2,
        (false, true, 8) => 1,
        (false, false, 16) => 2,
        (false, false, 24) => 3,
        (false, false, 32) => 4,
        _ => return None,
    };
    let total_pixels = w.checked_mul(h)?;
    if total_pixels.checked_mul(4)? > LIMIT {
        return None;
    }
    let cmap_entry_bytes = color_map_depth.div_ceil(8);
    let color_map_bytes = if color_map_type == 1 {
        color_map_len.checked_mul(cmap_entry_bytes)?
    } else {
        0
    };
    let cmap_start = 18usize.checked_add(id_len)?;
    let data_start = cmap_start.checked_add(color_map_bytes)?;
    let cmap = bytes.get(cmap_start..data_start)?;
    let data = bytes.get(data_start..)?;

    let decode_rgb16 = |lo: u8, hi: u8| -> [u8; 4] {
        let v = u16::from_le_bytes([lo, hi]);
        let r = (((v >> 10) & 0x1f) * 255 / 31) as u8;
        let g = (((v >> 5) & 0x1f) * 255 / 31) as u8;
        let b = ((v & 0x1f) * 255 / 31) as u8;
        let a = if (descriptor & 0x0f) == 0 || (v & 0x8000) != 0 {
            255
        } else {
            0
        };
        [r, g, b, a]
    };

    let decode_px = |raw: &[u8]| -> [u8; 4] {
        if is_indexed {
            let idx = match *raw {
                [i] => usize::from(i),
                [lo, hi] => usize::from(u16::from_le_bytes([lo, hi])),
                _ => return [0, 0, 0, 255],
            };
            let Some(rel) = idx.checked_sub(color_map_origin) else {
                return [0, 0, 0, 255];
            };
            let Some(entry) = cmap.get(rel * cmap_entry_bytes..(rel + 1) * cmap_entry_bytes) else {
                return [0, 0, 0, 255];
            };
            return match *entry {
                [lo, hi] => decode_rgb16(lo, hi),
                [b, g, r] => [r, g, b, 255],
                [b, g, r, a] => [r, g, b, a],
                _ => [0, 0, 0, 255],
            };
        }
        match *raw {
            [l] => [l, l, l, 255],
            [lo, hi] => decode_rgb16(lo, hi),
            [b, g, r] => [r, g, b, 255],
            [b, g, r, a] => [r, g, b, a],
            _ => [0, 0, 0, 255],
        }
    };

    let mut pixels = vec![0u8; total_pixels * 4];
    if !is_rle {
        let need = total_pixels.checked_mul(bytes_per_pixel)?;
        let src = data.get(..need)?;
        for (dst, chunk) in pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src.chunks_exact(bytes_per_pixel))
        {
            dst.copy_from_slice(&decode_px(chunk));
        }
    } else {
        let mut src_pos = 0usize;
        let mut dst_px = 0usize;
        while dst_px < total_pixels {
            let header = *data.get(src_pos)?;
            src_pos += 1;
            let count = usize::from(header & 0x7f) + 1;
            if dst_px + count > total_pixels {
                return None;
            }
            if (header & 0x80) != 0 {
                let raw = data.get(src_pos..src_pos + bytes_per_pixel)?;
                src_pos += bytes_per_pixel;
                let px = decode_px(raw);
                for i in 0..count {
                    let off = (dst_px + i) * 4;
                    pixels.get_mut(off..off + 4)?.copy_from_slice(&px);
                }
            } else {
                let raw_len = count.checked_mul(bytes_per_pixel)?;
                let raw = data.get(src_pos..src_pos + raw_len)?;
                src_pos += raw_len;
                for (i, chunk) in raw.chunks_exact(bytes_per_pixel).enumerate() {
                    let off = (dst_px + i) * 4;
                    pixels
                        .get_mut(off..off + 4)?
                        .copy_from_slice(&decode_px(chunk));
                }
            }
            dst_px += count;
        }
    }

    let top_origin = (descriptor & 0x20) != 0;
    let right_origin = (descriptor & 0x10) != 0;
    let (frames, n) = (meta.frames.max(1) as usize, n as usize);
    let [fx, fy, fw, fh] = match meta.axis {
        Orientation::Vertical => [0, n * (h / frames), w, h / frames],
        Orientation::Horizontal => [n * (w / frames), 0, w / frames, h],
    };
    if fw == 0 || fh == 0 || fx + fw > w || fy + fh > h {
        return None;
    }

    let mut out = Vec::with_capacity(fw * fh * 4);
    for row in 0..fh {
        let dy = fy + row;
        let sy = if top_origin { dy } else { h - 1 - dy };
        for col in 0..fw {
            let dx = fx + col;
            let sx = if right_origin { w - 1 - dx } else { dx };
            let off = (sy * w + sx) * 4;
            out.extend_from_slice(pixels.get(off..off + 4)?);
        }
    }
    Image::rgba(fw as u32, fh as u32, out)
}

fn doubled(path: &str) -> Option<String> {
    let (stem, ext) = path.rsplit_once('.')?;
    (!stem.ends_with("@2x") && !ext.contains('/')).then(|| format!("{stem}@2x.{ext}"))
}

/// Quarter-stepped device scale used when decoding and caching raster frames.
#[must_use]
pub fn quantized_scale(scale: f64) -> f32 {
    quarter(scale)
}

const MAX_QUARTERS: u8 = 8;
const MAX_SMALL_QUARTERS: u8 = 12;

fn quarter_capped(scale: f64, max_quarters: u8) -> f32 {
    let q = if scale < 1.0 {
        (scale * 4.).round() / 4.
    } else {
        (scale * 4.).ceil() / 4.
    };
    if q.is_finite() {
        q.clamp(0.25, f64::from(max_quarters) * 0.25) as f32
    } else {
        1.
    }
}

fn quarter(scale: f64) -> f32 {
    // Cap large-artwork decoded density at 2× device pixels so large wallpapers
    // stay within the 256 MiB decode cache budget.
    quarter_capped(scale, MAX_QUARTERS)
}

fn quarter_small(scale: f64) -> f32 {
    // Small UI sprites (<= 256 px) lift the cap to 3× (12 quarters) for crisp
    // high-DPI / zoomed icons, switches, and knobs with minimal memory cost.
    quarter_capped(scale, MAX_SMALL_QUARTERS)
}

fn quarter_for_meta(scale: f64, meta: ImageMeta) -> f32 {
    if meta
        .size
        .is_some_and(|s| s.width.max(s.height) > f64::from(upscale::SMALL_SPRITE_MAX_DIM))
    {
        quarter(scale)
    } else {
        quarter_small(scale)
    }
}

/// Samples the alpha channel (`0..=255`) of `img` at normalized coordinates
/// `(u, v)` in `[0.0, 1.0)`. Returns `None` outside `[0.0, 1.0)` or on empty images.
#[must_use]
pub fn image_alpha_at(img: &Image, u: f64, v: f64) -> Option<u8> {
    if img.width == 0 || img.height == 0 || !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
        return None;
    }
    let x = ((u * f64::from(img.width)).floor() as usize).min(img.width as usize - 1);
    let y = ((v * f64::from(img.height)).floor() as usize).min(img.height as usize - 1);
    img.rgba.get((y * img.width as usize + x) * 4 + 3).copied()
}

/// Whether `img` at normalized `(u, v)` has alpha `>= threshold`.
#[must_use]
pub fn image_hits_alpha(img: &Image, u: f64, v: f64, threshold: u8) -> bool {
    image_alpha_at(img, u, v).is_some_and(|a| a >= threshold)
}

/// Returns the installed Kontakt stock outline face (`stock-face.ttf`) bytes,
/// if discovered from the user's local installation.
#[must_use]
pub fn stock_face_bytes() -> Option<Vec<u8>> {
    stock::stock_face()
}

/// Resamples `image` directly to exact `(tw, th)` pixels in a single pass:
/// no-op when already exact, content-classified hybrid HiDPI upscale when
/// enlarging, and premultiplied Lanczos-2 when downscaling.
fn resize_to(image: Image, tw: u32, th: u32) -> Option<Image> {
    if tw == 0 || th == 0 {
        return None;
    }
    if image.width == tw && image.height == th {
        return Some(image);
    }
    if tw >= image.width && th >= image.height {
        upscale::upscale(&image, tw, th)
    } else {
        filtered(&image, tw, th, (lanczos2, 2.))
    }
}

/// Scales `image` to `scale` (no-op at 1.0), using the content-classified
/// hybrid HiDPI upscaler for upscales and premultiplied Lanczos-2 for downscales.
pub fn at(image: Image, scale: f32) -> Option<Image> {
    if (scale - 1.).abs() <= 1e-6 {
        return Some(image);
    }
    let size = |n: u32| ((f64::from(n) * f64::from(scale)).round() as u32).max(1);
    let (w, h) = (size(image.width), size(image.height));
    if scale > 1. {
        upscale::upscale(&image, w, h)
    } else {
        // Lanczos-2 keeps fine text and dial ticks crisp when downscaling
        // @2x assets or scaled artwork, without bilinear tent mush.
        filtered(&image, w, h, (lanczos2, 2.))
    }
}

/// The `size` pixels of `img` from `(x, y)`.
pub fn crop(img: &Image, (x, y): (u32, u32), (w, h): (u32, u32)) -> Option<Arc<Image>> {
    let stride = img.width as usize * 4;
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    for row in y as usize..(y + h) as usize {
        let at = row * stride + x as usize * 4;
        rgba.extend_from_slice(img.rgba.get(at..at + w as usize * 4)?);
    }
    Image::rgba(w, h, rgba).map(Arc::new)
}

/// Rotates `img` clockwise by `degrees` around its center into the unclipped
/// rotated bounding box using premultiplied-alpha bilinear sampling.
#[must_use]
pub fn rotate(img: &Image, degrees: f64) -> Option<Arc<Image>> {
    if img.width == 0 || img.height == 0 {
        return None;
    }
    if !degrees.is_finite() {
        return Image::rgba(img.width, img.height, img.rgba.to_vec()).map(Arc::new);
    }
    let norm = degrees.rem_euclid(360.0);
    if norm <= 1e-4 || (360.0 - norm) <= 1e-4 {
        return Image::rgba(img.width, img.height, img.rgba.to_vec()).map(Arc::new);
    }
    let (sw, sh) = (img.width as usize, img.height as usize);
    let (sin_raw, cos_raw) = norm.to_radians().sin_cos();
    let snap = |v: f64| if v.abs() < 1e-12 { 0.0 } else { v };
    let (sin_a, cos_a) = (snap(sin_raw), snap(cos_raw));
    let out_w = ((sw as f64 * cos_a.abs() + sh as f64 * sin_a.abs()) - 1e-9)
        .ceil()
        .max(1.0) as u32;
    let out_h = ((sw as f64 * sin_a.abs() + sh as f64 * cos_a.abs()) - 1e-9)
        .ceil()
        .max(1.0) as u32;
    if (out_w as usize)
        .saturating_mul(out_h as usize)
        .saturating_mul(4)
        > LIMIT
    {
        return None;
    }
    let (ow, oh) = (out_w as usize, out_h as usize);
    let (scx, scy) = ((sw as f64 - 1.0) * 0.5, (sh as f64 - 1.0) * 0.5);
    let (dcx, dcy) = ((ow as f64 - 1.0) * 0.5, (oh as f64 - 1.0) * 0.5);
    // Sample premultiplied RGBA in [0.0, 1.0] so transparent edges never bleed dark RGB.
    let sample = |ix: isize, iy: isize| -> [f64; 4] {
        let (Ok(ux), Ok(uy)) = (usize::try_from(ix), usize::try_from(iy)) else {
            return [0.0; 4];
        };
        if ux >= sw || uy >= sh {
            return [0.0; 4];
        }
        let off = (uy * sw + ux) * 4;
        match img.rgba.get(off..off + 4) {
            Some(&[r, g, b, a]) => {
                let af = f64::from(a) / 255.0;
                [
                    (f64::from(r) / 255.0) * af,
                    (f64::from(g) / 255.0) * af,
                    (f64::from(b) / 255.0) * af,
                    af,
                ]
            }
            _ => [0.0; 4],
        }
    };
    let mut out = Vec::with_capacity(ow * oh * 4);
    for y in 0..oh {
        let dy = y as f64 - dcy;
        for x in 0..ow {
            let dx = x as f64 - dcx;
            // Inverse of clockwise y-down rotation (dx', dy') = (dx*cos - dy*sin, dx*sin + dy*cos).
            let sx = dx * cos_a + dy * sin_a + scx;
            let sy = -dx * sin_a + dy * cos_a + scy;
            let x0 = sx.floor() as isize;
            let y0 = sy.floor() as isize;
            let fx = sx - x0 as f64;
            let fy = sy - y0 as f64;
            let [r00, g00, b00, a00] = sample(x0, y0);
            let [r10, g10, b10, a10] = sample(x0 + 1, y0);
            let [r01, g01, b01, a01] = sample(x0, y0 + 1);
            let [r11, g11, b11, a11] = sample(x0 + 1, y0 + 1);
            let interp = |c00: f64, c10: f64, c01: f64, c11: f64| {
                let top = c00 + (c10 - c00) * fx;
                let bot = c01 + (c11 - c01) * fx;
                top + (bot - top) * fy
            };
            let pr = interp(r00, r10, r01, r11);
            let pg = interp(g00, g10, g01, g11);
            let pb = interp(b00, b10, b01, b11);
            let a = interp(a00, a10, a01, a11).clamp(0.0, 1.0);
            if a > 1e-6 {
                out.push(((pr / a).clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push(((pg / a).clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push(((pb / a).clamp(0.0, 1.0) * 255.0).round() as u8);
                out.push((a * 255.0).round() as u8);
            } else {
                out.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Image::rgba(out_w, out_h, out).map(Arc::new)
}

/// Resamples `img` to `w` × `h`, routing upscales through the content-classified
/// hybrid HiDPI upscaler and non-upscales through premultiplied Catmull-Rom.
pub fn resample(img: &Image, w: u32, h: u32) -> Option<Image> {
    if w > img.width || h > img.height {
        upscale::upscale(img, w, h)
    } else {
        filtered(img, w, h, (catmull_rom, 2.))
    }
}

fn filtered(img: &Image, w: u32, h: u32, kernel: (fn(f64) -> f64, f64)) -> Option<Image> {
    let (sw, sh, w, h) = (
        img.width as usize,
        img.height as usize,
        w as usize,
        h as usize,
    );
    let src: Vec<[f32; 4]> = img
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&[r, g, b, a]| {
            let k = f32::from(a) / 255.;
            [
                f32::from(r) * k,
                f32::from(g) * k,
                f32::from(b) * k,
                f32::from(a),
            ]
        })
        .collect();
    if src.len() != sw * sh {
        return None;
    }
    let mut across = Vec::with_capacity(w * sh);
    let taps = weights(sw, w, kernel);
    for row in src.chunks_exact(sw.max(1)) {
        for (lo, ws) in &taps {
            let [r, g, b, a] = mix(row.iter().skip(*lo), ws);
            let a = a.clamp(0., 255.);
            across.push([r.clamp(0., a), g.clamp(0., a), b.clamp(0., a), a]);
        }
    }
    let mut out = Vec::with_capacity(w * h * 4);
    for (lo, ws) in weights(sh, h, kernel) {
        let rows: Vec<&[[f32; 4]]> = across
            .chunks_exact(w.max(1))
            .skip(lo)
            .take(ws.len())
            .collect();
        for x in 0..w {
            let [r, g, b, a] = mix(rows.iter().filter_map(|r| r.get(x)), &ws);
            let a = a.clamp(0., 255.);
            if a < 0.5 {
                out.extend([0, 0, 0, 0]);
            } else {
                let k = 255. / a;
                let r = (r.clamp(0., a) * k).round().clamp(0., 255.) as u8;
                let g = (g.clamp(0., a) * k).round().clamp(0., 255.) as u8;
                let b = (b.clamp(0., a) * k).round().clamp(0., 255.) as u8;
                let a = a.round().clamp(0., 255.) as u8;
                out.extend([r, g, b, a]);
            }
        }
    }
    Image::rgba(w as u32, h as u32, out)
}

fn mix<'a>(px: impl Iterator<Item = &'a [f32; 4]>, ws: &[f32]) -> [f32; 4] {
    let mut sum = [0.; 4];
    for (p, &w) in px.zip(ws) {
        for (s, c) in sum.iter_mut().zip(p) {
            *s += c * w;
        }
    }
    sum
}

fn weights(
    from: usize,
    to: usize,
    (kernel, support): (fn(f64) -> f64, f64),
) -> Vec<(usize, Vec<f32>)> {
    let ratio = to as f64 / from.max(1) as f64;
    let stretch = (1. / ratio).max(1.);
    let last = from.saturating_sub(1) as f64;
    (0..to)
        .map(|i| {
            let c = (i as f64 + 0.5) / ratio - 0.5;
            let lo = (c - support * stretch).ceil().clamp(0., last);
            let hi = (c + support * stretch).floor().clamp(lo, last);
            let mut ws: Vec<f32> = (lo as usize..=hi as usize)
                .map(|s| kernel((s as f64 - c) / stretch) as f32)
                .collect();
            let sum: f32 = ws.iter().sum();
            if sum != 0. {
                ws.iter_mut().for_each(|w| *w /= sum);
            }
            (lo as usize, ws)
        })
        .collect()
}

fn lanczos2(x: f64) -> f64 {
    let x = x.abs();
    if x < 1e-12 {
        1.
    } else if x < 2. {
        let pi_x = std::f64::consts::PI * x;
        (pi_x.sin() / pi_x) * ((pi_x * 0.5).sin() / (pi_x * 0.5))
    } else {
        0.
    }
}

fn catmull_rom(x: f64) -> f64 {
    let x = x.abs();
    if x < 1. {
        (1.5 * x - 2.5) * x * x + 1.
    } else if x < 2. {
        ((-0.5 * x + 2.5) * x - 4.) * x + 2.
    } else {
        0.
    }
}

fn jpeg(bytes: &[u8]) -> Option<Image> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    if usize::from(info.width) * usize::from(info.height) * 4 > LIMIT {
        return None;
    }
    Image::rgba(
        u32::from(info.width),
        u32::from(info.height),
        decoder.decode().ok()?,
    )
}

fn webp(bytes: &[u8]) -> Option<Image> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
    let (w, h) = decoder.dimensions();
    let size = decoder.output_buffer_size()?;
    if size > LIMIT {
        return None;
    }
    let mut px = vec![0; size];
    decoder.read_image(&mut px).ok()?;
    if !decoder.has_alpha() {
        px = expand_rgb(&px).collect();
    }
    Image::rgba(w, h, px)
}

fn svg(bytes: &[u8], scale: f32) -> Option<Image> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let (w, h) = (
        (size.width() * scale).ceil() as u32,
        (size.height() * scale).ceil() as u32,
    );
    if (w as usize) * (h as usize) * 4 > LIMIT {
        return None;
    }
    let mut pixmap = tiny_skia::Pixmap::new(w.max(1), h.max(1))?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let px: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Image::rgba(pixmap.width(), pixmap.height(), px)
}

fn svg_at_size(bytes: &[u8], w: u32, h: u32) -> Option<Image> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let size = tree.size();
    if size.width() <= 0.0 || size.height() <= 0.0 {
        return None;
    }
    let (w, h) = (w.max(1), h.max(1));
    if (w as usize).saturating_mul(h as usize).saturating_mul(4) > LIMIT {
        return None;
    }
    let sx = w as f32 / size.width();
    let sy = h as f32 / size.height();
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    let px: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    Image::rgba(pixmap.width(), pixmap.height(), px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_svg_rasters_as_vectors_at_its_device_scale() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><rect width="4" height="2" fill="#ff0000"/></svg>"##;
        let image = decode(svg, ImageMeta::default(), 0, 1.5).map(|(i, k)| (i.width, i.height, k));
        assert_eq!(image, Some((6, 3, 1.5)));
    }

    /// A picture font cut at its red markers: 256 glyphs of their own
    /// widths, the marker row dropped; characters map by Windows-1252.
    #[test]
    fn outline_font_is_read_once_off_thread_and_missing_fonts_settle() {
        let mut pictures = Pictures::new(Box::new(|path| {
            (path == "font.ttf").then(|| include_bytes!("../../../../assets/NotoSans.ttf").to_vec())
        }));
        assert!(pictures.outline_font(AssetRef(0), "font.ttf").is_none());
        assert!(pictures.outline_font(AssetRef(1), "missing.ttf").is_none());
        assert!(pictures.outline_font(AssetRef(0), "font.ttf").is_none());
        assert_eq!(pictures.pending(), 2);
        for _ in 0..1000 {
            pictures.poll();
            if pictures.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let font = pictures.outline_font(AssetRef(0), "font.ttf");
        assert!(font.is_some());
        assert_eq!(
            font.as_ref().map(Font::id),
            pictures
                .outline_font(AssetRef(0), "font.ttf")
                .as_ref()
                .map(Font::id)
        );
        assert!(pictures.outline_font(AssetRef(1), "missing.ttf").is_none());
        assert_eq!(pictures.pending(), 0);
        assert_eq!(pictures.failures().len(), 1);
        assert!(pictures.failures().iter().any(|f| f.path == "missing.ttf"));
    }

    #[test]
    fn a_picture_font_cuts_into_its_256_glyphs() {
        // Glyph n is n % 3 + 1 pixels wide, two rows tall under the markers.
        let widths: Vec<usize> = (0..256).map(|n| n % 3 + 1).collect();
        let w: usize = widths.iter().sum();
        let mut rgba = vec![0u8; w * 3 * 4];
        let mut x = 0;
        for width in &widths {
            if let Some(p) = rgba.get_mut(x * 4..x * 4 + 4) {
                p.copy_from_slice(&[255, 0, 0, 255]);
            }
            x += width;
        }
        let font = Image::rgba(w as u32, 3, rgba);
        let cut = font.as_ref().and_then(glyphs);
        assert!(cut.is_some(), "a well-formed font is cut");
        let Some(cut) = cut else { return };
        assert_eq!(cut.len(), 256);
        let sizes: Vec<(u32, u32)> = cut.iter().map(|g| (g.width, g.height)).collect();
        assert_eq!(sizes.get(65), Some(&(3, 2)), "'A' keeps its own width");
        assert_eq!(
            (glyph('A'), glyph('€'), glyph('é'), glyph('漢')),
            (65, 128, 233, 63)
        );
    }

    #[test]
    fn a_jpeg_decodes_whole_as_a_still() {
        let bytes = include_bytes!("../tests/fixtures/cover.jpg");
        let image = decode(bytes, ImageMeta::default(), 0, 1.).map(|(i, _)| i);
        let image = image
            .as_ref()
            .map(|i| (i.width, i.height, i.rgba.get(..4).map(<[u8]>::to_vec)));
        let Some((8, 4, Some(px))) = image else {
            panic!("{image:?}");
        };
        // The red it was saved with, give or take the JPEG's rounding.
        assert!(
            px[0] > 180 && px[1] < 70 && px[2] < 50 && px[3] == 255,
            "{px:?}"
        );
    }

    pub(crate) fn png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        if let Ok(mut w) = e.write_header() {
            assert!(w.write_image_data(rgba).is_ok());
        }
        out
    }

    /// A rebuilt tree (a swapped drum) can point an asset index at another
    /// file. The picture drawn for it is the new file's, whether the old
    /// file had decoded or was still on the worker when the swap came.
    #[test]
    fn an_asset_pointed_at_another_file_draws_the_new_file() {
        let colours = [[200, 40, 10, 255], [10, 90, 220, 255]];
        let files: Vec<(String, Vec<u8>)> = colours
            .iter()
            .enumerate()
            .map(|(n, c)| (format!("drum{n}.png"), png(1, 1, c)))
            .collect();
        let read = files.clone();
        let mut pictures = Pictures::new(Box::new(move |p| {
            read.iter().find(|(f, _)| f == p).map(|(_, b)| b.clone())
        }));
        let meta = ImageMeta::default();
        let settle = |p: &mut Pictures, path: &str| {
            for _ in 0..1000 {
                p.poll();
                if p.pending() == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            p.frame(AssetRef(0), path, meta, 0, 1.)
                .and_then(|i| i.rgba.get(..4).map(<[u8]>::to_vec))
        };
        let (old, new) = (&files[0].0, &files[1].0);
        pictures.frame(AssetRef(0), old, meta, 0, 1.);
        assert_eq!(settle(&mut pictures, old), Some(colours[0].to_vec()));
        pictures.frame(AssetRef(0), new, meta, 0, 1.);
        assert_eq!(
            settle(&mut pictures, new),
            Some(colours[1].to_vec()),
            "after a swap the asset draws its new file"
        );
        // Swapped back while the other file is still decoding.
        pictures.frame(AssetRef(0), old, meta, 0, 1.);
        pictures.frame(AssetRef(0), new, meta, 0, 1.);
        pictures.frame(AssetRef(0), old, meta, 0, 1.);
        assert_eq!(
            settle(&mut pictures, old),
            Some(colours[0].to_vec()),
            "a decode of a file the asset no longer names is dropped"
        );
    }

    #[test]
    fn a_frame_cuts_from_its_strip_on_either_axis() {
        // 2x4, rows red, green, blue, white.
        let px: Vec<u8> = [
            [255, 0, 0, 255],
            [0, 255, 0, 255],
            [0, 0, 255, 255],
            [255; 4],
        ]
        .iter()
        .flat_map(|c| [*c, *c])
        .flatten()
        .collect();
        let bytes = png(2, 4, &px);
        let meta = ImageMeta {
            frames: 2,
            ..ImageMeta::default()
        };
        let down = decode(&bytes, meta, 1, 1.).map(|(i, _)| i);
        assert_eq!(down.as_ref().map(|i| (i.width, i.height)), Some((2, 2)));
        assert_eq!(
            down.and_then(|i| i.rgba.get(..4).map(<[u8]>::to_vec)),
            Some(vec![0, 0, 255, 255])
        );
        let across = ImageMeta {
            axis: Orientation::Horizontal,
            ..meta
        };
        assert_eq!(
            decode(&bytes, across, 1, 1.).map(|(i, _)| (i.width, i.height)),
            Some((1, 4))
        );
    }

    #[test]
    fn frames_arrive_off_the_ui_thread_once_and_a_missing_file_is_not_pending() {
        let red = png(1, 2, &[255, 0, 0, 255, 0, 0, 255, 255]);
        let mut pictures =
            Pictures::new(Box::new(move |p| (p != "missing.png").then(|| red.clone())));
        let meta = ImageMeta {
            frames: 2,
            ..ImageMeta::default()
        };
        let ask = |p: &mut Pictures| {
            [
                p.frame(AssetRef(0), "a.png", meta, 0, 1.),
                p.frame(AssetRef(1), "b.png", meta, 0, 1.),
                p.frame(AssetRef(2), "missing.png", meta, 0, 1.),
            ]
        };
        assert!(
            ask(&mut pictures).iter().all(Option::is_none),
            "nothing waits"
        );
        ask(&mut pictures);
        assert_eq!(pictures.pending(), 3, "each frame is asked for once");
        for _ in 0..1000 {
            pictures.poll();
            if pictures.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let [a, b, missing] = ask(&mut pictures);
        assert!(a.is_some() && missing.is_none());
        // a.png and b.png hold the same bytes: one decode, shared.
        assert!(a.zip(b).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b)));
        assert_eq!(pictures.bytes(), 4);
        // The other frame is asked for; the one shown stands in meanwhile.
        assert!(pictures.frame(AssetRef(0), "a.png", meta, 1, 1.).is_some());
        assert_eq!(pictures.pending(), 1);
    }

    #[test]
    fn mixed_density_page_and_tray_both_arrive_without_retries() {
        let (tx, rx) = mpsc::channel();
        let png = png(1, 1, &[255; 4]);
        let mut pictures = Pictures::with_look_and_wake(
            Box::new(move |_| Some(png.clone())),
            |_| None,
            Arc::new(move || {
                let _ = tx.send(());
            }),
        );
        for (asset, scale) in [(0, 2.), (1, 1.)] {
            pictures.frame(AssetRef(asset), "mixed.png", ImageMeta::default(), 0, scale);
        }
        for _ in 0..2 {
            rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        }
        pictures.poll();
        assert_eq!(pictures.pending(), 0);
        assert_eq!(pictures.ready.values().flatten().count(), 2);
    }

    #[test]
    fn above_1x_the_double_size_variant_is_drawn() {
        let one = png(1, 1, &[255, 0, 0, 255]);
        let two = png(2, 2, &[0, 255, 0, 255].repeat(4));
        let mut pictures = Pictures::new(Box::new(move |p| match p {
            "k.png" => Some(one.clone()),
            "k@2x.png" => Some(two.clone()),
            _ => None,
        }));
        let mut at = |scale| {
            for _ in 0..1000 {
                pictures.poll();
                let image = pictures.frame(AssetRef(0), "k.png", ImageMeta::default(), 0, scale);
                if let Some(i) = image.filter(|i| f64::from(i.width) == scale.ceil()) {
                    return i.rgba.get(..4).map(<[u8]>::to_vec);
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            None
        };
        assert_eq!(at(2.), Some(vec![0, 255, 0, 255]));
        assert_eq!(at(1.), Some(vec![255, 0, 0, 255]));
    }

    #[test]
    fn a_frame_decodes_at_its_device_scale_and_keeps_its_edges() {
        // A white pixel beside a clear one.
        let img = Image::rgba(2, 1, vec![255, 255, 255, 255, 0, 0, 0, 0]);
        let big = img.and_then(|i| at(i, quarter(1.9)));
        assert_eq!(big.as_ref().map(|i| (i.width, i.height)), Some((4, 2)));
        // Premultiplied: what is not clear stays white, never grey.
        let px: Vec<[u8; 4]> = big
            .map(|i| i.rgba.as_chunks::<4>().0.to_vec())
            .unwrap_or_default();
        assert_eq!(px.first(), Some(&[255, 255, 255, 255]));
        assert!(
            px.iter().all(|p| p[3] == 0 || p[..3] == [255, 255, 255]),
            "{px:?}"
        );
        assert_eq!(quarter(1.23), 1.25);
        assert_eq!(quarter(1.), 1.);
        assert_eq!(quarter(4.), 2.);
        assert_eq!(quarter(0.85), 0.75);
        assert_eq!(quarter(0.6), 0.5);
        // Exact target-size single-pass resample for small sprites.
        let small_src = Image::rgba(26, 13, [200u8, 180, 160, 255].repeat(26 * 13)).unwrap();
        let exact_up = resize_to(small_src.clone(), 29, 15).unwrap();
        assert_eq!((exact_up.width, exact_up.height), (29, 15));
        let exact_down = resize_to(small_src, 22, 11).unwrap();
        assert_eq!((exact_down.width, exact_down.height), (22, 11));
        // Shrunk by half, a flat picture stays flat.
        let grey = Image::rgba(4, 4, [90u8, 90, 90, 255].repeat(16));
        let small = grey.and_then(|i| at(i, 0.5));
        assert_eq!(
            small.map(|i| i.rgba.to_vec()),
            Some([90u8, 90, 90, 255].repeat(4))
        );
    }

    #[test]
    fn cropped_and_rotated_hit_cache_with_stable_morf_image_identity() {
        let mut pictures = Pictures::new(Box::new(|_| None));
        let img = Arc::new(
            Image::rgba(64, 64, [42u8, 84, 126, 255].repeat(64 * 64)).expect("valid image"),
        );

        // Full-rect crop & zero-degree rotate fast-path return the source Arc.
        let full = pictures.cropped(&img, (0, 0), (64, 64)).expect("full crop");
        assert!(Arc::ptr_eq(&full, &img));
        let zero = pictures.rotated(&img, 0.0).expect("zero rotate");
        assert!(Arc::ptr_eq(&zero, &img));

        // Sub-rect crop caches both Arc<Image> and underlying morf::Image Texels::id.
        let c1 = pictures.cropped(&img, (0, 16), (64, 48)).expect("crop 1");
        let c2 = pictures.cropped(&img, (0, 16), (64, 48)).expect("crop 2");
        assert!(Arc::ptr_eq(&c1, &c2), "cropped() must hit cache");
        assert_eq!(c1.morf(), c2.morf(), "morf::Image handle must be stable");
        let c1_id = c1.morf().texels().id();
        let c2_id = c2.morf().texels().id();
        assert_eq!(c1_id, c2_id, "Texels::id must not churn across frames");

        // Rotate caches both Arc<Image> and underlying morf::Image Texels::id.
        let r1 = pictures.rotated(&img, 30.0).expect("rotate 1");
        let r2 = pictures.rotated(&img, 30.0).expect("rotate 2");
        assert!(Arc::ptr_eq(&r1, &r2), "rotated() must hit cache");
        assert_eq!(r1.morf(), r2.morf(), "morf::Image handle must be stable");
        let r1_id = r1.morf().texels().id();
        let r2_id = r2.morf().texels().id();
        assert_eq!(r1_id, r2_id, "Texels::id must not churn across frames");
    }

    #[test]
    fn rotate_expands_bounds_without_clipping_or_dark_alpha_fringe() {
        // 2x12 pure white needle (matching Conflux's knob_indicator.svg).
        let needle = Arc::new(
            Image::rgba(2, 12, [255u8, 255, 255, 255].repeat(2 * 12)).expect("valid needle"),
        );

        // 90° clockwise rotation must expand to exact 12x2 (never clipped to 2x12).
        let r90 = rotate(&needle, 90.0).expect("rotate 90");
        assert_eq!((r90.width, r90.height), (12, 2));
        assert!(
            r90.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|&p| p == [255, 255, 255, 255]),
            "90° rotated opaque white needle must stay solid white across all 12x2 pixels"
        );

        // 45° diagonal rotation must expand to 10x10 and keep pure white RGB on all antialiased edges.
        let r45 = rotate(&needle, 45.0).expect("rotate 45");
        assert_eq!((r45.width, r45.height), (10, 10));
        let non_clear: Vec<[u8; 4]> = r45
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .filter(|p| p[3] > 0)
            .collect();
        assert!(
            non_clear.len() >= 18,
            "45° rotated 2x12 needle should span the diagonal unclipped (got {} lit px)",
            non_clear.len()
        );
        assert!(
            non_clear.iter().all(|p| p[..3] == [255, 255, 255]),
            "premultiplied rotation must not introduce dark RGB fringes on transparent edges: {non_clear:?}"
        );

        // Equivalent mod-360 angles share the same cache slot; 360° returns the source Arc.
        let mut pictures = Pictures::new(Box::new(|_| None));
        let full_turn = pictures.rotated(&needle, 360.0).expect("360 rotate");
        assert!(Arc::ptr_eq(&full_turn, &needle));
        let neg90 = pictures.rotated(&needle, -90.0).expect("-90 rotate");
        let pos270 = pictures.rotated(&needle, 270.0).expect("270 rotate");
        assert!(Arc::ptr_eq(&neg90, &pos270));
        assert_eq!((neg90.width, neg90.height), (12, 2));
    }

    #[test]
    fn svg_rasters_at_explicit_target_size_and_caches_stably() {
        let svg_bytes = br##"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><rect width="4" height="2" fill="#00ff00"/></svg>"##;
        let (img, got) =
            decode_sized(svg_bytes, ImageMeta::default(), 0, 1.0, Some((24, 12))).expect("svg");
        assert_eq!((img.width, img.height, got), (24, 12, 1.0));
        assert_eq!(img.rgba.get(..4), Some(&[0u8, 255, 0, 255][..]));

        let bytes_owned = svg_bytes.to_vec();
        let mut pictures = Pictures::new(Box::new(move |p| {
            (p == "badge.svg").then(|| bytes_owned.clone())
        }));
        let wait_sized = |pictures: &mut Pictures, size: (u32, u32)| {
            for _ in 0..1000 {
                pictures.poll();
                if let Some(hit) = pictures.frame_at_size(
                    AssetRef(0),
                    "badge.svg",
                    ImageMeta::default(),
                    0,
                    1.0,
                    Some(size),
                ) && (hit.width, hit.height) == size
                {
                    return hit;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("timed out waiting for target-size SVG {size:?}");
        };
        let a1 = wait_sized(&mut pictures, (24, 12));
        let a2 = pictures
            .frame_at_size(
                AssetRef(0),
                "badge.svg",
                ImageMeta::default(),
                0,
                1.0,
                Some((24, 12)),
            )
            .expect("cached hit");
        assert!(Arc::ptr_eq(&a1, &a2), "sized SVG must hit cache");
        let b1 = wait_sized(&mut pictures, (48, 24));
        assert_eq!((b1.width, b1.height), (48, 24));
        assert!(!Arc::ptr_eq(&a1, &b1));
    }

    fn wait_ready(
        pictures: &mut Pictures,
        widget_key: Option<u64>,
        asset: AssetRef,
        path: &str,
        meta: ImageMeta,
        frame: usize,
        scale: f64,
    ) -> Arc<Image> {
        let _ = pictures.frame_at_size_for(widget_key, asset, path, meta, frame, scale, None);
        for _ in 0..2000 {
            pictures.poll();
            if pictures.pending() == 0
                && let Some(hit) =
                    pictures.frame_at_size_for(widget_key, asset, path, meta, frame, scale, None)
            {
                return hit;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("timed out waiting for {path} frame {frame} @ {scale}");
    }

    #[test]
    fn multi_frame_png_strip_decodes_full_png_once_across_16_frames() {
        let frames = 128u32;
        let mut rgba = Vec::with_capacity((4 * frames * 2 * 4) as usize);
        for f in 0..frames {
            let color = [((f * 2) & 0xff) as u8, ((f * 5) & 0xff) as u8, 200, 255];
            for _ in 0..8 {
                rgba.extend_from_slice(&color);
            }
        }
        let strip = png(4, frames * 2, &rgba);
        let meta = ImageMeta {
            frames,
            axis: Orientation::Vertical,
            ..ImageMeta::default()
        };
        let mut sheet_decodes = 0usize;
        for f in (0..frames).step_by(8) {
            let sheet = shared::raw_sheet(&strip, || {
                sheet_decodes += 1;
                decode_png_full_rgba(&strip)
            })
            .expect("raw sheet");
            let img = slice_raw_sheet(&sheet, meta, f).expect("sliced frame");
            assert_eq!((img.width, img.height), (4, 2));
            assert_eq!(
                img.rgba.get(..4),
                Some(&[((f * 2) & 0xff) as u8, ((f * 5) & 0xff) as u8, 200, 255][..])
            );
            // Also verify `decode` itself hits the cached sheet and matches pixels.
            let (via_decode, _) = decode(&strip, meta, f, 1.0).expect("strip frame");
            assert_eq!(via_decode.rgba, img.rgba);
        }
        assert_eq!(
            sheet_decodes, 1,
            "16 frames from one 128-frame PNG strip must run exactly 1 full PNG decode"
        );
        // Confirm the strip remains cached (closure must not execute again).
        let _ = shared::raw_sheet(&strip, || panic!("strip must already be cached"));
    }

    #[test]
    fn interleaved_scales_preserve_cached_frames_without_wipe() {
        let img_bytes = png(4, 4, &[10, 120, 220, 255].repeat(16));
        let mut pictures = Pictures::new(Box::new(move |p| {
            (p == "knob.png").then(|| img_bytes.clone())
        }));
        let meta = ImageMeta::default();
        let at_1 = wait_ready(&mut pictures, None, AssetRef(0), "knob.png", meta, 0, 1.0);
        let at_15 = wait_ready(&mut pictures, None, AssetRef(0), "knob.png", meta, 0, 1.5);
        assert_eq!((at_1.width, at_1.height), (4, 4));
        assert_eq!((at_15.width, at_15.height), (6, 6));
        // Asking for 1.0 again must be an immediate cache hit (pending == 0, same Image::id).
        let hit_1 = pictures
            .frame(AssetRef(0), "knob.png", meta, 0, 1.0)
            .expect("1x still cached");
        assert_eq!(pictures.pending(), 0);
        assert_eq!(hit_1.id(), at_1.id());
        let hit_15 = pictures
            .frame(AssetRef(0), "knob.png", meta, 0, 1.5)
            .expect("1.5x still cached");
        assert_eq!(pictures.pending(), 0);
        assert_eq!(hit_15.id(), at_15.id());
    }

    #[test]
    fn shared_asset_widgets_never_flash_each_others_frames() {
        let mut rgba = Vec::new();
        rgba.extend_from_slice(&[255, 0, 0, 255]); // frame 0: red
        rgba.extend_from_slice(&[0, 255, 0, 255]); // frame 1: green
        let strip = png(1, 2, &rgba);
        let mut pictures = Pictures::new(Box::new(move |_| Some(strip.clone())));
        let meta = ImageMeta {
            frames: 2,
            ..ImageMeta::default()
        };
        // Widget A decodes frame 0 (red).
        let a0 = wait_ready(&mut pictures, Some(101), AssetRef(0), "s.png", meta, 0, 1.0);
        assert_eq!(&*a0.rgba, &[255, 0, 0, 255]);
        // Widget B asks for frame 1 (unloaded yet) — must NOT get Widget A's red frame!
        let b1_pending =
            pictures.frame_at_size_for(Some(202), AssetRef(0), "s.png", meta, 1, 1.0, None);
        assert!(
            b1_pending.is_none(),
            "widget B must not flash widget A's frame from shared AssetRef"
        );
        let b1 = wait_ready(&mut pictures, Some(202), AssetRef(0), "s.png", meta, 1, 1.0);
        assert_eq!(&*b1.rgba, &[0, 255, 0, 255]);
    }

    #[test]
    fn kontakt_overlay_preserves_only_a_blank_white_single_frame_png() {
        let white = [255, 255, 255, 0];
        let opaque = ImageMeta {
            alpha: false,
            ..Default::default()
        };
        let pixels = |bytes: &[u8], meta: ImageMeta| {
            let (image, _) = decode(&png(1, 2, bytes), meta, 0, 1.).expect("PNG frame");
            image.rgba.to_vec()
        };
        assert_eq!(pixels(&white.repeat(2), opaque), white.repeat(2));
        assert_eq!(
            pixels(
                &white.repeat(2),
                ImageMeta {
                    frames: 2,
                    ..opaque
                }
            ),
            vec![255; 4]
        );
        for other in [[255, 255, 255, 128], [1, 2, 3, 0]] {
            let result = pixels(&[white, other].concat(), opaque);
            assert!(
                result
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|pixel| pixel.last() == Some(&255))
            );
        }
    }

    #[test]
    fn has_alpha_channel_no_forces_opaque_pixels() {
        let semi = png(2, 2, &[10, 20, 30, 64].repeat(4));
        let meta = ImageMeta {
            alpha: false,
            ..ImageMeta::default()
        };
        let (img, _) = decode(&semi, meta, 0, 1.0).expect("opaque png");
        assert!(
            img.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255),
            "Has Alpha Channel: no must force alpha=255"
        );
    }

    #[test]
    fn svg_and_tga_strips_slice_frames_on_both_axes() {
        // Horizontal 2-frame SVG: left half red, right half blue.
        let svg_h = br##"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="4"><rect x="0" y="0" width="4" height="4" fill="#ff0000"/><rect x="4" y="0" width="4" height="4" fill="#0000ff"/></svg>"##;
        let meta_h = ImageMeta {
            frames: 2,
            axis: Orientation::Horizontal,
            ..ImageMeta::default()
        };
        let (f0, _) = decode(svg_h, meta_h, 0, 1.0).expect("svg frame 0");
        let (f1, _) = decode(svg_h, meta_h, 1, 1.0).expect("svg frame 1");
        assert_eq!((f0.width, f0.height), (4, 4));
        assert_eq!(f0.rgba.get(..4), Some(&[255, 0, 0, 255][..]));
        assert_eq!(f1.rgba.get(..4), Some(&[0, 0, 255, 255][..]));

        // Uncompressed 24-bit top-origin 1×2 vertical TGA strip (red over green).
        let mut tga24 = vec![0u8; 18];
        tga24[2] = 2; // uncompressed truecolor
        tga24[12..14].copy_from_slice(&1u16.to_le_bytes());
        tga24[14..16].copy_from_slice(&2u16.to_le_bytes());
        tga24[16] = 24;
        tga24[17] = 0x20; // top-left origin
        tga24.extend_from_slice(&[0, 0, 255, 0, 255, 0]); // BGR: red, green
        let meta_v = ImageMeta {
            frames: 2,
            axis: Orientation::Vertical,
            ..ImageMeta::default()
        };
        let (t0, _) = decode(&tga24, meta_v, 0, 1.0).expect("tga24 f0");
        let (t1, _) = decode(&tga24, meta_v, 1, 1.0).expect("tga24 f1");
        assert_eq!(&*t0.rgba, &[255, 0, 0, 255]);
        assert_eq!(&*t1.rgba, &[0, 255, 0, 255]);

        // RLE 32-bit bottom-origin 2×1 horizontal TGA (blue left, yellow right).
        let mut tga_rle = vec![0u8; 18];
        tga_rle[2] = 10; // RLE truecolor
        tga_rle[12..14].copy_from_slice(&2u16.to_le_bytes());
        tga_rle[14..16].copy_from_slice(&1u16.to_le_bytes());
        tga_rle[16] = 32;
        tga_rle[17] = 0x08; // 8 alpha bits, bottom origin
        tga_rle.push(0x01); // 2 raw pixels
        tga_rle.extend_from_slice(&[255, 0, 0, 200, 0, 255, 255, 180]); // BGRA
        let (r0, _) = decode(&tga_rle, meta_h, 0, 1.0).expect("tga rle f0");
        let (r1, _) = decode(&tga_rle, meta_h, 1, 1.0).expect("tga rle f1");
        assert_eq!(&*r0.rgba, &[0, 0, 255, 200]);
        assert_eq!(&*r1.rgba, &[255, 255, 0, 180]);

        // 16-bit RGB555 uncompressed TGA (pure red: 0b0_11111_00000_00000 = 0x7c00).
        let mut tga16 = vec![0u8; 18];
        tga16[2] = 2;
        tga16[12..14].copy_from_slice(&1u16.to_le_bytes());
        tga16[14..16].copy_from_slice(&1u16.to_le_bytes());
        tga16[16] = 16;
        tga16[17] = 0x20;
        tga16.extend_from_slice(&0x7c00u16.to_le_bytes());
        let (b16, _) = decode(&tga16, ImageMeta::default(), 0, 1.0).expect("tga16");
        assert_eq!(&*b16.rgba, &[255, 0, 0, 255]);
    }

    #[test]
    fn strip_frames_hit_pre_read_sheet_cache_without_rereading_source() {
        let frames = 16u32;
        let mut rgba = Vec::with_capacity((4 * frames * 2 * 4) as usize);
        for f in 0..frames {
            let color = [((f * 13) & 0xff) as u8, 80, 210, 255];
            for _ in 0..8 {
                rgba.extend_from_slice(&color);
            }
        }
        let strip = png(4, frames * 2, &rgba);
        let reads = Arc::new(AtomicUsize::new(0));
        let reads_w = Arc::clone(&reads);
        let mut pictures = Pictures::new(Box::new(move |p: &str| {
            reads_w.fetch_add(1, Ordering::SeqCst);
            (p == "knob_strip.png").then(|| strip.clone())
        }));
        let meta = ImageMeta {
            frames,
            axis: Orientation::Vertical,
            ..ImageMeta::default()
        };
        // First frame reads the PNG once and populates PathSheetCache.
        let f0 = wait_ready(
            &mut pictures,
            None,
            AssetRef(0),
            "knob_strip.png",
            meta,
            0,
            1.0,
        );
        assert_eq!((f0.width, f0.height), (4, 2));
        let reads_after_first = reads.load(Ordering::SeqCst);
        assert_eq!(reads_after_first, 1, "first frame should read source once");

        // Remaining frames must slice from PathSheetCache in RAM with zero extra reads.
        for f in 1..frames {
            let img = wait_ready(
                &mut pictures,
                None,
                AssetRef(0),
                "knob_strip.png",
                meta,
                f as usize,
                1.0,
            );
            assert_eq!((img.width, img.height), (4, 2));
            assert_eq!(img.rgba[0], ((f * 13) & 0xff) as u8);
        }
        assert_eq!(
            reads.load(Ordering::SeqCst),
            reads_after_first,
            "subsequent strip frames must hit pre-read PathSheetCache without re-reading disk/UFS/NKR"
        );
    }

    #[test]
    fn rotated_quantizes_angles_and_derived_caches_use_lru_eviction() {
        let mut pictures = Pictures::new(Box::new(|_| None));
        let base = Arc::new(Image::rgba(4, 4, [20, 40, 60, 255].repeat(16)).expect("base 4x4"));

        // Nearby angles within the same 0.5° bucket share one cached Image::id().
        let r_a = pictures.rotated(&base, 45.05).expect("rot a");
        let r_b = pictures.rotated(&base, 45.20).expect("rot b");
        assert_eq!(
            r_a.id(),
            r_b.id(),
            "0.5° quantization must reuse rotated image"
        );

        // Overflowing rotated (cap 256) evicts oldest unreferenced entries via LRU,
        // keeping hot/recently-used entries alive instead of wiping the whole cache.
        let hot_rot = pictures.rotated(&base, 90.0).expect("hot rot");
        for step in 1..=300u32 {
            let deg = (f64::from(step) * 0.5) + 1.0;
            if (deg - 90.0).abs() > 0.25 {
                let _ = pictures.rotated(&base, deg);
            }
            if step % 50 == 0 {
                let _ = pictures.rotated(&base, 90.0);
            }
        }
        assert!(pictures.rotated.len() <= ROTATED_CAP);
        let hot_rot_after = pictures.rotated(&base, 90.0).expect("hot rot still cached");
        assert_eq!(
            hot_rot.id(),
            hot_rot_after.id(),
            "LRU eviction must keep hot rotated entry instead of wiping cache"
        );

        // Overflowing boosted (cap 128) retains a hot entry via LRU instead of `.clear()`.
        let hot_boost = pictures.boosted(&base, 42);
        for b in 1..=200u8 {
            if b != 42 {
                let _ = pictures.boosted(&base, b);
            }
            if b % 40 == 0 {
                let _ = pictures.boosted(&base, 42);
            }
        }
        assert!(pictures.boosted.len() <= BOOSTED_CAP);
        assert_eq!(
            pictures.boosted(&base, 42).id(),
            hot_boost.id(),
            "boosted LRU must preserve hot entry past cap"
        );

        // Overflowing cropped (cap 1024) retains a hot entry via LRU instead of `.clear()`.
        let big =
            Arc::new(Image::rgba(64, 64, [10, 20, 30, 255].repeat(64 * 64)).expect("base 64x64"));
        let hot_crop = pictures.cropped(&big, (0, 0), (8, 8)).expect("hot crop");
        for i in 1..=1100u32 {
            let x = i % 56;
            let y = (i / 56) % 56;
            if (x, y) != (0, 0) {
                let _ = pictures.cropped(&big, (x, y), (8, 8));
            }
            if i % 200 == 0 {
                let _ = pictures.cropped(&big, (0, 0), (8, 8));
            }
        }
        assert!(pictures.cropped.len() <= CROPPED_CAP);
        assert_eq!(
            pictures
                .cropped(&big, (0, 0), (8, 8))
                .expect("hot crop after")
                .id(),
            hot_crop.id(),
            "cropped LRU must preserve hot entry past cap"
        );
    }

    #[test]
    fn bmp_decodes_24bit_32bit_8bit_and_multiframe_strips() {
        // 1. 2x2 24-bit bottom-up BMP (4-byte padded rows: 2*3 = 6 -> 8 bytes/row).
        let mut bmp24 = Vec::new();
        bmp24.extend_from_slice(b"BM");
        bmp24.extend_from_slice(&(54u32 + 16).to_le_bytes()); // file size
        bmp24.extend_from_slice(&0u32.to_le_bytes());
        bmp24.extend_from_slice(&54u32.to_le_bytes()); // pixel offset
        bmp24.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        bmp24.extend_from_slice(&2i32.to_le_bytes()); // width
        bmp24.extend_from_slice(&2i32.to_le_bytes()); // height (bottom-up)
        bmp24.extend_from_slice(&1u16.to_le_bytes()); // planes
        bmp24.extend_from_slice(&24u16.to_le_bytes()); // bpp
        bmp24.extend_from_slice(&[0u8; 24]); // compression..colors_important
        // Bottom row (y=1): blue (0,0,255), white (255,255,255), 2 pad bytes
        bmp24.extend_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
        // Top row (y=0): red (255,0,0), green (0,255,0), 2 pad bytes
        bmp24.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);

        let meta = ImageMeta {
            frames: 1,
            axis: Orientation::Vertical,
            alpha: true,
            ..ImageMeta::default()
        };
        let (img24, density) = decode(&bmp24, meta, 0, 1.0).expect("24-bit BMP must decode");
        assert_eq!((img24.width, img24.height, density), (2, 2, 1.0));
        assert_eq!(&img24.rgba[0..4], &[255, 0, 0, 255]); // (0,0) red
        assert_eq!(&img24.rgba[4..8], &[0, 255, 0, 255]); // (1,0) green
        assert_eq!(&img24.rgba[8..12], &[0, 0, 255, 255]); // (0,1) blue
        assert_eq!(&img24.rgba[12..16], &[255, 255, 255, 255]); // (1,1) white

        // 2. Vertical 2-frame strip slicing on a 32-bit top-down BGRA BMP (1x2 -> two 1x1 frames).
        let mut bmp32 = Vec::new();
        bmp32.extend_from_slice(b"BM");
        bmp32.extend_from_slice(&(54u32 + 8).to_le_bytes());
        bmp32.extend_from_slice(&0u32.to_le_bytes());
        bmp32.extend_from_slice(&54u32.to_le_bytes());
        bmp32.extend_from_slice(&40u32.to_le_bytes());
        bmp32.extend_from_slice(&1i32.to_le_bytes());
        bmp32.extend_from_slice(&(-2i32).to_le_bytes()); // top-down
        bmp32.extend_from_slice(&1u16.to_le_bytes());
        bmp32.extend_from_slice(&32u16.to_le_bytes());
        bmp32.extend_from_slice(&[0u8; 24]);
        // Frame 0 (y=0): BGRA(10, 20, 30, 200) -> RGBA(30, 20, 10, 200)
        bmp32.extend_from_slice(&[10, 20, 30, 200]);
        // Frame 1 (y=1): BGRA(40, 50, 60, 128) -> RGBA(60, 50, 40, 128)
        bmp32.extend_from_slice(&[40, 50, 60, 128]);
        let strip_meta = ImageMeta {
            frames: 2,
            axis: Orientation::Vertical,
            alpha: true,
            ..ImageMeta::default()
        };
        let (f1, _) = decode(&bmp32, strip_meta, 1, 1.0).expect("32-bit BMP strip frame 1");
        assert_eq!((f1.width, f1.height), (1, 1));
        assert_eq!(&f1.rgba[..4], &[60, 50, 40, 128]);
    }

    #[test]
    fn hostile_bmp_bitfields_and_headers_never_panic() {
        let meta = ImageMeta::default();
        let make_bitfields_bmp = |w: i32, h: i32, off: u32, masks: [u32; 4]| {
            let mut b = Vec::new();
            b.extend_from_slice(b"BM");
            b.extend_from_slice(&(70u32 + 4).to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&off.to_le_bytes());
            b.extend_from_slice(&56u32.to_le_bytes()); // BITMAPV3INFOHEADER with RGBA masks
            b.extend_from_slice(&w.to_le_bytes());
            b.extend_from_slice(&h.to_le_bytes());
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&32u16.to_le_bytes());
            b.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
            b.extend_from_slice(&[0u8; 20]);
            for m in masks {
                b.extend_from_slice(&m.to_le_bytes());
            }
            b.extend_from_slice(&[0xFF, 0x80, 0x40, 0xFF]);
            b
        };
        // Full 32-bit mask, 25-bit mask, non-contiguous mask, and zero masks must not panic/overflow.
        for masks in [
            [0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF, 0xFFFF_FFFF],
            [0x01FF_FFFF, 0x00FF_0000, 0x0000_00FF, 0],
            [0x8000_0001, 0x0000_00FF, 0x0000_FF00, 0],
            [0, 0, 0, 0],
        ] {
            let bmp = make_bitfields_bmp(1, 1, 70, masks);
            let _ = decode(&bmp, meta, 0, 1.0);
        }
        // Invalid dimensions / height overflow / OOB pixel offset must return None cleanly.
        assert!(decode(&make_bitfields_bmp(0, 1, 70, [0; 4]), meta, 0, 1.0).is_none());
        assert!(decode(&make_bitfields_bmp(1, i32::MIN, 70, [0; 4]), meta, 0, 1.0).is_none());
        assert!(decode(&make_bitfields_bmp(1, 1, u32::MAX, [0; 4]), meta, 0, 1.0).is_none());
    }

    #[test]
    fn picture_font_tolerates_quantized_red_delimiters_and_loads_tga_fallback() {
        let w = 256usize * 2;
        let h = 3usize;
        let mut rgba = vec![0u8; w * h * 4];
        for g in 0..256usize {
            let x = g * 2;
            let marker = if g % 2 == 0 {
                [254, 2, 1, 255]
            } else {
                [248, 8, 7, 200]
            };
            rgba[x * 4..x * 4 + 4].copy_from_slice(&marker);
            // Non-marker body pixel at row 1.
            let body = (w + x) * 4;
            rgba[body..body + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
        // Build an uncompressed 32-bit top-down TGA (descriptor bit 5 = 0x20).
        let mut tga = vec![0u8; 18 + rgba.len()];
        tga[2] = 2; // uncompressed true-color
        tga[12..14].copy_from_slice(&(w as u16).to_le_bytes());
        tga[14..16].copy_from_slice(&(h as u16).to_le_bytes());
        tga[16] = 32;
        tga[17] = 0x28; // top-down, 8-bit alpha
        for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
            let dst = 18 + i * 4;
            tga[dst..dst + 4].copy_from_slice(&[px[2], px[1], px[0], px[3]]); // BGRA
        }

        let mut pictures = Pictures::new(Box::new(move |path| {
            (path == "Resources/pictures/noire_font.tga").then(|| tga.clone())
        }));
        assert!(
            pictures
                .font(AssetRef(0), "Resources/pictures/noire_font.png")
                .is_none()
        );
        for _ in 0..1000 {
            pictures.poll();
            if pictures.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let cut = pictures
            .font(AssetRef(0), "Resources/pictures/noire_font.png")
            .expect(".png font request must fall back to .tga and cut quantized red markers");
        assert_eq!(cut.len(), 256);
        assert_eq!((cut[65].width, cut[65].height), (2, 2));

        // Case-insensitive `.PNG` suffix must also fall back to `.tga`.
        assert!(
            pictures
                .font(AssetRef(1), "Resources/pictures/noire_font.PNG")
                .is_none()
        );
        for _ in 0..1000 {
            pictures.poll();
            if pictures.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            pictures
                .font(AssetRef(1), "Resources/pictures/noire_font.PNG")
                .is_some(),
            "uppercase .PNG font request must also fall back to .tga"
        );
    }

    #[test]
    fn vector_svg_returns_ready_or_fallback_and_bumps_arrivals() {
        let simple = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#00ff00"/></svg>"##.to_vec();
        let filtered = br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><defs><filter id="f"><feGaussianBlur stdDeviation="1"/></filter></defs><rect width="16" height="16" fill="#ff0000" filter="url(#f)"/></svg>"##.to_vec();
        let mut pics = Pictures::new(Box::new(move |path| match path {
            "simple.svg" => Some(simple.clone()),
            "filtered.svg" => Some(filtered.clone()),
            _ => None,
        }));
        let before_arrivals = pics.arrivals();
        assert!(matches!(
            pics.vector_svg(AssetRef(0), "simple.svg"),
            VectorSvgState::Pending
        ));
        assert!(matches!(
            pics.vector_svg(AssetRef(1), "filtered.svg"),
            VectorSvgState::Pending
        ));
        for _ in 0..1000 {
            pics.poll();
            if pics.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(pics.arrivals() > before_arrivals);
        assert!(matches!(
            pics.vector_svg(AssetRef(0), "simple.svg"),
            VectorSvgState::Ready(v) if v.draws.len() == 1
        ));
        assert!(matches!(
            pics.vector_svg(AssetRef(1), "filtered.svg"),
            VectorSvgState::Fallback
        ));
    }

    #[test]
    fn alpha_at_samples_sized_svg_entries() {
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect x="0" y="0" width="5" height="10" fill="#ffffff"/></svg>"##.to_vec();
        let mut pics = Pictures::new(Box::new(move |p| (p == "half.svg").then(|| svg.clone())));
        pics.begin_page(2.5);
        assert!(
            pics.frame_at_size(
                AssetRef(0),
                "half.svg",
                ImageMeta::default(),
                0,
                2.5,
                Some((40, 40)),
            )
            .is_none()
        );
        for _ in 0..1000 {
            pics.poll();
            if pics.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert_eq!(pics.alpha_at(AssetRef(0), 0, 0.2, 0.5), Some(255));
        assert_eq!(pics.alpha_at(AssetRef(0), 0, 0.8, 0.5), Some(0));
    }

    #[test]
    fn downscale_uses_lanczos2_sharper_than_linear_and_clamps_premul_halos() {
        // High-frequency 2x pattern (2px white bar, 2px black bar) downscaled to 0.5x
        // must preserve high contrast (sharper than linear tent averaging).
        let mut stripes = Vec::with_capacity(16 * 4 * 4);
        for _y in 0..4 {
            for x in 0..16 {
                let c = if (x / 2) % 2 == 0 { 255 } else { 0 };
                stripes.extend_from_slice(&[c, c, c, 255]);
            }
        }
        let img = Image::rgba(16, 4, stripes).unwrap();
        let down = at(img.clone(), 0.5).unwrap();
        let linear_ref = filtered(&img, 8, 2, (|x| (1. - x.abs()).max(0.), 1.)).unwrap();
        assert_eq!((down.width, down.height), (8, 2));
        // Compute peak-to-valley contrast across the interior of row 0.
        let contrast = |im: &Image| {
            let vals: Vec<u8> = (1..7).map(|x| im.rgba[x * 4]).collect();
            let hi = *vals.iter().max().unwrap();
            let lo = *vals.iter().min().unwrap();
            (hi.saturating_sub(lo), hi, lo)
        };
        let (lanczos_c, l_hi, l_lo) = contrast(&down);
        let (linear_c, b_hi, b_lo) = contrast(&linear_ref);
        assert!(
            lanczos_c >= linear_c + 40,
            "Lanczos-2 downscale must preserve sharper stripe contrast than bilinear \
             (lanczos={lanczos_c} [{l_lo}..{l_hi}] vs linear={linear_c} [{b_lo}..{b_hi}])"
        );

        // Sharp bright white opaque block surrounded by transparent [0, 0, 0, 0]:
        // negative filter lobes must never produce dark RGB fringes on semi-transparent
        // edges or phantom non-zero RGB on fully transparent pixels.
        let mut alpha_edge = vec![0u8; 16 * 16 * 4];
        for y in 4..12 {
            for x in 4..12 {
                let off = (y * 16 + x) * 4;
                alpha_edge[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let edge_img = Image::rgba(16, 16, alpha_edge).unwrap();
        for scaled in [
            at(edge_img.clone(), 0.5).unwrap(),
            at(edge_img, 1.5).unwrap(),
        ] {
            for px in scaled.rgba.as_chunks::<4>().0 {
                if px[3] == 0 {
                    assert_eq!(*px, [0, 0, 0, 0], "transparent pixel leaked RGB: {px:?}");
                } else {
                    assert_eq!(
                        &px[..3],
                        &[255, 255, 255],
                        "white-on-transparent edge produced dark halo: {px:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn small_sprites_lift_hidpi_cap_to_3x_while_large_wallpapers_stay_at_2x() {
        let small_bytes = png(32, 32, &[240, 140, 30, 255].repeat(32 * 32));
        let large_bytes = png(320, 40, &[30, 32, 36, 255].repeat(320 * 40));
        let mut pictures = Pictures::new(Box::new(move |p| match p {
            "icon.png" => Some(small_bytes.clone()),
            "wall.png" => Some(large_bytes.clone()),
            _ => None,
        }));
        let meta = ImageMeta::default();
        let _ = pictures.frame_with_density(AssetRef(0), "icon.png", meta, 0, 3.0);
        let _ = pictures.frame_with_density(AssetRef(1), "wall.png", meta, 0, 3.0);
        for _ in 0..2000 {
            pictures.poll();
            if pictures.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let (icon, icon_density) = pictures
            .frame_with_density(AssetRef(0), "icon.png", meta, 0, 3.0)
            .expect("small sprite decoded");
        assert_eq!((icon.width, icon.height), (96, 96));
        assert_eq!(icon_density, 3.0);

        let (wall, wall_density) = pictures
            .frame_with_density(AssetRef(1), "wall.png", meta, 0, 3.0)
            .expect("large wallpaper decoded");
        assert_eq!((wall.width, wall.height), (640, 80));
        assert_eq!(wall_density, 2.0);
    }

    #[test]
    fn glyphs_at_scale_cuts_red_markers_and_upscales_smoothly() {
        // 256 3x3 glyphs under top-row red delimiters; glyph 'A' (65) has a 1px diagonal.
        let w = 256 * 3;
        let h = 4;
        let mut rgba = vec![0u8; w * h * 4];
        for g in 0..256usize {
            let x = g * 3;
            rgba[x * 4..x * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
            if g == 65 {
                for i in 0..3usize {
                    let off = ((i + 1) * w + x + i) * 4;
                    rgba[off..off + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
        let strip = Image::rgba(w as u32, h as u32, rgba).expect("valid font strip");
        let cut_1x = glyphs_at_scale(&strip, 1.0).expect("1x glyphs");
        assert_eq!((cut_1x[65].width, cut_1x[65].height), (3, 3));

        let cut_2x = glyphs_at_scale(&strip, 2.0).expect("2x glyphs");
        assert_eq!(cut_2x.len(), 256);
        assert_eq!((cut_2x[65].width, cut_2x[65].height), (6, 6));
        let has_aa_shoulder = cut_2x[65]
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[3] > 0 && p[3] < 255);
        assert!(
            has_aa_shoulder,
            "2x glyph strip must reconstruct smooth anti-aliased diagonal contours"
        );
    }

    #[test]
    fn large_sprite_strip_above_32_mib_decodes_and_oversized_records_failure() {
        // 1. A 256×36864 vertical 144-frame RGBA strip is 36 MiB (> old 32 MiB LIMIT, < 128 MiB).
        let (w, fh, frames) = (256u32, 256u32, 144u32);
        let h = fh * frames;
        let mut strip_png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut strip_png, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(png::Compression::Fastest);
            let mut writer = enc.write_header().expect("png header");
            let mut stream = writer.stream_writer().expect("png stream");
            let row = vec![42u8; (w * 4) as usize];
            for _ in 0..h {
                std::io::Write::write_all(&mut stream, &row).expect("write row");
            }
            stream.finish().expect("finish png");
        }

        // 2. A synthetic BMP claiming 16000×16000 (1 GiB RGBA > 128 MiB LIMIT).
        let mut huge_bmp = vec![0u8; 54];
        huge_bmp[0..2].copy_from_slice(b"BM");
        huge_bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        huge_bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        huge_bmp[18..22].copy_from_slice(&16_000i32.to_le_bytes());
        huge_bmp[22..26].copy_from_slice(&16_000i32.to_le_bytes());
        huge_bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        huge_bmp[28..30].copy_from_slice(&32u16.to_le_bytes());

        let before_failures = decode_failures();
        let mut pictures = Pictures::new(Box::new(move |p| match p {
            "large_strip.png" => Some(strip_png.clone()),
            "hostile.bmp" => Some(huge_bmp.clone()),
            _ => None,
        }));
        let strip_meta = ImageMeta {
            frames,
            axis: Orientation::Vertical,
            ..ImageMeta::default()
        };
        let _ = pictures.frame(AssetRef(0), "large_strip.png", strip_meta, 7, 1.0);
        let _ = pictures.frame(AssetRef(1), "hostile.bmp", ImageMeta::default(), 0, 1.0);
        for _ in 0..5000 {
            pictures.poll();
            if pictures.pending() == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }

        let got = pictures
            .frame(AssetRef(0), "large_strip.png", strip_meta, 7, 1.0)
            .expect("36 MiB multi-frame PNG strip must decode under 128 MiB limit");
        assert_eq!((got.width, got.height), (256, 256));

        assert!(
            pictures
                .frame(AssetRef(1), "hostile.bmp", ImageMeta::default(), 0, 1.0)
                .is_none(),
            "hostile 1 GiB BMP must be rejected"
        );
        assert!(
            decode_failures() > before_failures,
            "oversized decode failure must increment decode_failures()"
        );
        assert!(
            pictures
                .failures()
                .iter()
                .any(|f| f.path == "hostile.bmp" && f.reason.contains("128 MiB")),
            "expected recorded failure for hostile.bmp, got {:?}",
            pictures.failures()
        );
    }
}
