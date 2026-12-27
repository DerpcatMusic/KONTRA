//! Read-only NKX/NKR directory index; encrypted members need a caller-supplied keystream.
//! Format references: unnks and nkxtract; verified against local v0x110 archives.
use crate::{read_bytes::ReadBytesExt, Error};
use std::{
    collections::{HashMap, HashSet},
    io::{BufReader, Read, Seek, SeekFrom},
};

/// Built-in 16-byte XOR keys for NKS v0x0100 (Kontakt 2-era `.nks` archives),
/// indexed by `key_index` (0..32) and phased by absolute archive byte offset:
/// `plain[i] = cipher[i] ^ NKS_V100_KEYS[key_index][(data_offset + i) % 16]`.
pub const NKS_V100_KEYS: [[u8; 16]; 32] = [
    [
        0x53, 0x1A, 0xB0, 0x9B, 0x83, 0xC3, 0x4F, 0x34, 0x96, 0x30, 0x4C, 0xAE, 0x1B, 0x0D, 0xB7,
        0xA5,
    ],
    [
        0xCA, 0x7A, 0x41, 0xD7, 0x02, 0xAE, 0x52, 0xE1, 0x76, 0xE0, 0x55, 0x49, 0x23, 0x67, 0x57,
        0xC1,
    ],
    [
        0x85, 0x20, 0xD0, 0xAA, 0x0A, 0x10, 0xC0, 0xD8, 0xC7, 0x4A, 0xFE, 0x95, 0x69, 0x13, 0xCD,
        0xE8,
    ],
    [
        0x6F, 0x45, 0xB1, 0x17, 0x97, 0xF1, 0x81, 0x6A, 0x96, 0x48, 0xBC, 0x32, 0x0C, 0xBC, 0x20,
        0x0A,
    ],
    [
        0xB7, 0x62, 0x79, 0x5D, 0xE7, 0x9B, 0xB8, 0x28, 0x32, 0xF3, 0x44, 0x01, 0x68, 0x49, 0x95,
        0x59,
    ],
    [
        0xCA, 0x31, 0xFE, 0xFE, 0x76, 0x96, 0xCA, 0xE3, 0x26, 0xA4, 0x8B, 0x24, 0x1A, 0xE4, 0xAF,
        0x45,
    ],
    [
        0x53, 0xA9, 0x54, 0xBB, 0x02, 0xAC, 0x5E, 0xAD, 0x40, 0xF3, 0xC6, 0xFB, 0xFF, 0xF7, 0x34,
        0x80,
    ],
    [
        0x41, 0x05, 0xD1, 0x94, 0x88, 0xE5, 0x56, 0xD5, 0x8D, 0xBA, 0x6A, 0x28, 0x34, 0x29, 0x2A,
        0xFA,
    ],
    [
        0xC0, 0xBD, 0x09, 0xCC, 0x43, 0x8A, 0xDA, 0xEE, 0x59, 0x11, 0x2B, 0x8A, 0x16, 0x64, 0xD5,
        0xE5,
    ],
    [
        0x3D, 0x8B, 0xD1, 0xE2, 0xB3, 0x25, 0x4D, 0xC8, 0x33, 0x52, 0xFF, 0x44, 0x42, 0xD1, 0xBA,
        0xB2,
    ],
    [
        0x66, 0x66, 0x3F, 0x98, 0x93, 0x7F, 0x55, 0x73, 0xE6, 0x16, 0x1C, 0xB7, 0x96, 0xD9, 0x9E,
        0x11,
    ],
    [
        0x27, 0x89, 0xA7, 0xEF, 0xE0, 0xA0, 0xD7, 0x42, 0x80, 0x36, 0xF5, 0x82, 0x2D, 0x25, 0x86,
        0xF3,
    ],
    [
        0xAD, 0x6C, 0x9E, 0x28, 0xD8, 0xD1, 0xF7, 0xC5, 0x4D, 0xCB, 0x40, 0x89, 0x65, 0x9E, 0xB7,
        0x8B,
    ],
    [
        0x65, 0xC8, 0xFA, 0xC3, 0xF8, 0x9C, 0x1A, 0xCD, 0xDC, 0x2D, 0xF2, 0xEA, 0xDB, 0x6D, 0xB7,
        0x48,
    ],
    [
        0xFD, 0x96, 0xD0, 0x83, 0xFC, 0xC9, 0xE7, 0x6B, 0xF8, 0xF5, 0x40, 0x08, 0x6C, 0xFB, 0x49,
        0xDB,
    ],
    [
        0x61, 0x10, 0x73, 0x67, 0xE1, 0x62, 0x41, 0xF0, 0xAF, 0xFE, 0x9E, 0x83, 0x35, 0xF1, 0x74,
        0x36,
    ],
    [
        0xBE, 0xAD, 0x7A, 0xB1, 0xE5, 0xAF, 0x4E, 0xED, 0x4D, 0x5F, 0xC3, 0x3C, 0x93, 0x38, 0x7C,
        0x8A,
    ],
    [
        0x81, 0x28, 0xBA, 0xE2, 0x85, 0x3A, 0x72, 0x34, 0x61, 0x72, 0xA3, 0x55, 0x23, 0xF8, 0xE6,
        0x47,
    ],
    [
        0x58, 0x7A, 0x47, 0xBB, 0x7D, 0xCB, 0x53, 0xD4, 0xB6, 0xD0, 0x72, 0x2E, 0xC3, 0x9C, 0x77,
        0x1F,
    ],
    [
        0x2F, 0xDA, 0x76, 0x3C, 0xCA, 0x6B, 0xD5, 0x1F, 0x5A, 0x51, 0xA6, 0x68, 0x8E, 0xCC, 0x34,
        0x02,
    ],
    [
        0x33, 0xC2, 0xDC, 0xA8, 0xAA, 0x64, 0x1F, 0xA7, 0x9A, 0x0F, 0xF5, 0xE5, 0xE2, 0x70, 0x63,
        0x22,
    ],
    [
        0xD2, 0xEC, 0x4F, 0x7E, 0x9A, 0x3F, 0x94, 0x3B, 0x02, 0x63, 0x52, 0xC5, 0x5C, 0xB3, 0x87,
        0xEF,
    ],
    [
        0xB7, 0x50, 0xE4, 0x80, 0x56, 0xC4, 0xD9, 0xEE, 0x61, 0xE5, 0xF3, 0x69, 0xD9, 0xFC, 0x67,
        0x1B,
    ],
    [
        0xD1, 0x27, 0xEF, 0xAF, 0xDC, 0xFC, 0xD4, 0x10, 0xC2, 0x6F, 0x4C, 0x73, 0x77, 0xF6, 0x07,
        0x97,
    ],
    [
        0x4D, 0xEB, 0x05, 0x4B, 0x68, 0x31, 0xAA, 0x32, 0x72, 0x1A, 0x14, 0xC3, 0x91, 0x88, 0xAC,
        0x93,
    ],
    [
        0x96, 0x53, 0xFB, 0xD7, 0x78, 0xEB, 0xC0, 0x24, 0x00, 0x3F, 0x3F, 0x7A, 0xC5, 0xDD, 0xDB,
        0x81,
    ],
    [
        0x5B, 0x5A, 0xE7, 0x12, 0xC8, 0xF4, 0xBA, 0xF9, 0x37, 0x76, 0x01, 0xFA, 0xF1, 0x5C, 0x5A,
        0x12,
    ],
    [
        0x88, 0x38, 0x1E, 0xFE, 0x55, 0x54, 0x7D, 0x02, 0x25, 0x99, 0xD1, 0xE3, 0x30, 0xAF, 0x2C,
        0x35,
    ],
    [
        0x4B, 0x66, 0x33, 0xDD, 0x5E, 0x55, 0x30, 0xCE, 0x17, 0xC1, 0x62, 0x16, 0xE0, 0xC0, 0x98,
        0x1E,
    ],
    [
        0x0F, 0x9D, 0xFE, 0x2D, 0x5D, 0x7F, 0x36, 0x2F, 0x9A, 0x46, 0xAA, 0xB5, 0x9F, 0xB6, 0x21,
        0x3C,
    ],
    [
        0x83, 0xD7, 0x91, 0xB2, 0x12, 0x9B, 0x34, 0x36, 0x7A, 0xC2, 0xDE, 0x20, 0x48, 0xFB, 0x8E,
        0x41,
    ],
    [
        0x93, 0x4C, 0x43, 0x6C, 0x77, 0xB3, 0x11, 0x34, 0xC6, 0x0E, 0x73, 0xF8, 0xF9, 0x38, 0xE3,
        0x1D,
    ],
];

