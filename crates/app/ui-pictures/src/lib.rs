//! A tree's pictures, decoded on a worker thread: only the frames the view
//! draws, each once per file content.
//!
//! [`Pictures::frame`] asks the worker for a frame the first time the view
//! draws it and hands back what is ready: that frame, else the frame of the
//! same picture that arrived last (a knob keeps its old frame while the new
//! one decodes), else nothing. [`Pictures::poll`] takes what the worker
//! finished. No frame ever waits on a decode.
//!
//! Frames decode at the scale they are drawn at on the device, in quarter
//! steps, so the painter maps them pixel for pixel; a new scale drops the
//! frames of the old one.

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
    /// A picture font: decoded at its own pixels, its glyphs cut by marker.
    font: bool,
    whole: Option<Whole>,
}

/// A file read and parsed whole, once.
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

/// Set by a worker when a decode arrives, taken by [`arrived`].
// ponytail: one flag for every store in the process, so one editor's
// arrival draws another's frame too; per editor if that ever costs.
static ARRIVED: AtomicBool = AtomicBool::new(false);

/// Whether a picture arrived since the last call: the host's cue to draw a
/// frame, whose [`Pictures::poll`] takes it. Only an arrival asks for a
/// frame, so a decode that never comes back costs nothing.
pub fn arrived() -> bool {
    ARRIVED.swap(false, Ordering::AcqRel)
}

/// Pictures decoded in this process so far (frames, fonts, outlines and
/// vectors), for tests and probes that check nothing decodes twice.
static DECODES: AtomicUsize = AtomicUsize::new(0);

/// How many decodes ran in this process.
#[must_use]
pub fn decodes() -> usize {
    DECODES.load(Ordering::Relaxed)
}

/// What every store in the process decoded, by content, so a face made
/// again (another preset of the library, the editor reopened, a second
/// rack slot) finds its pictures decoded and draws the same pixels, which
/// the renderer keeps as the same textures.
mod shared {
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};
    use std::sync::{Arc, LazyLock, Mutex, PoisonError};

    use super::{DECODES, Font, Image, Ordering, Vector, Whole};

    /// Decoded pixels kept for no one past this are let go.
    // ponytail: frees what no store holds once over budget, all at once;
    // an LRU if faces start churning through more than this.
    const BUDGET: usize = 256 << 20;

    #[derive(Clone)]
    pub(super) enum Parsed {
        Outline(Option<Font>),
        Vector(Option<Arc<Vector>>),
    }

    impl Parsed {
        pub(super) fn outline(self) -> Option<Font> {
            match self {
                Self::Outline(f) => f,
                Self::Vector(_) => None,
            }
        }
        pub(super) fn vector(self) -> Option<Arc<Vector>> {
            match self {
                Self::Vector(v) => v,
                Self::Outline(_) => None,
            }
        }
    }

    #[derive(Default)]
    struct Store {
        images: HashMap<u64, Option<Arc<Image>>>,
        bytes: usize,
        // ponytail: outlines and vectors are few and small; never let go.
        parsed: HashMap<u64, Parsed>,
    }

    static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

    fn store() -> std::sync::MutexGuard<'static, Store> {
        STORE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The image keyed `key`, decoded by `decode` the first time.
    pub(super) fn image(
        key: u64,
        decode: impl FnOnce() -> Option<Arc<Image>>,
    ) -> Option<Arc<Image>> {
        if let Some(hit) = store().images.get(&key) {
            return hit.clone();
        }
        // Decoded unlocked: two stores racing for one picture decode it
        // twice, once each, and the first kept wins.
        DECODES.fetch_add(1, Ordering::Relaxed);
        let image = decode();
        let mut s = store();
        let kept = s.images.entry(key).or_insert(image).clone();
        s.bytes += kept.as_ref().map_or(0, |i| i.rgba.len());
        if s.bytes > BUDGET {
            s.images
                .retain(|_, i| i.as_ref().is_some_and(|i| Arc::strong_count(i) > 1));
            s.bytes = (s.images.values().flatten()).map(|i| i.rgba.len()).sum();
        }
        kept
    }

    /// `bytes` read whole as `whole`, parsed by `parse` the first time.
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
    done: mpsc::Receiver<Done>,
    ready: HashMap<(AssetRef, u32), Option<Arc<Image>>>,
    last: HashMap<AssetRef, Arc<Image>>,
    fonts: HashMap<AssetRef, Option<Glyphs>>,
    outlines: HashMap<AssetRef, Option<Font>>,
    vectors: HashMap<AssetRef, Option<Arc<Vector>>>,
    pending: usize,
    /// The scale the frames in `ready` decoded at.
    scale: f32,
}

