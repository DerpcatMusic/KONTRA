#![allow(clippy::single_range_in_vec_init)] // pin lists of one window

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use kontra_stream::{
    BlobKey, Encoding, LoadRequest, MAX_CHANNELS, MemSource, PAGE_FRAMES, SampleFmt, Source, Store,
    StoreConfig,
};

const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::I16,
    channels: 1,
};

/// A mono ramp whose frame n holds n (mod 32768), so any read can be checked by position.
fn ramp(frames: u64) -> (BlobKey, Arc<MemSource>) {
    let bytes = (0..frames)
        .flat_map(|n| ((n % 32_768) as i16).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "ramp".into(),
        offset: frames,
        fmt: FMT,
    };
    (key, Arc::new(MemSource::new(FMT, bytes)))
}

fn value(frame: u64) -> f32 {
    (frame % 32_768) as f32 / 32_768.0
}

fn eventually(mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

#[test]
fn a_pinned_head_plays_at_once_and_the_rest_is_silent_but_keeps_time() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let (key, source) = ramp(4 * PAGE_FRAMES);
    let sample = store
        .load(&key, source, 4 * PAGE_FRAMES, &[0..PAGE_FRAMES])
        .unwrap();

    let mut out = vec![[1.0; 2]; 2 * PAGE_FRAMES as usize];
    let read = sample.read(&client, 0, &mut out);
    assert_eq!(read.missing, PAGE_FRAMES as u32);
    for (n, frame) in out.iter().enumerate().take(PAGE_FRAMES as usize) {
        assert_eq!(frame[0], value(n as u64));
    }
    assert!(out[PAGE_FRAMES as usize..].iter().all(|f| *f == [0.0; 2]));
}

#[test]
fn a_prefetched_page_becomes_resident_and_reads_exactly() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let (key, source) = ramp(8 * PAGE_FRAMES);
    let sample = store.load(&key, source, 8 * PAGE_FRAMES, &[]).unwrap();

    let first = 5 * PAGE_FRAMES + 100;
    sample.prefetch(&client, first, 300, 0, 1.0, false);
    let mut out = vec![[0.0; 2]; 300];
    assert!(eventually(
        || sample.read(&client, first, &mut out).missing == 0
    ));
    for (n, frame) in out.iter().enumerate() {
        assert_eq!(frame[0], value(first + n as u64));
    }
}

#[test]
fn a_run_of_requested_pages_lands_page_by_page() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let (key, source) = ramp(8 * PAGE_FRAMES + 77);
    let sample = store.load(&key, source, 8 * PAGE_FRAMES + 77, &[]).unwrap();

    // Pages 2..=8 (the last one short) asked for at once: served in one read.
    let first = 2 * PAGE_FRAMES;
    let frames = 6 * PAGE_FRAMES + 77;
    sample.prefetch(&client, first, frames, 0, 1.0, false);
    let mut out = vec![[0.0; 2]; frames as usize];
    assert!(eventually(
        || sample.read(&client, first, &mut out).missing == 0
    ));
    for (n, frame) in out.iter().enumerate() {
        assert_eq!(frame[0], value(first + n as u64), "frame {n}");
    }
}

#[test]
fn reads_past_the_end_are_silence_not_missing() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let (key, source) = ramp(100);
    let sample = store.load(&key, source, 100, &[0..100]).unwrap();
    let mut out = vec![[1.0; 2]; 200];
    assert_eq!(sample.read(&client, 0, &mut out).missing, 0);
    assert_eq!(out[99][0], value(99));
    assert!(out[100..].iter().all(|f| *f == [0.0; 2]));
}

#[test]
fn a_small_cache_evicts_and_reloads_without_wrong_audio() {
    // Two slots for a ten-page sample: every page is evicted and read again.
    let config = StoreConfig {
        cache_bytes: 2 * PAGE_FRAMES as usize * 8,
        ..StoreConfig::DEFAULT
    };
    let mut store = Store::new(config).unwrap();
    let client = store.client();
    let (key, source) = ramp(10 * PAGE_FRAMES);
    let sample = store.load(&key, source, 10 * PAGE_FRAMES, &[]).unwrap();
    let mut out = vec![[0.0; 2]; PAGE_FRAMES as usize];
    for round in 0..3 {
        for page in 0..10 {
            let first = page * PAGE_FRAMES;
            sample.prefetch(&client, first, PAGE_FRAMES, 0, 1.0, false);
            assert!(
                eventually(|| sample.read(&client, first, &mut out).missing == 0),
                "round {round} page {page}"
            );
            assert_eq!(out[7][0], value(first + 7));
        }
    }
    assert!(client.stats().pages_read >= 30);
}