/// XORs `bytes` starting at `absolute_offset` in a v0x0100 archive using built-in
/// key `key_index` (`0..32`). Returns `false` if `key_index >= 32`.
pub fn apply_v100_key(key_index: u32, absolute_offset: u64, bytes: &mut [u8]) -> bool {
    let Some(key) = usize::try_from(key_index)
        .ok()
        .and_then(|idx| NKS_V100_KEYS.get(idx))
    else {
        return false;
    };
    for (i, b) in bytes.iter_mut().enumerate() {
        *b ^= key[(absolute_offset.wrapping_add(i as u64) & 15) as usize];
    }
    true
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub header_offset: u64,
    pub header_version: u16,
    pub issue: Option<&'static str>,
    pub offset: u64,
    pub size: u64,
    pub encoded: bool,
    pub key_index: u32,
    pub valid: bool,
    /// The member header was read and `issue`/`valid`/`offset`/`size` are final.
    pub checked: bool,
}
#[derive(Debug, Clone)]
pub struct Archive {
    pub entries: HashMap<String, Entry>,
    // Only case collisions need extra storage; ordinary indexes keep their existing size.
    case_variants: HashMap<String, Entry>,
    /// Archive file length in bytes.
    pub length: u64,
    pub issues: Vec<String>,
}
impl Archive {
    /// Index every member and validate every member header.
    pub fn read<R: Read + Seek>(reader: R) -> Result<Self, Error> {
        let mut reader = BufReader::new(reader);
        let mut archive = Self::read_index(&mut reader)?;
        for e in archive
            .entries
            .values_mut()
            .chain(archive.case_variants.values_mut())
        {
            check(&mut reader, e, archive.length)?;
        }
        let invalid_headers = archive.members().filter(|entry| !entry.valid).count();
        if invalid_headers > 0 {
            archive.issues.push(format!(
                "{invalid_headers} archive members have missing/corrupt headers"
            ));
        }
        Ok(archive)
    }
    /// Index member names only: headers are validated per member by
    /// [`Archive::member`]. Reading a directory is sequential; every member
    /// header is a random read, so skipping unused members saves most I/O.
    pub fn read_index<R: Read + Seek>(reader: R) -> Result<Self, Error> {
        // 256 KiB: a directory and its neighbours arrive in one read.
        let mut reader = BufReader::with_capacity(256 << 10, reader);
        let length = reader.seek(SeekFrom::End(0))?;
        let mut entries = HashMap::new();
        let mut case_variants = HashMap::new();
        let mut member_count = 0;
        let mut visited = HashSet::new();
        let mut issues = Vec::new();
        if length >= 4 {
            reader.seek(SeekFrom::Start(0))?;
            let head_magic = reader.read_u32_le()?;
            if matches!(head_magic, 0x4916e63c | 0x3ce61649) {
                read_nks_archive(
                    &mut reader,
                    length,
                    head_magic == 0x3ce61649,
                    &mut visited,
                    &mut entries,
                    &mut case_variants,
                    &mut member_count,
                    &mut issues,
                )?;
                return Ok(Self {
                    entries,
                    case_variants,
                    length,
                    issues,
                });
            }
        }
        directory(
            &mut reader,
            0,
            "",
            length,
            &mut visited,
            &mut entries,
            &mut case_variants,
            &mut member_count,
            &mut issues,
            0,
        )?;
        Ok(Self {
            entries,
            case_variants,
            length,
            issues,
        })
    }
    /// Index a multi-part `.nkx`/`.nks` volume from its paired `.nkc` catalog
    /// instead of traversing an in-archive directory tree (continuation parts
    /// often omit a root `0x5e70ac54` directory).
    pub fn read_index_with_catalog<R: Read + Seek>(
        mut reader: R,
        catalog: &crate::nkc::Catalog,
    ) -> Result<Self, Error> {
        let length = reader.seek(SeekFrom::End(0))?;
        let paths = catalog.full_paths();
        let mut entries = HashMap::new();
        let mut case_variants = HashMap::new();
        let mut member_count = 0usize;
        let issues = Vec::new();

        for (idx, record) in catalog.records.iter().enumerate() {
            if !matches!(
                record.kind,
                crate::nkc::NodeKind::File | crate::nkc::NodeKind::Resource
            ) {
                continue;
            }
            let file_offset = u64::from(record.offset);
            // Catalog records may address another part in a multi-part volume set.
            if file_offset.checked_add(22).is_none_or(|end| end > length) {
                continue;
            }
            let raw_name = paths.get(idx).map_or(record.name.as_str(), String::as_str);
            let full = raw_name.replace('\\', "/");
            if full.is_empty()
                || full
                    .split('/')
                    .any(|seg| seg.is_empty() || seg == "." || seg == "..")
            {
                continue;
            }
            if member_count >= 1_000_000 {
                return Err(invalid("Excessive NKX member"));
            }
            member_count += 1;
            let e = Entry {
                name: full.clone(),
                header_offset: file_offset,
                header_version: 0,
                offset: file_offset,
                size: u64::from(record.size),
                encoded: false,
                key_index: 0xff,
                valid: false,
                checked: false,
                issue: None,
            };
            case_variants.remove(&full);
            if let Some(previous) = entries.insert(full.to_lowercase(), e) {
                if previous.name != full {
                    case_variants.insert(previous.name.clone(), previous);
                }
            }
        }
        Ok(Self {
            entries,
            case_variants,
            length,
            issues,
        })
    }
    /// The entry for `name` with its header validated (read from `reader` if
    /// the archive was indexed lazily).
    pub fn member<R: Read + Seek>(
        &self,
        mut reader: R,
        name: &str,
    ) -> Result<Option<Entry>, Error> {
        let Some(e) = self.find(name) else {
            return Ok(None);
        };
        let mut e = e.clone();
        if !e.checked {
            check(&mut reader, &mut e, self.length)?;
        }
        Ok(Some(e))
    }
    /// Keeps `e`, a member [`Archive::member`] checked, so later lookups of
    /// it read nothing (a caller that checks many members at once, off the
    /// lookups' thread).
    pub fn keep(&mut self, e: Entry) {
        if let Some(variant) = self.case_variants.get_mut(&e.name) {
            *variant = e;
        } else if let Some(entry) = self.entries.get_mut(&e.name.to_lowercase()) {
            if entry.name == e.name {
                *entry = e;
            }
        }
    }
    /// Every distinct exact path, including case variants, in the archive's
    /// own order (by member header offset), never the index's hash order.
    /// Identical paths are last-wins.
    pub fn members(&self) -> impl Iterator<Item = &Entry> {
        let mut all: Vec<&Entry> = self
            .entries
            .values()
            .chain(self.case_variants.values())
            .collect();
        all.sort_by(|a, b| (a.header_offset, &a.name).cmp(&(b.header_offset, &b.name)));
        all.into_iter()
    }
    /// Exact case first; an absent exact spelling uses the last folded directory entry.
    pub fn find(&self, name: &str) -> Option<&Entry> {
        let name = name.replace('\\', "/");
        self.case_variants
            .get(&name)
            .or_else(|| self.entries.get(&name.to_lowercase()))
    }
    pub fn read_entry<R: Read + Seek>(&self, mut reader: R, name: &str) -> Result<Vec<u8>, Error> {
        self.read_entry_with_key(&mut reader, name, None)
    }
    /// Read the raw (undecrypted) bytes and validated [`Entry`] metadata for `name`.
    pub fn read_raw_entry<R: Read + Seek>(
        &self,
        reader: R,
        name: &str,
    ) -> Result<(Entry, Vec<u8>), Error> {
        self.read_raw_entry_prefix(reader, name, usize::MAX)
    }
    /// Read up to `max_bytes` raw (undecrypted) bytes and validated [`Entry`] metadata for `name`.
    pub fn read_raw_entry_prefix<R: Read + Seek>(
        &self,
        mut reader: R,
        name: &str,
        max_bytes: usize,
    ) -> Result<(Entry, Vec<u8>), Error> {
        let e = self
            .member(&mut reader, name)?
            .ok_or(Error::Static("Archive member not found"))?;
        if !e.valid {
            return Err(invalid(e.issue.unwrap_or("Invalid archive member")));
        }
        let size = usize::try_from(e.size)
            .map_err(|_| invalid("Archive member exceeds addressable memory"))?
            .min(max_bytes);
        reader.seek(SeekFrom::Start(e.offset))?;
        let bytes = reader.read_bytes(size)?;
        Ok((e, bytes))
    }
    pub fn read_entry_with_key<R: Read + Seek>(
        &self,
        reader: R,
        name: &str,
        key: Option<&dyn crate::nis::LibraryKey>,
    ) -> Result<Vec<u8>, Error> {
        self.read_entry_prefix_with_key(reader, name, usize::MAX, key)
    }
    /// Read and decrypt at most `max_bytes` from `name` (prefix-safe because the NKR cipher
    /// is an offset-0 XOR stream).
    pub fn read_entry_prefix_with_key<R: Read + Seek>(
        &self,
        mut reader: R,
        name: &str,
        max_bytes: usize,
        key: Option<&dyn crate::nis::LibraryKey>,
    ) -> Result<Vec<u8>, Error> {
        let (e, mut bytes) = self.read_raw_entry_prefix(&mut reader, name, max_bytes)?;
        if e.encoded && e.key_index != 0xff {
            if e.header_version == 0x100 && apply_v100_key(e.key_index, e.offset, &mut bytes) {
                return Ok(bytes);
            }
            let key = key.ok_or_else(|| {
                if e.key_index == 0x100 {
                    invalid("Encrypted archive member needs local library access data")
                } else {
                    invalid(&format!(
                        "Encrypted archive member (cipher {:#x}) needs local library access data",
                        e.key_index
                    ))
                }
            })?;
            key.apply(&mut bytes);
        }
        Ok(bytes)
    }
}
fn invalid(message: &str) -> Error {
    Error::Generic(message.into())
}