impl Pictures {
    /// A store whose worker reads files through `read`.
    #[must_use]
    pub fn new(read: Box<Read>) -> Self {
        Self::spawn(read, |_| None, None)
    }

    /// A store whose worker reads files through `read` and wakes `on_arrive`
    /// whenever a decoded picture finishes.
    #[must_use]
    pub fn with_wake(read: Box<Read>, on_arrive: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::spawn(read, |_| None, Some(on_arrive))
    }

    /// A store whose worker reads files through `read` and draws each
    /// picture as `look` makes it (`None` keeps it as it is).
    #[must_use]
    pub fn with_look(read: Box<Read>, look: fn(&Image) -> Option<Image>) -> Self {
        Self::spawn(read, look, None)
    }

    /// Like [`Self::with_look`], also invoking `on_arrive` on the decode
    /// worker whenever a picture finishes so the editor redraws immediately.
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
        let (outbox, done) = mpsc::channel::<Done>();
        std::thread::spawn(move || {
            for job in inbox {
                if let Some(whole) = job.whole {
                    let bytes = match job.path.as_str() {
                        "@stock/raldo" => stock::outline(),
                        _ => read(&job.path),
                    };
                    let done = match whole {
                        Whole::Outline => Done::Outline(
                            job.asset,
                            bytes.and_then(|b| {
                                shared::parsed(&b, whole, || {
                                    shared::Parsed::Outline(Font::new(b.clone()).ok())
                                })
                                .outline()
                            }),
                        ),
                        Whole::Vector => Done::Vector(
                            job.asset,
                            bytes.and_then(|b| {
                                shared::parsed(&b, whole, || {
                                    shared::Parsed::Vector(vector::vector(&b).map(Arc::new))
                                })
                                .vector()
                            }),
                        ),
                    };
                    if outbox.send(done).is_err() {
                        break;
                    }
                    ARRIVED.store(true, Ordering::Release);
                    if let Some(wake) = &on_arrive {
                        wake();
                    }
                    continue;
                }
                // Decoded at its own pixels, `got` of them a picture pixel,
                // then resampled to the device unless it is a picture font.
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
                    // Above 1x, the library's double-size variant when it
                    // ships one (`name@2x.png`).
                    let double = (job.scale > 1. && !job.font)
                        .then(|| doubled(&job.path).and_then(|p| read(&p)))
                        .flatten();
                    let (bytes, density) = match double {
                        Some(bytes) => (Some(bytes), 2_f32),
                        None => (read(&job.path), 1.),
                    };
                    bytes.and_then(|bytes| {
                        // The same frame of the same bytes, drawn the same
                        // way, decodes once in the process, whatever store,
                        // path or asset asks for it.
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
                if outbox
                    .send(Done::Image(
                        job.asset, job.frame, job.scale, job.font, image,
                    ))
                    .is_err()
                {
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
            ready: HashMap::new(),
            last: HashMap::new(),
            fonts: HashMap::new(),
            outlines: HashMap::new(),
            vectors: HashMap::new(),
            pending: 0,
            scale: 1.,
        }
    }

    /// Frame `n` of the picture `asset` at `path`, decoded for `scale` device
    /// pixels a picture pixel, or what stands in for it until it is; asks
    /// for it the first time.
    pub fn frame(
        &mut self,
        asset: AssetRef,
        path: &str,
        meta: ImageMeta,
        n: usize,
        scale: f64,
    ) -> Option<Arc<Image>> {
        let scale = quarter(scale);
        if scale != self.scale {
            // The old frames stand in (`last`) until the new ones arrive.
            self.ready.clear();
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
                let job = Job {
                    asset,
                    frame: n,
                    path: path.to_owned(),
                    meta,
                    scale,
                    font: false,
                    whole: None,
                };
                if self.jobs.send(job).is_ok() {
                    self.pending += 1;
                }
            }
        }
        self.last.get(&asset).cloned()
    }

    /// Takes what the worker finished; `true` when a frame arrived and the
    /// view should be drawn again.
    pub fn poll(&mut self) -> bool {
        let mut arrived = false;
        while let Ok(done) = self.done.try_recv() {
            self.pending = self.pending.saturating_sub(1);
            let (asset, n, scale, font, image) = match done {
                Done::Image(asset, n, scale, font, image) => (asset, n, scale, font, image),
                Done::Outline(asset, font) => {
                    arrived |= font.is_some();
                    self.outlines.insert(asset, font);
                    continue;
                }
                Done::Vector(asset, vector) => {
                    arrived |= vector.is_some();
                    self.vectors.insert(asset, vector);
                    continue;
                }
            };
            if font {
                let glyphs = image.as_deref().and_then(glyphs);
                arrived |= glyphs.is_some();
                self.fonts.insert(asset, glyphs);
                continue;
            }
            if let Some(image) = &image {
                self.last.insert(asset, image.clone());
                arrived = true;
            }
            if scale == self.scale {
                self.ready.insert((asset, n), image);
            }
        }
        arrived
    }

    /// The glyphs of the picture font `asset` at `path`, once decoded; asks
    /// for them the first time. `None` until then, and for a file that is
    /// not a picture font.
    pub fn font(&mut self, asset: AssetRef, path: &str) -> Option<Glyphs> {
        if let Some(glyphs) = self.fonts.get(&asset) {
            return glyphs.clone();
        }
        self.fonts.insert(asset, None);
        let job = Job {
            asset,
            frame: 0,
            path: path.to_owned(),
            meta: ImageMeta::default(),
            scale: 1.,
            font: true,
            whole: None,
        };
        if self.jobs.send(job).is_ok() {
            self.pending += 1;
        }
        None
    }

    /// A library outline face, read and parsed on the worker.
    pub fn outline_font(&mut self, asset: AssetRef, path: &str) -> Option<Font> {
        if let Some(font) = self.outlines.get(&asset) {
            return font.clone();
        }
        self.outlines.insert(asset, None);
        let job = Job {
            asset,
            frame: 0,
            path: path.to_owned(),
            meta: ImageMeta::default(),
            scale: 1.,
            font: false,
            whole: Some(Whole::Outline),
        };
        if self.jobs.send(job).is_ok() {
            self.pending += 1;
        }
        None
    }

    /// The SVG `asset` at `path` as vector paths, parsed on the worker;
    /// `None` until then, and for any other file or an SVG paths cannot
    /// say, which [`Pictures::frame`] draws as pixels.
    pub fn vector(&mut self, asset: AssetRef, path: &str) -> Option<Arc<Vector>> {
        if !path.to_ascii_lowercase().ends_with(".svg") {
            return None;
        }
        if let Some(vector) = self.vectors.get(&asset) {
            return vector.clone();
        }
        self.vectors.insert(asset, None);
        let job = Job {
            asset,
            frame: 0,
            path: path.to_owned(),
            meta: ImageMeta::default(),
            scale: 1.,
            font: false,
            whole: Some(Whole::Vector),
        };
        if self.jobs.send(job).is_ok() {
            self.pending += 1;
        }
        None
    }

    /// Asked for and not back yet.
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

impl std::fmt::Debug for Pictures {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pictures")
            .field("pending", &self.pending)
            .finish_non_exhaustive()
    }
}

/// A Kontakt picture font's glyphs (KSP manual, `get_font_id`; v1's
/// `src/artwork.rs` `font_frames`): 256 Windows-1252 characters side by
/// side, a fully red pixel on the top row starting each; that row is not
/// drawn. `None` when the markers are not 256 from x = 0.
fn glyphs(image: &Image) -> Option<Glyphs> {
    let (w, h) = (image.width as usize, image.height as usize);
    if h < 2 {
        return None;
    }
    let top = image.rgba.get(..w * 4)?.as_chunks::<4>().0;
    let starts: Vec<usize> = (top.iter().enumerate())
        .filter(|(_, p)| matches!(p, [255, 0, 0, _]))
        .map(|(x, _)| x)
        .collect();
    if starts.len() != 256 || starts.first() != Some(&0) {
        return None;
    }
    let ends = starts.iter().skip(1).copied().chain([w]);
    (starts.iter().zip(ends))
        .map(|(&x0, x1)| {
            let mut rgba = Vec::with_capacity((x1 - x0) * (h - 1) * 4);
            for y in 1..h {
                rgba.extend_from_slice(image.rgba.get((y * w + x0) * 4..(y * w + x1) * 4)?);
            }
            Image::rgba((x1 - x0) as u32, (h - 1) as u32, rgba).map(Arc::new)
        })
        .collect()
}

/// Windows-1252's bytes 0x80 to 0x9f, its undefined ones as C1 controls.
const EXTENDED: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// The glyph `c` is drawn with: its Windows-1252 byte, the font's question
/// mark for characters outside that alphabet (v1's `font_glyph`).
#[must_use]
pub fn glyph(c: char) -> usize {
    match c as u32 {
        0..=127 | 160..=255 => c as usize,
        _ => (EXTENDED.iter().position(|&g| g == c)).map_or(usize::from(b'?'), |n| n + 128),
    }
}

/// Above this a PNG is not a UI picture (v2's bound).
const LIMIT: usize = 32 << 20;

/// Frame `n` of a PNG strip of `meta.frames` along `meta.axis`, as RGBA8,
/// with how many of its pixels make a file pixel: 1, but an SVG is drawn as
/// vectors at `scale`. A vertical strip stops decoding at the frame's last
/// row.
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
        Orientation::Vertical => {
            let fh = h / frames;
            [0, n * fh, w, fh]
        }
        Orientation::Horizontal => {
            let fw = w / frames;
            [n * fw, 0, fw, h]
        }
    };
    if fw == 0 || fh == 0 || x + fw > w || y + fh > h {
        return None;
    }
    let mut out = Vec::with_capacity(fw * fh * 4);
    let mut take = |row: &[u8]| -> Option<()> {
        let px = row.get(x * channels..(x + fw) * channels)?;
        match channels {
            4 => out.extend_from_slice(px),
            3 => out.extend(
                px.as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|&[r, g, b]| [r, g, b, 255]),
            ),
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
        // Adam7 rows arrive out of order: the whole image, then the frame.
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

/// `path` with `@2x` before its extension.
fn doubled(path: &str) -> Option<String> {
    let (stem, ext) = path.rsplit_once('.')?;
    (!stem.ends_with("@2x") && !ext.contains('/')).then(|| format!("{stem}@2x.{ext}"))
}

/// `scale` up to the next quarter, between a quarter and four.
fn quarter(scale: f64) -> f32 {
    let q = (scale * 4.).ceil() / 4.;
    if q.is_finite() {
        q.clamp(0.25, 4.) as f32
    } else {
        1.
    }
}

/// A library picture at `scale`, unchanged at 1, through a linear filter:
/// Kontakt 8 draws its pictures at 150 % bilinear (oracle fit on Areia's
/// buttons: linear 5.6 and 7.2, Catmull-Rom 9.0 and 14.5, nearest 14.7 and 32.7).
pub fn at(image: Image, scale: f32) -> Option<Image> {
    if scale == 1. {
        return Some(image);
    }
    let size = |n: u32| ((f64::from(n) * f64::from(scale)).round() as u32).max(1);
    filtered(&image, size(image.width), size(image.height), (linear, 1.))
}

/// The `size` pixels of `img` from `at`.
pub fn crop(img: &Image, (x, y): (u32, u32), (w, h): (u32, u32)) -> Option<Arc<Image>> {
    let stride = img.width as usize * 4;
    let mut rgba = Vec::with_capacity(w as usize * h as usize * 4);
    for row in y as usize..(y + h) as usize {
        let at = row * stride + x as usize * 4;
        rgba.extend_from_slice(img.rgba.get(at..at + w as usize * 4)?);
    }
    Image::rgba(w, h, rgba).map(Arc::new)
}

/// `img` at `w` × `h` through a Catmull-Rom filter, widened when it
/// shrinks, in premultiplied alpha so an edge keeps its colour.
pub fn resample(img: &Image, w: u32, h: u32) -> Option<Image> {
    filtered(img, w, h, (catmull_rom, 2.))
}

/// `img` at `w` × `h` through `kernel` of `support` source pixels each way.
fn filtered(img: &Image, w: u32, h: u32, kernel: (fn(f64) -> f64, f64)) -> Option<Image> {
    let (sw, sh) = (img.width as usize, img.height as usize);
    let (w, h) = (w as usize, h as usize);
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
            let px = mix(rows.iter().filter_map(|r| r.get(x)), &ws);
            let k = if px[3] > 0. { 255. / px[3] } else { 0. };
            let [r, g, b, a] = px;
            out.extend([r * k, g * k, b * k, a].map(|c| c.round().clamp(0., 255.) as u8));
        }
    }
    Image::rgba(w as u32, h as u32, out)
}

/// The weighted sum of `px`.
fn mix<'a>(px: impl Iterator<Item = &'a [f32; 4]>, ws: &[f32]) -> [f32; 4] {
    let mut sum = [0.; 4];
    for (p, &w) in px.zip(ws) {
        for (s, c) in sum.iter_mut().zip(p) {
            *s += c * w;
        }
    }
    sum
}

/// For each of `to` samples across `from`: its first source sample and the
/// weights from there.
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

/// A JPEG (a library's cover), whole, as RGBA8: JPEGs are stills.
fn jpeg(bytes: &[u8]) -> Option<Image> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().ok()?;
    let info = decoder.info()?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    if usize::from(info.width) * usize::from(info.height) * 4 > LIMIT {
        return None;
    }
    Image::rgba(w, h, decoder.decode().ok()?)
}

/// A WebP (Kontakt 8 `native_ui` artwork), as RGBA8.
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
        px = px
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect();
    }
    Image::rgba(w, h, px)
}

/// Rasters an SVG as vectors at `scale` device pixels a picture pixel:
/// Kontakt 8 `native_ui` icons are vector art.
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
    let scale = tiny_skia::Transform::from_scale(scale, scale);
    resvg::render(&tree, scale, &mut pixmap.as_mut());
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
