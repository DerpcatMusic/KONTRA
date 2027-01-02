//! Sample store: preloads, streaming and the I/O thread (05-STREAM.md).
//!
//! One mechanism serves both: a sample is cut into [`PAGE_FRAMES`]-frame pages.
//! The preload law pins pages at load; every other page streams through one
//! shared cache. The audio thread reads lock-free and never waits: a page not in
//! memory plays as silence and is counted, so a voice keeps its timeline (rule 4).

mod cache;
mod codec;
mod file;
mod fmt;
mod probe;
mod sample;
#[cfg(target_arch = "x86_64")]
mod sample_simd;
mod sniff;
mod source;
mod store;
mod ttpw;

pub use codec::{
    ByteRegion, ByteRegionReader, ByteTransform, OpenedSample, SampleCodec, SampleCodecRegistry,
    register_codec,
};
pub use file::{Files, decode, describe, header, open};
pub use fmt::{Encoding, MAX_CHANNELS, Mix, SampleFmt};
pub use probe::fast_storage;
pub use sample::{Decoded, PAGE_FRAMES, Read, Sample, SampleId};
pub use source::{BLOCK_FRAMES, BlockDecoder, BlockScale, MemSource, Packing, Source};
pub use store::{
    BlobKey, Heads, LoadObserver, LoadRequest, MAX_PAGES, Store, StoreConfig, StreamClient,
    StreamStats, pinned_bytes_read,
};