/// Read an `NKSArchive` container starting with magic `0x4916e63c` (LE) or `0x3ce61649` (BE).
///
/// If the payload immediately following the 27-byte header begins with an NKX directory
/// (`0x5e70ac54`), indexes that directory; otherwise exposes sequential `0x4916e63c`
/// members in the file.
#[allow(clippy::too_many_arguments)]
fn read_nks_archive<R: ReadBytesExt>(
    r: &mut R,
    length: u64,
    big_endian: bool,
    visited: &mut HashSet<u64>,
    entries: &mut HashMap<String, Entry>,
    case_variants: &mut HashMap<String, Entry>,
    member_count: &mut usize,
    issues: &mut Vec<String>,
) -> Result<(), Error> {
    if length < 27 {
        return Err(invalid("Truncated NKSArchive header"));
    }
    let mut offset = 0u64;
    let mut index = 0usize;
    while offset.checked_add(27).is_some_and(|end| end <= length) {
        r.seek(SeekFrom::Start(offset))?;
        let mut header = [0u8; 27];
        r.read_exact(&mut header)?;
        let magic = if big_endian {
            u32::from_be_bytes([header[0], header[1], header[2], header[3]])
        } else {
            u32::from_le_bytes([header[0], header[1], header[2], header[3]])
        };
        if magic != 0x4916e63c {
            break;
        }
        let version = if big_endian {
            u16::from_be_bytes([header[4], header[5]])
        } else {
            u16::from_le_bytes([header[4], header[5]])
        };
        if !(0x100..=0x111).contains(&version) {
            return Err(invalid(&format!(
                "Unsupported NKSArchive version {version:#x} at {offset:#x}"
            )));
        }
        let key_index = if big_endian {
            u32::from_be_bytes([header[10], header[11], header[12], header[13]])
        } else {
            u32::from_le_bytes([header[10], header[11], header[12], header[13]])
        };
        let size = if big_endian {
            u64::from_be_bytes([
                header[19], header[20], header[21], header[22], header[23], header[24], header[25],
                header[26],
            ])
        } else {
            u64::from_le_bytes([
                header[19], header[20], header[21], header[22], header[23], header[24], header[25],
                header[26],
            ])
        };
        let payload_offset = offset + 27;
        // An NKSArchive wrapper may immediately precede a standard 0x5e70ac54 directory.
        if offset == 0 && payload_offset + 22 <= length {
            r.seek(SeekFrom::Start(payload_offset))?;
            if r.read_u32_le()? == 0x5e70ac54 {
                return directory(
                    r,
                    payload_offset,
                    "",
                    length,
                    visited,
                    entries,
                    case_variants,
                    member_count,
                    issues,
                    0,
                );
            }
        }
        if *member_count >= 1_000_000 {
            return Err(invalid("Excessive NKX member"));
        }
        *member_count += 1;
        let name = format!("member_{index:04}");
        let valid = payload_offset
            .checked_add(size)
            .is_some_and(|end| end <= length);
        let mut entry = Entry {
            name: name.clone(),
            header_offset: offset,
            header_version: version,
            offset: payload_offset,
            size,
            encoded: key_index != 0xff && (version == 0x100 || key_index != 0),
            key_index,
            valid,
            checked: true,
            issue: (!valid).then_some("Truncated NKX member payload"),
        };
        if entry.valid && entry.encoded && entry.key_index != 0xff && entry.size > 0 {
            if clear_member(r, &entry, 0x4916e63c, None)? {
                entry.encoded = false;
            }
        }
        entries.insert(name, entry);
        index += 1;
        let Some(next) = payload_offset.checked_add(size) else {
            break;
        };
        if next <= offset || next >= length {
            break;
        }
        offset = next;
    }
    if entries.is_empty() {
        return Err(invalid("Empty or invalid NKSArchive container"));
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)] // The recursive directory walk shares its bounded index.
fn directory<R: ReadBytesExt>(
    r: &mut R,
    offset: u64,
    prefix: &str,
    length: u64,
    visited: &mut HashSet<u64>,
    entries: &mut HashMap<String, Entry>,
    case_variants: &mut HashMap<String, Entry>,
    member_count: &mut usize,
    issues: &mut Vec<String>,
    depth: usize,
) -> Result<(), Error> {
    if depth > 32 || !visited.insert(offset) {
        return Err(invalid(&format!("Invalid/cyclic NKX directory at {offset:#x} ({prefix}), depth {depth}, file length {length}")));
    }
    let available = length.saturating_sub(offset);
    if offset.checked_add(22).is_none_or(|n| n > length) {
        return Err(invalid(&format!("Truncated NKX directory header at {offset:#x} ({prefix}): need 22 bytes, available {available}, file length {length}")));
    }
    r.seek(SeekFrom::Start(offset))?;
    let magic = r.read_u32_le().map_err(|e| {
        Error::context(
            format!("NKX directory signature read at {offset:#x} ({prefix}), file length {length}"),
            e,
        )
    })?;
    if magic != 0x5e70ac54 {
        let issue = format!("Invalid NKX directory signature at {offset:#x} ({prefix}): got {magic:#010x} (little-endian), expected 0x5e70ac54, file length {length}, available {available}");
        if depth == 0 {
            return Err(invalid(&issue));
        }
        issues.push(issue);
        return Ok(());
    }
    let version = r.read_u16_le()?;
    if !(0x100..=0x111).contains(&version) {
        return Err(invalid(&format!("Unsupported NKX directory version {version:#x} at {offset:#x} ({prefix}), supported 0x100..=0x111, file length {length}")));
    }
    r.read_u32_le()?;
    r.read_u32_le()?;
    let count = r.read_u32_le()?;
    r.read_u32_le()?;
    if count > 1_000_000 {
        return Err(invalid("Invalid NKX directory size"));
    }
    if version == 0x100 {
        return walk_v100(
            r,
            offset + 22,
            count,
            prefix,
            length,
            visited,
            entries,
            case_variants,
            member_count,
            issues,
            depth,
        );
    }
    let mut children = Vec::with_capacity(count as usize);
    // Entries are contiguous after the 22-byte directory header: read them
    // all before any seek elsewhere, tracking the position without syscalls.
    let mut start = offset + 22;
    for entry in 0..count {
        if start.checked_add(8).is_none_or(|n| n > length) {
            return Err(invalid(&format!("Truncated NKX directory entry {entry}/{count} at {start:#x} ({prefix}): need 8 bytes, available {}, file length {length}", length.saturating_sub(start))));
        }
        let size = r.read_u16_le()? as u64;
        let reference = r.read_u32_le()?;
        let kind = r.read_u16_le()?;
        if size < 8 || !size.is_multiple_of(2) || start + size > length {
            return Err(invalid(&format!("Invalid NKX directory entry {entry}/{count} length {size} at {start:#x} ({prefix}), available {}, file length {length}", length.saturating_sub(start))));
        }
        // Bounded by the check above; `read_bytes` would seek and drop the read buffer.
        let mut bytes = vec![0; (size - 8) as usize];
        r.read_exact(&mut bytes)?;
        let name = decode_directory_name(&bytes, version)?;
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            return Err(invalid("Invalid NKX filename component"));
        }
        let full = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        children.push((kind, reference, full));
        start += size;
    }
    for (kind, reference, full) in children {
        match kind {
            1 => directory(
                r,
                reference as u64,
                &full,
                length,
                visited,
                entries,
                case_variants,
                member_count,
                issues,
                depth + 1,
            )?,
            0 | 2 | 4 => {
                if *member_count >= 1_000_000 {
                    return Err(invalid("Excessive NKX member"));
                }
                *member_count += 1;
                let file_offset = if kind == 2 {
                    reference ^ 0x1f4e0c8d
                } else {
                    reference
                } as u64;
                let e = Entry {
                    name: full.clone(),
                    header_offset: file_offset,
                    header_version: 0,
                    offset: file_offset,
                    size: 0,
                    encoded: false,
                    key_index: 0xff,
                    valid: false,
                    checked: false,
                    issue: None,
                };
                case_variants.remove(&full);
                if let Some(previous) = entries.insert(full.to_lowercase(), e) {
                    if previous.name != full {
                        case_variants.insert(previous.name.clone(), previous);
                    }
                }
            }
            _ => return Err(invalid("Unknown NKX entry kind")),
        }
    }
    Ok(())
}

