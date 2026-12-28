//! Sample files as the store reads them: PCM straight from disk, FLAC/Ogg/MP3
//! decoded per read, or external codecs registered in [`SampleCodecRegistry`].
//! Where the bytes are is the format's job ([`ir::Sample`]).

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use kontra_ir as ir;

use symphonia::core::audio::{AudioBufferRef, Signal};
use symphonia::core::codecs::{Decoder, DecoderOptions};
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::MediaSourceStream;
use symphonia::default::codecs::{FlacDecoder, MpaDecoder, VorbisDecoder};
use symphonia::default::formats::{FlacReader, MpaReader, OggReader};

use crate::codec::{ByteRegion, ByteTransform, SampleCodecRegistry};
use crate::sniff::{Layout, Pcm, parse_mp3_header, sniff};
use crate::store::MAX_PAGES;
use crate::{Encoding, PAGE_FRAMES, SampleFmt, Source};

type Region = ByteRegion;

/// Maximum plausible decoded frames per compressed byte (well above even
/// constant-silence FLAC's ~6,553 frames/byte ceiling, while rejecting
/// corrupt tiny headers claiming billions of frames).
const MAX_COMPRESSED_FRAMES_PER_BYTE: u64 = 8192;
/// Minimum slack allowed for tiny silent compressed files before applying the
/// compression ratio check.
const COMPRESSED_FRAME_SLACK: u64 = 65_536;
/// Absolute upper bound on frames per sample matching [`MAX_PAGES`] at [`PAGE_FRAMES`].
const MAX_SAMPLE_FRAMES: u64 = (MAX_PAGES as u64) * PAGE_FRAMES;

/// Opens `sample` for the store: its source and the packed layout it reads as.
///
/// # Errors
/// When the file cannot be opened, or its header names a layout this cannot read.
pub fn open(sample: &ir::Sample) -> io::Result<(Arc<dyn Source>, SampleFmt)> {
    opened(sample).map(|o| (o.source, o.fmt))
}

/// The sample a script names by path (`set_sample`): the whole file, its
/// length and rate read from the header.
///
/// # Errors
/// As [`open`].
pub fn describe(path: &Path) -> io::Result<ir::Sample> {
    let mut sample = ir::Sample {
        name: path
            .file_stem()
            .map_or(String::new(), |s| s.to_string_lossy().into_owned()),
        file: path.to_path_buf(),
        offset: 0,
        len: None,
        channels: 0,
        frames: 0,
        rate: 0,
        keystream: None,
        raw: None,
    };
    (sample.channels, sample.frames, sample.rate) = header(&sample)?;
    Ok(sample)
}

/// What `sample`'s own header says: channels, frames and rate (what a
/// translator's saved values are checked against).
///
/// # Errors
/// As [`open`].
pub fn header(sample: &ir::Sample) -> io::Result<(u8, u64, u32)> {
    let o = opened(sample)?;
    Ok((o.fmt.channels, o.frames, o.rate))
}

/// The files an instrument's samples live in, each opened once: a monolith
/// or bank holds thousands of samples, and each opening its own handle
/// opened the file thousands of times per load and kept as many open.
pub struct Files(HashMap<PathBuf, Arc<File>>);

impl Files {
    /// Opens each of `paths` once; one that fails is opened again, and its
    /// error reported, by the sample that asks for it.
    pub fn new<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Self {
        let mut files = HashMap::new();
        for path in paths {
            if !files.contains_key(path)
                && let Ok(file) = random_access(path)
            {
                files.insert(path.to_path_buf(), Arc::new(file));
            }
        }
        Self(files)
    }

    /// [`open`], reading through the file's shared handle. Safe from
    /// several loader threads at once.
    ///
    /// # Errors
    /// As [`open`].
    pub fn open(&self, sample: &ir::Sample) -> io::Result<(Arc<dyn Source>, SampleFmt)> {
        let file = match self.0.get(&sample.file) {
            Some(file) => Arc::clone(file),
            None => Arc::new(random_access(&sample.file)?),
        };
        opened_in(sample, file).map(|o| (o.source, o.fmt))
    }
}

/// Opens `path` for a preload's short, scattered reads.
fn random_access(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    // Preloads read short, scattered ranges: no read-ahead until the
    // preload is in ([`Region::loaded`]). With it the kernel read 7.3 GB
    // from disk to pin 3.0 GB of David And Goliath's heads; without, 3.1 GB.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let _ = rustix::fs::fadvise(&file, 0, None, rustix::fs::Advice::Random);
    Ok(file)
}

/// The whole of `sample` as stereo frames, and its rate; for short files
/// read once (convolution responses), never for streaming.
///
/// # Errors
/// As [`open`], and when the header names no rate or the file is longer than `max_frames`.
pub fn decode(sample: &ir::Sample, max_frames: u64) -> io::Result<(u32, Vec<[f32; 2]>)> {
    let o = opened(sample)?;
    // 64 MiB holds stereo f32 at any `max_frames` a response asks for.
    const MAX_BYTES: usize = 64 << 20;
    if o.rate == 0 || o.frames == 0 || o.frames > max_frames {
        return Err(unsupported(format!("{} frames at {} Hz", o.frames, o.rate)));
    }
    let frames = usize::try_from(o.frames).map_err(|_| unsupported("length".into()))?;
    let size = frames
        .checked_mul(o.fmt.bytes_per_frame())
        .filter(|&n| n <= MAX_BYTES)
        .ok_or_else(|| unsupported(format!("{frames} frames of {:?}", o.fmt)))?;
    let mut bytes = vec![0; size];
    o.source.read(0, &mut bytes)?;
    let mut out = vec![[0.0; 2]; frames];
    o.fmt.decode(&bytes, 0, &mut out, None);
    Ok((o.rate, out))
}

struct Opened {
    source: Arc<dyn Source>,
    fmt: SampleFmt,
    rate: u32,
    frames: u64,
}

fn opened(sample: &ir::Sample) -> io::Result<Opened> {
    opened_in(sample, Arc::new(random_access(&sample.file)?))
}

fn opened_in(sample: &ir::Sample, file: Arc<File>) -> io::Result<Opened> {
    let len = match sample.len {
        Some(len) => len,
        None => file.metadata()?.len().saturating_sub(sample.offset),
    };
    let transform: Option<Arc<dyn ByteTransform>> = sample
        .keystream
        .clone()
        .map(|k| Arc::new(k) as Arc<dyn ByteTransform>);
    let region = ByteRegion::new(file, sample.offset, len, transform);
    let size = region.len();
    let layout = match sample.raw {
        Some(ir::RawPcm::I16Le) => Layout::Pcm {
            offset: 0,
            len: size,
            channels: sample.channels,
            pcm: Pcm {
                bits: 16,
                float: false,
                big_endian: false,
            },
            rate: sample.rate,
        },
        None => sniff(size, |pos, out| region.read_at(pos, out))?,
    };
    let (opened, compressed) = match layout {
        Layout::Pcm {
            offset,
            len,
            channels,
            pcm,
            rate,
        } => {
            let (encoding, convert) = match pcm {
                Pcm {
                    bits: 16,
                    float: false,
                    big_endian: false,
                } => (Encoding::I16, None),
                Pcm {
                    bits: 24,
                    float: false,
                    big_endian: false,
                } => (Encoding::I24, None),
                Pcm {
                    bits: 32,
                    float: true,
                    big_endian: false,
                } => (Encoding::F32, None),
                Pcm {
                    bits: 8 | 16 | 24 | 32,
                    float: false,
                    ..
                }
                | Pcm {
                    bits: 32 | 64,
                    float: true,
                    ..
                } => (Encoding::F32, Some(pcm)),
                Pcm { bits, .. } => return Err(unsupported(format!("{bits}-bit PCM"))),
            };
            let source = PcmSource {
                region: region.slice(offset, len),
                width: usize::from(pcm.bits / 8),
                channels: usize::from(channels),
                convert,
            };
            let frame = u64::from(pcm.bits / 8) * u64::from(channels);
            let effective_rate = if rate == 0 { sample.rate } else { rate };
            (
                Opened {
                    source: Arc::new(source),
                    fmt: SampleFmt { encoding, channels },
                    rate: effective_rate,
                    frames: len / frame.max(1),
                },
                false,
            )
        }
        Layout::Flac => {
            let (source, rate, frames) = FlacSource::new(region)?;
            let fmt = SampleFmt {
                encoding: source.encoding,
                channels: u8::try_from(source.channels)
                    .map_err(|_| unsupported("channels".into()))?,
            };
            (
                Opened {
                    source: Arc::new(source),
                    fmt,
                    rate: if rate == 0 { sample.rate } else { rate },
                    frames,
                },
                true,
            )
        }
        Layout::Ogg => {
            let (source, rate, frames) = OggSource::new(region)?;
            let fmt = SampleFmt {
                encoding: Encoding::F32,
                channels: u8::try_from(source.channels)
                    .map_err(|_| unsupported("channels".into()))?,
            };
            (
                Opened {
                    source: Arc::new(source),
                    fmt,
                    rate: if rate == 0 { sample.rate } else { rate },
                    frames,
                },
                true,
            )
        }
        Layout::Mp3 { offset, len } => {
            let audio_region = region.slice(offset, len);
            let (source, rate, frames) = Mp3Source::new(audio_region)?;
            let fmt = SampleFmt {
                encoding: Encoding::F32,
                channels: u8::try_from(source.channels)
                    .map_err(|_| unsupported("channels".into()))?,
            };
            (
                Opened {
                    source: Arc::new(source),
                    fmt,
                    rate: if rate == 0 { sample.rate } else { rate },
                    frames,
                },
                true,
            )
        }
        Layout::Ttpw(ttpw) => {
            let fmt = SampleFmt {
                encoding: Encoding::I24,
                channels: ttpw.channels,
            };
            let (rate, frames) = (ttpw.rate, u64::from(ttpw.frames));
            (
                Opened {
                    source: Arc::new(TtpwSource { region, ttpw }),
                    fmt,
                    rate: if rate == 0 { sample.rate } else { rate },
                    frames,
                },
                true,
            )
        }
        Layout::Unknown {
            head,
            len: head_len,
        } => {
            let head_slice = head.get(..head_len).unwrap_or_default();
            let opened_codec = SampleCodecRegistry::global()
                .open(head_slice, region)
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        "unrecognized audio format (not WAV, AIFF, FLAC, OGG, MP3, TTPW or registered codec)",
                    )
                })??;
            (
                Opened {
                    source: opened_codec.source,
                    fmt: opened_codec.fmt,
                    rate: if opened_codec.rate == 0 {
                        sample.rate
                    } else {
                        opened_codec.rate
                    },
                    frames: opened_codec.frames,
                },
                true,
            )
        }
    };
    if !(1..=crate::MAX_CHANNELS).contains(&usize::from(opened.fmt.channels)) {
        return Err(unsupported(format!("{} channels", opened.fmt.channels)));
    }
    if opened.rate == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "sample rate is zero",
        ));
    }
    if opened.frames > MAX_SAMPLE_FRAMES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "sample frame count {} exceeds maximum {MAX_SAMPLE_FRAMES}",
                opened.frames
            ),
        ));
    }
    if compressed {
        let max_plausible = size
            .saturating_mul(MAX_COMPRESSED_FRAMES_PER_BYTE)
            .saturating_add(COMPRESSED_FRAME_SLACK);
        if opened.frames > max_plausible {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "compressed sample claims {} frames for {size}-byte payload",
                    opened.frames
                ),
            ));
        }
    }
    Ok(opened)
}

