//! The picture types the views draw: decoded RGBA8 pixels backed by MORF 2's
//! [`morf::Image`], and library fonts with bytes kept for glyph metrics.

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

/// Straight (not premultiplied) RGBA8 pixels, row by row, backed by a shared
/// [`morf::Image`] handle for zero-copy rendering in MORF 2.
#[derive(Clone, Debug)]
pub struct Image {
    id: u64,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    morf: morf::Image,
}

impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width && self.height == other.height && self.rgba == other.rgba
    }
}

impl Image {
    /// `None` when `rgba` is not `width × height` pixels or the image is empty.
    #[must_use]
    pub fn rgba(width: u32, height: u32, rgba: impl Into<Vec<u8>>) -> Option<Self> {
        let rgba: Vec<u8> = rgba.into();
        let want = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if want == 0 || rgba.len() != want {
            return None;
        }
        let shared: Arc<[u8]> = Arc::from(rgba.as_slice());
        let morf = morf::Image::from_rgba(width, height, rgba).ok()?;
        Some(Self {
            id: NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            rgba: shared,
            morf,
        })
    }

    /// Monotonic process-unique identity of this decoded image (ABA-free memo key).
    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }

    /// Cheap clone of the underlying MORF 2 [`morf::Image`] handle.
    #[must_use]
    pub fn morf(&self) -> morf::Image {
        self.morf.clone()
    }
}

struct FontData {
    id: u64,
    bytes: Arc<[u8]>,
    morf: morf::Font,
}

/// A font file: its bytes (for outlines and metrics) and its MORF face.
#[derive(Clone)]
pub struct Font(Arc<FontData>);

impl Font {
    /// # Errors
    /// When `bytes` is no font MORF can read.
    pub fn new(bytes: impl Into<Arc<[u8]>>) -> Result<Self, String> {
        let bytes: Arc<[u8]> = bytes.into();
        let morf = morf::Font::from_bytes("kontra", &bytes)?;
        let mut h = std::hash::DefaultHasher::new();
        bytes.hash(&mut h);
        Ok(Self(Arc::new(FontData {
            id: h.finish(),
            bytes,
            morf,
        })))
    }

    /// Identity of the font's content.
    #[must_use]
    pub fn id(&self) -> u64 {
        self.0.id
    }

    /// The face index inside the file (always the first face).
    #[must_use]
    pub const fn index(&self) -> u32 {
        0
    }

    /// The face as MORF text takes it.
    #[must_use]
    pub fn morf(&self) -> morf::Font {
        self.0.morf.clone()
    }
}

impl AsRef<[u8]> for Font {
    fn as_ref(&self) -> &[u8] {
        &self.0.bytes
    }
}

impl PartialEq for Font {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Font").field(&self.0.id).finish()
    }
}