/// NKS v0x0100 fixed 135-byte directory entries:
/// `name[129]` (ASCII NUL-padded), `u32` direct offset, `u16` type (`1` = directory).
const V100_NAME_LEN: usize = 129;
const V100_DIRENT_STRIDE: u64 = 135;

#[allow(clippy::too_many_arguments)]
fn walk_v100<R: ReadBytesExt>(
    r: &mut R,
    mut start: u64,
    count: u32,
    prefix: &str,
    length: u64,
    visited: &mut HashSet<u64>,
    entries: &mut HashMap<String, Entry>,
    case_variants: &mut HashMap<String, Entry>,
    member_count: &mut usize,
    issues: &mut Vec<String>,
    depth: usize,
) -> Result<(), Error> {
    let mut children = Vec::with_capacity(count as usize);
    let mut raw = [0u8; V100_DIRENT_STRIDE as usize];
    for entry in 0..count {
        if start
            .checked_add(V100_DIRENT_STRIDE)
            .is_none_or(|n| n > length)
        {
            return Err(invalid(&format!(
                "Truncated NKS v0x0100 directory entry {entry}/{count} at {start:#x} ({prefix}): need {V100_DIRENT_STRIDE} bytes, available {}, file length {length}",
                length.saturating_sub(start)
            )));
        }
        r.read_exact(&mut raw)?;
        let nul = raw[..V100_NAME_LEN]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(V100_NAME_LEN);
        let name: String = raw[..nul].iter().map(|&b| b as char).collect();
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            return Err(invalid("Invalid NKS v0x0100 filename component"));
        }
        let target = u32::from_le_bytes([
            raw[V100_NAME_LEN],
            raw[V100_NAME_LEN + 1],
            raw[V100_NAME_LEN + 2],
            raw[V100_NAME_LEN + 3],
        ]);
        let kind = u16::from_le_bytes([raw[V100_NAME_LEN + 4], raw[V100_NAME_LEN + 5]]);
        let full = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        children.push((kind, target, full));
        start += V100_DIRENT_STRIDE;
    }
    for (kind, target, full) in children {
        if kind == 1 {
            directory(
                r,
                u64::from(target),
                &full,
                length,
                visited,
                entries,
                case_variants,
                member_count,
                issues,
                depth + 1,
            )?;
        } else {
            if *member_count >= 1_000_000 {
                return Err(invalid("Excessive NKX member"));
            }
            *member_count += 1;
            let file_offset = u64::from(target);
            let e = Entry {
                name: full.clone(),
                header_offset: file_offset,
                header_version: 0x100,
                offset: file_offset,
                size: 0,
                encoded: false,
                key_index: 0xff,
                valid: false,
                checked: false,
                issue: None,
            };
            case_variants.remove(&full);
            if let Some(previous) = entries.insert(full.to_lowercase(), e) {
                if previous.name != full {
                    case_variants.insert(previous.name.clone(), previous);
                }
            }
        }
    }
    Ok(())
}

/// Bytes a stale directory offset can point past its member header.
const STALE_DIRECTORY_SHIFT: u64 = 0x8000;

/// The (up to) 31 header bytes at `at`, zero-padded; `None` when fewer than 22 remain.
fn header_at<R: Read + Seek>(r: &mut R, at: u64, length: u64) -> Result<Option<[u8; 31]>, Error> {
    if at.checked_add(22).is_none_or(|end| end > length) {
        return Ok(None);
    }
    r.seek(SeekFrom::Start(at))?;
    let mut header = [0; 31];
    let n = (length - at).min(31) as usize;
    r.read_exact(&mut header[..n])?;
    Ok(Some(header))
}

/// A member header magic: the three forms `check` accepts.
fn has_magic(header: &[u8; 31]) -> bool {
    matches!(
        u32::from_le_bytes([header[0], header[1], header[2], header[3]]),
        0x2ae905fa | 0x4916e63c | 0x16ccf80a
    )
}