fn unsupported(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, what)
}

impl Pcm {
    fn value(self, b: &[u8]) -> f32 {
        if let Ok(bytes) = <[u8; 8]>::try_from(b) {
            return if self.big_endian {
                f64::from_be_bytes(bytes)
            } else {
                f64::from_le_bytes(bytes)
            } as f32;
        }
        let mut raw = [0u8; 4];
        let width = usize::from(self.bits / 8);
        for (i, byte) in b.iter().take(width).enumerate() {
            // Little endian, the top byte last; big endian reversed.
            let at = if self.big_endian { width - 1 - i } else { i };
            if let Some(slot) = raw.get_mut(at + 4 - width) {
                *slot = *byte;
            }
        }
        let word = i32::from_le_bytes(raw);
        if self.float {
            f32::from_bits(word as u32)
        } else if self.bits == 8 && !self.big_endian {
            // WAV 8-bit is unsigned.
            ((word >> 24) as u8 as f32 - 128.0) / 128.0
        } else {
            word as f32 / 2_147_483_648.0
        }
    }
}

struct PcmSource {
    region: Region,
    width: usize,
    channels: usize,
    /// Set when the stored layout is not one the store packs: converted to f32.
    convert: Option<Pcm>,
}

impl Source for PcmSource {
    fn loaded(&self) {
        self.region.loaded();
    }

    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
        let frame = (self.width * self.channels) as u64;
        let Some(pcm) = self.convert else {
            return self.region.read_at(first.saturating_mul(frame), out);
        };
        // Zero-fill outside the file after conversion. A raw 0 byte is
        // negative full scale in unsigned 8-bit WAV.
        let available = self
            .region
            .len()
            .saturating_sub(first.saturating_mul(frame));
        let values = (out.len() / 4).min((available / self.width as u64) as usize);
        if let Some(tail) = out.get_mut(values * 4..) {
            tail.fill(0);
        }
        if values == 0 {
            return Ok(());
        }
        let mut raw = vec![0; values * self.width];
        self.region.read_at(first.saturating_mul(frame), &mut raw)?;
        for (dest, src) in out
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(raw.chunks_exact(self.width))
        {
            dest.copy_from_slice(&pcm.value(src).to_le_bytes());
        }
        Ok(())
    }
}

/// A Toontrack `ttpw` sample: the segment table (and, for difference-coded
/// samples, the running-sum checkpoints) is read at open; a read fetches the
/// words its frames occupy in one positional read and widens each value to
/// 24 bits.
struct TtpwSource {
    region: Region,
    ttpw: crate::ttpw::Ttpw,
}

impl Source for TtpwSource {
    fn loaded(&self) {
        self.region.loaded();
    }

    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
        out.fill(0);
        let t = &self.ttpw;
        let frame = 3 * usize::from(t.channels);
        let (Ok(first), Ok(count)) = (
            u32::try_from(first),
            u32::try_from(out.len() / frame.max(1)),
        ) else {
            return Ok(());
        };
        let end = first.saturating_add(count).min(t.frames);
        if first >= end {
            return Ok(());
        }
        let Some((word0, word_end)) = t.words_of(first, end) else {
            // At or past the end: the tail stays silent.
            return Ok(());
        };
        let mut words = vec![0; (word_end - word0) as usize * 4];
        self.region.read_at(t.data.0 + word0 * 4, &mut words)?;
        let mut dest = out.as_chunks_mut::<3>().0.iter_mut();
        t.decode(&words, word0, first, end - first, |v| {
            if let Some(d) = dest.next() {
                d.copy_from_slice(v.to_le_bytes().get(..3).unwrap_or_default());
            }
        });
        Ok(())
    }
}

/// Copies frames in `range` (`pos..end`) that overlap a packed packet buffer
/// covering `buf_range` (`buf_ts..buf_ts + buf_frames`) into `out` (whose frame
/// 0 is `first`). Returns the advanced `pos`.
fn copy_buffered(
    out: &mut [u8],
    first: u64,
    range: Range<u64>,
    frame: usize,
    buf: &[u8],
    buf_range: Range<u64>,
) -> u64 {
    let (pos, end) = (range.start, range.end);
    if pos >= end || pos < buf_range.start || pos >= buf_range.end {
        return pos;
    }
    let take_end = end.min(buf_range.end);
    let src_off = (pos - buf_range.start) as usize * frame;
    let dst_off = (pos - first) as usize * frame;
    let bytes = (take_end - pos) as usize * frame;
    if let (Some(src), Some(dst)) = (
        buf.get(src_off..src_off + bytes),
        out.get_mut(dst_off..dst_off + bytes),
    ) {
        dst.copy_from_slice(src);
    }
    take_end
}

struct FlacCursor {
    reader: FlacReader,
    decoder: FlacDecoder,
    track: u32,
    /// Frame timestamp expected from the next `reader.next_packet()` call.
    next_ts: u64,
    /// Cached decoded packet when a packet extended past the previous read's `end`.
    buf_ts: u64,
    buf_frames: u64,
    buf: Vec<u8>,
}

/// Upper bound on frames decoded sequentially from frame 0 when a codec's
/// `SeekMode::Accurate` fails on an in-range read (~100 s at 48 kHz). Seeks
/// beyond this bound return an error instead of stalling the stream thread or
/// silently outputting zeros.
const MAX_SEQUENTIAL_SEEK_FALLBACK_FRAMES: u64 = 4_800_000;

/// FLAC, as UVI banks store it in `.flac`, `.wav` and `.aif` members. Keeps a
/// persistent reader + decoder cursor so sequential DFD page reads advance
/// without re-opening metadata or binary-search seeking; seeks only on
/// discontinuity.
struct FlacSource {
    region: Region,
    encoding: Encoding,
    channels: usize,
    frames: u64,
    cursor: Mutex<Option<FlacCursor>>,
    /// Times the stream was opened (and its metadata parsed).
    opens: AtomicU32,
}

impl FlacSource {
    /// The source, its rate and its length in frames, from the stream's header.
    fn new(region: Region) -> io::Result<(Self, u32, u64)> {
        let (cursor, channels, encoding, rate, frames) = Self::open_cursor(&region)?;
        let source = Self {
            region,
            encoding,
            channels,
            frames,
            cursor: Mutex::new(Some(cursor)),
            opens: AtomicU32::new(1),
        };
        Ok((source, rate, frames))
    }

    fn open_cursor(region: &Region) -> io::Result<(FlacCursor, usize, Encoding, u32, u64)> {
        let stream = MediaSourceStream::new(Box::new(region.reader()), Default::default());
        let reader =
            FlacReader::try_new(stream, &FormatOptions::default()).map_err(symphonia_err)?;
        let track_ref = reader
            .default_track()
            .ok_or_else(|| unsupported("FLAC without a track".into()))?;
        let track = track_ref.id;
        let params = track_ref.codec_params.clone();
        let channels = params.channels.map_or(0, |c| c.count());
        let encoding = match params.bits_per_sample {
            Some(16) => Encoding::I16,
            Some(24) => Encoding::I24,
            _ => Encoding::F32,
        };
        let (rate, frames) = (
            params.sample_rate.unwrap_or(0),
            params.n_frames.unwrap_or(0),
        );
        let decoder =
            FlacDecoder::try_new(&params, &DecoderOptions::default()).map_err(symphonia_err)?;
        let cursor = FlacCursor {
            reader,
            decoder,
            track,
            next_ts: 0,
            buf_ts: 0,
            buf_frames: 0,
            buf: Vec::new(),
        };
        Ok((cursor, channels, encoding, rate, frames))
    }

