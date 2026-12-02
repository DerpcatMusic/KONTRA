//! A tree's pictures, decoded on a worker thread: only the frames the view
//! draws, each once per file content, at quarter-stepped device scale.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use kontra_ui_model::{AssetRef, ImageMeta, Orientation};

mod cache;
mod canvas;
mod discovery;
mod face_atlas;
mod metrics;
mod outline;
mod squash;
pub mod stock;
mod vector;
pub use canvas::canvas;
pub use metrics::em_per_height;
use morf::prelude::{Font, Image};
pub use morf::scene::Vector;
pub use squash::{MIN_SQUASH, line_width, squashed};

/// Reads a library-relative path; `None` when there is no such file.
pub type Read = dyn Fn(&str) -> Option<Vec<u8>> + Send;

struct Job {
    asset: AssetRef,
    frame: u32,
    path: String,
    meta: ImageMeta,
    scale: f32,
    font: bool,
    whole: Option<Whole>,
}

#[derive(Clone, Copy)]
enum Whole {
    Outline,
    Vector,
}

enum Done {
    Image(AssetRef, u32, f32, bool, Option<Arc<Image>>),
    Outline(AssetRef, Option<Font>),
    Vector(AssetRef, Option<Arc<Vector>>),
}

/// A picture font's 256 glyphs, in Windows-1252 order.
pub type Glyphs = Arc<[Arc<Image>]>;

static ARRIVED: AtomicBool = AtomicBool::new(false);
static DECODES: AtomicUsize = AtomicUsize::new(0);

/// Whether a picture arrived since the last call.
pub fn arrived() -> bool {
    ARRIVED.swap(false, Ordering::AcqRel)
}

/// How many decodes ran in this process.
#[must_use]
pub fn decodes() -> usize {
    DECODES.load(Ordering::Relaxed)
}