/// Read and validate a member header: one read of the longest header form.
fn check<R: Read + Seek>(r: &mut R, e: &mut Entry, length: u64) -> Result<(), Error> {
    // Areia 1.2.0 `Areia_0.nkx` (17 members of one run): the directory offset is
    // 0x8000 bytes past the member header, which is valid there. Only when the
    // declared position holds no header, so correct entries never move.
    let mut file_offset = e.header_offset;
    let mut found = header_at(r, file_offset, length)?;
    if file_offset >= STALE_DIRECTORY_SHIFT && !found.as_ref().is_some_and(has_magic) {
        let earlier = file_offset - STALE_DIRECTORY_SHIFT;
        if let Some(header) = header_at(r, earlier, length)?.filter(has_magic) {
            file_offset = earlier;
            found = Some(header);
        }
    }
    e.checked = true;
    e.issue = if let Some(header) = found {
        let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        let version = u16::from_le_bytes([header[4], header[5]]);
        let header_size = match magic {
            0x2ae905fa => 22,
            0x4916e63c => 27,
            0x16ccf80a => 31,
            _ => 0,
        };
        if header[..22].iter().all(|b| *b == 0) {
            Some("Zero-filled NKX member header")
        } else if header_size == 0 {
            Some("Invalid NKX member signature")
        } else if !(0x100..=0x111).contains(&version) {
            Some("Unsupported NKX member version")
        } else if file_offset
            .checked_add(header_size)
            .is_none_or(|end| end > length)
        {
            Some("Truncated NKX member header")
        } else {
            e.header_version = version;
            e.offset = file_offset + header_size;
            e.key_index = u32::from_le_bytes([header[10], header[11], header[12], header[13]]);
            // `key_index == 0xff` always marks an unencrypted member regardless of
            // header magic. In v0x0100, `key_index` 0..32 selects one of the 32
            // built-in 16-byte XOR keys; in v0x0110/0x0111, `0x16ccf80a` and
            // `key_index == 0x100` use the library keystream, while `0x4916e63c`
            // with `key_index == 0` is unencrypted.
            e.encoded = e.key_index != 0xff
                && (version == 0x100
                    || magic == 0x16ccf80a
                    || e.key_index == 0x100
                    || (magic == 0x4916e63c && e.key_index != 0));
            let at = if magic == 0x2ae905fa { 14 } else { 19 };
            e.size = u64::from_le_bytes([
                header[at],
                header[at + 1],
                header[at + 2],
                header[at + 3],
                header[at + 4],
                header[at + 5],
                header[at + 6],
                header[at + 7],
            ]);
            if e.offset.checked_add(e.size).is_none_or(|end| end > length) {
                Some("Truncated NKX member payload")
            } else {
                // Shared/unencrypted NKR containers can keep key_index=0x100 and
                // 0x16ccf80a/0x2ae905fa headers on plaintext scripts, IRs, images,
                // and fonts. Verify structural plaintext signatures before honoring
                // the encryption hint so plaintext members are never XOR-garbled.
                if e.encoded && e.key_index != 0xff && e.size > 0 {
                    let inline_preview = (magic == 0x2ae905fa).then_some(&header[22..30]);
                    if clear_member(r, e, magic, inline_preview)? {
                        e.encoded = false;
                    }
                }
                None
            }
        }
    } else {
        Some("Truncated NKX member header")
    };
    e.valid = e.issue.is_none();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn repeated_records_cannot_bypass_the_global_member_limit() {
        let mut bytes = 0x5e70ac54u32.to_le_bytes().to_vec();
        bytes.extend(0x110u16.to_le_bytes());
        bytes.extend([0; 8]);
        bytes.extend(2u32.to_le_bytes());
        bytes.extend([0; 4]);
        for _ in 0..2 {
            bytes.extend(12u16.to_le_bytes());
            bytes.extend(80u32.to_le_bytes());
            bytes.extend(0u16.to_le_bytes());
            bytes.extend([b'a', 0, 0, 0]);
        }
        let mut entries = HashMap::new();
        let mut count = 999_999;
        let error = directory(
            &mut Cursor::new(bytes),
            0,
            "",
            46,
            &mut HashSet::new(),
            &mut entries,
            &mut HashMap::new(),
            &mut count,
            &mut Vec::new(),
            0,
        )
        .unwrap_err();
        assert!(error.to_string().contains("Excessive NKX member"));
        assert_eq!(count, 1_000_000);
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn member_header_offset_overflow_is_rejected_without_panic() {
        let mut header = vec![0u8; 32];
        header[..4].copy_from_slice(&0x2ae905fau32.to_le_bytes());
        header[4..6].copy_from_slice(&0x110u16.to_le_bytes());
        header[14..18].copy_from_slice(&u32::MAX.to_le_bytes());
        // Overflowing header offset near u64::MAX must return None without panicking.
        assert!(header_at(&mut Cursor::new(&header), u64::MAX - 4, u64::MAX)
            .unwrap()
            .is_none());
        // Valid 22-byte header with oversized payload must be flagged cleanly.
        let mut entry = Entry {
            name: "overflow.wav".into(),
            header_offset: 0,
            header_version: 0,
            offset: 0,
            size: 0,
            key_index: 0,
            encoded: false,
            checked: false,
            valid: false,
            issue: None,
        };
        check(&mut Cursor::new(&header), &mut entry, header.len() as u64).unwrap();
        assert!(!entry.valid);
        assert_eq!(entry.issue, Some("Truncated NKX member payload"));
    }
}

fn decode_directory_name(bytes: &[u8], version: u16) -> Result<String, Error> {
    // v0x110+ always stores UTF-16LE directory names; older v0x100..0x10f archives
    // may store either UTF-16LE or 8-bit Latin-1/ASCII.
    if version < 0x110 && bytes.len() >= 2 && bytes[0] != 0 && bytes[1] != 0 {
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        let (decoded, _, _) = encoding_rs::WINDOWS_1252.decode(&bytes[..end]);
        return Ok(decoded.into_owned());
    }
    let words: Vec<_> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16(&words).map_err(|_| invalid("Invalid NKX filename"))
}

/// Structurally verify whether an archive member marked with `key_index != 0xff` is
/// actually stored in plaintext (common in shared/unencrypted `.nkr` containers).
///
/// Every check requires strong format invariants (RIFF/AIFF/NCW header consistency,
/// full PNG chunk CRCs, SFNT font table math, or bounded high-confidence UTF-8/text
/// validation) so encrypted payloads never bypass their cipher.
fn clear_member<R: Read + Seek>(
    r: &mut R,
    e: &Entry,
    magic: u32,
    inline_preview: Option<&[u8]>,
) -> Result<bool, Error> {
    let ext = e
        .name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();

    // Fast path for 22-byte header PNGs whose first 8 bytes are already in `header[22..30]`.
    if let Some(preview) = inline_preview {
        if preview == b"\x89PNG\r\n\x1a\n" && e.size <= 32 << 20 {
            r.seek(SeekFrom::Start(e.offset))?;
            let bytes = r.read_bytes(e.size as usize)?;
            return Ok(clear_png(&bytes));
        }
    }

    let probe_len = match ext.as_str() {
        "txt" | "ksp" | "nka" | "nui" | "xml" | "svg" | "json" | "css" | "js" | "ini" | "cfg" => {
            e.size.min(4096) as usize
        }
        _ => e.size.min(128) as usize,
    };
    if probe_len == 0 {
        return Ok(false);
    }

    r.seek(SeekFrom::Start(e.offset))?;
    let probe = r.read_bytes(probe_len)?;

    // PNG (for 0x16ccf80a / 0x4916e63c where inline_preview wasn't available).
    if probe.starts_with(b"\x89PNG\r\n\x1a\n") && e.size <= 32 << 20 {
        r.seek(SeekFrom::Start(e.offset))?;
        let bytes = r.read_bytes(e.size as usize)?;
        return Ok(clear_png(&bytes));
    }

    // Audio & media containers (WAV, AIFF/AIFC, NCW, WebP, FLAC, Ogg) — valid across
    // both 0x16ccf80a (IR samples / audio) and 0x2ae905fa / 0x4916e63c.
    if clear_riff_wave(&probe, e.size)
        || clear_riff_webp(&probe, e.size)
        || clear_aiff(&probe, e.size)
        || clear_ncw(&probe, e.size)
        || clear_flac(&probe)
        || clear_ogg(&probe)
    {
        return Ok(true);
    }

    // OpenType / TrueType fonts (.ttf / .otf).
    if matches!(ext.as_str(), "ttf" | "otf") && clear_sfnt(&probe) {
        return Ok(true);
    }

    // Plaintext scripts, picture layouts, NKA/NUI/XML/SVG/JSON text files.
    if matches!(
        ext.as_str(),
        "txt" | "ksp" | "nka" | "nui" | "xml" | "svg" | "json" | "css" | "js" | "ini" | "cfg"
    ) {
        if ext == "txt" && e.size <= 64 << 10 {
            let full = if e.size as usize == probe.len() {
                probe.as_slice()
            } else {
                // Prefix already tells us if it's clear text; read full only for tiny layout check.
                probe.as_slice()
            };
            if clear_picture_layout(full) {
                return Ok(true);
            }
        }
        if clear_text_prefix(&probe, e.size, &ext) {
            return Ok(true);
        }
    }

    // XML/SVG without a recognized extension on 0x2ae905fa/0x4916e63c.
    let _ = magic;
    if probe.len() >= 16 && clear_xml_prefix(&probe) {
        return Ok(true);
    }

    Ok(false)
}

fn clear_riff_wave(probe: &[u8], total_size: u64) -> bool {
    if probe.len() < 20 || &probe[0..4] != b"RIFF" || &probe[8..12] != b"WAVE" {
        return false;
    }
    let riff_size = u32::from_le_bytes([probe[4], probe[5], probe[6], probe[7]]) as u64;
    let declared = riff_size.saturating_add(8);
    if riff_size < 12 || declared > total_size || total_size - declared > 64 {
        return false;
    }
    let subchunk = &probe[12..16];
    let subchunk_size = u32::from_le_bytes([probe[16], probe[17], probe[18], probe[19]]) as u64;
    subchunk
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b' ' || b == b'_')
        && subchunk_size <= riff_size
}

fn clear_riff_webp(probe: &[u8], total_size: u64) -> bool {
    if probe.len() < 16 || &probe[0..4] != b"RIFF" || &probe[8..12] != b"WEBP" {
        return false;
    }
    let riff_size = u32::from_le_bytes([probe[4], probe[5], probe[6], probe[7]]) as u64;
    riff_size >= 12
        && riff_size.saturating_add(8) == total_size
        && matches!(&probe[12..16], b"VP8 " | b"VP8L" | b"VP8X")
}

fn clear_aiff(probe: &[u8], total_size: u64) -> bool {
    if probe.len() < 20 || &probe[0..4] != b"FORM" {
        return false;
    }
    if !matches!(&probe[8..12], b"AIFF" | b"AIFC") {
        return false;
    }
    let form_size = u32::from_be_bytes([probe[4], probe[5], probe[6], probe[7]]) as u64;
    let declared = form_size.saturating_add(8);
    if form_size < 12 || declared > total_size || total_size - declared > 64 {
        return false;
    }
    let subchunk = &probe[12..16];
    let subchunk_size = u32::from_be_bytes([probe[16], probe[17], probe[18], probe[19]]) as u64;
    subchunk
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b' ')
        && subchunk_size <= form_size
}

fn clear_ncw(probe: &[u8], total_size: u64) -> bool {
    const NCW_HEADER_SIZE: usize = 120;
    if probe.len() < NCW_HEADER_SIZE || total_size < NCW_HEADER_SIZE as u64 {
        return false;
    }
    let Ok(header) = ncw::NcwHeader::read(&mut &probe[..NCW_HEADER_SIZE]) else {
        return false;
    };
    header.channels > 0
        && header.channels <= 64
        && matches!(header.bits_per_sample, 8 | 16 | 24 | 32)
        && header.sample_rate > 0
        && header.blocks_offset >= NCW_HEADER_SIZE as u32
        && header.data_offset >= header.blocks_offset
        && u64::from(header.data_offset) + u64::from(header.data_size) <= total_size
}

fn clear_flac(probe: &[u8]) -> bool {
    if probe.len() < 42 || &probe[0..4] != b"fLaC" {
        return false;
    }
    // First metadata block must be STREAMINFO (type 0) of length 34.
    let block_type = probe[4] & 0x7f;
    let block_len = ((probe[5] as u32) << 16) | ((probe[6] as u32) << 8) | (probe[7] as u32);
    block_type == 0 && block_len == 34
}

fn clear_ogg(probe: &[u8]) -> bool {
    probe.len() >= 28 && &probe[0..5] == b"OggS\x00" && probe[5] <= 7 && probe[26] >= 1
}