    fn pack_s32(
        encoding: Encoding,
        channels: usize,
        buf: &symphonia::core::audio::AudioBuffer<i32>,
        skip: usize,
        dest: &mut [u8],
    ) {
        let width = encoding.bytes();
        let frame = width * channels;
        // Interleave the two planes in one pass with a compile-time frame stride.
        if channels == 2 && buf.spec().channels.count() == 2 {
            let left = buf.chan(0).get(skip..).unwrap_or_default();
            let right = buf.chan(1).get(skip..).unwrap_or_default();
            match encoding {
                Encoding::I16 => {
                    for ((d, &l), &r) in dest.as_chunks_mut::<4>().0.iter_mut().zip(left).zip(right)
                    {
                        let [_, _, a, b] = l.to_le_bytes();
                        let [_, _, c, e] = r.to_le_bytes();
                        *d = [a, b, c, e];
                    }
                    return;
                }
                Encoding::I24 => {
                    for ((d, &l), &r) in dest.as_chunks_mut::<6>().0.iter_mut().zip(left).zip(right)
                    {
                        let [_, a, b, c] = l.to_le_bytes();
                        let [_, e, f, g] = r.to_le_bytes();
                        *d = [a, b, c, e, f, g];
                    }
                    return;
                }
                Encoding::F32 => {}
            }
        }
        for c in 0..channels.min(buf.spec().channels.count()) {
            let (values, at) = (buf.chan(c).get(skip..).unwrap_or_default(), c * width);
            match encoding {
                Encoding::I16 => put(dest, frame, at, values, |v| {
                    ((v >> 16) as i16).to_le_bytes()
                }),
                Encoding::I24 => put(dest, frame, at, values, |v| {
                    let [_, a, b, c] = v.to_le_bytes();
                    [a, b, c]
                }),
                Encoding::F32 => put(dest, frame, at, values, |v| {
                    (v as f32 / 2_147_483_648.0).to_le_bytes()
                }),
            }
        }
    }
}

fn symphonia_err(e: symphonia::core::errors::Error) -> io::Error {
    match e {
        symphonia::core::errors::Error::IoError(e) => e,
        e => io::Error::new(io::ErrorKind::InvalidData, e.to_string()),
    }
}

impl Source for FlacSource {
    fn loaded(&self) {
        self.region.loaded();
    }

    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
        out.fill(0);
        let width = self.encoding.bytes();
        let frame = width * self.channels;
        let count = (out.len() / frame.max(1)) as u64;
        if count == 0 {
            return Ok(());
        }
        let end = first + count;
        let mut guard = self.cursor.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            let (cursor, ..) = Self::open_cursor(&self.region)?;
            self.opens.fetch_add(1, Ordering::Relaxed);
            *guard = Some(cursor);
        }
        let Some(c) = guard.as_mut() else {
            return Ok(());
        };
        let mut pos = copy_buffered(
            out,
            first,
            first..end,
            frame,
            &c.buf,
            c.buf_ts..c.buf_ts.saturating_add(c.buf_frames),
        );
        if pos >= end {
            return Ok(());
        }
        if pos != c.next_ts {
            c.buf_frames = 0;
            c.decoder.reset();
            let to = SeekTo::TimeStamp {
                ts: pos,
                track_id: c.track,
            };
            if let Err(seek_err) = c.reader.seek(SeekMode::Accurate, to) {
                if self.frames > 0 && pos >= self.frames {
                    *guard = None;
                    return Ok(());
                }
                if pos > MAX_SEQUENTIAL_SEEK_FALLBACK_FRAMES {
                    *guard = None;
                    return Err(symphonia_err(seek_err));
                }
                match Self::open_cursor(&self.region) {
                    Ok((fresh, ..)) => {
                        self.opens.fetch_add(1, Ordering::Relaxed);
                        *c = fresh;
                    }
                    Err(open_err) => {
                        *guard = None;
                        return Err(open_err);
                    }
                }
            }
        }
        while pos < end {
            let packet = match c.reader.next_packet() {
                Ok(p) => p,
                Err(symphonia::core::errors::Error::IoError(e))
                    if e.kind() == io::ErrorKind::UnexpectedEof =>
                {
                    if pos < self.frames {
                        *guard = None;
                        return Err(io::Error::new(
                            io::ErrorKind::UnexpectedEof,
                            "FLAC ended before its declared frame count",
                        ));
                    }
                    // FlacReader's PacketParser can be left exhausted at EOF;
                    // drop the cursor so a subsequent backward read re-opens cleanly.
                    *guard = None;
                    return Ok(());
                }
                Err(e) => {
                    *guard = None;
                    return Err(symphonia_err(e));
                }
            };
            if packet.track_id() != c.track {
                continue;
            }
            let decoded = match c.decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(e) => {
                    *guard = None;
                    return Err(symphonia_err(e));
                }
            };
            let AudioBufferRef::S32(buf) = decoded else {
                return Err(unsupported("FLAC decoded to a non-i32 buffer".into()));
            };
            let pkt_frames = buf.frames() as u64;
            let pkt_ts = packet.ts;
            if pkt_ts > pos {
                *guard = None;
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "gap in FLAC packet timeline",
                ));
            }
            let pkt_end = pkt_ts.saturating_add(pkt_frames);
            c.next_ts = pkt_end;
            if pkt_end <= pos {
                continue;
            }
            if pkt_end > end {
                // Packet extends past `end`: cache its packed bytes so the next
                // sequential page read continues without seeking or re-decoding.
                let need = pkt_frames as usize * frame;
                c.buf.resize(need, 0);
                Self::pack_s32(self.encoding, self.channels, &buf, 0, &mut c.buf);
                c.buf_ts = pkt_ts;
                c.buf_frames = pkt_frames;
                let _ = copy_buffered(
                    out,
                    first,
                    first.max(pkt_ts)..end,
                    frame,
                    &c.buf,
                    pkt_ts..pkt_end,
                );
                break;
            }
            c.buf_frames = 0;
            let write_from = pos.max(pkt_ts);
            let skip = (write_from - pkt_ts) as usize;
            let at = (write_from - first) as usize * frame;
            if let Some(dest) = out.get_mut(at..) {
                Self::pack_s32(self.encoding, self.channels, &buf, skip, dest);
            }
            pos = pkt_end;
        }
        Ok(())
    }
}

struct OggCursor {
    reader: OggReader,
    decoder: VorbisDecoder,
    track: u32,
    next_ts: u64,
    buf_ts: u64,
    buf_frames: u64,
    buf: Vec<u8>,
}

/// Ogg/Vorbis, as UVI banks store it in `.ogg` members. Keeps a persistent
/// reader + decoder cursor like [`FlacSource`].
/// Returns `true` if the first Ogg audio page (`absgp > 0`) is NOT marked EOS,
/// distinguishing multi-page Vorbis beginning-of-stream pre-skip (`delay > 0`)
/// from single-page end truncation (Vorbis I §A.2).
fn ogg_has_multiple_audio_pages(region: &Region) -> bool {
    let mut off = 0u64;
    let len = region.len();
    let mut hdr = [0u8; 27];
    let mut segs = [0u8; 255];
    // Scan at most 16 pages (header pages + first audio page).
    for _ in 0..16 {
        if off.saturating_add(27) > len {
            return false;
        }
        if region.read_at(off, &mut hdr).is_err() || &hdr[0..4] != b"OggS" {
            return false;
        }
        let header_type = hdr[5];
        let absgp = i64::from_le_bytes(hdr[6..14].try_into().unwrap_or([0; 8]));
        let n_segs = usize::from(hdr[26]);
        let seg_off = off.saturating_add(27);
        if seg_off.saturating_add(n_segs as u64) > len {
            return false;
        }
        let Some(table) = segs.get_mut(..n_segs) else {
            return false;
        };
        if !table.is_empty() && region.read_at(seg_off, table).is_err() {
            return false;
        }
        if absgp > 0 {
            // EOS (0x04) on the very first audio page => single audio page.
            return (header_type & 0x04) == 0;
        }
        let body_len: u64 = table.iter().map(|&b| u64::from(b)).sum();
        off = seg_off
            .saturating_add(n_segs as u64)
            .saturating_add(body_len);
    }
    false
}

struct OggSource {
    region: Region,
    channels: usize,
    frames: u64,
    delay: u64,
    cursor: Mutex<Option<OggCursor>>,
}

impl OggSource {
    fn new(region: Region) -> io::Result<(Self, u32, u64)> {
        let (cursor, channels, rate, frames, delay) = Self::open_cursor(&region)?;
        let source = Self {
            region,
            channels,
            frames,
            delay,
            cursor: Mutex::new(Some(cursor)),
        };
        Ok((source, rate, frames))
    }