struct Counting(MemSource, AtomicUsize);

impl Source for Counting {
    fn read(&self, first: u64, out: &mut [u8]) -> std::io::Result<()> {
        self.1.fetch_add(1, Ordering::Relaxed);
        self.0.read(first, out)
    }
}

#[test]
fn two_loads_of_one_blob_share_pinned_pages() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let bytes = (0..2 * PAGE_FRAMES)
        .flat_map(|n| (n as i16).to_le_bytes())
        .collect();
    let source = Arc::new(Counting(MemSource::new(FMT, bytes), AtomicUsize::new(0)));
    let key = BlobKey {
        file: "shared".into(),
        offset: 0,
        fmt: FMT,
    };
    let a = store
        .load(&key, source.clone(), 2 * PAGE_FRAMES, &[0..PAGE_FRAMES])
        .unwrap();
    let b = store
        .load(&key, source.clone(), 2 * PAGE_FRAMES, &[0..2 * PAGE_FRAMES])
        .unwrap();
    // The second load reads only the page the first did not pin.
    assert_eq!(source.1.load(Ordering::Relaxed), 2);
    let client = store.client();
    let mut out = vec![[0.0; 2]; 10];
    assert_eq!(b.read(&client, PAGE_FRAMES, &mut out).missing, 0);
    assert_eq!(out[9][0], value(PAGE_FRAMES + 9));
    drop(a);
}

/// Two zones of one load naming the same sample (Areia's pads: 640 zones,
/// 320 samples) read it once and hold one copy, its windows merged.
#[test]
fn one_sample_twice_in_a_load_is_read_and_held_once() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let bytes = (0..2 * PAGE_FRAMES)
        .flat_map(|n| (n as i16).to_le_bytes())
        .collect();
    let source = Arc::new(Counting(MemSource::new(FMT, bytes), AtomicUsize::new(0)));
    let key = BlobKey {
        file: "twice".into(),
        offset: 0,
        fmt: FMT,
    };
    let request = |pin| kontra_stream::LoadRequest {
        key: key.clone(),
        source: source.clone(),
        frames: 2 * PAGE_FRAMES,
        pin: vec![pin],
    };
    let loaded = store.load_many(vec![
        request(0..PAGE_FRAMES),
        request(PAGE_FRAMES..2 * PAGE_FRAMES),
    ]);
    let [Ok(a), Ok(b)] = &loaded[..] else {
        panic!("load failed")
    };
    assert!(Arc::ptr_eq(a, b));
    // One read of both pages, both resident for either zone.
    assert_eq!(source.1.load(Ordering::Relaxed), 1);
    let client = store.client();
    let mut out = vec![[0.0; 2]; 10];
    assert_eq!(a.read(&client, PAGE_FRAMES, &mut out).missing, 0);
}

#[test]
fn an_unsupported_layout_is_refused_at_load() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let fmt = SampleFmt {
        encoding: Encoding::I16,
        channels: 17,
    };
    let key = BlobKey {
        file: "f".into(),
        offset: 0,
        fmt,
    };
    let source = Arc::new(MemSource::new(fmt, vec![0; 80]));
    assert!(store.load(&key, source, 10, &[]).is_err());
}

