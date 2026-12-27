//! `.nkc` catalog parser for multi-part `.nkx` / `.nks` archive volumes.
//!
//! Layout (little-endian):
//! - Header (40 bytes): `u32` magic (`0x3FE1107A`), `u16` version (`0x110` or `0x111`),
//!   `u16` pad, 20 zero/reserved bytes, `u32` `h1`, `u32` `h2`, `u32` `h3`.
//! - Pre-order flat directory tree records (24 bytes + UTF-16LE name each):
//!   `u32` direct offset into paired `.nkx`/`.nks`, `u32` size, `u16` node kind
//!   (`1` = directory, `2` = file, `4` = resource), `u16` `f3`, `u32` `f4`,
//!   `u32` `child_count`, `u32` `name_units`, `[u16; name_units]` UTF-16LE name.

use std::io::SeekFrom;

use crate::{read_bytes::ReadBytesExt, Error};

/// `.nkc` catalog file magic (`0x3FE1107A` little-endian).
pub const MAGIC: u32 = 0x3FE1_107A;

const HEADER_BYTES: u64 = 0x28;
const RECORD_FIXED_BYTES: u64 = 24;
const MAX_NAME_UNITS: u32 = 4096;
const MAX_RECORDS: usize = 1_000_000;

/// Node kind recorded for each `.nkc` catalog entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Directory,
    File,
    Resource,
    Unknown(u16),
}

impl NodeKind {
    #[must_use]
    pub const fn from_u16(raw: u16) -> Self {
        match raw {
            1 => Self::Directory,
            2 => Self::File,
            4 => Self::Resource,
            other => Self::Unknown(other),
        }
    }

    #[must_use]
    pub const fn as_u16(self) -> u16 {
        match self {
            Self::Directory => 1,
            Self::File => 2,
            Self::Resource => 4,
            Self::Unknown(other) => other,
        }
    }
}

/// One pre-order record inside a `.nkc` catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// Direct byte offset of the member header inside the paired `.nkx`/`.nks` volume.
    pub offset: u32,
    /// Payload size in bytes (for file/resource entries).
    pub size: u32,
    pub kind: NodeKind,
    pub f3: u16,
    pub f4: u32,
    /// Number of immediate children following this directory record in pre-order.
    pub child_count: u32,
    /// Leaf entry name decoded from UTF-16LE.
    pub name: String,
}

/// Parsed `.nkc` archive catalog paired with a `.nkx`/`.nks` volume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    pub version: u16,
    pub h1: u32,
    pub h2: u32,
    pub h3: u32,
    pub records: Vec<Record>,
}

impl Catalog {
    /// Parse a `.nkc` catalog from `reader`. Requires exact EOF consumption.
    pub fn read<R: ReadBytesExt>(mut reader: R) -> Result<Self, Error> {
        let start = reader.stream_position()?;
        let end = reader.seek(SeekFrom::End(0))?;
        reader.seek(SeekFrom::Start(start))?;
        let total_len = end.saturating_sub(start);
        if total_len < HEADER_BYTES {
            return Err(Error::Static("Truncated NKC catalog header"));
        }

        let magic = reader.read_u32_le()?;
        if magic != MAGIC {
            return Err(Error::Generic(format!(
                "Invalid NKC catalog magic {magic:#010x}, expected {MAGIC:#010x}"
            )));
        }
        let version = reader.read_u16_le()?;
        if version != 0x0110 && version != 0x0111 {
            return Err(Error::Generic(format!(
                "Unsupported NKC catalog version {version:#x}"
            )));
        }
        // 2-byte pad + 20 reserved bytes.
        let mut reserved = [0u8; 22];
        reader.read_exact(&mut reserved)?;
        let h1 = reader.read_u32_le()?;
        let h2 = reader.read_u32_le()?;
        let h3 = reader.read_u32_le()?;

        if reader.stream_position()?.saturating_sub(start) != HEADER_BYTES {
            return Err(Error::Static("Corrupt NKC catalog header alignment"));
        }

        let mut records = Vec::new();
        while end.saturating_sub(reader.stream_position()?) >= RECORD_FIXED_BYTES {
            if records.len() >= MAX_RECORDS {
                return Err(Error::Static("Excessive NKC catalog records"));
            }
            let offset = reader.read_u32_le()?;
            let size = reader.read_u32_le()?;
            let kind = NodeKind::from_u16(reader.read_u16_le()?);
            let f3 = reader.read_u16_le()?;
            let f4 = reader.read_u32_le()?;
            let child_count = reader.read_u32_le()?;
            let name_units = reader.read_u32_le()?;
            if name_units > MAX_NAME_UNITS {
                return Err(Error::Static("Excessive NKC record name length"));
            }
            let name_bytes = u64::from(name_units) * 2;
            if reader.stream_position()? + name_bytes > end {
                return Err(Error::Static("Truncated NKC record name"));
            }
            let mut units = Vec::with_capacity(name_units as usize);
            for _ in 0..name_units {
                units.push(reader.read_u16_le()?);
            }
            while units.last() == Some(&0) {
                units.pop();
            }
            let name = String::from_utf16(&units)
                .map_err(|_| Error::Static("Invalid UTF-16LE in NKC record name"))?;
            records.push(Record {
                offset,
                size,
                kind,
                f3,
                f4,
                child_count,
                name,
            });
        }

        if reader.stream_position()? != end {
            return Err(Error::Static("Trailing bytes after NKC catalog records"));
        }

        Ok(Self {
            version,
            h1,
            h2,
            h3,
            records,
        })
    }