    fn open_cursor(region: &Region) -> io::Result<(OggCursor, usize, u32, u64, u64)> {
        let stream = MediaSourceStream::new(Box::new(region.reader()), Default::default());
        let reader =
            OggReader::try_new(stream, &FormatOptions::default()).map_err(symphonia_err)?;
        let track_ref = reader
            .default_track()
            .ok_or_else(|| unsupported("OGG without a track".into()))?;
        let track = track_ref.id;
        let params = track_ref.codec_params.clone();
        let channels = params.channels.map_or(0, |c| c.count());
        let raw_delay = u64::from(params.delay.unwrap_or(0));
        let delay = if raw_delay > 0 && ogg_has_multiple_audio_pages(region) {
            raw_delay
        } else {
            0
        };
        let (rate, frames) = (
            params.sample_rate.unwrap_or(0),
            params
                .n_frames
                .unwrap_or(0)
                .saturating_sub(raw_delay)
                .saturating_sub(u64::from(params.padding.unwrap_or(0))),
        );
        let decoder =
            VorbisDecoder::try_new(&params, &DecoderOptions::default()).map_err(symphonia_err)?;
        let cursor = OggCursor {
            reader,
            decoder,
            track,
            next_ts: 0,
            buf_ts: 0,
            buf_frames: 0,
            buf: Vec::new(),
        };
        Ok((cursor, channels, rate, frames, delay))
    }
}

fn pack_f32(
    channels: usize,
    buf: &symphonia::core::audio::AudioBuffer<f32>,
    skip: usize,
    limit: usize,
    dest: &mut [u8],
) {
    let frame = 4 * channels;
    for c in 0..channels.min(buf.spec().channels.count()) {
        let chan = buf.chan(c);
        let end = skip.saturating_add(limit).min(chan.len());
        let (values, at) = (chan.get(skip..end).unwrap_or_default(), c * 4);
        for (f, &v) in dest.chunks_exact_mut(frame).zip(values) {
            if let Some(d) = f.get_mut(at..).and_then(|d| d.first_chunk_mut::<4>()) {
                *d = v.to_le_bytes();
            }
        }
    }
}

impl Source for OggSource {
    fn loaded(&self) {
        self.region.loaded();
    }

    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
        out.fill(0);
        let frame = 4 * self.channels;
        let count = (out.len() / frame.max(1)) as u64;
        let count = if self.frames == 0 {
            count
        } else {
            count.min(self.frames.saturating_sub(first))
        };
        if count == 0 {
            return Ok(());
        }
        let first = first.saturating_add(self.delay);
        let end = first.saturating_add(count);
        let mut guard = self.cursor.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            let (cursor, ..) = Self::open_cursor(&self.region)?;
            *guard = Some(cursor);
        }
        let Some(c) = guard.as_mut() else {
            return Ok(());
        };
        let mut pos = copy_buffered(
            out,
            first,
            first..end,
            frame,
            &c.buf,
            c.buf_ts..c.buf_ts.saturating_add(c.buf_frames),
        );
        if pos >= end {
            return Ok(());
        }
        if pos != c.next_ts {
            c.buf_frames = 0;
            // Vorbis MDCT overlap-add and OggReader's per-page granule math both
            // need at least one full preceding Ogg page decoded after a seek
            // (`LogicalStream::reset` clears `prev_blocksize`).
            if pos > c.next_ts && pos - c.next_ts <= 32_768 {
                // Short forward gap: decode forward without resetting the stream.
            } else if pos < 32_768 {
                let (cursor, ..) = Self::open_cursor(&self.region)?;
                *c = cursor;
            } else {
                c.decoder.reset();
                c.next_ts = 0;
                let to = SeekTo::TimeStamp {
                    ts: pos.saturating_sub(16_384),
                    track_id: c.track,
                };
                if let Err(seek_err) = c.reader.seek(SeekMode::Accurate, to) {
                    if self.frames > 0 && pos >= self.frames.saturating_add(self.delay) {
                        *guard = None;
                        return Ok(());
                    }
                    if pos > MAX_SEQUENTIAL_SEEK_FALLBACK_FRAMES {
                        *guard = None;
                        return Err(symphonia_err(seek_err));
                    }
                    match Self::open_cursor(&self.region) {
                        Ok((fresh, ..)) => {
                            *c = fresh;
                        }
                        Err(open_err) => {
                            *guard = None;
                            return Err(open_err);
                        }
                    }
                }
            }
        }
        while pos < end {
            let packet = match c.reader.next_packet() {
                Ok(p) => p,
                Err(symphonia::core::errors::Error::IoError(e))
                    if e.kind() == io::ErrorKind::UnexpectedEof =>
                {
                    c.next_ts = u64::MAX;
                    return Ok(());
                }
                Err(e) => {
                    *guard = None;
                    return Err(symphonia_err(e));
                }
            };
            if packet.track_id() != c.track {
                continue;
            }
            let decoded = match c.decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(e) => {
                    *guard = None;
                    return Err(symphonia_err(e));
                }
            };
            let AudioBufferRef::F32(buf) = decoded else {
                return Err(unsupported("OGG Vorbis decoded to a non-f32 buffer".into()));
            };
            let trim_start = packet.trim_start() as usize;
            let trim_end = packet.trim_end() as usize;
            let valid_frames = buf.frames().saturating_sub(trim_start + trim_end);
            if valid_frames == 0 {
                continue;
            }
            let pkt_frames = valid_frames as u64;
            // A single audio page can have a final granule shorter than
            // the sum of packet durations. Its first timestamps then overlap
            // at zero. Preserve decoded order and trim only at the file end.
            let pkt_ts = packet.ts.max(c.next_ts);
            let pkt_end = pkt_ts.saturating_add(pkt_frames);
            c.next_ts = pkt_end;
            if pkt_end <= pos {
                continue;
            }
            if pkt_end > end {
                let need = valid_frames * frame;
                c.buf.resize(need, 0);
                pack_f32(self.channels, &buf, trim_start, valid_frames, &mut c.buf);
                c.buf_ts = pkt_ts;
                c.buf_frames = pkt_frames;
                let _ = copy_buffered(
                    out,
                    first,
                    first.max(pkt_ts)..end,
                    frame,
                    &c.buf,
                    pkt_ts..pkt_end,
                );
                break;
            }
            c.buf_frames = 0;
            let write_from = first.max(pkt_ts);
            let skip = trim_start + (write_from - pkt_ts) as usize;
            let limit = (pkt_end - write_from) as usize;
            let at = (write_from - first) as usize * frame;
            if let Some(dest) = out.get_mut(at..) {
                pack_f32(self.channels, &buf, skip, limit, dest);
            }
            pos = pkt_end;
        }
        Ok(())
    }
}

/// Lead-in decoded before a seek target so MP3 bit-reservoir, IMDCT overlap,
/// and synthesis filterbank history converge before emitting samples.
const MP3_SEEK_LEADIN_FRAMES: u64 = 4 * 1152;

struct Mp3Cursor {
    reader: MpaReader,
    decoder: MpaDecoder,
    track: u32,
    next_ts: u64,
    buf_ts: u64,
    buf_frames: u64,
    buf: Vec<u8>,
}

/// MPEG Layer III (MP3) elementary stream (ID3v2/ID3v1 stripped at open).
/// Keeps a persistent reader + decoder cursor like [`FlacSource`] and [`OggSource`].
struct Mp3Source {
    region: Region,
    channels: usize,
    frames: u64,
    delay: u64,
    cursor: Mutex<Option<Mp3Cursor>>,
}

impl Mp3Source {
    fn new(region: Region) -> io::Result<(Self, u32, u64)> {
        let (cursor, channels, rate, mut frames) = Self::open_cursor(&region)?;
        if frames == 0 {
            frames = Self::count_exact_frames(&region)?;
        }
        // Keep the decoder and seeks on the encoded timeline. Validate the
        // tagged trim before subtraction, then expose only playable frames.
        let params = cursor.decoder.codec_params();
        let delay = u64::from(params.delay.unwrap_or(0));
        let padding = u64::from(params.padding.unwrap_or(0));
        frames = frames.checked_sub(delay + padding).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "MP3 trim exceeds duration")
        })?;
        let source = Self {
            delay,
            region,
            channels,
            frames,
            cursor: Mutex::new(Some(cursor)),
        };
        Ok((source, rate, frames))
    }

    fn open_cursor(region: &Region) -> io::Result<(Mp3Cursor, usize, u32, u64)> {
        let stream = MediaSourceStream::new(Box::new(region.reader()), Default::default());
        let reader =
            MpaReader::try_new(stream, &FormatOptions::default()).map_err(symphonia_err)?;
        let track_ref = reader
            .default_track()
            .ok_or_else(|| unsupported("MP3 without a track".into()))?;
        let track = track_ref.id;
        let params = track_ref.codec_params.clone();
        let channels = params.channels.map_or(0, |c| c.count());
        let (rate, frames) = (
            params.sample_rate.unwrap_or(0),
            params.n_frames.unwrap_or(0),
        );
        let decoder =
            MpaDecoder::try_new(&params, &DecoderOptions::default()).map_err(symphonia_err)?;
        let cursor = Mp3Cursor {
            reader,
            decoder,
            track,
            next_ts: 0,
            buf_ts: 0,
            buf_frames: 0,
            buf: Vec::new(),
        };
        Ok((cursor, channels, rate, frames))
    }

    /// Counts audio frames when Symphonia's estimator returns `None` (e.g. short
    /// CBR MP3 files under 16 frames / 16 KiB without a Xing or VBRI header).
    fn count_exact_frames(region: &Region) -> io::Result<u64> {
        let size = region.len();
        let mut pos = 0u64;
        let mut total_samples = 0u64;
        let mut expected: Option<crate::sniff::Mp3FrameMeta> = None;
        while pos.saturating_add(4) <= size {
            let mut raw = [0u8; 4];
            region.read_at(pos, &mut raw)?;
            let Some(hdr) = parse_mp3_header(u32::from_be_bytes(raw)) else {
                break;
            };
            if let Some(first) = expected {
                if !first.matches_stream(hdr) {
                    break;
                }
            } else {
                expected = Some(hdr);
            }
            let next = pos.saturating_add(hdr.frame_bytes as u64);
            if next > size {
                break;
            }
            total_samples = total_samples.saturating_add(hdr.samples_per_frame);
            pos = next;
        }
        Ok(total_samples)
    }
}