#[test]
fn a_six_channel_sample_pins_and_streams_through_its_mix() {
    let fmt = SampleFmt {
        encoding: Encoding::I16,
        channels: 6,
    };
    // Channel c of frame n holds n + c, so the mix's picks can be checked.
    let frames = 4 * PAGE_FRAMES;
    let bytes = (0..frames)
        .flat_map(|n| (0..6).flat_map(move |c| (((n + c) % 32_768) as i16).to_le_bytes()))
        .collect();
    let key = BlobKey {
        file: "six".into(),
        offset: 0,
        fmt,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let source = Arc::new(MemSource::new(fmt, bytes));
    let sample = store.load(&key, source, frames, &[0..PAGE_FRAMES]).unwrap();
    let mut mix = [[0.0; 2]; MAX_CHANNELS];
    mix[5] = [1.0, 0.0];
    mix[2] = [0.0, 1.0];
    let mut out = vec![[0.0; 2]; PAGE_FRAMES as usize];
    assert_eq!(
        sample.read_mixed(&client, 0, &mut out, Some(&mix)).missing,
        0
    );
    assert_eq!(out[7], [value(12), value(9)]);
    let late = 3 * PAGE_FRAMES;
    assert!(eventually(|| {
        sample.prefetch(&client, late, PAGE_FRAMES, 0, 1.0, false);
        sample
            .read_mixed(&client, late, &mut out, Some(&mix))
            .missing
            == 0
    }));
    assert_eq!(out[7], [value(late + 12), value(late + 9)]);
}

#[test]
fn a_registered_block_codec_stays_compressed_and_plays_exactly() {
    use kontra_stream::{
        BLOCK_FRAMES, BlockDecoder, BlockScale, ByteRegion, OpenedSample, Packing, SampleCodec,
        Source,
    };
    use std::io;

    const MAGIC: &[u8; 4] = b"KBLK";

    struct MockBlockDecoder;
    impl BlockDecoder for MockBlockDecoder {
        fn decode_block(
            &self,
            encoded: &[u8],
            _block_index: usize,
            out: &mut [[i32; BLOCK_FRAMES]; 2],
        ) -> Option<usize> {
            // Simple 2-byte compressed block format: `[frames_lo, frames_hi, base_l, base_r]`
            // representing a constant stereo block of `frames` samples.
            let frames = u16::from_le_bytes([*encoded.first()?, *encoded.get(1)?]) as usize;
            let l = i16::from_le_bytes([*encoded.get(2)?, *encoded.get(3)?]) as i32;
            let r = i16::from_le_bytes([*encoded.get(4)?, *encoded.get(5)?]) as i32;
            let n = frames.min(BLOCK_FRAMES);
            for i in 0..n {
                out[0][i] = l + i as i32;
                out[1][i] = r - i as i32;
            }
            Some(n)
        }
    }

    struct MockBlockSource {
        region: ByteRegion,
        blocks: usize,
        packing: Packing,
    }

    impl Source for MockBlockSource {
        fn read(&self, first: u64, out: &mut [u8]) -> io::Result<()> {
            out.fill(0);
            let _ = first;
            Ok(())
        }
        fn packing(&self) -> Option<&Packing> {
            Some(&self.packing)
        }
        fn block_bytes(&self, blocks: std::ops::Range<usize>) -> Option<u64> {
            Some((blocks.len() * 6) as u64)
        }
        fn read_blocks(&self, blocks: std::ops::Range<usize>) -> io::Result<(Vec<u8>, Vec<u32>)> {
            let start = blocks.start.min(self.blocks);
            let end = blocks.end.min(self.blocks);
            let mut bytes = vec![0u8; (end - start) * 6];
            self.region.read_at(8 + (start * 6) as u64, &mut bytes)?;
            let starts: Vec<u32> = (0..=(end - start)).map(|i| (i * 6) as u32).collect();
            Ok((bytes, starts))
        }
    }

    struct MockCodec;
    impl SampleCodec for MockCodec {
        fn id(&self) -> &'static str {
            "mock-kblk"
        }
        fn matches(&self, head: &[u8]) -> bool {
            head.get(..4) == Some(MAGIC.as_slice())
        }
        fn open(&self, region: ByteRegion) -> io::Result<OpenedSample> {
            let mut hdr = [0u8; 8];
            region.read_at(0, &mut hdr)?;
            let frames = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
            let blocks = frames.div_ceil(BLOCK_FRAMES as u64) as usize;
            let source = MockBlockSource {
                region,
                blocks,
                packing: Packing {
                    decoder: Arc::new(MockBlockDecoder),
                    scale: BlockScale::I16,
                },
            };
            Ok(OpenedSample {
                source: Arc::new(source),
                fmt: SampleFmt {
                    encoding: Encoding::I16,
                    channels: 2,
                },
                rate: 48_000,
                frames,
            })
        }
    }

    kontra_stream::register_codec(Arc::new(MockCodec));

    let frames = 1500u64;
    let blocks = frames.div_ceil(BLOCK_FRAMES as u64) as usize;
    let mut data = Vec::new();
    data.extend_from_slice(MAGIC);
    data.extend_from_slice(&(frames as u32).to_le_bytes());
    for b in 0..blocks {
        let len = (frames - (b * BLOCK_FRAMES) as u64).min(BLOCK_FRAMES as u64) as u16;
        let base_l = ((b as i16) + 1) * 1000;
        let base_r = -((b as i16) + 1) * 1000;
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(&base_l.to_le_bytes());
        data.extend_from_slice(&base_r.to_le_bytes());
    }
    let path =
        std::env::temp_dir().join(format!("kontra-stream-codec-{}.kblk", std::process::id()));
    std::fs::write(&path, &data).unwrap();
    let sample = kontra_ir::Sample {
        name: "kblk".into(),
        file: path.clone(),
        offset: 0,
        len: None,
        channels: 2,
        frames,
        rate: 48_000,
        keystream: None,
        raw: None,
    };
    let (source, fmt) = kontra_stream::open(&sample).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let key = BlobKey {
        file: "kblk".into(),
        offset: 0,
        fmt,
    };
    let loaded = store.load(&key, source, frames, &[0..frames]).unwrap();
    // Held compressed: far smaller than raw 16-bit stereo PCM (6000 bytes).
    assert!(store.pinned_bytes() < 512, "{}", store.pinned_bytes());
    let client = store.client();
    let mut out = vec![[9.0; 2]; 10];
    assert_eq!(loaded.read(&client, 510, &mut out).missing, 0);
    // Frame 510 is index 510 of block 0 (base_l=1000, base_r=-1000).
    assert_eq!(out[0], [1510.0 / 32_768.0, -1510.0 / 32_768.0]);
    // Frame 512 is index 0 of block 1 (base_l=2000, base_r=-2000).
    assert_eq!(out[2], [2000.0 / 32_768.0, -2000.0 / 32_768.0]);
    let _ = std::fs::remove_file(path);
}