    /// Reconstructs `'/'`-joined paths for every record using the pre-order
    /// `child_count` directory stack.
    #[must_use]
    pub fn full_paths(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.records.len());
        let mut stack: Vec<(&str, u32)> = Vec::new();

        for r in &self.records {
            while stack.last().is_some_and(|(_, remaining)| *remaining == 0) {
                stack.pop();
            }
            let mut path = String::new();
            for (dir, _) in &stack {
                if !dir.is_empty() {
                    path.push_str(dir);
                    path.push('/');
                }
            }
            path.push_str(&r.name);
            out.push(path);

            if let Some((_, remaining)) = stack.last_mut() {
                *remaining -= 1;
            }
            if r.kind == NodeKind::Directory && r.child_count > 0 {
                stack.push((r.name.as_str(), r.child_count));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn encode_record(
        buf: &mut Vec<u8>,
        offset: u32,
        size: u32,
        kind: NodeKind,
        child_count: u32,
        name: &str,
    ) {
        let units: Vec<u16> = name.encode_utf16().collect();
        buf.extend_from_slice(&offset.to_le_bytes());
        buf.extend_from_slice(&size.to_le_bytes());
        buf.extend_from_slice(&kind.as_u16().to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes()); // f3
        buf.extend_from_slice(&0u32.to_le_bytes()); // f4
        buf.extend_from_slice(&child_count.to_le_bytes());
        buf.extend_from_slice(&(units.len() as u32).to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
    }

    fn build_catalog(version: u16, records: &[(u32, u32, NodeKind, u32, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC.to_le_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&[0u8; 22]);
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&3u32.to_le_bytes());
        for &(offset, size, kind, child_count, name) in records {
            encode_record(&mut out, offset, size, kind, child_count, name);
        }
        out
    }

    #[test]
    fn parses_v110_and_v111_and_reconstructs_preorder_paths() {
        for version in [0x0110u16, 0x0111] {
            let bytes = build_catalog(
                version,
                &[
                    (0, 0, NodeKind::Directory, 2, "Samples"),
                    (0, 0, NodeKind::Directory, 1, "Strings"),
                    (0x1000, 512, NodeKind::File, 0, "violin_c4.ncw"),
                    (0x2000, 256, NodeKind::File, 0, "cello_g2.ncw"),
                    (0x3000, 64, NodeKind::Resource, 0, "wallpaper.png"),
                ],
            );
            let cat = Catalog::read(Cursor::new(&bytes)).unwrap();
            assert_eq!(cat.version, version);
            assert_eq!((cat.h1, cat.h2, cat.h3), (1, 2, 3));
            assert_eq!(
                cat.full_paths(),
                vec![
                    "Samples",
                    "Samples/Strings",
                    "Samples/Strings/violin_c4.ncw",
                    "Samples/cello_g2.ncw",
                    "wallpaper.png",
                ]
            );
        }
    }

    #[test]
    fn rejects_bad_magic_version_and_trailing_bytes() {
        let mut bytes = build_catalog(0x0110, &[(0x40, 10, NodeKind::File, 0, "a.wav")]);
        bytes.push(0xff);
        assert!(Catalog::read(Cursor::new(&bytes)).is_err());

        let bad_ver = build_catalog(0x0109, &[]);
        assert!(Catalog::read(Cursor::new(&bad_ver)).is_err());
    }
}