impl Source for Mp3Source {
    fn loaded(&self) {
        self.region.loaded();
    }

    fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
        out.fill(0);
        let frame = 4 * self.channels;
        let count = ((out.len() / frame.max(1)) as u64).min(self.frames.saturating_sub(first));
        if count == 0 {
            return Ok(());
        }
        let first = first + self.delay;
        let end = first + count;
        let mut guard = self.cursor.lock().unwrap_or_else(PoisonError::into_inner);
        if guard.is_none() {
            let (cursor, ..) = Self::open_cursor(&self.region)?;
            *guard = Some(cursor);
        }
        let Some(c) = guard.as_mut() else {
            return Ok(());
        };
        let mut pos = copy_buffered(
            out,
            first,
            first..end,
            frame,
            &c.buf,
            c.buf_ts..c.buf_ts.saturating_add(c.buf_frames),
        );
        if pos >= end {
            return Ok(());
        }
        if pos != c.next_ts {
            c.buf_frames = 0;
            if pos > c.next_ts && pos - c.next_ts <= 32_768 {
                // Short forward gap: decode forward without resetting the decoder.
            } else {
                c.decoder.reset();
                let to = SeekTo::TimeStamp {
                    ts: pos.saturating_sub(MP3_SEEK_LEADIN_FRAMES),
                    track_id: c.track,
                };
                if let Err(seek_err) = c.reader.seek(SeekMode::Accurate, to) {
                    if pos > MAX_SEQUENTIAL_SEEK_FALLBACK_FRAMES {
                        *guard = None;
                        return Err(symphonia_err(seek_err));
                    }
                    match Self::open_cursor(&self.region) {
                        Ok((fresh, ..)) => {
                            *c = fresh;
                        }
                        Err(open_err) => {
                            *guard = None;
                            return Err(open_err);
                        }
                    }
                }
            }
        }
        while pos < end {
            let packet = match c.reader.next_packet() {
                Ok(p) => p,
                Err(symphonia::core::errors::Error::IoError(e))
                    if e.kind() == io::ErrorKind::UnexpectedEof =>
                {
                    c.next_ts = u64::MAX;
                    return Ok(());
                }
                Err(e) => {
                    *guard = None;
                    return Err(symphonia_err(e));
                }
            };
            if packet.track_id() != c.track {
                continue;
            }
            let decoded = match c.decoder.decode(&packet) {
                Ok(buf) => buf,
                Err(symphonia::core::errors::Error::DecodeError(_)) => {
                    // Per Symphonia's decoder contract, single-packet `DecodeError`s are
                    // recoverable (including Symphonia 0.5.5's `mpa: invalid main_data offset`
                    // when a silent trailing granule has `part2_3_length == 0` at the exact
                    // end of `main_data`). Conceal that packet as silence (`out` is zeroed)
                    // and advance the stream timeline.
                    c.buf_frames = 0;
                    let pkt_end = packet.ts.saturating_add(packet.dur.max(1));
                    c.next_ts = pkt_end;
                    if pkt_end > pos {
                        pos = pkt_end;
                    }
                    continue;
                }
                Err(e) => {
                    *guard = None;
                    return Err(symphonia_err(e));
                }
            };
            let AudioBufferRef::F32(buf) = decoded else {
                return Err(unsupported("MP3 decoded to a non-f32 buffer".into()));
            };
            // `MpaDecoder::decode` already trims `packet.trim_start()`/`trim_end()`.
            let pkt_frames = buf.frames() as u64;
            if pkt_frames == 0 {
                continue;
            }
            let pkt_ts = packet.ts;
            let pkt_end = pkt_ts.saturating_add(pkt_frames);
            c.next_ts = pkt_end;
            if pkt_end <= pos {
                continue;
            }
            if pkt_end > end {
                let need = pkt_frames as usize * frame;
                c.buf.resize(need, 0);
                pack_f32(self.channels, &buf, 0, pkt_frames as usize, &mut c.buf);
                c.buf_ts = pkt_ts;
                c.buf_frames = pkt_frames;
                let _ = copy_buffered(
                    out,
                    first,
                    first.max(pkt_ts)..end,
                    frame,
                    &c.buf,
                    pkt_ts..pkt_end,
                );
                break;
            }
            c.buf_frames = 0;
            let write_from = pos.max(pkt_ts);
            let skip = (write_from - pkt_ts) as usize;
            let limit = (pkt_end - write_from) as usize;
            let at = (write_from - first) as usize * frame;
            if let Some(dest) = out.get_mut(at..) {
                pack_f32(self.channels, &buf, skip, limit, dest);
            }
            pos = pkt_end;
        }
        Ok(())
    }
}