/// A container's samples read through one handle on its file: the file is
/// opened once per load, not once per sample.
#[test]
#[cfg(target_os = "linux")]
fn the_samples_of_one_file_open_it_once() {
    let frames = 1000u64;
    let pcm_bytes: Vec<u8> = (0..frames as i16)
        .flat_map(|n| [n.to_le_bytes(), (-n).to_le_bytes()].concat())
        .collect();
    let mut one = b"RIFF".to_vec();
    one.extend_from_slice(&((36 + pcm_bytes.len()) as u32).to_le_bytes());
    one.extend_from_slice(b"WAVEfmt ");
    one.extend_from_slice(&16u32.to_le_bytes());
    one.extend_from_slice(&1u16.to_le_bytes()); // PCM
    one.extend_from_slice(&2u16.to_le_bytes()); // stereo
    one.extend_from_slice(&48_000u32.to_le_bytes());
    one.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    one.extend_from_slice(&4u16.to_le_bytes());
    one.extend_from_slice(&16u16.to_le_bytes());
    one.extend_from_slice(b"data");
    one.extend_from_slice(&(pcm_bytes.len() as u32).to_le_bytes());
    one.extend_from_slice(&pcm_bytes);

    let path = std::env::temp_dir().join(format!("kontra-monolith-{}.bin", std::process::id()));
    std::fs::write(&path, [one.as_slice(), one.as_slice()].concat()).unwrap();
    let at = |offset: u64| kontra_ir::Sample {
        name: format!("at {offset}"),
        file: path.clone(),
        offset,
        len: Some(one.len() as u64),
        channels: 2,
        frames,
        rate: 48_000,
        keystream: None,
        raw: None,
    };
    let handles = || {
        (std::fs::read_dir("/proc/self/fd").unwrap().flatten())
            .filter(|fd| std::fs::read_link(fd.path()).is_ok_and(|p| p == path))
            .count()
    };
    let files = kontra_stream::Files::new([path.as_path()]);
    let opened = [at(0), at(one.len() as u64)].map(|s| files.open(&s).unwrap());
    drop(files);
    assert_eq!(handles(), 1);
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (n, (source, fmt)) in opened.into_iter().enumerate() {
        let key = BlobKey {
            file: format!("monolith {n}").into(),
            offset: 0,
            fmt,
        };
        let loaded = store.load(&key, source, frames, &[0..frames]).unwrap();
        let mut out = vec![[0.0; 2]; 4];
        loaded.read(&store.client(), 500, &mut out);
        assert_eq!(out[1][0], -out[1][1], "sample {n} reads its own bytes");
        assert!(out[1][0] > 0.0);
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn load_progress_counts_pinned_bytes_for_new_and_reused_pages() {
    use std::sync::atomic::{AtomicU64, Ordering};
    #[derive(Default)]
    struct AtomicObserver {
        total: AtomicU64,
        done: AtomicU64,
    }
    impl kontra_stream::LoadObserver for AtomicObserver {
        fn begin(&self) {
            self.total.store(0, Ordering::Relaxed);
            self.done.store(0, Ordering::Relaxed);
        }
        fn sample_total(&self, bytes: u64) {
            self.total.store(bytes, Ordering::Relaxed);
        }
        fn samples(&self, bytes: u64) {
            self.done.fetch_add(bytes, Ordering::Relaxed);
        }
    }
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let progress = Arc::new(AtomicObserver::default());
    store.set_progress(Arc::clone(&progress) as Arc<dyn kontra_stream::LoadObserver>);
    let (key, source) = ramp(2 * PAGE_FRAMES);
    kontra_stream::LoadObserver::begin(progress.as_ref());
    let first = store
        .load(&key, source.clone(), 2 * PAGE_FRAMES, &[0..2 * PAGE_FRAMES])
        .unwrap();
    let loaded = progress.done.load(Ordering::Relaxed);
    assert_eq!(loaded, store.pinned_bytes());
    assert_eq!(progress.total.load(Ordering::Relaxed), loaded);
    kontra_stream::LoadObserver::begin(progress.as_ref());
    let second = store
        .load(&key, source, 2 * PAGE_FRAMES, &[0..2 * PAGE_FRAMES])
        .unwrap();
    assert_eq!(progress.done.load(Ordering::Relaxed), loaded);
    drop((first, second));
}

#[test]
fn a_deferred_head_is_silent_until_its_heads_load_then_reads_exactly() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let (key, source) = ramp(4 * PAGE_FRAMES);
    store.defer_heads(true);
    let sample = store
        .load(&key, source, 4 * PAGE_FRAMES, &[0..PAGE_FRAMES])
        .unwrap();
    assert!(!sample.is_pinned(0));
    let heads = store.take_heads().unwrap();
    heads.load(2);
    assert!(sample.is_pinned(0));
    let mut out = vec![[0.0; 2]; 64];
    assert_eq!(sample.read(&client, 10, &mut out).missing, 0);
    assert_eq!(out[0][0], value(10));
}

#[test]
fn load_many_now_reads_its_heads_even_when_the_store_defers_them() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (key, source) = ramp(4 * PAGE_FRAMES);
    store.defer_heads(true);
    let request = LoadRequest {
        key,
        source,
        frames: 4 * PAGE_FRAMES,
        pin: vec![0..PAGE_FRAMES],
    };
    let sample = store.load_many_now(vec![request]).remove(0).unwrap();
    assert!(sample.is_pinned(0));
    assert!(store.take_heads().is_none());
}