/// Process-wide content-keyed decode cache so reopened faces reuse pixels/textures.
mod shared {
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};
    use std::sync::{Arc, LazyLock, Mutex, PoisonError};

    use super::{DECODES, Font, Image, Ordering, Vector, Whole};

    const BUDGET: usize = 256 << 20;

    #[derive(Clone)]
    pub(super) enum Parsed {
        Outline(Option<Font>),
        Vector(Option<Arc<Vector>>),
    }

    #[derive(Default)]
    struct Store {
        images: HashMap<u64, Option<Arc<Image>>>,
        bytes: usize,
        parsed: HashMap<u64, Parsed>,
    }

    static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

    fn store() -> std::sync::MutexGuard<'static, Store> {
        STORE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn image(
        key: u64,
        decode: impl FnOnce() -> Option<Arc<Image>>,
    ) -> Option<Arc<Image>> {
        if let Some(hit) = store().images.get(&key) {
            return hit.clone();
        }
        DECODES.fetch_add(1, Ordering::Relaxed);
        let image = decode();
        let mut s = store();
        let kept = s.images.entry(key).or_insert(image).clone();
        s.bytes += kept.as_ref().map_or(0, |i| i.rgba.len());
        if s.bytes > BUDGET {
            s.images
                .retain(|_, i| i.as_ref().is_some_and(|i| Arc::strong_count(i) > 1));
            s.bytes = s.images.values().flatten().map(|i| i.rgba.len()).sum();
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

/// The decoded frames of one tree's pictures, by asset and frame.
pub struct Pictures {
    jobs: mpsc::Sender<Job>,
    done: mpsc::Receiver<(String, Done)>,
    /// The path each asset was last asked for: an asset index the tree
    /// points at another file (a swapped drum) drops what it decoded.
    paths: HashMap<AssetRef, String>,
    ready: HashMap<(AssetRef, u32), Option<Arc<Image>>>,
    last: HashMap<AssetRef, Arc<Image>>,
    /// Brightened copies by source image; the source is held, so its
    /// address cannot be reused by another picture while the entry lives.
    boosted: HashMap<(usize, u8), (Arc<Image>, Arc<Image>)>,
    fonts: HashMap<AssetRef, Option<Glyphs>>,
    outlines: HashMap<AssetRef, Option<Font>>,
    vectors: HashMap<AssetRef, Option<Arc<Vector>>>,
    pending: usize,
    scale: f32,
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

    fn spawn(
        read: Box<Read>,
        look: fn(&Image) -> Option<Image>,
        on_arrive: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let (outbox, done) = mpsc::channel::<(String, Done)>();
        std::thread::spawn(move || {
            for job in inbox {
                let path = job.path.clone();
                let result = run_job(job, &*read, look);
                if outbox.send((path, result)).is_err() {
                    break;
                }
                ARRIVED.store(true, Ordering::Release);
                if let Some(wake) = &on_arrive {
                    wake();
                }
            }
        });
        Self {
            jobs,
            done,
            paths: HashMap::new(),
            ready: HashMap::new(),
            last: HashMap::new(),
            boosted: HashMap::new(),
            fonts: HashMap::new(),
            outlines: HashMap::new(),
            vectors: HashMap::new(),
            pending: 0,
            scale: 1.,
        }
    }

    /// Binds `asset` to `path`, forgetting what it decoded from another file.
    fn bind(&mut self, asset: AssetRef, path: &str) {
        match self.paths.get(&asset) {
            Some(p) if p == path => {}
            had => {
                if had.is_some() {
                    self.ready.retain(|(a, _), _| *a != asset);
                    self.last.remove(&asset);
                    self.fonts.remove(&asset);
                    self.outlines.remove(&asset);
                    self.vectors.remove(&asset);
                }
                self.paths.insert(asset, path.to_owned());
            }
        }
    }

    fn enqueue(&mut self, job: Job) {
        if self.jobs.send(job).is_ok() {
            self.pending += 1;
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
        self.bind(asset, path);
        let scale = quarter(scale);
        if scale != self.scale {
            self.ready.clear();
            self.boosted.clear();
            self.scale = scale;
        }
        let n = u32::try_from(n)
            .unwrap_or(u32::MAX)
            .min(meta.frames.saturating_sub(1));
        match self.ready.get(&(asset, n)) {
            Some(Some(image)) => return Some(image.clone()),
            Some(None) => {}
            None => {
                self.ready.insert((asset, n), None);
                self.enqueue(Job {
                    asset,
                    frame: n,
                    path: path.to_owned(),
                    meta,
                    scale,
                    font: false,
                    whole: None,
                });
            }
        }
        self.last.get(&asset).cloned()
    }

    /// Takes what the worker finished; `true` when something arrived to redraw.
    pub fn poll(&mut self) -> bool {
        let mut arrived = false;
        while let Ok((path, done)) = self.done.try_recv() {
            self.pending = self.pending.saturating_sub(1);
            let asset = match &done {
                Done::Image(a, ..) | Done::Outline(a, _) | Done::Vector(a, _) => *a,
            };
            // A decode of the file the asset named before a swap.
            if self.paths.get(&asset).is_some_and(|p| *p != path) {
                continue;
            }
            match done {
                Done::Outline(asset, font) => {
                    arrived |= font.is_some();
                    self.outlines.insert(asset, font);
                }
                Done::Vector(asset, vector) => {
                    arrived |= vector.is_some();
                    self.vectors.insert(asset, vector);
                }
                Done::Image(asset, _, _, true, image) => {
                    let g = image.as_deref().and_then(glyphs);
                    arrived |= g.is_some();
                    self.fonts.insert(asset, g);
                }
                Done::Image(asset, n, scale, false, image) => {
                    if let Some(image) = &image {
                        self.last.insert(asset, image.clone());
                        arrived = true;
                    }
                    if scale == self.scale {
                        self.ready.insert((asset, n), image);
                    }
                }
            }
        }
        arrived
    }

    fn fetch_once<T: Clone>(
        slot: &mut HashMap<AssetRef, Option<T>>,
        jobs: &mpsc::Sender<Job>,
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
            font,
            whole,
        };
        if jobs.send(job).is_ok() {
            *pending += 1;
        }
        None
    }

    /// The glyphs of the picture font `asset` at `path`, once decoded.
    pub fn font(&mut self, asset: AssetRef, path: &str) -> Option<Glyphs> {
        self.bind(asset, path);
        Self::fetch_once(
            &mut self.fonts,
            &self.jobs,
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
            &self.jobs,
            &mut self.pending,
            asset,
            path,
            false,
            Some(Whole::Outline),
        )
    }

    /// The SVG `asset` at `path` as vector paths, parsed on the worker.
    pub fn vector(&mut self, asset: AssetRef, path: &str) -> Option<Arc<Vector>> {
        if !path.to_ascii_lowercase().ends_with(".svg") {
            return None;
        }
        self.bind(asset, path);
        Self::fetch_once(
            &mut self.vectors,
            &self.jobs,
            &mut self.pending,
            asset,
            path,
            false,
            Some(Whole::Vector),
        )
    }

    /// Samples the alpha channel (`0..=255`) of decoded `asset` frame `n` at
    /// normalized coordinates `(u, v)` in `0.0..=1.0`, or `None` if not decoded yet.
    #[must_use]
    pub fn alpha_at(&self, asset: AssetRef, frame: u32, u: f64, v: f64) -> Option<u8> {
        let img = self
            .ready
            .get(&(asset, frame))
            .and_then(Option::as_ref)
            .or_else(|| self.last.get(&asset))?;
        image_alpha_at(img, u, v)
    }

    /// Returns a cached brightened copy of `img` (`rgb += boost`, alpha unchanged)
    /// for hover/hit highlights on alpha-masked artwork.
    pub fn boosted(&mut self, img: &Arc<Image>, boost: u8) -> Arc<Image> {
        if boost == 0 {
            return Arc::clone(img);
        }
        let key = (Arc::as_ptr(img) as usize, boost);
        if let Some((source, hit)) = self.boosted.get(&key)
            && Arc::ptr_eq(source, img)
        {
            return Arc::clone(hit);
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
        if self.boosted.len() >= 128 {
            self.boosted.clear();
        }
        self.boosted
            .insert(key, (Arc::clone(img), Arc::clone(&out)));
        out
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
            .filter(|i| seen.insert(Arc::as_ptr(i)))
            .map(|i| i.rgba.len())
            .sum()
    }
}

fn run_job(job: Job, read: &Read, look: fn(&Image) -> Option<Image>) -> Done {
    if let Some(whole) = job.whole {
        let bytes = match job.path.as_str() {
            "@stock/raldo" => stock::outline(),
            _ => read(&job.path),
        };
        return match whole {
            Whole::Outline => Done::Outline(
                job.asset,
                bytes.and_then(|b| {
                    match shared::parsed(&b, whole, || {
                        shared::Parsed::Outline(Font::new(b.clone()).ok())
                    }) {
                        shared::Parsed::Outline(f) => f,
                        shared::Parsed::Vector(_) => None,
                    }
                }),
            ),
            Whole::Vector => Done::Vector(
                job.asset,
                bytes.and_then(|b| {
                    match shared::parsed(&b, whole, || {
                        shared::Parsed::Vector(vector::vector(&b).map(Arc::new))
                    }) {
                        shared::Parsed::Vector(v) => v,
                        shared::Parsed::Outline(_) => None,
                    }
                }),
            ),
        };
    }
    let finish = |(image, got): (Image, f32)| {
        if job.font {
            return Some(Arc::new(image));
        }
        let image = look(&image).unwrap_or(image);
        at(image, job.scale / got).map(Arc::new)
    };
    let image = if job.path.starts_with("@stock/") {
        stock::frame(&job.path, job.meta, job.frame).and_then(|i| finish((i, 1.)))
    } else {
        let double = (job.scale > 1. && !job.font)
            .then(|| doubled(&job.path).and_then(|p| read(&p)))
            .flatten();
        let (bytes, density) = match double {
            Some(bytes) => (Some(bytes), 2_f32),
            None => (read(&job.path), 1.),
        };
        bytes.and_then(|bytes| {
            let mut h = std::hash::DefaultHasher::new();
            bytes.hash(&mut h);
            let axis = job.meta.axis == Orientation::Vertical;
            (job.frame, job.meta.frames, axis, job.font).hash(&mut h);
            if !job.font {
                (job.scale.to_bits(), density.to_bits(), look as usize).hash(&mut h);
            }
            shared::image(h.finish(), || {
                let want = if job.font { 1. } else { job.scale / density };
                let (image, got) = decode(&bytes, job.meta, job.frame, want)?;
                finish((image, got * density))
            })
        })
    };
    Done::Image(job.asset, job.frame, job.scale, job.font, image)
}

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pictures")
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

/// Cuts a Kontakt 256-glyph picture font by top-row red markers.
fn glyphs(image: &Image) -> Option<Glyphs> {
    let (w, h) = (image.width as usize, image.height as usize);
    if h < 2 {
        return None;
    }
    let top = image.rgba.get(..w * 4)?.as_chunks::<4>().0;
    let starts: Vec<usize> = top
        .iter()
        .enumerate()
        .filter(|(_, p)| matches!(p, [255, 0, 0, _]))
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
            let mut rgba = Vec::with_capacity((x1 - x0) * (h - 1) * 4);
            for y in 1..h {
                rgba.extend_from_slice(image.rgba.get((y * w + x0) * 4..(y * w + x1) * 4)?);
            }
            Image::rgba((x1 - x0) as u32, (h - 1) as u32, rgba).map(Arc::new)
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

const LIMIT: usize = 32 << 20;

fn expand_rgb(px: &[u8]) -> impl Iterator<Item = u8> + '_ {
    px.as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
}

/// Decodes frame `n` of a PNG strip (or JPEG/WebP/SVG) as RGBA8 plus pixel density.
fn decode(bytes: &[u8], meta: ImageMeta, n: u32, scale: f32) -> Option<(Image, f32)> {
    if bytes.starts_with(&[0xff, 0xd8]) {
        return jpeg(bytes).map(|i| (i, 1.));
    }
    if bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return webp(bytes).map(|i| (i, 1.));
    }
    let head = bytes.get(..bytes.len().min(256)).unwrap_or_default();
    if head.windows(4).any(|w| w == b"<svg") {
        return svg(bytes, scale).map(|i| (i, scale));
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

fn doubled(path: &str) -> Option<String> {
    let (stem, ext) = path.rsplit_once('.')?;
    (!stem.ends_with("@2x") && !ext.contains('/')).then(|| format!("{stem}@2x.{ext}"))
}

fn quarter(scale: f64) -> f32 {
    let q = (scale * 4.).ceil() / 4.;
    if q.is_finite() {
        q.clamp(0.25, 4.) as f32
    } else {
        1.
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

/// Scales `image` linearly to `scale` (no-op at 1.0).
pub fn at(image: Image, scale: f32) -> Option<Image> {
    if scale == 1. {
        return Some(image);
    }
    let size = |n: u32| ((f64::from(n) * f64::from(scale)).round() as u32).max(1);
    filtered(&image, size(image.width), size(image.height), (linear, 1.))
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

/// Resamples `img` to `w` × `h` via premultiplied Catmull-Rom.
pub fn resample(img: &Image, w: u32, h: u32) -> Option<Image> {
    filtered(img, w, h, (catmull_rom, 2.))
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
            across.push(mix(row.iter().skip(*lo), ws));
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
            let k = if a > 0. { 255. / a } else { 0. };
            out.extend([r * k, g * k, b * k, a].map(|c| c.round().clamp(0., 255.) as u8));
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

fn linear(x: f64) -> f64 {
    (1. - x.abs()).max(0.)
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
        // Shrunk by half, a flat picture stays flat.
        let grey = Image::rgba(4, 4, [90u8, 90, 90, 255].repeat(16));
        let small = grey.and_then(|i| at(i, 0.5));
        assert_eq!(
            small.map(|i| i.rgba.to_vec()),
            Some([90u8, 90, 90, 255].repeat(4))
        );
    }
}