/// Writes full-scale `i32`s into one channel of interleaved frames: the top
/// bytes for integer layouts, a float in -1..1 otherwise.
fn put<const N: usize>(
    dest: &mut [u8],
    frame: usize,
    at: usize,
    values: &[i32],
    bytes: impl Fn(i32) -> [u8; N],
) {
    for (f, &v) in dest.chunks_exact_mut(frame).zip(values) {
        if let Some(d) = f.get_mut(at..).and_then(|d| d.first_chunk_mut::<N>()) {
            *d = bytes(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join("kontra-stream-file-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = dir.join(format!("{}-{seq}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn sample(file: std::path::PathBuf, offset: u64, len: Option<u64>, frames: u64) -> ir::Sample {
        ir::Sample {
            name: "t".into(),
            file,
            offset,
            len,
            channels: 2,
            frames,
            rate: 48_000,
            keystream: None,
            raw: None,
        }
    }

    #[test]
    fn zero_sample_rate_wav_returns_error() {
        let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
        wav.extend(b"fmt ");
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes()); // PCM
        wav.extend(2u16.to_le_bytes()); // 2ch
        wav.extend(0u32.to_le_bytes()); // rate = 0 (hostile!)
        wav.extend(0u32.to_le_bytes()); // byte rate
        wav.extend(4u16.to_le_bytes()); // block align
        wav.extend(16u16.to_le_bytes()); // bits
        wav.extend(b"data");
        wav.extend(8u32.to_le_bytes());
        wav.extend([0u8; 8]);
        let path = temp("zero_rate.wav", &wav);
        let err = describe(&path).expect_err("WAV with rate == 0 must return Err");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        let mut s = sample(path, 0, None, 2);
        s.rate = 0;
        let err_open = open(&s)
            .err()
            .expect("open() with effective rate == 0 must return Err");
        assert_eq!(err_open.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn corrupt_flac_claiming_huge_frames_returns_error_without_oom() {
        let mut flac = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/ramp-16-stereo.flac"
        ))
        .unwrap();
        // Patch FLAC STREAMINFO total_samples (36-bit field at bytes 21..26:
        // low 4 bits of byte 21 + bytes 22..26) to the maximum 36-bit value
        // (~68.7 billion frames) inside a tiny ~25 KB file.
        assert_eq!(&flac[..4], b"fLaC");
        flac[21] |= 0x0F;
        flac[22] = 0xFF;
        flac[23] = 0xFF;
        flac[24] = 0xFF;
        flac[25] = 0xFF;
        let path = temp("huge_frames.flac", &flac);
        let err = describe(&path).expect_err("corrupt FLAC claiming huge frames must return Err");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn bank_slices_never_read_the_next_sample_or_transform_missing_bytes() {
        let file = Arc::new(File::open(temp("short.bank", b"abcd")).unwrap());
        let region = ByteRegion::new(file.clone(), 0, 2, None);
        let mut bytes = [0; 3];
        region.slice(1, 3).read_at(0, &mut bytes).unwrap();
        assert_eq!(bytes, [b'b', 0, 0]);
        let short = ByteRegion::new(file, 2, 3, None);
        assert_eq!(
            short.read_at(0, &mut bytes).unwrap_err().kind(),
            io::ErrorKind::UnexpectedEof
        );
    }

    #[test]
    fn wav_unsigned_bias_stops_at_eof_and_double_precision_preserves_level() {
        for (tag, bits, data, expected) in [
            (1u16, 8u16, vec![0, 128, 255], [-1., 0., 127. / 128.]),
            (
                3,
                64,
                [-0.5f64, 0.125, 1.25]
                    .into_iter()
                    .flat_map(f64::to_le_bytes)
                    .collect(),
                [-0.5, 0.125, 1.25],
            ),
        ] {
            let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0".to_vec();
            wav.extend(tag.to_le_bytes());
            wav.extend(1u16.to_le_bytes());
            wav.extend(48000u32.to_le_bytes());
            wav.extend((48000 * u32::from(bits / 8)).to_le_bytes());
            wav.extend((bits / 8).to_le_bytes());
            wav.extend(bits.to_le_bytes());
            wav.extend(b"data");
            wav.extend((data.len() as u32).to_le_bytes());
            wav.extend(data);
            let (src, _) = open(&describe(&temp("level.wav", &wav)).unwrap()).unwrap();
            let mut out = [0xaa; 16];
            src.read(0, &mut out).unwrap();
            assert_eq!(
                out.as_chunks::<4>()
                    .0
                    .iter()
                    .copied()
                    .map(f32::from_le_bytes)
                    .collect::<Vec<_>>(),
                [expected[0], expected[1], expected[2], 0.]
            );
        }
    }

    #[test]
    fn signed_eight_bit_aifc_excludes_ssnd_offset_and_padding() {
        let mut data = b"FORM\0\0\0\0AIFCCOMM\0\0\0\x16".to_vec();
        data.extend(1u16.to_be_bytes());
        data.extend(2u32.to_be_bytes());
        data.extend(8u16.to_be_bytes());
        data.extend([0; 10]);
        data.extend(b"sowtSSND\0\0\0\x0c");
        data.extend(1u32.to_be_bytes());
        data.extend(0u32.to_be_bytes());
        data.extend([42, 128, 0, 77]);
        let s = sample(temp("signed.aifc", &data), 0, None, 2);
        assert_eq!(decode(&s, 2).unwrap().1, [[-1.; 2], [0.; 2]]);
    }

    #[test]
    fn big_endian_aiff_is_converted_to_float() {
        let mut aiff = b"FORM\0\0\0\0AIFF".to_vec();
        aiff.extend(b"COMM\0\0\0\x12");
        aiff.extend(2u16.to_be_bytes());
        aiff.extend(2u32.to_be_bytes());
        aiff.extend(16u16.to_be_bytes());
        aiff.extend([0; 10]);
        aiff.extend(b"SSND\0\0\0\x10");
        aiff.extend([0; 8]);
        aiff.extend(
            [0x40i16, 0x00, -0x4000, 0x2000]
                .iter()
                .flat_map(|v| v.to_be_bytes()),
        );
        let (source, fmt) = open(&sample(temp("be.aif", &aiff), 0, None, 2)).unwrap();
        assert_eq!(fmt.encoding, Encoding::F32);
        let mut out = vec![0; 16];
        source.read(1, &mut out).unwrap();
        let v = f32::from_le_bytes([out[0], out[1], out[2], out[3]]);
        assert_eq!(v, -0.5);
    }

    #[test]
    fn stereo_packet_packing_matches_scalar_channel_bytes() {
        use symphonia::core::audio::{AudioBuffer, Channels, SignalSpec};
        let spec = SignalSpec::new(48_000, Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
        let mut buf = AudioBuffer::<i32>::new(517, spec);
        buf.render_reserved(None);
        for c in 0..2 {
            for (i, v) in buf.chan_mut(c).iter_mut().enumerate() {
                *v = (i as i32).wrapping_mul(0x3141_5927).rotate_left(c as u32);
            }
        }
        for encoding in [Encoding::I16, Encoding::I24] {
            let width = encoding.bytes();
            let mut expected = Vec::new();
            for i in 3..517 {
                for c in 0..2 {
                    expected.extend_from_slice(&buf.chan(c)[i].to_le_bytes()[4 - width..]);
                }
            }
            let mut actual = vec![0; expected.len()];
            FlacSource::pack_s32(encoding, 2, &buf, 3, &mut actual);
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn backward_reads_after_eof_match_one_pass_at_packet_boundaries() {
        for (name, frames, stride) in [
            ("ramp-16-stereo.flac", 10_000, 4),
            ("sine-stereo.ogg", 12_000, 8),
            ("sine-stereo.mp3", 13_230, 8),
        ] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/data")
                .join(name);
            let s = describe(&path).unwrap();
            assert_eq!(s.frames as usize, frames);
            let (source, _) = open(&s).unwrap();
            let mut full = vec![0; frames * stride];
            source.read(0, &mut full).unwrap();
            for first in [frames - 1, 997, 1, 7, 511, 512, 513, frames / 2, 0] {
                let mut got = vec![0; stride * 257];
                source.read(first as u64, &mut got).unwrap();
                let n = stride * (frames - first).min(257);
                assert_eq!(
                    got[..n],
                    full[first * stride..first * stride + n],
                    "{name} at {first}"
                );
                assert!(got[n..].iter().all(|&b| b == 0));
            }
        }
    }

    /// A 10,000-frame stereo ramp (left `n`, right `-n`) in 1,024-frame FLAC
    /// blocks, stored after 100 bytes of something else, as in a UFS bank.
    #[test]
    fn flac_decodes_the_frames_asked_for_across_blocks() {
        let flac = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/ramp-16-stereo.flac"
        ))
        .unwrap();
        let mut bank = vec![0xAA; 100];
        bank.extend(&flac);
        let len = Some(flac.len() as u64);
        let (source, fmt) = open(&sample(temp("ramp.ufs", &bank), 100, len, 10_000)).unwrap();
        assert_eq!((fmt.encoding, fmt.channels), (Encoding::I16, 2));
        let mut out = vec![0; 2_000 * 4];
        source.read(1_000, &mut out).unwrap();
        for (i, f) in out.as_chunks::<4>().0.iter().enumerate() {
            let n = 1_000 + i as i16;
            assert_eq!(
                [
                    i16::from_le_bytes([f[0], f[1]]),
                    i16::from_le_bytes([f[2], f[3]])
                ],
                [n, -n]
            );
        }
        // Past the end stays silent.
        source.read(9_990, &mut out).unwrap();
        assert!(out[10 * 4..].iter().all(|&b| b == 0));
    }

    fn ramp_flac_region() -> Region {
        let flac = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/ramp-16-stereo.flac"
        ))
        .unwrap();
        let mut bank = vec![0xAA; 100];
        bank.extend(&flac);
        let path = temp("ramp-seq.ufs", &bank);
        ByteRegion::new(
            Arc::new(File::open(path).unwrap()),
            100,
            flac.len() as u64,
            None,
        )
    }

    /// Checks `out` (16-bit stereo) against the ramp: frame n is [n, -n].
    fn assert_ramp(out: &[u8], first: u64) {
        for (i, f) in out.as_chunks::<4>().0.iter().enumerate() {
            let n = first + i as u64;
            let want = if n < 10_000 {
                [n as i16, -(n as i16)]
            } else {
                [0, 0]
            };
            let got = [
                i16::from_le_bytes([f[0], f[1]]),
                i16::from_le_bytes([f[2], f[3]]),
            ];
            assert_eq!(
                got,
                want,
                "frame {n} (read first={first}, len={})",
                out.len() / 4
            );
        }
    }

    /// The stream workers read a FLAC sample page after page. Each read must
    /// carry on from where the last stopped: the stream is opened (metadata
    /// parsed, decoder built) once, not once per page. Random reads in any
    /// order still decode exactly (the oracle is the ramp itself).
    #[test]
    fn sequential_flac_page_reads_open_the_stream_once() {
        let source = FlacSource::new(ramp_flac_region()).unwrap().0;
        // 1024-frame pages (PAGE_FRAMES), as `store.rs` asks for them.
        let page = 1024u64;
        let mut out = vec![0u8; page as usize * 4];
        let start = std::time::Instant::now();
        let mut reads = 0;
        for k in 0..10_000u64.div_ceil(page) {
            source.read(k * page, &mut out).unwrap();
            assert_ramp(&out, k * page);
            reads += 1;
        }
        let sequential = start.elapsed();
        let opens = source.opens.load(std::sync::atomic::Ordering::Relaxed);
        eprintln!("{reads} sequential page reads: {sequential:?}, {opens} opens");
        assert_eq!(
            opens, 1,
            "{reads} sequential reads opened the stream {opens} times"
        );

        // Odd lengths straddling FLAC blocks, then jumps both ways.
        let mut at = 0u64;
        for len in [1usize, 333, 1024, 7, 2048, 999] {
            let mut out = vec![0u8; len * 4];
            source.read(at, &mut out).unwrap();
            assert_ramp(&out, at);
            at += len as u64;
        }
        for first in [9_000u64, 17, 5_000, 4_999, 0, 9_990, 3_072] {
            source.read(first, &mut out).unwrap();
            assert_ramp(&out, first);
        }
    }

    /// Before/after timing of the same sequential page reads (`--nocapture`
    /// prints it; not asserted, machines differ). A fresh open per read is
    /// what the stream workers did before the decoder was kept.
    #[test]
    fn flac_sequential_read_benchmark() {
        let region = ramp_flac_region();
        let page = 1024u64;
        let mut out = vec![0u8; page as usize * 4];
        let rounds = 20;
        let kept = FlacSource::new(region.clone()).unwrap().0;
        let start = std::time::Instant::now();
        for _ in 0..rounds {
            for k in 0..10_000u64.div_ceil(page) {
                kept.read(k * page, &mut out).unwrap();
            }
        }
        let kept_time = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..rounds {
            for k in 0..10_000u64.div_ceil(page) {
                // A new source per read: open, parse, seek, decode, drop.
                let fresh = FlacSource::new(region.clone()).unwrap().0;
                fresh.read(k * page, &mut out).unwrap();
            }
        }
        let fresh_time = start.elapsed();
        eprintln!(
            "FLAC sequential pages x{rounds}: kept decoder {kept_time:?}, fresh per read {fresh_time:?} ({:.1}x)",
            fresh_time.as_secs_f64() / kept_time.as_secs_f64()
        );
    }

    /// An embedded OGG Vorbis sample (offset inside a bank, as in UFS) decodes
    /// cleanly to f32 stereo, matches its independent 440 Hz / 880 Hz sine oracle,
    /// and returns identical frames on sequential vs random-access reads.
    #[test]
    fn ogg_vorbis_decodes_embedded_stream_and_seeks() {
        let ogg = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.ogg"
        ))
        .unwrap();
        let mut bank = vec![0x55; 128];
        bank.extend(&ogg);
        let path = temp("sine.ufs", &bank);
        let s = sample(path, 128, Some(ogg.len() as u64), 12_000);
        let (ch, frames, rate) = header(&s).expect("OGG header must parse");
        assert_eq!((ch, rate), (2, 48_000));
        assert!(frames >= 11_000, "unexpected OGG frame count {frames}");

        let (source, fmt) = open(&s).expect("OGG source must open");
        assert_eq!((fmt.encoding, fmt.channels), (Encoding::F32, 2));

        // Sequential 1024-frame page reads across the whole file.
        let mut full = vec![0u8; 12_000 * 8];
        let page = 1024usize;
        for start in (0..12_000).step_by(page) {
            let take = (12_000 - start).min(page);
            source
                .read(start as u64, &mut full[start * 8..(start + take) * 8])
                .unwrap();
        }
        // Independent oracle: left is 440 Hz sine (non-trivial RMS, ~440 zero-crossings/s),
        // right is 880 Hz sine (~2x left zero-crossing rate).
        let frames_f32: Vec<[f32; 2]> = full
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| {
                [
                    f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                ]
            })
            .collect();
        let slice = &frames_f32[1000..11_000];
        let rms_l = (slice.iter().map(|f| f[0] * f[0]).sum::<f32>() / slice.len() as f32).sqrt();
        let rms_r = (slice.iter().map(|f| f[1] * f[1]).sum::<f32>() / slice.len() as f32).sqrt();
        assert!(
            rms_l > 0.05 && rms_r > 0.05,
            "silent OGG decode: {rms_l}, {rms_r}"
        );
        let zc_l = slice
            .windows(2)
            .filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0)
            .count();
        let zc_r = slice
            .windows(2)
            .filter(|w| w[0][1] <= 0.0 && w[1][1] > 0.0)
            .count();
        assert!(
            (zc_r as f32 / zc_l.max(1) as f32 - 2.0).abs() < 0.1,
            "expected ~2:1 freq ratio, got zc_l={zc_l}, zc_r={zc_r}"
        );

        // Random-access seeks (backwards and forwards) must match sequential decode.
        for first in [8_000u64, 512, 4_096, 123, 0] {
            let mut chunk = vec![0u8; 512 * 8];
            source.read(first, &mut chunk).unwrap();
            let got: Vec<[f32; 2]> = chunk
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| {
                    [
                        f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                        f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                    ]
                })
                .collect();
            let want = &frames_f32[first as usize..first as usize + 512];
            for (i, (g, w)) in got.iter().zip(want).enumerate() {
                assert!(
                    (g[0] - w[0]).abs() < 1e-4 && (g[1] - w[1]).abs() < 1e-4,
                    "OGG seek mismatch at frame {}: got {g:?}, want {w:?}",
                    first as usize + i
                );
            }
        }
    }

    #[test]
    fn rf64_wav_opens_and_streams_pcm_frames() {
        let mut rf64 = b"RF64\xff\xff\xff\xffWAVE".to_vec();
        rf64.extend(b"ds64");
        rf64.extend(28u32.to_le_bytes());
        rf64.extend(200u64.to_le_bytes());
        rf64.extend(16u64.to_le_bytes());
        rf64.extend(4u64.to_le_bytes());
        rf64.extend(0u32.to_le_bytes());
        rf64.extend(b"fmt \x10\0\0\0");
        rf64.extend(1u16.to_le_bytes());
        rf64.extend(2u16.to_le_bytes());
        rf64.extend(48_000u32.to_le_bytes());
        rf64.extend((48_000u32 * 4).to_le_bytes());
        rf64.extend(4u16.to_le_bytes());
        rf64.extend(16u16.to_le_bytes());
        rf64.extend(b"data\xff\xff\xff\xff");
        let samples: [[i16; 2]; 4] = [[100, -100], [200, -200], [300, -300], [400, -400]];
        for [l, r] in samples {
            rf64.extend(l.to_le_bytes());
            rf64.extend(r.to_le_bytes());
        }
        let path = temp("test.rf64.wav", &rf64);
        let s = sample(path, 0, None, 4);
        let (source, fmt) = open(&s).expect("RF64 WAV must open");
        assert_eq!((fmt.encoding, fmt.channels), (Encoding::I16, 2));
        let mut out = vec![0u8; 16];
        source.read(0, &mut out).unwrap();
        for (i, f) in out.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(
                [
                    i16::from_le_bytes([f[0], f[1]]),
                    i16::from_le_bytes([f[2], f[3]])
                ],
                samples[i]
            );
        }
    }

    /// An ID3v2-tagged MP3 sample embedded at an offset inside a bank decodes
    /// cleanly to f32 stereo, matches its independent 440 Hz / 880 Hz sine oracle,
    /// and returns identical frames on sequential vs random-access seeks.
    #[test]
    fn mp3_decodes_embedded_stream_and_seeks() {
        let mp3 = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.mp3"
        ))
        .unwrap();
        assert_eq!(&mp3[..3], b"ID3", "fixture should include ID3v2 header");
        let mut bank = vec![0x55; 128];
        bank.extend(&mp3);
        let path = temp("sine-mp3.ufs", &bank);
        let s = sample(path, 128, Some(mp3.len() as u64), 12_000);
        let (ch, frames, rate) = header(&s).expect("MP3 header must parse");
        assert_eq!((ch, rate), (2, 44_100));
        assert!(frames >= 11_000, "unexpected MP3 frame count {frames}");

        let (source, fmt) = open(&s).expect("MP3 source must open");
        assert_eq!((fmt.encoding, fmt.channels), (Encoding::F32, 2));

        // Sequential 1024-frame page reads across 12,000 frames.
        let mut full = vec![0u8; 12_000 * 8];
        let page = 1024usize;
        for start in (0..12_000).step_by(page) {
            let take = (12_000 - start).min(page);
            source
                .read(start as u64, &mut full[start * 8..(start + take) * 8])
                .unwrap();
        }
        let frames_f32: Vec<[f32; 2]> = full
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| {
                [
                    f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                ]
            })
            .collect();
        let slice = &frames_f32[1_500..11_000];
        let rms_l = (slice.iter().map(|f| f[0] * f[0]).sum::<f32>() / slice.len() as f32).sqrt();
        let rms_r = (slice.iter().map(|f| f[1] * f[1]).sum::<f32>() / slice.len() as f32).sqrt();
        assert!(
            rms_l > 0.05 && rms_r > 0.05,
            "silent MP3 decode: {rms_l}, {rms_r}"
        );
        let zc_l = slice
            .windows(2)
            .filter(|w| w[0][0] <= 0.0 && w[1][0] > 0.0)
            .count();
        let zc_r = slice
            .windows(2)
            .filter(|w| w[0][1] <= 0.0 && w[1][1] > 0.0)
            .count();
        assert!(
            (zc_r as f32 / zc_l.max(1) as f32 - 2.0).abs() < 0.1,
            "expected ~2:1 freq ratio, got zc_l={zc_l}, zc_r={zc_r}"
        );

        // Random-access seeks (backwards and forwards) must match sequential decode.
        for first in [8_000u64, 512, 4_096, 123, 0] {
            let mut chunk = vec![0u8; 512 * 8];
            source.read(first, &mut chunk).unwrap();
            let got: Vec<[f32; 2]> = chunk
                .as_chunks::<8>()
                .0
                .iter()
                .map(|b| {
                    [
                        f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                        f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                    ]
                })
                .collect();
            let want = &frames_f32[first as usize..first as usize + 512];
            for (i, (g, w)) in got.iter().zip(want).enumerate() {
                assert!(
                    (g[0] - w[0]).abs() < 1e-4 && (g[1] - w[1]).abs() < 1e-4,
                    "MP3 seek mismatch at frame {}: got {g:?}, want {w:?}",
                    first as usize + i
                );
            }
        }

        // Reading past EOF stays silent.
        let mut past = vec![0xAAu8; 256 * 8];
        source.read(frames + 5_000, &mut past).unwrap();
        assert!(past.iter().all(|&b| b == 0));
    }

    /// Short raw CBR MP3 without ID3v2 or Xing/Info (where Symphonia's estimator
    /// returns `None`) plus an optional ID3v1 trailer must still report exact
    /// non-zero frames and decode cleanly.
    #[test]
    fn mp3_raw_short_cbr_without_xing_and_with_id3v1_trailer() {
        let mp3 = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.mp3"
        ))
        .unwrap();
        // Skip ID3v2 tag and the first (Info/Xing) frame to get raw audio frames.
        let id3_size = ((mp3[6] as usize & 0x7F) << 21)
            | ((mp3[7] as usize & 0x7F) << 14)
            | ((mp3[8] as usize & 0x7F) << 7)
            | (mp3[9] as usize & 0x7F);
        let first_frame = 10 + id3_size;
        let first_hdr = parse_mp3_header(u32::from_be_bytes([
            mp3[first_frame],
            mp3[first_frame + 1],
            mp3[first_frame + 2],
            mp3[first_frame + 3],
        ]))
        .expect("fixture first frame");
        let second_frame = first_frame + first_hdr.frame_bytes;
        // Take exactly 4 audio frames (~1.6 KB, well below Symphonia's 16-frame / 16 KiB estimator).
        let mut cursor = second_frame;
        for _ in 0..4 {
            let hdr = parse_mp3_header(u32::from_be_bytes([
                mp3[cursor],
                mp3[cursor + 1],
                mp3[cursor + 2],
                mp3[cursor + 3],
            ]))
            .expect("audio frame");
            cursor += hdr.frame_bytes;
        }
        let mut raw_cbr = mp3[second_frame..cursor].to_vec();
        let mut id3v1 = vec![0u8; 128];
        id3v1[..3].copy_from_slice(b"TAG");
        raw_cbr.extend(id3v1);

        let path = temp("short-raw-cbr.mp3", &raw_cbr);
        let desc = describe(&path).expect("short raw CBR MP3 must describe");
        assert_eq!(
            (desc.channels, desc.rate, desc.frames),
            (2, 44_100, 4 * 1152)
        );
        let (rate, pcm) = decode(&desc, 16_384).expect("short raw CBR MP3 must decode");
        assert_eq!(rate, 44_100);
        assert_eq!(pcm.len(), 4 * 1152);
        let peak = pcm
            .iter()
            .fold(0.0f32, |m, &[l, r]| m.max(l.abs()).max(r.abs()));
        assert!(
            peak > 0.05,
            "decoded short CBR MP3 should be audible, peak={peak}"
        );
    }

    #[test]
    fn corrupt_mp3_claiming_huge_xing_frames_returns_error_without_oom() {
        let mut mp3 = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.mp3"
        ))
        .unwrap();
        let tag_pos = mp3
            .windows(4)
            .position(|w| w == b"Info" || w == b"Xing")
            .expect("fixture has Xing/Info tag");
        // Ensure frames flag (bit 0) is set and patch frame count to u32::MAX (~4.9e12 samples).
        mp3[tag_pos + 7] |= 0x01;
        mp3[tag_pos + 8..tag_pos + 12].copy_from_slice(&u32::MAX.to_be_bytes());
        let path = temp("hostile-xing.mp3", &mp3);
        let err = describe(&path).expect_err("corrupt MP3 claiming huge frames must return Err");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    /// Reproduces Symphonia 0.5.5's `mpa: invalid main_data offset` quirk when a
    /// trailing MPEG-1 stereo frame ends with a 0-bit final granule channel right at
    /// `main_data.len() * 8` (observed on VCSL `Gong 2/hit_full2_loudest_ST.mp3` & `scrape1.mp3`):
    /// preceding frames must decode audibly and the affected frame conceals cleanly as silence.
    #[test]
    fn mp3_conceals_single_packet_decode_error_without_dropping_sample() {
        let mp3 = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.mp3"
        ))
        .unwrap();
        let id3_size = ((mp3[6] as usize & 0x7F) << 21)
            | ((mp3[7] as usize & 0x7F) << 14)
            | ((mp3[8] as usize & 0x7F) << 7)
            | (mp3[9] as usize & 0x7F);
        let first_frame = 10 + id3_size;
        let first_hdr = parse_mp3_header(u32::from_be_bytes([
            mp3[first_frame],
            mp3[first_frame + 1],
            mp3[first_frame + 2],
            mp3[first_frame + 3],
        ]))
        .expect("fixture first frame");
        let audio_start = first_frame + first_hdr.frame_bytes;
        // Take 4 valid audio frames, then append a synthetic MPEG-1 stereo frame at
        // the same rate/bitrate whose side info sums part2_3_length to exact main_data
        // bit length with 0 bits left for gr1/ch1 (triggers `mpa: invalid main_data offset`).
        let mut cursor = audio_start;
        for _ in 0..4 {
            let hdr = parse_mp3_header(u32::from_be_bytes([
                mp3[cursor],
                mp3[cursor + 1],
                mp3[cursor + 2],
                mp3[cursor + 3],
            ]))
            .expect("audio frame");
            cursor += hdr.frame_bytes;
        }
        let mut bytes = mp3[audio_start..cursor].to_vec();
        // Build a matching 128 kbps 44.1 kHz MPEG-1 Layer III stereo frame (417 bytes,
        // 381 main_data bytes = 3048 bits): p23 = [1524, 1524, 0, 0] -> gr1/ch0 starts at 3048.
        let hdr_word: u32 = 0xFFFB_9000; // MPEG-1 L3, no CRC, 128 kbps, 44.1 kHz, no pad, stereo
        let bad_hdr = parse_mp3_header(hdr_word).expect("valid header");
        let mut bad_frame = vec![0u8; bad_hdr.frame_bytes];
        bad_frame[..4].copy_from_slice(&hdr_word.to_be_bytes());
        // Pack 32-byte side info: 20 header bits (all 0), then 4x59-bit granule-channels
        // with part2_3_length (top 12 bits of each 59-bit block) = [1524, 1524, 0, 0].
        let mut side = 0u128;
        let mut side_hi = 0u128;
        let set_bits = |hi: &mut u128, lo: &mut u128, bit_off: usize, width: usize, val: u32| {
            for b in 0..width {
                let bit = (val >> (width - 1 - b)) & 1;
                if bit != 0 {
                    let pos = bit_off + b;
                    if pos < 128 {
                        *hi |= 1u128 << (127 - pos);
                    } else {
                        *lo |= 1u128 << (255 - pos);
                    }
                }
            }
        };
        set_bits(&mut side_hi, &mut side, 20, 12, 1524);
        set_bits(&mut side_hi, &mut side, 20 + 59, 12, 1524);
        bad_frame[4..20].copy_from_slice(&side_hi.to_be_bytes());
        bad_frame[20..36].copy_from_slice(&side.to_be_bytes());
        bytes.extend(&bad_frame);

        let path = temp("trailing-zero-part23.mp3", &bytes);
        let desc = describe(&path).expect("MP3 must describe");
        assert_eq!(desc.frames, 5 * 1152);
        let (rate, pcm) = decode(&desc, 16_384).expect("single-packet DecodeError must conceal");
        assert_eq!(rate, 44_100);
        assert_eq!(pcm.len(), 5 * 1152);
        let head_peak = pcm[..4 * 1152]
            .iter()
            .fold(0.0f32, |m, &[l, r]| m.max(l.abs()).max(r.abs()));
        assert!(
            head_peak > 0.05,
            "valid frames before concealed packet must stay audible: {head_peak}"
        );
        let tail_peak = pcm[4 * 1152..]
            .iter()
            .fold(0.0f32, |m, &[l, r]| m.max(l.abs()).max(r.abs()));
        assert_eq!(
            tail_peak, 0.0,
            "concealed frame must be zero-filled silence"
        );
    }

    #[test]
    fn flac_seek_failure_falls_back_to_sequential_decode_and_errors_past_cap() {
        let mut flac = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/ramp-16-stereo.flac"
        ))
        .unwrap();
        // Zero out STREAMINFO total_samples (36-bit field across bytes 21..26:
        // low 4 bits of byte 21 + bytes 22..25) so Symphonia's FlacReader::seek
        // fails with SeekError::Unseekable while the stream remains valid FLAC.
        flac[21] &= 0xF0;
        flac[22..26].fill(0);
        let path = temp("unseekable-ramp.flac", &flac);
        let region = ByteRegion::new(
            Arc::new(File::open(&path).unwrap()),
            0,
            flac.len() as u64,
            None,
        );
        let (source, rate, frames) = FlacSource::new(region).unwrap();
        assert_eq!(rate, 44_100);
        assert_eq!(frames, 0, "STREAMINFO total_samples was zeroed");

        // Random jump forces SeekMode::Accurate -> fails -> bounded sequential decode fallback
        // must recover the exact ramp instead of silently returning zeros.
        let mut out = vec![0u8; 512 * 4];
        source.read(5_000, &mut out).unwrap();
        assert_ramp(&out, 5_000);
        // Backward jump also recovers exact audio via fresh cursor + sequential discard.
        source.read(1_234, &mut out).unwrap();
        assert_ramp(&out, 1_234);

        // Seeking beyond the bounded sequential cap on an unseekable stream must surface Err
        // instead of silently zero-filling.
        let err = source
            .read(MAX_SEQUENTIAL_SEEK_FALLBACK_FRAMES + 1024, &mut out)
            .expect_err("unbounded failed seek must return Err, not silent Ok(())");
        assert!(
            matches!(
                err.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof
            ),
            "unexpected seek error kind: {err:?}"
        );
    }

    #[test]
    fn ogg_seek_failure_falls_back_or_surfaces_error_instead_of_silent_zeros() {
        let ogg = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/sine-stereo.ogg"
        ))
        .unwrap();
        let path = temp("seek-fallback-sine.ogg", &ogg);
        let region = ByteRegion::new(
            Arc::new(File::open(&path).unwrap()),
            0,
            ogg.len() as u64,
            None,
        );
        let (mut source, _rate, frames) = OggSource::new(region).unwrap();
        assert!(frames > 0);
        // Past EOF on a known-length Ogg still returns zero-filled Ok(()).
        let mut past = vec![0xAAu8; 128 * 8];
        source.read(frames + 50_000, &mut past).unwrap();
        assert!(past.iter().all(|&b| b == 0));

        // On a stream with unknown total frames (frames == 0), a seek past the
        // sequential fallback cap must surface Err rather than silent zeros.
        source.frames = 0;
        let mut out = vec![0u8; 128 * 8];
        let err = source
            .read(MAX_SEQUENTIAL_SEEK_FALLBACK_FRAMES + 1024, &mut out)
            .expect_err("unbounded failed Ogg seek must return Err, not silent Ok(())");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