#[test]
fn heads_read_for_a_deferred_load_are_shared_with_the_next_load_of_the_blob() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (key, source) = ramp(4 * PAGE_FRAMES);
    store.defer_heads(true);
    let first = store
        .load(&key, source, 4 * PAGE_FRAMES, &[0..PAGE_FRAMES])
        .unwrap();
    assert_eq!(store.pinned_bytes(), 0);
    store.take_heads().unwrap().load(2);
    assert!(store.pinned_bytes() > 0);
    // A second instance of the instrument: its head is the first's, nothing to read.
    let (_, source) = ramp(4 * PAGE_FRAMES);
    let second = store
        .load(&key, source, 4 * PAGE_FRAMES, &[0..PAGE_FRAMES])
        .unwrap();
    assert!(second.is_pinned(0));
    assert!(store.take_heads().is_none());
    drop((first, second));
}

#[test]
fn stores_that_share_pages_in_the_process_pin_one_copy_of_an_instrument() {
    let (mut a, mut b) = (
        Store::new(StoreConfig::DEFAULT).unwrap(),
        Store::new(StoreConfig::DEFAULT).unwrap(),
    );
    a.share_pages_in_process();
    b.share_pages_in_process();
    let (key, source) = ramp(4 * PAGE_FRAMES);
    let first = a
        .load(&key, source, 4 * PAGE_FRAMES, &[0..PAGE_FRAMES])
        .unwrap();
    let (_, source) = ramp(4 * PAGE_FRAMES);
    let second = b
        .load(&key, source, 4 * PAGE_FRAMES, &[0..PAGE_FRAMES])
        .unwrap();
    assert!(second.is_pinned(0));
    assert_eq!(b.client().stats().bytes_read, 0);
    drop((first, second));
}