fn clear_sfnt(probe: &[u8]) -> bool {
    if probe.len() < 12 {
        return false;
    }
    if !matches!(&probe[0..4], b"OTTO" | b"\x00\x01\x00\x00" | b"true") {
        return false;
    }
    let num_tables = u16::from_be_bytes([probe[4], probe[5]]);
    if num_tables == 0 || num_tables > 128 {
        return false;
    }
    let search_range = u16::from_be_bytes([probe[6], probe[7]]);
    let entry_selector = u16::from_be_bytes([probe[8], probe[9]]);
    let range_shift = u16::from_be_bytes([probe[10], probe[11]]);
    let log2 = (15 - num_tables.leading_zeros()) as u16;
    let max_pow2 = 1u16 << log2;
    search_range == max_pow2.saturating_mul(16)
        && entry_selector == log2
        && range_shift == num_tables.saturating_mul(16).saturating_sub(search_range)
}

fn clear_xml_prefix(probe: &[u8]) -> bool {
    let trimmed = trim_bom_and_ws(probe);
    if !(trimmed.starts_with(b"<?xml") || trimmed.starts_with(b"<svg")) {
        return false;
    }
    is_clean_text(probe, false)
}

fn trim_bom_and_ws(mut bytes: &[u8]) -> &[u8] {
    if let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        bytes = rest;
    }
    while let Some((&first, rest)) = bytes.split_first() {
        if matches!(first, b' ' | b'\t' | b'\r' | b'\n') {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

fn clear_text_prefix(probe: &[u8], total_size: u64, ext: &str) -> bool {
    let truncated = (probe.len() as u64) < total_size;
    if probe.len() < 32 {
        // Short text files require structural syntax to avoid false positives on tiny blobs.
        let trimmed = trim_bom_and_ws(probe);
        let structural = trimmed.starts_with(b"<?xml")
            || trimmed.starts_with(b"<svg")
            || trimmed.starts_with(b"on ")
            || trimmed.starts_with(b"{")
            || trimmed.starts_with(b"%")
            || trimmed.starts_with(b"[")
            || (ext == "json" && (trimmed.starts_with(b"{") || trimmed.starts_with(b"[")));
        return structural && probe.len() >= 8 && is_clean_text(probe, false);
    }
    is_clean_text(probe, truncated)
}

fn is_clean_text(bytes: &[u8], truncated: bool) -> bool {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if bytes.is_empty() {
        return false;
    }
    // Reject NULs and binary C0/DEL control bytes (allowing tab, LF, FF, CR).
    if bytes
        .iter()
        .any(|&b| b == 0 || (b < 0x20 && !matches!(b, b'\t' | b'\n' | 0x0c | b'\r')) || b == 0x7f)
    {
        return false;
    }
    // Validate UTF-8 (tolerating up to 3 trailing bytes if the probe sliced mid-codepoint).
    let valid_utf8 = match std::str::from_utf8(bytes) {
        Ok(_) => true,
        Err(err) => truncated && bytes.len() - err.valid_up_to() <= 3,
    };
    let ascii_printable = bytes
        .iter()
        .filter(|&&b| (0x20..=0x7e).contains(&b) || matches!(b, b'\t' | b'\n' | b'\r'))
        .count();
    if valid_utf8 {
        // Even internationalized UTF-8 KSP/JSON/XML is overwhelmingly printable text.
        ascii_printable * 100 >= bytes.len() * 80
    } else {
        // Windows-1252 fallback (e.g. legacy Kontakt scripts with Latin-1 comments):
        // reject C1 undefined control bytes and require >= 92% printable ASCII.
        let has_c1_ctrl = bytes
            .iter()
            .any(|&b| matches!(b, 0x81 | 0x8d | 0x8f | 0x90 | 0x9d));
        !has_c1_ctrl && ascii_printable * 100 >= bytes.len() * 92
    }
}

/// A complete plaintext PNG, including chunk framing and every CRC. A matching
/// signature alone must never cause encrypted bytes to bypass their cipher.
fn clear_png(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return false;
    }
    let (mut at, mut data) = (8usize, false);
    while let Some(header) = bytes.get(at..at + 8) {
        let size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let Some(end) = at.checked_add(12).and_then(|n| n.checked_add(size)) else {
            return false;
        };
        let Some(chunk) = bytes.get(at + 4..end) else {
            return false;
        };
        let kind = &header[4..8];
        if !kind.iter().all(u8::is_ascii_alphabetic)
            || (at == 8 && (kind != b"IHDR" || size != 13))
            || (at != 8 && kind == b"IHDR")
        {
            return false;
        }
        let mut crc = flate2::Crc::new();
        crc.update(&chunk[..chunk.len() - 4]);
        let Some(tail) = chunk.get(chunk.len() - 4..).and_then(|s| s.try_into().ok()) else {
            return false;
        };
        if crc.sum() != u32::from_be_bytes(tail) {
            return false;
        }
        data |= kind == b"IDAT" && size > 0;
        if kind == b"IEND" {
            return size == 0 && data && end == bytes.len();
        }
        at = end;
    }
    false
}

/// A bounded picture-layout property list, not arbitrary UTF-8 or a KSP script.
fn clear_picture_layout(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let text = text.trim_start_matches('\u{feff}');
    if !text
        .bytes()
        .all(|b| b.is_ascii_graphic() || b" \t\r\n".contains(&b))
    {
        return false;
    }
    let (mut fields, mut frames, mut flags) = (HashSet::new(), false, false);
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let Some((key, value)) = line.split_once(':') else {
            return false;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        let boolean = value.eq_ignore_ascii_case("yes") || value.eq_ignore_ascii_case("no");
        let number = value.parse::<u32>().is_ok();
        if key.is_empty()
            || !key.bytes().all(|b| b.is_ascii_alphabetic() || b == b' ')
            || !fields.insert(key.clone())
            || fields.len() > 32
            || (!boolean && !number)
        {
            return false;
        }
        match key.as_str() {
            "number of animations" => {
                if !number {
                    return false;
                }
                frames = true;
            }
            "horizontal animation"
            | "horizontal resizable"
            | "vertical resizable"
            | "has alpha channel" => {
                if !boolean {
                    return false;
                }
                flags = true;
            }
            _ => {}
        }
    }
    frames && flags
}

#[cfg(test)]
mod stale_offset_tests {
    use super::*;
    use std::io::Cursor;

    /// A 22-byte member header (version 0x110, payload size 4) at `at`, padded to `len`.
    fn archive_with_header_at(at: usize, len: usize) -> Vec<u8> {
        let mut bytes = vec![0u8; len];
        bytes[at..at + 4].copy_from_slice(&0x2ae905fau32.to_le_bytes());
        bytes[at + 4..at + 6].copy_from_slice(&0x110u16.to_le_bytes());
        bytes[at + 14..at + 18].copy_from_slice(&4u32.to_le_bytes());
        bytes[at + 22..at + 26].copy_from_slice(&[1, 2, 3, 4]);
        bytes
    }

    fn entry(header_offset: u64) -> Entry {
        Entry {
            name: "Samples/x.ncw".into(),
            header_offset,
            header_version: 0,
            issue: None,
            offset: header_offset,
            size: 0,
            encoded: false,
            key_index: 0xff,
            valid: false,
            checked: false,
        }
    }

    #[test]
    fn stale_directory_offset_recovers_the_header_32_kib_earlier() {
        let len = 0x8000 + 64;
        let bytes = archive_with_header_at(0, len);
        let mut e = entry(0x8000);
        check(&mut Cursor::new(&bytes), &mut e, len as u64).unwrap();
        assert!(e.valid, "{:?}", e.issue);
        assert_eq!((e.offset, e.size), (22, 4));
    }

    #[test]
    fn a_correct_offset_is_never_moved() {
        let len = 0x8000 + 64;
        let mut bytes = archive_with_header_at(0x8000, len);
        // A valid header 32 KiB earlier must not win over a valid declared one.
        bytes[..4].copy_from_slice(&0x2ae905fau32.to_le_bytes());
        let mut e = entry(0x8000);
        check(&mut Cursor::new(&bytes), &mut e, len as u64).unwrap();
        assert!(e.valid);
        assert_eq!(e.offset, 0x8000 + 22);
    }

    struct XorKey(u8);
    impl crate::nis::LibraryKey for XorKey {
        fn apply_at(&self, _offset: u64, bytes: &mut [u8]) {
            for b in bytes {
                *b ^= self.0;
            }
        }
    }

    fn build_single_member_archive(
        name: &str,
        kind: u16,
        magic: u32,
        key_index: u32,
        payload: &[u8],
    ) -> Vec<u8> {
        let name_utf16: Vec<u8> = name
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        let entry_len = (8 + name_utf16.len()) as u16;
        let member_offset = 22u32 + entry_len as u32;
        let stored_ref = if kind == 2 {
            member_offset ^ 0x1f4e0c8d
        } else {
            member_offset
        };

        let mut buf = Vec::new();
        // Directory header (22 bytes)
        buf.extend_from_slice(&0x5e70ac54u32.to_le_bytes());
        buf.extend_from_slice(&0x111u16.to_le_bytes());
        buf.extend_from_slice(&0xb335u32.to_le_bytes());
        buf.extend_from_slice(&0xffu32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes()); // count = 1
        buf.extend_from_slice(&1u32.to_le_bytes());
        // Directory entry
        buf.extend_from_slice(&entry_len.to_le_bytes());
        buf.extend_from_slice(&stored_ref.to_le_bytes());
        buf.extend_from_slice(&kind.to_le_bytes());
        buf.extend_from_slice(&name_utf16);
        assert_eq!(buf.len(), member_offset as usize);

        // Member header
        buf.extend_from_slice(&magic.to_le_bytes());
        buf.extend_from_slice(&0x111u16.to_le_bytes());
        buf.extend_from_slice(&0xb335u32.to_le_bytes());
        buf.extend_from_slice(&key_index.to_le_bytes());
        if magic == 0x2ae905fa {
            buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        } else if magic == 0x16ccf80a {
            buf.extend_from_slice(&[1, 0, 0, 0, 0]);
            buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
            buf.extend_from_slice(&[0; 4]);
        } else {
            buf.extend_from_slice(&[1, 0, 0, 0, 0]);
            buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        }
        buf.extend_from_slice(payload);
        buf
    }

    fn minimal_wav(pcm_bytes: usize) -> Vec<u8> {
        let mut wav = Vec::with_capacity(44 + pcm_bytes);
        let riff_size = (36 + pcm_bytes) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&48000u32.to_le_bytes());
        wav.extend_from_slice(&192000u32.to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm_bytes as u32).to_le_bytes());
        wav.resize(44 + pcm_bytes, 0x12);
        wav
    }

    #[test]
    fn kidx_0x100_plaintext_ksp_script_and_wav_ir_are_not_xor_corrupted() {
        // Large (>64 KiB) plaintext KSP script with magic=0x2ae905fa and kidx=0x100.
        let mut script = b"{ Compiled on Fri Aug 14 04:22:45 2020 }\r\non init\r\n".to_vec();
        while script.len() < 80 * 1024 {
            script.extend_from_slice(b"  declare $v := 1\r\n");
        }
        script.extend_from_slice(b"end on\r\n");

        let ksp_archive_bytes =
            build_single_member_archive("Orchestral.txt", 4, 0x2ae905fa, 0x100, &script);
        let ksp_archive = Archive::read(Cursor::new(&ksp_archive_bytes)).unwrap();
        let entry = ksp_archive.find("Orchestral.txt").unwrap();
        assert!(
            !entry.encoded,
            "plaintext KSP script must not be marked encoded"
        );
        let key = XorKey(0xA5);
        // Even when a LibraryKey is supplied, plaintext KSP must NOT be XORed!
        let read_back = ksp_archive
            .read_entry_with_key(
                Cursor::new(&ksp_archive_bytes),
                "Orchestral.txt",
                Some(&key),
            )
            .unwrap();
        assert_eq!(read_back, script);

        // Plaintext WAV IR with magic=0x16ccf80a and kidx=0x100.
        let wav = minimal_wav(1024);
        let wav_archive_bytes =
            build_single_member_archive("Sordino IR.wav", 2, 0x16ccf80a, 0x100, &wav);
        let wav_archive = Archive::read(Cursor::new(&wav_archive_bytes)).unwrap();
        let wav_entry = wav_archive.find("Sordino IR.wav").unwrap();
        assert!(
            !wav_entry.encoded,
            "plaintext WAV IR must not be marked encoded"
        );
        let wav_read_back = wav_archive
            .read_entry_with_key(
                Cursor::new(&wav_archive_bytes),
                "Sordino IR.wav",
                Some(&key),
            )
            .unwrap();
        assert_eq!(wav_read_back, wav);
    }

    #[test]
    fn kidx_0x100_encrypted_wav_and_ksp_remain_encoded_and_decrypt_with_key() {
        let key = XorKey(0x5A);
        let wav_plain = minimal_wav(512);
        let mut wav_enc = wav_plain.clone();
        crate::nis::LibraryKey::apply(&key, &mut wav_enc);

        let archive_bytes =
            build_single_member_archive("Encrypted.wav", 2, 0x16ccf80a, 0x100, &wav_enc);
        let archive = Archive::read(Cursor::new(&archive_bytes)).unwrap();
        let entry = archive.find("Encrypted.wav").unwrap();
        assert!(entry.encoded, "encrypted WAV must stay marked encoded");
        assert!(archive
            .read_entry(Cursor::new(&archive_bytes), "Encrypted.wav")
            .is_err());
        let decrypted = archive
            .read_entry_with_key(Cursor::new(&archive_bytes), "Encrypted.wav", Some(&key))
            .unwrap();
        assert_eq!(decrypted, wav_plain);
    }

    /// Virtual sparse reader supporting >4 GiB lengths without allocating gigabytes of RAM.
    struct SparseReader {
        prefix: Vec<u8>,
        total_len: u64,
        pos: u64,
    }

    impl Read for SparseReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.pos >= self.total_len {
                return Ok(0);
            }
            let avail = (self.total_len - self.pos).min(buf.len() as u64) as usize;
            for (i, slot) in buf[..avail].iter_mut().enumerate() {
                let at = self.pos + i as u64;
                *slot = self.prefix.get(at as usize).copied().unwrap_or(0);
            }
            self.pos += avail as u64;
            Ok(avail)
        }
    }

    impl Seek for SparseReader {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            let next = match pos {
                SeekFrom::Start(n) => n as i128,
                SeekFrom::End(n) => self.total_len as i128 + n as i128,
                SeekFrom::Current(n) => self.pos as i128 + n as i128,
            };
            if next < 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "negative seek",
                ));
            }
            self.pos = next as u64;
            Ok(self.pos)
        }
    }

    #[test]
    fn member_header_reads_full_u64_size_above_4_gib() {
        let large_size: u64 = (1u64 << 32) + 0x1234;
        for (magic, hdr_len, size_at) in [(0x2ae905fau32, 22u64, 14usize), (0x16ccf80au32, 31, 19)]
        {
            let mut prefix = vec![0u8; 64];
            prefix[0..4].copy_from_slice(&magic.to_le_bytes());
            prefix[4..6].copy_from_slice(&0x111u16.to_le_bytes());
            prefix[10..14].copy_from_slice(&0xffu32.to_le_bytes());
            prefix[size_at..size_at + 8].copy_from_slice(&large_size.to_le_bytes());

            let total_len = hdr_len + large_size;
            let mut reader = SparseReader {
                prefix,
                total_len,
                pos: 0,
            };
            let mut e = entry(0);
            check(&mut reader, &mut e, total_len).unwrap();
            assert!(e.valid, "issue={:?}", e.issue);
            assert_eq!(e.offset, hdr_len);
            assert_eq!(e.size, large_size);
        }
    }

    #[test]
    fn legacy_cipher_index_uses_caller_key_and_nks_archive_parses() {
        let key = XorKey(0x3C);
        let plain = b"legacy sample payload 1234567890";
        let mut enc = plain.to_vec();
        crate::nis::LibraryKey::apply(&key, &mut enc);

        // Standalone NKSArchive (0x4916e63c) with non-v0x100 legacy key_index 0x05.
        let mut nks_arch = Vec::new();
        nks_arch.extend_from_slice(&0x4916e63cu32.to_le_bytes());
        nks_arch.extend_from_slice(&0x110u16.to_le_bytes());
        nks_arch.extend_from_slice(&0u32.to_le_bytes());
        nks_arch.extend_from_slice(&0x05u32.to_le_bytes()); // legacy cipher index
        nks_arch.extend_from_slice(&[0; 5]);
        nks_arch.extend_from_slice(&(enc.len() as u64).to_le_bytes());
        nks_arch.extend_from_slice(&enc);

        let archive = Archive::read(Cursor::new(&nks_arch)).unwrap();
        assert_eq!(archive.entries.len(), 1);
        let entry = archive.find("member_0000").unwrap();
        assert_eq!(entry.key_index, 0x05);
        assert!(entry.encoded);
        assert!(archive
            .read_entry(Cursor::new(&nks_arch), "member_0000")
            .is_err());
        let decrypted = archive
            .read_entry_with_key(Cursor::new(&nks_arch), "member_0000", Some(&key))
            .unwrap();
        assert_eq!(decrypted, plain);
    }

    #[test]
    fn corpus_nkr_plaintext_and_encrypted_classification() {
        let Ok(root) = std::env::var("NI_FILE_CORPUS_DIR") else {
            return;
        };
        let mut stack = vec![std::path::PathBuf::from(root)];
        let mut nkrs = Vec::new();
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("nkr"))
                {
                    nkrs.push(path);
                }
            }
        }
        nkrs.sort();
        assert!(!nkrs.is_empty(), "expected .nkr files in corpus");
        for path in nkrs {
            let mut file = std::fs::File::open(&path).unwrap();
            let archive = Archive::read(&mut file).unwrap();
            let filename = path.file_name().unwrap().to_string_lossy();
            let total = archive.members().count();
            let clear = archive.members().filter(|e| !e.encoded).count();
            let enc = archive.members().filter(|e| e.encoded).count();
            println!("{filename}: total={total} clear={clear} encoded={enc}");

            if filename == "Pyramid v1.0.0.nkr" {
                let mut scripts_ok = 0usize;
                let mut wavs_ok = 0usize;
                for member in archive.members() {
                    assert!(
                        !member.encoded,
                        "expected plaintext in Pyramid v1.0.0.nkr: {}",
                        member.name
                    );
                    if member.name.starts_with("Resources/scripts/")
                        && member.name.ends_with(".txt")
                    {
                        let data = archive.read_entry(&mut file, &member.name).unwrap();
                        assert!(
                            !data.contains(&0),
                            "KSP script must not contain NUL bytes: {}",
                            member.name
                        );
                        let text = crate::kontakt::objects::BParScript::decode_source(data);
                        assert!(
                            text.starts_with("{ Compiled on") && text.contains("on init"),
                            "unexpected KSP header in {}",
                            member.name
                        );
                        scripts_ok += 1;
                    } else if member.name.starts_with("Resources/ir_samples/")
                        && member.name.ends_with(".wav")
                    {
                        let data = archive.read_entry(&mut file, &member.name).unwrap();
                        assert!(
                            data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE",
                            "WAV IR must start with RIFF....WAVE: {}",
                            member.name
                        );
                        wavs_ok += 1;
                    }
                }
                assert_eq!(scripts_ok, 3, "expected 3 plaintext KSP scripts");
                assert_eq!(wavs_ok, 4, "expected 4 plaintext WAV IRs");
            } else if matches!(
                filename.as_ref(),
                "Pyramid - Areia.nkr" | "Afflatus_Brass.nkr" | "Pyramid - Dolce.nkr"
            ) {
                // Every kidx=0x100 member in genuinely encrypted NKRs must stay encoded!
                for member in archive.members() {
                    if member.key_index == 0x100 {
                        assert!(
                            member.encoded,
                            "encrypted member falsely marked plaintext: {filename}:{}",
                            member.name
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn v100_fixed_135b_dirents_and_builtin_32_xor_keys_decrypt_by_absolute_offset() {
        // Build a v0x0100 archive with root -> subdir "Samples" -> 2 files:
        // 1) key_index = 0 (built-in key #0, encrypted with absolute-offset phasing)
        // 2) key_index = 0xff (plaintext despite 0x16ccf80a magic)
        let plain0 = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x02\x00";
        let plain1 = b"PLAINTEXT_V100_PAYLOAD";

        let root_off = 0usize;
        let sub_off = 22 + 135; // root header + 1 v100 dirent
        let f0_off = sub_off + 22 + 2 * 135; // sub header + 2 v100 dirents
        let f0_payload_off = f0_off + 31;
        let f1_off = f0_payload_off + plain0.len();

        let mut buf = Vec::new();
        // Root directory (v0x100, count = 1 -> "Samples" at sub_off)
        buf.extend_from_slice(&0x5e70_ac54u32.to_le_bytes());
        buf.extend_from_slice(&0x0100u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        let mut dir_ent = [0u8; 135];
        dir_ent[..7].copy_from_slice(b"Samples");
        dir_ent[129..133].copy_from_slice(&(sub_off as u32).to_le_bytes());
        dir_ent[133..135].copy_from_slice(&1u16.to_le_bytes()); // directory
        buf.extend_from_slice(&dir_ent);
        assert_eq!(buf.len(), sub_off);

        // Subdirectory (v0x100, count = 2 -> "k0.wav", "plain.bin")
        buf.extend_from_slice(&0x5e70_ac54u32.to_le_bytes());
        buf.extend_from_slice(&0x0100u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        let mut f0_ent = [0u8; 135];
        f0_ent[..6].copy_from_slice(b"k0.wav");
        f0_ent[129..133].copy_from_slice(&(f0_off as u32).to_le_bytes());
        f0_ent[133..135].copy_from_slice(&2u16.to_le_bytes()); // file
        buf.extend_from_slice(&f0_ent);
        let mut f1_ent = [0u8; 135];
        f1_ent[..9].copy_from_slice(b"plain.bin");
        f1_ent[129..133].copy_from_slice(&(f1_off as u32).to_le_bytes());
        f1_ent[133..135].copy_from_slice(&2u16.to_le_bytes()); // file
        buf.extend_from_slice(&f1_ent);
        assert_eq!(buf.len(), f0_off);

        // File 0: 0x16ccf80a, version 0x100, key_index = 0
        let mut enc0 = plain0.to_vec();
        assert!(apply_v100_key(0, f0_payload_off as u64, &mut enc0));
        assert_ne!(&enc0, plain0);
        buf.extend_from_slice(&0x16cc_f80au32.to_le_bytes());
        buf.extend_from_slice(&0x0100u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes()); // key_index 0
        buf.extend_from_slice(&[0u8; 5]);
        buf.extend_from_slice(&(enc0.len() as u64).to_le_bytes());
        buf.extend_from_slice(&[0u8; 4]);
        buf.extend_from_slice(&enc0);
        assert_eq!(buf.len(), f1_off);

        // File 1: 0x16ccf80a, version 0x100, key_index = 0xff (plain!)
        buf.extend_from_slice(&0x16cc_f80au32.to_le_bytes());
        buf.extend_from_slice(&0x0100u16.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0xffu32.to_le_bytes());
        buf.extend_from_slice(&[0u8; 5]);
        buf.extend_from_slice(&(plain1.len() as u64).to_le_bytes());
        buf.extend_from_slice(&[0u8; 4]);
        buf.extend_from_slice(plain1);

        let _ = root_off;
        let archive = Archive::read(Cursor::new(&buf)).unwrap();
        let e0 = archive.find("Samples/k0.wav").unwrap();
        assert!(e0.valid);
        assert_eq!(e0.header_version, 0x0100);
        assert_eq!(e0.key_index, 0);
        assert!(e0.encoded);
        assert_eq!(
            archive
                .read_entry(Cursor::new(&buf), "Samples/k0.wav")
                .unwrap(),
            plain0
        );

        let e1 = archive.find("Samples/plain.bin").unwrap();
        assert!(e1.valid);
        assert_eq!(e1.key_index, 0xff);
        assert!(!e1.encoded, "key_index == 0xff must never set encoded");
        assert_eq!(
            archive
                .read_entry(Cursor::new(&buf), "Samples/plain.bin")
                .unwrap(),
            plain1
        );
    }

    #[test]
    fn read_index_with_catalog_indexes_headerless_multipart_volume() {
        // Continuation .nkx volume with NO 0x5e70ac54 root directory: raw member at offset 0.
        let payload = b"MULTIPART_SAMPLE_BYTES";
        let mut vol = Vec::new();
        vol.extend_from_slice(&0x4916_e63cu32.to_le_bytes());
        vol.extend_from_slice(&0x0110u16.to_le_bytes());
        vol.extend_from_slice(&0u32.to_le_bytes());
        vol.extend_from_slice(&0xffu32.to_le_bytes());
        vol.extend_from_slice(&[0u8; 5]);
        vol.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        vol.extend_from_slice(payload);

        let catalog = crate::nkc::Catalog {
            version: 0x0110,
            h1: 0,
            h2: 0,
            h3: 0,
            records: vec![
                crate::nkc::Record {
                    offset: 0,
                    size: 0,
                    kind: crate::nkc::NodeKind::Directory,
                    f3: 0,
                    f4: 0,
                    child_count: 1,
                    name: "Samples".into(),
                },
                crate::nkc::Record {
                    offset: 0,
                    size: payload.len() as u32,
                    kind: crate::nkc::NodeKind::File,
                    f3: 0,
                    f4: 0,
                    child_count: 0,
                    name: "part2.ncw".into(),
                },
            ],
        };

        let archive = Archive::read_index_with_catalog(Cursor::new(&vol), &catalog).unwrap();
        assert_eq!(
            archive
                .read_entry(Cursor::new(&vol), "Samples/part2.ncw")
                .unwrap(),
            payload
        );
    }
}