/// A sample a loader handle loads streams through the owner's I/O thread,
/// and dropping the handle leaves that thread serving.
#[test]
fn a_loader_handle_loads_into_the_store_and_its_drop_keeps_the_io_thread() {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let (key, source) = ramp(8 * PAGE_FRAMES);
    let mut loader = store.loader();
    let sample = loader.load(&key, source, 8 * PAGE_FRAMES, &[]).unwrap();
    drop(loader);
    let first = 5 * PAGE_FRAMES + 100;
    sample.prefetch(&client, first, 300, 0, 1.0, false);
    let mut out = vec![[0.0; 2]; 300];
    assert!(eventually(
        || sample.read(&client, first, &mut out).missing == 0
    ));
    assert_eq!(out[0][0], value(first));
}

/// A request wakes the I/O thread at once: an idle scheduler must not sleep
/// out a timer before serving a page the audio thread asked for. The median
/// time from `prefetch` to resident (a memory source, so no disk) stays far
/// below a 1 ms polling period.
#[test]
fn a_request_wakes_the_idle_io_thread_at_once() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let pages = 96u64;
    let (key, source) = ramp(pages * PAGE_FRAMES);
    let sample = store.load(&key, source, pages * PAGE_FRAMES, &[]).unwrap();
    let mut out = vec![[0.0; 2]; 16];
    let mut waits = Vec::new();
    for page in 0..pages {
        let first = page * PAGE_FRAMES;
        // Let the I/O thread go idle again.
        std::thread::sleep(Duration::from_millis(3));
        let start = Instant::now();
        sample.prefetch(&client, first, 16, 0, 1.0, false);
        let mut spins = 0u64;
        while sample.read(&client, first, &mut out).missing != 0 {
            spins += 1;
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "page {page} never landed"
            );
            if spins < 16 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
        let _ = spins;
        waits.push(start.elapsed());
    }
    waits.sort();
    let median = waits[waits.len() / 2];
    eprintln!(
        "prefetch->resident: median {median:?}, p90 {:?}, max {:?}",
        waits[waits.len() * 9 / 10],
        waits[waits.len() - 1]
    );
    // Still 6x below the 3ms idle sleep, proving instant thread wake while
    // tolerating shared cloud-VM scheduler jitter (~155us observed on GH runners).
    assert!(
        median < Duration::from_micros(500),
        "median wake latency {median:?}"
    );
}

#[test]
fn a_short_view_cannot_truncate_a_longer_views_pinned_head() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let client = store.client();
    let (key, source) = ramp(PAGE_FRAMES + 1);
    let mut held = Vec::new();
    for frames in [PAGE_FRAMES - 1, PAGE_FRAMES, PAGE_FRAMES + 1] {
        let sample = store
            .load(&key, source.clone(), frames, &[0..PAGE_FRAMES])
            .unwrap();
        sample.prefetch(&client, PAGE_FRAMES, 1, 0, 1.0, false);
        assert!(client.settle(Duration::from_secs(5)));
        let mut out = [[0.; 2]; 3];
        assert_eq!(sample.read(&client, PAGE_FRAMES - 2, &mut out).missing, 0);
        for (i, got) in out.into_iter().enumerate() {
            let at = PAGE_FRAMES - 2 + i as u64;
            assert_eq!(got, [if at < frames { value(at) } else { 0. }; 2]);
        }
        held.push(sample);
    }
}
