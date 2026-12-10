//! Bounded UFS2/v3 records, decrypted names and explicitly keyed member reads.
//! Leaf-table links recover exact member paths; opaque record footers are retained.
//! Some faithfully parsed record fields are retained but unused by this crate.
#![allow(dead_code)]
use super::crypto;
#[path = "ufs_cache.rs"]
mod cache;
use anyhow::{Context, Result, bail, ensure};
#[cfg(any(not(unix), test))]
use std::io::{Read, Seek, SeekFrom};
use std::{
    collections::{HashMap, HashSet},
    fs::{File, Metadata, OpenOptions},
    path::{Path, PathBuf},
};

const HEADER_SIZE: u64 = 320;
const DIRECTORY_TAG: u32 = 0x2fba_3632;
const FILE_TAG: u32 = 0x6758_50e4;
const DESCRIPTOR_TAG: u32 = 0x1847_b398;
const TABLE_TAG: u32 = 0x3ca8_6aaf;
const MAX_RECORDS: usize = 4_000_000;
pub const MAX_MEMBER_SIZE: u64 = 512 << 20;

/// Canonicalizes UFS2 v1/v2 sequential tags (`0x32534655..=0x3253465a`) to v3 tags.
fn canonical_tag(raw: u32, version: u32) -> u32 {
    if version <= 2 {
        match raw {
            0x3253_4655 => 0x3253_4655,
            0x3253_4656 => FILE_TAG,
            0x3253_4657 => DIRECTORY_TAG,
            0x3253_4658 => DESCRIPTOR_TAG,
            0x3253_4659 => 0x4f9c_82ab,
            0x3253_465a => TABLE_TAG,
            _ => raw,
        }
    } else {
        raw
    }
}

fn ensure_safe_component(name: &str, at: u64) -> Result<()> {
    ensure!(
        !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\']),
        "Unsafe UFS path component at {at}"
    );
    Ok(())
}

#[derive(Debug)]
pub struct Header {
    pub version: u32,
    pub uuid: [u8; 16],
    /// Historical API name for the opaque word at +32; it is not a verified file size.
    pub expected_size: u64,
    pub physical_size: u64,
    pub bank_name: String,
    pub root_entry_offset: u64,
    pub encoded_names: bool,
}

#[derive(Debug)]
pub struct NeedsMetadataNamespace;
impl std::fmt::Display for NeedsMetadataNamespace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Encoded UFS names or metadata-protected members require a metadata namespace")
    }
}
impl std::error::Error for NeedsMetadataNamespace {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Offset of the eight-byte payload-length prefix.
    pub offset: u64,
    pub payload_offset: u64,
    pub length: u64,
    pub available: u64,
    pub tag: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    Clear,
    Metadata,
    Content,
    Unknown(u8),
}
impl From<u8> for Protection {
    fn from(mode: u8) -> Self {
        match mode {
            0 => Self::Clear,
            1 => Self::Metadata,
            2 => Self::Content,
            n => Self::Unknown(n),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub record_offset: u64,
    pub name: String,
    pub parent: Option<u64>,
    pub path: Option<String>,
    pub size: u64,
    pub offset: u64,
    pub mode: Protection,
    pub footer: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    pub record_offset: u64,
    pub name: String,
    pub parent: Option<u64>,
    pub path: Option<String>,
    pub children: Vec<u64>,
    pub child_descriptor: u64,
    pub child_index: Option<u64>,
    pub last_child_table: Option<u64>,
    pub child_table: Option<u64>,
    pub child_count: Option<u32>,
    pub footer: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Directory {
    pub files: Vec<Member>,
    pub directories: Vec<Folder>,
    pub records: Vec<Record>,
    pub warnings: Vec<String>,
    /// Deliberately kept out of Debug: it is bank access material.
    pub metadata_key: u64,
}

impl std::fmt::Debug for Directory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Directory")
            .field("files", &self.files)
            .field("directories", &self.directories)
            .field("records", &self.records)
            .field("warnings", &self.warnings)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct Ufs {
    path: PathBuf,
    pub header: Header,
    snapshot: Metadata,
    header_bytes: Vec<u8>,
    // Pin the original inode; operations always use independently opened cursors.
    _snapshot_file: File,
}

fn u64_le(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}
fn u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

fn text(bytes: &[u8]) -> Result<String> {
    let end = bytes
        .iter()
        .position(|&b| b == 0)
        .context("UFS name lacks NUL terminator")?;
    std::str::from_utf8(&bytes[..end])
        .map(str::to_owned)
        .context("UFS name is not UTF-8; check metadata namespace")
}

fn open_regular(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    ensure!(
        file.metadata()?.file_type().is_file(),
        "UFS input is not a regular file"
    );
    Ok(file)
}

fn same_file(before: &Metadata, after: &Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return false;
        }
    }
    // Timestamps detect ordinary in-place writes, not adversarial content changes.
    before.len() == after.len() && before.modified().ok() == after.modified().ok()
}

/// A positioned read that leaves no cursor behind, so loader threads share
/// one handle.
fn read_pinned(file: &File, offset: u64, bytes: &mut [u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(bytes, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut done = 0;
        while done < bytes.len() {
            match file.seek_read(&mut bytes[done..], offset + done as u64)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                n => done += n,
            }
        }
        Ok(())
    }
}

fn read_at(file: &mut File, offset: u64, size: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![0; size];
    read_exact_positioned(file, offset, &mut bytes)?;
    Ok(bytes)
}

fn read_exact_positioned(file: &mut File, offset: u64, bytes: &mut [u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        // One positioned read avoids a separate lseek for every scattered
        // metadata/header range, without inflating bytes or changing framing.
        file.read_exact_at(bytes, offset)
    }
    #[cfg(not(unix))]
    {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(bytes)
    }
}

#[derive(Default, serde::Serialize)]
struct DirectoryIo {
    reads: u64,
    requested_bytes: u64,
    elapsed_ns: u64,
    max_read_ns: u64,
}
fn directory_read_at(
    file: &mut File,
    offset: u64,
    size: usize,
    audit: Option<&mut DirectoryIo>,
) -> Result<Vec<u8>> {
    let mut bytes = vec![0; size];
    directory_read_into(file, offset, &mut bytes, audit)?;
    Ok(bytes)
}
fn directory_read_into(
    file: &mut File,
    offset: u64,
    bytes: &mut [u8],
    audit: Option<&mut DirectoryIo>,
) -> Result<()> {
    let start = audit.as_ref().map(|_| std::time::Instant::now());
    let result = read_exact_positioned(file, offset, bytes).map_err(Into::into);
    if let (Some(audit), Some(start)) = (audit, start) {
        let elapsed = start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        audit.reads += 1;
        audit.requested_bytes += bytes.len() as u64;
        audit.elapsed_ns = audit.elapsed_ns.saturating_add(elapsed);
        audit.max_read_ns = audit.max_read_ns.max(elapsed);
    }
    result
}

/// Experimental, bounded, aligned lookahead for record headers only. Metadata
/// and resource payload reads keep their exact existing ranges. A zero window
/// uses direct reads and the same fixed stack header as the buffered oracle.
struct HeaderWindow {
    physical_size: u64,
    bytes: Vec<u8>,
    offset: Option<u64>,
    valid: usize,
}
impl HeaderWindow {
    fn configured_size() -> usize {
        std::env::var("KONTRA_UFS_HEADER_WINDOW_BYTES")
            .ok()
            .and_then(|s| s.parse().ok())
            .filter(|size| matches!(*size, 512 | 4096 | 8192 | 65536))
            .unwrap_or(0)
    }
    fn new(physical_size: u64, size: usize) -> Self {
        Self {
            physical_size,
            bytes: vec![0; size],
            offset: None,
            valid: 0,
        }
    }
    #[cfg(test)]
    fn read_into(
        &mut self,
        file: &mut File,
        offset: u64,
        output: &mut [u8],
        audit: Option<&mut DirectoryIo>,
    ) -> Result<()> {
        self.read_into_with_lookahead(file, offset, output, true, audit)
    }
    fn read_into_with_lookahead(
        &mut self,
        file: &mut File,
        offset: u64,
        output: &mut [u8],
        allow_lookahead: bool,
        mut audit: Option<&mut DirectoryIo>,
    ) -> Result<()> {
        ensure!(
            offset
                .checked_add(output.len() as u64)
                .is_some_and(|end| end <= self.physical_size),
            "UFS header range exceeds physical container"
        );
        if self.bytes.is_empty() {
            return directory_read_into(file, offset, output, audit);
        }
        let mut copied = 0;
        while copied < output.len() {
            let at = offset + copied as u64;
            if self
                .offset
                .is_none_or(|start| at < start || at - start >= self.valid as u64)
            {
                if !allow_lookahead {
                    return directory_read_into(file, at, &mut output[copied..], audit);
                }
                let start = at / self.bytes.len() as u64 * self.bytes.len() as u64;
                let valid = (self.physical_size - start).min(self.bytes.len() as u64) as usize;
                directory_read_into(file, start, &mut self.bytes[..valid], audit.as_deref_mut())?;
                self.offset = Some(start);
                self.valid = valid;
            }
            let index = (at - self.offset.unwrap()) as usize;
            let count = (output.len() - copied).min(self.valid - index);
            output[copied..copied + count].copy_from_slice(&self.bytes[index..index + count]);
            copied += count;
        }
        Ok(())
    }
}
fn elapsed_ms(start: Option<std::time::Instant>) -> f64 {
    start.map_or(0., |start| start.elapsed().as_secs_f64() * 1000.)
}

fn member_path(
    mut offset: u64,
    names: &HashMap<u64, &str>,
    parents: &HashMap<u64, u64>,
    root: Option<u64>,
) -> Result<Option<String>> {
    let mut parts = Vec::new();
    for _ in 0..256 {
        if Some(offset) == root && !parents.contains_key(&offset) {
            parts.reverse();
            let path = parts.join("/");
            ensure!(path.len() <= 4096, "UFS member path exceeds resource limit");
            return Ok(Some(path));
        }
        let name = names.get(&offset).context("Missing UFS path metadata")?;
        ensure!(
            !name.is_empty() && !matches!(*name, "." | "..") && !name.contains(['/', '\\']),
            "Unsafe UFS path component at record {offset}"
        );
        parts.push(*name);
        let Some(parent) = parents.get(&offset) else {
            return Ok(None);
        };
        offset = *parent;
    }
    bail!("UFS member path exceeds depth limit or contains a directory cycle")
}

impl Ufs {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file =
            open_regular(path).with_context(|| format!("Opening UFS {}", path.display()))?;
        let snapshot = file.metadata()?;
        let physical_size = snapshot.len();
        ensure!(physical_size >= HEADER_SIZE, "UFS header is truncated");
        let bytes = read_at(&mut file, 0, HEADER_SIZE as usize)?;
        ensure!(
            bytes.iter().any(|&b| b != 0),
            "UFS header is zero-filled; the bank file is incomplete or damaged"
        );
        if &bytes[..5] == b"UviFS" || &bytes[..5] == b"UVI S" {
            bail!(
                "Legacy UFS1 container detected; UFS1 volumes are not supported (expected UFS2 v1..=v3)"
            );
        }
        ensure!(&bytes[..4] == b"UFS2", "Expected UFS2 container");
        ensure!(
            same_file(&snapshot, &file.metadata()?),
            "UFS bank changed while reading header"
        );
        let version = u32_le(&bytes[4..8]);
        ensure!(
            (1..=3).contains(&version),
            "Unsupported UFS version {version}"
        );
        Ok(Self {
            path: path.to_owned(),
            header: Header {
                version,
                uuid: bytes[8..24].try_into().unwrap(),
                expected_size: u64_le(&bytes[32..40]),
                physical_size,
                bank_name: text(&bytes[48..304])?,
                root_entry_offset: u64_le(&bytes[40..48]),
                encoded_names: bytes[304] != 0,
            },
            snapshot,
            header_bytes: bytes,
            _snapshot_file: file,
        })
    }

    /// Both snapshots pin the same unchanged bank file.
    pub fn same_bank(&self, other: &Ufs) -> bool {
        self.path == other.path
            && same_file(&self.snapshot, &other.snapshot)
            && self.header_bytes == other.header_bytes
    }

    /// Fills `bytes` from `offset` through the pinned handle, once the bank
    /// on disk is checked to be the one opened. A load reads thousands of
    /// members and sample headers: one stat each, not an open of the bank
    /// and a re-read of its header. Positioned, so threads share the handle.
    pub fn read_exact_at(&self, offset: u64, bytes: &mut [u8]) -> Result<()> {
        ensure!(
            same_file(&self.snapshot, &std::fs::metadata(&self.path)?),
            "UFS bank changed since header snapshot; reload bank"
        );
        read_pinned(&self._snapshot_file, offset, bytes)?;
        self.check_snapshot(&self._snapshot_file)
    }

    pub fn check_snapshot(&self, file: &File) -> Result<()> {
        ensure!(
            same_file(&self.snapshot, &file.metadata()?),
            "UFS bank changed since header snapshot; reload bank"
        );
        Ok(())
    }

    // The returned private cursor is positioned after the validated header.
    pub fn open_snapshot(&self) -> Result<File> {
        let mut file = open_regular(&self.path)?;
        self.check_snapshot(&file)?;
        ensure!(
            read_at(&mut file, 0, HEADER_SIZE as usize)? == self.header_bytes,
            "UFS bank header changed since snapshot; reload bank"
        );
        self.check_snapshot(&file)?;
        Ok(file)
    }

    /// Walk the length-prefixed record chain without scanning opaque resource bytes.
    pub fn records(&self) -> Result<Vec<Record>> {
        self.records_profiled(None, HeaderWindow::configured_size(), true)
    }
    fn records_profiled(
        &self,
        mut audit: Option<&mut DirectoryIo>,
        window_size: usize,
        locality_gate: bool,
    ) -> Result<Vec<Record>> {
        let mut file = self.open_snapshot()?;
        let mut window = HeaderWindow::new(self.header.physical_size, window_size);
        let mut records = Vec::new();
        let mut offset = HEADER_SIZE;
        let mut allow_lookahead = !locality_gate;
        while offset < self.header.physical_size {
            ensure!(
                records.len() < MAX_RECORDS,
                "UFS exceeds record resource limit"
            );
            ensure!(
                self.header.physical_size - offset >= 8,
                "Truncated UFS record length at {offset}"
            );
            // Length and tag in one read: the walk visits every record of
            // multi-gigabyte banks.
            let mut head = [0; 12];
            let head_size = (self.header.physical_size - offset).min(12) as usize;
            window.read_into_with_lookahead(
                &mut file,
                offset,
                &mut head[..head_size],
                allow_lookahead,
                audit.as_deref_mut(),
            )?;
            let length = u64_le(&head[..head_size]);
            let payload_offset = offset + 8;
            let available = length.min(self.header.physical_size - payload_offset);
            let tag = (available >= 4 && head_size == 12)
                .then(|| canonical_tag(u32_le(&head[8..12]), self.header.version));
            records.push(Record {
                offset,
                payload_offset,
                length,
                available,
                tag,
            });
            if available < length {
                break;
            }
            offset = payload_offset
                .checked_add(length)
                .context("UFS record offset overflow")?;
            // A preceding short record establishes locality. An isolated
            // sample header following a long opaque payload remains a direct
            // read, avoiding one whole page of readahead for every sample.
            allow_lookahead = !locality_gate || length <= window_size.saturating_sub(8) as u64;
        }
        self.check_snapshot(&file)?;
        Ok(records)
    }

    /// The members below the root folder whose name passes `keep`, with
    /// their paths, found by following folder links from the root entry.
    /// Unlike [`Self::decode_directory`], it does not walk the record chain,
    /// which visits every sample of a bank (140 000 scattered reads in an
    /// 18 GB one). It reads only folders, their child tables and the kept
    /// members. A name `keep` rejects is taken to be a member, not a folder.
    pub fn list_members(
        &self,
        namespace: &[u8],
        keep: impl Fn(&str) -> bool,
    ) -> Result<Vec<Member>> {
        self.walk_tree(namespace, keep, |_| false, false)
            .map(|d| d.files)
    }

    /// Decodes the full directory tree in O(folders + files) by following
    /// `root_entry_offset -> Descriptor -> Table` links without walking the
    /// linear record chain across sample payloads.
    pub fn decode_directory_tree(&self, namespace: &[u8]) -> Result<Directory> {
        self.walk_tree(namespace, |_| true, |_| false, true)
    }

    /// Like [`Self::decode_directory_tree`], but skips reading the scattered
    /// per-file metadata records for entries where `defer(name)` returns true
    /// (typically audio samples). Deferred entries carry exact `record_offset`,
    /// `name`, `parent`, and `path`, with `offset == 0`, and can be resolved on
    /// demand via [`Self::resolve_member`].
    pub fn decode_directory_tree_lazy(
        &self,
        namespace: &[u8],
        defer: impl Fn(&str) -> bool,
    ) -> Result<Directory> {
        self.walk_tree(namespace, |_| true, defer, true)
    }

    /// Resolves a deferred member (one with `offset == 0` returned by
    /// [`Self::decode_directory_tree_lazy`]) by reading its single file record.
    pub fn resolve_member(&self, member: &Member) -> Result<Member> {
        if member.offset != 0 {
            return Ok(member.clone());
        }
        let start = member.record_offset;
        ensure!(start >= HEADER_SIZE, "UFS member offset points into header");
        let payload = start + 8;
        let have = self.header.physical_size.saturating_sub(payload).min(289) as usize;
        ensure!(have >= 277, "UFS file record at {start} is truncated");
        let mut buf = [0u8; 8 + 289];
        let slice = &mut buf[..8 + have];
        self.read_exact_at(start, slice)?;
        let rec_len = u64_le(&slice[..8]).min(have as u64) as usize;
        ensure!(rec_len >= 277, "UFS file record at {start} is truncated");
        let b = &slice[8..8 + rec_len];
        let tag = canonical_tag(u32_le(&b[..4]), self.header.version);
        ensure!(
            tag == FILE_TAG,
            "UFS record at {start} is not a file ({tag:#x})"
        );
        Ok(Member {
            record_offset: start,
            name: member.name.clone(),
            parent: member.parent,
            path: member.path.clone(),
            size: u64_le(&b[260..268]),
            offset: u64_le(&b[268..276]),
            mode: b[276].into(),
            footer: b[277..].to_vec(),
        })
    }

    fn walk_tree(
        &self,
        namespace: &[u8],
        keep: impl Fn(&str) -> bool,
        defer: impl Fn(&str) -> bool,
        collect_folders: bool,
    ) -> Result<Directory> {
        if self.header.encoded_names {
            if self.header.version <= 2 {
                bail!(
                    "UFS2 v{} encrypted metadata names require legacy key material",
                    self.header.version
                );
            }
            if namespace.is_empty() {
                return Err(NeedsMetadataNamespace.into());
            }
        }
        let key = crypto::metadata_key(namespace, &self.header.bank_name);
        let version = self.header.version;
        let physical_size = self.header.physical_size;
        let mut file = self.open_snapshot()?;
        // The record whose payload starts at `payload`: its canonical tag and
        // up to `want` payload bytes (fewer at the end of the file).
        let read_vec = |file: &mut File, payload: u64, want: u64| -> Result<(u32, Vec<u8>)> {
            let start = payload
                .checked_sub(8)
                .filter(|&s| s >= HEADER_SIZE)
                .context("UFS link points into the header")?;
            let have = physical_size.saturating_sub(payload).min(want);
            ensure!(have >= 4, "UFS link at {payload} is past the end");
            let mut bytes = vec![0; 8 + have as usize];
            read_exact_positioned(file, start, &mut bytes)?;
            // Only what the record holds; the rest belongs to the next one.
            bytes.truncate(8 + have.min(u64_le(&bytes[..8])) as usize);
            ensure!(bytes.len() >= 12, "UFS record at {start} is empty");
            let payload_bytes = bytes.split_off(8);
            Ok((
                canonical_tag(u32_le(&payload_bytes[..4]), version),
                payload_bytes,
            ))
        };
        let expect = |(tag, bytes): (u32, Vec<u8>), want: u32, need: usize| {
            ensure!(
                tag == want && bytes.len() >= need,
                "UFS link does not point at the expected record"
            );
            Ok(bytes)
        };
        let mut members = Vec::new();
        let mut directories = Vec::new();
        let mut tables = HashSet::new();
        let mut seen_folders = HashSet::new();
        let root = self.header.root_entry_offset;
        let root_bytes = expect(read_vec(&mut file, root, 272)?, DIRECTORY_TAG, 268)?;
        seen_folders.insert(root);
        let mut folders: Vec<(u64, Option<u64>, String, String, Vec<u8>)> =
            vec![(root, None, String::new(), String::new(), root_bytes)];
        let mut child_buf = [0u8; 8 + 289];
        while let Some((folder, parent_record, folder_name, prefix, bytes)) = folders.pop() {
            let descriptor_off = u64_le(&bytes[260..268]);
            let descriptor = expect(read_vec(&mut file, descriptor_off, 28)?, DESCRIPTOR_TAG, 28)?;
            let child_index = u64_le(&descriptor[4..12]);
            let first_table = u64_le(&descriptor[12..20]);
            let last_table = u64_le(&descriptor[20..28]);
            let mut table = first_table;
            let mut previous = u64::MAX;
            let mut batch: Vec<(usize, String, u64)> = Vec::new();
            while table != u64::MAX {
                ensure!(
                    tables.insert(table) && tables.len() < MAX_RECORDS,
                    "UFS child tables loop or exceed the record limit"
                );
                let count =
                    u32_le(&expect(read_vec(&mut file, table, 8)?, TABLE_TAG, 8)?[4..8]) as usize;
                let used = 24usize
                    .checked_add(count.checked_mul(264).context("UFS table size overflow")?)
                    .context("UFS table size overflow")?;
                let mut entries =
                    expect(read_vec(&mut file, table, used as u64)?, TABLE_TAG, used)?;
                for i in 0..count {
                    let at = 8 + i * 264;
                    ensure!(
                        entries[at..at + 264].iter().any(|&b| b != 0),
                        "UFS child table at {table} entry {i} is zero-filled; \
                         the bank file is incomplete or damaged"
                    );
                    if self.header.encoded_names {
                        crypto::transform(&mut entries[at..at + 256], key, table + at as u64);
                    }
                    let name = text(&entries[at..at + 256])?;
                    ensure_safe_component(&name, table + at as u64)?;
                    if !keep(&name) {
                        continue;
                    }
                    let child = u64_le(&entries[at + 256..at + 264]);
                    let order = batch.len();
                    batch.push((order, name, child));
                }
                let link_at = 8 + count * 264;
                ensure!(
                    u64_le(&entries[link_at..link_at + 8]) == previous,
                    "UFS child table at {table} has inconsistent previous link"
                );
                previous = table;
                table = u64_le(&entries[link_at + 8..link_at + 16]);
            }
            ensure!(
                previous == last_table,
                "UFS directory record {} has inconsistent last table",
                folder - 8
            );
            let mut folder_children: Vec<(usize, u64)> = if collect_folders {
                Vec::with_capacity(batch.len())
            } else {
                Vec::new()
            };
            let mut eager = Vec::new();
            for (order, name, child) in batch {
                let start = child
                    .checked_sub(8)
                    .filter(|&s| s >= HEADER_SIZE)
                    .context("UFS link points into the header")?;
                if defer(&name) {
                    ensure!(
                        members.len() < MAX_RECORDS,
                        "UFS exceeds record resource limit"
                    );
                    if collect_folders {
                        folder_children.push((order, start));
                    }
                    let path = format!("{prefix}{name}");
                    members.push(Member {
                        record_offset: start,
                        name,
                        parent: Some(folder - 8),
                        path: Some(path),
                        size: 0,
                        offset: 0,
                        mode: Protection::Clear,
                        footer: Vec::new(),
                    });
                } else {
                    eager.push((order, name, child, start));
                }
            }
            // Sort by physical offset so eager child metadata reads hit sequential OS pages.
            eager.sort_unstable_by_key(|&(_, _, child, _)| child);
            for (order, name, child, start) in eager {
                let have = physical_size.saturating_sub(child).min(289) as usize;
                ensure!(have >= 4, "UFS link at {child} is past the end");
                let slice = &mut child_buf[..8 + have];
                read_exact_positioned(&mut file, start, slice)?;
                let rec_len = u64_le(&slice[..8]).min(have as u64) as usize;
                ensure!(rec_len >= 4, "UFS record at {start} is empty");
                let b = &slice[8..8 + rec_len];
                let tag = canonical_tag(u32_le(&b[..4]), version);
                let path = format!("{prefix}{name}");
                match tag {
                    DIRECTORY_TAG if b.len() >= 268 => {
                        ensure!(
                            seen_folders.insert(child) && seen_folders.len() < MAX_RECORDS,
                            "UFS directory tree contains a cycle or exceeds limit at {child}"
                        );
                        if collect_folders {
                            folder_children.push((order, start));
                        }
                        folders.push((
                            child,
                            Some(folder - 8),
                            name,
                            format!("{path}/"),
                            b.to_vec(),
                        ));
                    }
                    FILE_TAG if b.len() >= 277 => {
                        ensure!(
                            members.len() < MAX_RECORDS,
                            "UFS exceeds record resource limit"
                        );
                        if collect_folders {
                            folder_children.push((order, start));
                        }
                        members.push(Member {
                            record_offset: start,
                            name,
                            parent: Some(folder - 8),
                            path: Some(path),
                            size: u64_le(&b[260..268]),
                            offset: u64_le(&b[268..276]),
                            mode: b[276].into(),
                            footer: b[277..].to_vec(),
                        });
                    }
                    _ => bail!("UFS child {path} has an unknown record ({tag:#x})"),
                }
            }
            if collect_folders {
                folder_children.sort_unstable_by_key(|&(order, _)| order);
                let children: Vec<u64> = folder_children.into_iter().map(|(_, off)| off).collect();
                let child_count = Some(children.len() as u32);
                let folder_path = if parent_record.is_none() {
                    Some(String::new())
                } else {
                    Some(prefix.trim_end_matches('/').to_owned())
                };
                directories.push(Folder {
                    record_offset: folder - 8,
                    name: folder_name,
                    parent: parent_record,
                    path: folder_path,
                    children,
                    child_descriptor: descriptor_off,
                    child_index: Some(child_index),
                    last_child_table: Some(last_table),
                    child_table: Some(first_table),
                    child_count,
                    footer: bytes[268..].to_vec(),
                });
            }
        }
        if namespace.is_empty() && members.iter().any(|m| m.mode == Protection::Metadata) {
            return Err(NeedsMetadataNamespace.into());
        }
        self.check_snapshot(&file)?;
        Ok(Directory {
            files: members,
            directories,
            records: Vec::new(),
            warnings: Vec::new(),
            metadata_key: key,
        })
    }

    pub fn decode_directory(&self, namespace: &[u8]) -> Result<Directory> {
        // The product cache is metadata-only and remains outside scanner runs.
        // Unit fixtures call cache load/store explicitly in their owned directory.
        let read_only = std::env::var_os("KONTRA_UFS_CACHE_READ_ONLY").is_some();
        if !cfg!(test)
            && let Some(root) =
                cache::root(std::env::var_os("KONTRA_SCAN_ACTIVE").is_some() && !read_only)
        {
            return self.decode_directory_cached_policy(namespace, &root, !read_only);
        }
        self.decode_directory_window(namespace, HeaderWindow::configured_size())
    }
    fn decode_directory_cached(&self, namespace: &[u8], root: &Path) -> Result<Directory> {
        self.decode_directory_cached_policy(namespace, root, true)
    }
    fn decode_directory_cached_policy(
        &self,
        namespace: &[u8],
        root: &Path,
        write: bool,
    ) -> Result<Directory> {
        if let Some(stamp) = cache::stamp(self, namespace) {
            if let Some(directory) = cache::load(root, self, namespace, stamp) {
                return Ok(directory);
            }
            let directory =
                self.decode_directory_window(namespace, HeaderWindow::configured_size())?;
            if write {
                cache::store(root, self, namespace, stamp, &directory);
            }
            return Ok(directory);
        }
        self.decode_directory_window(namespace, HeaderWindow::configured_size())
    }
    fn decode_directory_window(&self, namespace: &[u8], window_size: usize) -> Result<Directory> {
        self.decode_directory_policy(namespace, window_size, true)
    }
    fn decode_directory_policy(
        &self,
        namespace: &[u8],
        window_size: usize,
        locality_gate: bool,
    ) -> Result<Directory> {
        // Fixed aggregates only: no per-record events, names, keys or payloads.
        // Disabled runs do not create timing clocks.
        let audit = std::env::var_os("KONTRA_AUDIT_UFS_DIRECTORY").is_some();
        let phase_start = || audit.then(std::time::Instant::now);
        let mut records_io = DirectoryIo::default();
        let mut metadata_io = DirectoryIo::default();
        let mut children_io = DirectoryIo::default();
        let mut metadata_transform_ns = 0u64;
        let mut child_transform_ns = 0u64;
        let mut transform_bytes = 0u64;
        let total_start = phase_start();
        let io_before = audit.then(|| process_read_counters()).flatten();
        if self.header.encoded_names {
            if self.header.version <= 2 {
                bail!(
                    "UFS2 v{} encrypted metadata names require legacy key material",
                    self.header.version
                );
            }
            if namespace.is_empty() {
                return Err(NeedsMetadataNamespace.into());
            }
        }
        let start = phase_start();
        let records =
            self.records_profiled(audit.then_some(&mut records_io), window_size, locality_gate)?;
        let record_chain_ms = elapsed_ms(start);
        let start = phase_start();
        let key = crypto::metadata_key(namespace, &self.header.bank_name);
        let namespace_ms = elapsed_ms(start);
        let mut directory = Directory {
            files: Vec::new(),
            directories: Vec::new(),
            records,
            warnings: Vec::new(),
            metadata_key: key,
        };
        let mut file = self.open_snapshot()?;
        let start = phase_start();
        for record in &directory.records {
            if record.available < record.length {
                directory.warnings.push(format!(
                    "Record at {} has {} of {} payload bytes; unavailable tail preserved",
                    record.offset, record.available, record.length
                ));
            }
            if let Some(DIRECTORY_TAG | FILE_TAG) = record.tag {
                let is_file = record.tag == Some(FILE_TAG);
                let required = if is_file { 277 } else { 268 };
                ensure!(
                    record.available >= required,
                    "Truncated UFS metadata record at {}",
                    record.offset
                );
                ensure!(
                    record.length == if is_file { 289 } else { 272 },
                    "Unexpected UFS metadata record length at {}",
                    record.offset
                );
                let mut bytes = directory_read_at(
                    &mut file,
                    record.payload_offset,
                    record.available as usize,
                    audit.then_some(&mut metadata_io),
                )?;
                if self.header.encoded_names {
                    let transform_start = phase_start();
                    crypto::transform(&mut bytes[4..260], key, record.payload_offset + 4);
                    if let Some(start) = transform_start {
                        metadata_transform_ns +=
                            start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                        transform_bytes += 256;
                    }
                }
                let name = text(&bytes[4..260])
                    .with_context(|| format!("UFS metadata record {}", record.offset))?;
                if is_file {
                    let member = Member {
                        record_offset: record.offset,
                        name,
                        parent: None,
                        path: None,
                        size: u64_le(&bytes[260..268]),
                        offset: u64_le(&bytes[268..276]),
                        mode: bytes[276].into(),
                        footer: bytes[277..].to_vec(),
                    };
                    if member
                        .offset
                        .checked_add(member.size)
                        .is_none_or(|end| end > self.header.physical_size)
                    {
                        directory.warnings.push(format!(
                            "Member record {} references bytes outside the physical container",
                            record.offset
                        ));
                    }
                    if let Protection::Unknown(mode) = member.mode {
                        directory.warnings.push(format!(
                            "Member record {} uses unsupported mode {}",
                            record.offset, mode
                        ));
                    }
                    directory.files.push(member);
                } else {
                    directory.directories.push(Folder {
                        record_offset: record.offset,
                        name,
                        parent: None,
                        path: None,
                        children: Vec::new(),
                        child_index: None,
                        last_child_table: None,
                        child_descriptor: u64_le(&bytes[260..268]),
                        child_table: None,
                        child_count: None,
                        footer: bytes[268..].to_vec(),
                    });
                }
            }
        }
        let metadata_pass_ms = elapsed_ms(start);
        let start = phase_start();
        let by_payload: HashMap<u64, &Record> = directory
            .records
            .iter()
            .map(|r| (r.payload_offset, r))
            .collect();
        let names: HashMap<u64, &str> = directory
            .files
            .iter()
            .map(|m| (m.record_offset, m.name.as_str()))
            .chain(
                directory
                    .directories
                    .iter()
                    .map(|d| (d.record_offset, d.name.as_str())),
            )
            .collect();
        let mut parents = HashMap::new();
        let mut folder_links = HashMap::new();
        let temporary_indices_ms = elapsed_ms(start);
        let start = phase_start();
        for folder in &directory.directories {
            let Some(descriptor) = by_payload.get(&folder.child_descriptor) else {
                directory.warnings.push(format!(
                    "Directory record {} has unavailable child descriptor",
                    folder.record_offset
                ));
                continue;
            };
            if descriptor.tag != Some(DESCRIPTOR_TAG) || descriptor.available < 28 {
                directory.warnings.push(format!(
                    "Directory record {} has an unrecognized child descriptor",
                    folder.record_offset
                ));
                continue;
            }
            let bytes = directory_read_at(
                &mut file,
                descriptor.payload_offset,
                28,
                audit.then_some(&mut children_io),
            )?;
            let index = u64_le(&bytes[4..12]);
            let first = u64_le(&bytes[12..20]);
            let last = u64_le(&bytes[20..28]);
            let mut pointer = first;
            let mut previous = u64::MAX;
            let mut visited = HashSet::new();
            let mut children = Vec::new();
            while pointer != u64::MAX {
                ensure!(
                    visited.insert(pointer),
                    "UFS child table chain contains a cycle at {pointer}"
                );
                let Some(table) = by_payload
                    .get(&pointer)
                    .filter(|r| r.tag == Some(TABLE_TAG) && r.available >= 8)
                else {
                    directory.warnings.push(format!(
                        "Directory record {} has unavailable child table at {pointer}",
                        folder.record_offset
                    ));
                    break;
                };
                let count = u32_le(&directory_read_at(
                    &mut file,
                    pointer + 4,
                    4,
                    audit.then_some(&mut children_io),
                )?) as u64;
                let used = 24 + count * 264;
                ensure!(
                    used <= table.available,
                    "UFS child table at {pointer} lacks active entries or links"
                );
                ensure!(
                    children.len() as u64 + count <= MAX_RECORDS as u64,
                    "UFS directory exceeds child resource limit"
                );
                let mut bytes = directory_read_at(
                    &mut file,
                    pointer,
                    used as usize,
                    audit.then_some(&mut children_io),
                )?;
                for i in 0..count as usize {
                    let at = 8 + i * 264;
                    // A live entry always holds a name and a link: an all-zero slot is a
                    // zero-filled page, not a namespace mismatch.
                    ensure!(
                        bytes[at..at + 264].iter().any(|&b| b != 0),
                        "UFS child table at {pointer} entry {i} is zero-filled; \
                         the bank file is incomplete or damaged"
                    );
                    if self.header.encoded_names {
                        let transform_start = phase_start();
                        crypto::transform(&mut bytes[at..at + 256], key, pointer + at as u64);
                        if let Some(start) = transform_start {
                            child_transform_ns +=
                                start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                            transform_bytes += 256;
                        }
                    }
                    let name = text(&bytes[at..at + 256])?;
                    let child_pointer = u64_le(&bytes[at + 256..at + 264]);
                    let Some(child) = by_payload.get(&child_pointer) else {
                        directory.warnings.push(format!("Child table at {pointer} references unavailable metadata at {child_pointer}"));
                        continue;
                    };
                    ensure!(
                        names.get(&child.offset).is_some_and(|n| *n == name),
                        "UFS child name disagrees with metadata at {child_pointer}"
                    );
                    ensure!(
                        parents.insert(child.offset, folder.record_offset).is_none(),
                        "UFS metadata at {child_pointer} has multiple directory links"
                    );
                    children.push(child.offset);
                }
                let at = 8 + count as usize * 264;
                ensure!(
                    u64_le(&bytes[at..at + 8]) == previous,
                    "UFS child table at {pointer} has inconsistent previous link"
                );
                previous = pointer;
                pointer = u64_le(&bytes[at + 8..at + 16]);
            }
            if pointer == u64::MAX {
                ensure!(
                    previous == last,
                    "UFS directory record {} has inconsistent last table",
                    folder.record_offset
                );
            }
            folder_links.insert(folder.record_offset, (index, first, last, children));
        }
        let child_links_ms = elapsed_ms(start);
        let start = phase_start();
        let root = directory
            .directories
            .iter()
            .find(|d| d.record_offset + 8 == self.header.root_entry_offset)
            .map(|d| d.record_offset);
        let paths: HashMap<u64, Option<String>> = names
            .keys()
            .map(|&offset| member_path(offset, &names, &parents, root).map(|path| (offset, path)))
            .collect::<Result<_>>()?;
        for member in &mut directory.files {
            member.parent = parents.get(&member.record_offset).copied();
            member.path = paths.get(&member.record_offset).cloned().flatten();
        }
        for folder in &mut directory.directories {
            folder.parent = parents.get(&folder.record_offset).copied();
            folder.path = paths.get(&folder.record_offset).cloned().flatten();
            if let Some((index, first, last, children)) = folder_links.remove(&folder.record_offset)
            {
                folder.child_index = Some(index);
                folder.child_table = Some(first);
                folder.last_child_table = Some(last);
                folder.child_count = Some(children.len() as u32);
                folder.children = children;
            }
        }
        let unresolved = directory.files.iter().filter(|m| m.path.is_none()).count();
        if unresolved > 0 {
            directory.warnings.push(format!(
                "{unresolved} member paths could not be linked to the container root"
            ));
        }
        if namespace.is_empty()
            && directory
                .files
                .iter()
                .any(|m| m.mode == Protection::Metadata)
        {
            return Err(NeedsMetadataNamespace.into());
        }
        let path_links_ms = elapsed_ms(start);
        let start = phase_start();
        self.check_snapshot(&file)?;
        let snapshot_check_ms = elapsed_ms(start);
        if audit {
            let retained_bytes = directory.records.capacity() * std::mem::size_of::<Record>()
                + directory.files.capacity() * std::mem::size_of::<Member>()
                + directory.directories.capacity() * std::mem::size_of::<Folder>()
                + directory.warnings.capacity() * std::mem::size_of::<String>()
                + directory
                    .files
                    .iter()
                    .map(|m| {
                        m.name.capacity()
                            + m.path.as_ref().map_or(0, String::capacity)
                            + m.footer.capacity()
                    })
                    .sum::<usize>()
                + directory
                    .directories
                    .iter()
                    .map(|d| {
                        d.name.capacity()
                            + d.path.as_ref().map_or(0, String::capacity)
                            + d.footer.capacity()
                            + d.children.capacity() * std::mem::size_of::<u64>()
                    })
                    .sum::<usize>()
                + directory
                    .warnings
                    .iter()
                    .map(String::capacity)
                    .sum::<usize>();
            eprintln!(
                "UFS_DIRECTORY_PROFILE {}",
                serde_json::json!({
                    "schema":1,"scope":"opt-in elapsed wall time; phase times include read/transform times; retained bytes are visible vector/string capacities, not peak allocator/RSS",
                    "total_ms":elapsed_ms(total_start),"record_chain_ms":record_chain_ms,"namespace_ms":namespace_ms,
                    "metadata_pass_ms":metadata_pass_ms,"temporary_indices_ms":temporary_indices_ms,"child_links_ms":child_links_ms,
                    "path_links_ms":path_links_ms,"snapshot_check_ms":snapshot_check_ms,
                    "records_io":records_io,"metadata_io":metadata_io,"children_io":children_io,
                    "metadata_transform_ns":metadata_transform_ns,"child_transform_ns":child_transform_ns,"transformed_name_bytes":transform_bytes,
                    "records":directory.records.len(),"members":directory.files.len(),"folders":directory.directories.len(),
                "header_window_bytes":window_size,
                "header_window_locality_gate":locality_gate,
                    "linked_nodes":parents.len(),"retained_capacity_bytes":retained_bytes,"decoded_payloads":0
                ,"process_read_delta":process_read_counters().zip(io_before).map(|(after,before)| after.into_iter().zip(before).map(|(a,b)|a.saturating_sub(b)).collect::<Vec<_>>()),
                "process_read_fields":["rchar","syscr","read_bytes"],"process_read_scope":"Linux process counters; includes surrounding proc/header reads; physical read_bytes depends on OS cache"
                })
            );
        }
        Ok(directory)
    }

    /// Where a member's bytes are and the key they are stored under, for
    /// reading it in pieces. Same checks and access rules as [`Self::read_member`].
    pub fn locate(
        &self,
        member: &Member,
        metadata_key: u64,
        content_key: Option<u64>,
    ) -> Result<(u64, u64, Option<u64>)> {
        ensure!(
            member
                .offset
                .checked_add(member.size)
                .is_some_and(|end| end <= self.header.physical_size),
            "UFS member range exceeds physical container"
        );
        if self.header.version <= 2 && member.mode != Protection::Clear {
            bail!(
                "UFS2 v{} encrypted members require legacy cipher support",
                self.header.version
            );
        }
        let key = match member.mode {
            Protection::Clear => None,
            Protection::Metadata => Some(metadata_key),
            Protection::Content => Some(
                content_key.context("UFS mode 2 member requires a caller-supplied content key")?,
            ),
            Protection::Unknown(mode) => bail!(
                "PACE/iLok hardware or cloud license required (UFS protection mode {mode} is iLok-bound)"
            ),
        };
        Ok((member.offset, member.size, key))
    }

    /// Never derives or guesses content access data; encrypted mode 2 needs a supplied key.
    pub fn read_member(
        &self,
        member: &Member,
        metadata_key: u64,
        content_key: Option<u64>,
    ) -> Result<Vec<u8>> {
        ensure!(
            member.size <= MAX_MEMBER_SIZE,
            "UFS member exceeds 512 MiB resource limit"
        );
        ensure!(
            member
                .offset
                .checked_add(member.size)
                .is_some_and(|end| end <= self.header.physical_size),
            "UFS member range exceeds physical container"
        );
        if self.header.version <= 2 && member.mode != Protection::Clear {
            bail!(
                "UFS2 v{} encrypted members require legacy cipher support",
                self.header.version
            );
        }
        let key = match member.mode {
            Protection::Clear => None,
            Protection::Metadata => Some(metadata_key),
            Protection::Content => Some(
                content_key.context("UFS mode 2 member requires a caller-supplied content key")?,
            ),
            Protection::Unknown(mode) => bail!(
                "PACE/iLok hardware or cloud license required (UFS protection mode {mode} is iLok-bound)"
            ),
        };
        let size = usize::try_from(member.size).context("UFS member does not fit address space")?;
        let mut bytes = vec![0; size];
        self.read_exact_at(member.offset, &mut bytes)?;
        if let Some(key) = key {
            crypto::transform_blocks(&mut bytes, key, member.offset);
        }
        Ok(bytes)
    }
}

fn process_read_counters() -> Option<[u64; 3]> {
    let text = std::fs::read_to_string("/proc/self/io").ok()?;
    let value = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(name)?.trim().parse::<u64>().ok())
    };
    Some([value("rchar:")?, value("syscr:")?, value("read_bytes:")?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn positioned_reads_preserve_exact_bytes_eof_and_cursor() {
        let path =
            std::env::temp_dir().join(format!("kontra-positioned-{}.bin", std::process::id()));
        let bytes: Vec<u8> = (0..1057).map(|i| (i * 17) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let mut file = File::open(&path).unwrap();
        file.seek(SeekFrom::Start(23)).unwrap();
        for offset in [0, 17, 511, 1024, 1045, 7] {
            let mut got = [0; 12];
            read_exact_positioned(&mut file, offset, &mut got).unwrap();
            assert_eq!(
                got.as_slice(),
                &bytes[offset as usize..offset as usize + 12]
            );
            assert_eq!(file.stream_position().unwrap(), 23);
        }
        let error = read_exact_positioned(&mut file, 1056, &mut [0; 2]).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
        assert_eq!(file.stream_position().unwrap(), 23);
        std::fs::remove_file(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires the user-owned bank; OS-warm header mechanism comparison only"]
    fn owned_bank_positioned_header_profile() {
        let path = std::env::var_os("KONTRA_PROFILE_BANK").expect("owned bank path");
        let ufs = Ufs::open(Path::new(&path)).unwrap();
        let records = ufs.records_profiled(None, 0, true).unwrap();
        for repetition in 0..5 {
            for positioned in if repetition % 2 == 0 {
                [false, true]
            } else {
                [true, false]
            } {
                let mut file = ufs.open_snapshot().unwrap();
                let mut requested_bytes = 0u64;
                let start = std::time::Instant::now();
                for record in &records {
                    let mut head = [0; 12];
                    let size = (ufs.header.physical_size - record.offset).min(12) as usize;
                    if positioned {
                        read_exact_positioned(&mut file, record.offset, &mut head[..size]).unwrap();
                    } else {
                        file.seek(SeekFrom::Start(record.offset)).unwrap();
                        file.read_exact(&mut head[..size]).unwrap();
                    }
                    requested_bytes += size as u64;
                    assert_eq!(u64_le(&head[..size]), record.length);
                    assert_eq!(
                        (record.available >= 4 && size == 12).then(|| u32_le(&head[8..12])),
                        record.tag
                    );
                }
                let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
                ufs.check_snapshot(&file).unwrap();
                println!(
                    "UFS_POSITIONED_HEADER_PROFILE {}",
                    serde_json::json!({
                        "schema":1,"positioned":positioned,"repetition":repetition,"elapsed_ms":elapsed_ms,
                        "records":records.len(),"requested_bytes":requested_bytes,"exact_parity":true,
                        "scope":"same-process ordered alternating warm header mechanism runs; reconstructed seek/read oracle; stack headers both paths; OS cache uncontrolled; no payload decode"
                    })
                );
            }
        }
    }

    fn assert_directory_windows(ufs: &Ufs, namespace: &[u8], direct: &Directory) {
        for size in [512, 4096, 8192, 65536] {
            let buffered = ufs.decode_directory_window(namespace, size).unwrap();
            // Do not print directory names, metadata keys or opaque footers.
            assert!(buffered == *direct, "directory differs for window {size}");
        }
    }

    #[test]
    fn aligned_header_windows_match_direct_bytes_across_edges_and_eof() {
        let path =
            std::env::temp_dir().join(format!("kontra-header-window-{}.bin", std::process::id()));
        let bytes: Vec<u8> = (0..131_083).map(|i| (i * 73 + i / 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let offsets = [
            0, 7, 319, 507, 511, 512, 4091, 4095, 8191, 65531, 65535, 131071,
        ];
        for size in [0, 512, 4096, 8192, 65536] {
            let mut file = File::open(&path).unwrap();
            let mut window = HeaderWindow::new(bytes.len() as u64, size);
            let mut audit = DirectoryIo::default();
            for offset in offsets.into_iter().chain(offsets.into_iter().rev()) {
                let mut got = [0; 12];
                window
                    .read_into(&mut file, offset as u64, &mut got, Some(&mut audit))
                    .unwrap();
                assert_eq!(got.as_slice(), &bytes[offset..offset + 12]);
            }
            let mut tail = [0; 3];
            window
                .read_into(&mut file, (bytes.len() - 3) as u64, &mut tail, None)
                .unwrap();
            assert_eq!(tail.as_slice(), &bytes[bytes.len() - 3..]);
            assert!(
                window
                    .read_into(&mut file, bytes.len() as u64, &mut [0], None)
                    .is_err()
            );
            assert!(
                window
                    .read_into(&mut file, u64::MAX, &mut [0; 2], None)
                    .is_err()
            );
            let before = audit.reads;
            window
                .read_into(&mut file, bytes.len() as u64, &mut [], Some(&mut audit))
                .unwrap();
            // Zero-length direct reads may still call Read; buffered mode does not refill.
            assert_eq!(audit.reads, before + u64::from(size == 0));
            assert!(window.bytes.len() <= 65536);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn locality_gate_keeps_isolated_headers_direct_and_reuses_short_record_pages() {
        let path =
            std::env::temp_dir().join(format!("kontra-header-locality-{}.bin", std::process::id()));
        let bytes: Vec<u8> = (0..16384).map(|i| (i * 13) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        let mut file = File::open(&path).unwrap();
        let mut window = HeaderWindow::new(bytes.len() as u64, 4096);
        let mut audit = DirectoryIo::default();
        for (offset, lookahead) in [
            (0, false),
            (8192, false),
            (8480, true),
            (8768, true),
            (12280, true),
        ] {
            let mut got = [0; 12];
            window
                .read_into_with_lookahead(&mut file, offset, &mut got, lookahead, Some(&mut audit))
                .unwrap();
            assert_eq!(
                got.as_slice(),
                &bytes[offset as usize..offset as usize + 12]
            );
        }
        assert_eq!(
            audit.reads, 4,
            "two direct headers and two aligned page fills"
        );
        assert_eq!(audit.requested_bytes, 24 + 8192);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    #[ignore = "requires the user-owned bank; metadata-only numeric timing and exact parity"]
    fn owned_bank_header_window_parity_profile() {
        let path = std::env::var_os("KONTRA_PROFILE_BANK").expect("owned bank path");
        let ufs = Ufs::open(Path::new(&path)).unwrap();
        let namespace = super::super::access::Namespaces::native().metadata;
        let mut direct = None;
        for (window_bytes, locality_gate) in [
            (0, true),
            (512, false),
            (4096, false),
            (4096, true),
            (0, true),
        ] {
            let before = process_read_counters();
            let start = std::time::Instant::now();
            let directory = ufs
                .decode_directory_policy(&namespace, window_bytes, locality_gate)
                .unwrap();
            let elapsed_ms = start.elapsed().as_secs_f64() * 1000.;
            let io_delta = before.zip(process_read_counters()).map(|(a, b)| {
                [
                    b[0].saturating_sub(a[0]),
                    b[1].saturating_sub(a[1]),
                    b[2].saturating_sub(a[2]),
                ]
            });
            if let Some(ref oracle) = direct {
                assert!(
                    directory == *oracle,
                    "owned directory differs for window {window_bytes}"
                );
            }
            println!(
                "UFS_HEADER_WINDOW_PARITY {}",
                serde_json::json!({
                    "schema":1,"window_bytes":window_bytes,"locality_gate":locality_gate,"elapsed_ms":elapsed_ms,
                    "records":directory.records.len(),"members":directory.files.len(),
                    "process_io_delta_rchar_syscr_read_bytes":io_delta,"exact_parity":true,
                    "scope":"ordered same-process metadata-only runs; OS cache uncontrolled; baseline first; no payload decode; no cache flush"
                })
            );
            if direct.is_none() {
                direct = Some(directory);
            }
        }
    }

    #[test]
    #[ignore = "requires the local UFS numeric corpus"]
    fn reference_directories_match_independent_numeric_index() {
        let corpus = std::env::var_os("KONTRA_UFS_CORPUS").expect("KONTRA_UFS_CORPUS");
        let namespaces = super::super::access::Namespaces::native();
        let corpus: serde_json::Value =
            serde_json::from_slice(&std::fs::read(corpus).unwrap()).unwrap();
        let mut files = 0;
        let mut folders = 0;
        for bank in corpus["corpus"].as_array().unwrap() {
            let ufs = Ufs::open(Path::new(bank["path"].as_str().unwrap())).unwrap();
            let directory = ufs.decode_directory(&namespaces.metadata).unwrap();
            assert_eq!(
                directory.files.len() as u64,
                bank["counts"]["file"].as_u64().unwrap()
            );
            assert_eq!(
                directory.directories.len() as u64,
                bank["counts"]["folder"].as_u64().unwrap()
            );
            assert!(directory.files.iter().all(|member| member.path.is_some()));
            assert!(
                directory
                    .directories
                    .iter()
                    .all(|folder| folder.path.is_some())
            );
            files += directory.files.len();
            folders += directory.directories.len();
        }
        assert_eq!((files, folders), (127828, 1409));
    }
    use std::io::Write;

    #[cfg(unix)]
    #[test]
    fn same_header_size_and_mtime_replacement_cannot_supply_stale_member_bytes() {
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let fixture = Fixture(std::env::temp_dir().join(format!(
                "uvi-reopened-bank-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )));
        std::fs::create_dir(&fixture.0).unwrap();
        let path = fixture.0.join("bank.ufs");
        let replacement = fixture.0.join("replacement.ufs");
        let mut bytes = vec![0; HEADER_SIZE as usize];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[48..56].copy_from_slice(b"Authored");
        bytes.extend_from_slice(&4u64.to_le_bytes());
        bytes.extend_from_slice(b"AAAA");
        let size = bytes.len() as u64;
        bytes[32..40].copy_from_slice(&size.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        let ufs = Ufs::open(&path).unwrap();
        let member = Member {
            record_offset: HEADER_SIZE,
            name: "authored.bin".into(),
            path: Some("authored.bin".into()),
            parent: None,
            offset: HEADER_SIZE + 8,
            size: 4,
            mode: Protection::Clear,
            footer: Vec::new(),
        };
        assert_eq!(ufs.read_member(&member, 0, None).unwrap(), b"AAAA");
        assert_eq!(ufs.records().unwrap().len(), 1);
        assert!(ufs.decode_directory(b"authored namespace").is_ok());
        bytes[HEADER_SIZE as usize + 8..].copy_from_slice(b"BBBB");
        std::fs::write(&replacement, &bytes).unwrap();
        let file = OpenOptions::new().write(true).open(&replacement).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(ufs.snapshot.modified().unwrap()))
            .unwrap();
        drop(file);
        std::fs::rename(&replacement, &path).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), ufs.snapshot.len());
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            ufs.snapshot.modified().unwrap()
        );
        for error in [
            ufs.records().unwrap_err(),
            ufs.decode_directory(b"authored namespace").unwrap_err(),
            ufs.read_member(&member, 0, None).unwrap_err(),
        ] {
            assert!(error.to_string().contains("changed since header snapshot"));
        }
        // The retained owner pins the original inode, without shared cursor reads.
        use std::os::unix::fs::FileExt;
        let mut original = [0; 4];
        ufs._snapshot_file
            .read_exact_at(&mut original, HEADER_SIZE + 8)
            .unwrap();
        assert_eq!(&original, b"AAAA");
        // A fresh owner is allowed to read the replacement bank.
        assert_eq!(
            Ufs::open(&path)
                .unwrap()
                .read_member(&member, 0, None)
                .unwrap(),
            b"BBBB"
        );
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn authored_records_member_and_missing_footer() {
        let path =
            std::env::temp_dir().join(format!("kontra-synthetic-ufs-{}.ufs", std::process::id()));
        let namespace = b"authored metadata namespace";
        let key = crypto::metadata_key(namespace, "Synthetic");
        let mut bytes = vec![0; 320];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[48..57].copy_from_slice(b"Synthetic");
        bytes[304] = 1;
        let plain: Vec<u8> = (0..1031).map(|i| i as u8).collect();
        let mut encrypted = plain.clone();
        crypto::transform_blocks(&mut encrypted, key, 328);
        bytes.extend_from_slice(&(encrypted.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&encrypted);
        let record_offset = bytes.len() as u64;
        let mut metadata = vec![0; 277];
        metadata[..4].copy_from_slice(&FILE_TAG.to_le_bytes());
        metadata[4..12].copy_from_slice(b"test.wav");
        crypto::transform(&mut metadata[4..260], key, record_offset + 12);
        metadata[260..268].copy_from_slice(&(plain.len() as u64).to_le_bytes());
        metadata[268..276].copy_from_slice(&328u64.to_le_bytes());
        metadata[276] = 1;
        bytes.extend_from_slice(&289u64.to_le_bytes());
        bytes.extend_from_slice(&metadata);
        let expected = bytes.len() as u64 + 12;
        bytes[32..40].copy_from_slice(&expected.to_le_bytes());
        File::create(&path).unwrap().write_all(&bytes).unwrap();
        let ufs = Ufs::open(&path).unwrap();
        let directory = ufs.decode_directory_window(namespace, 0).unwrap();
        assert_directory_windows(&ufs, namespace, &directory);
        assert_eq!(directory.files.len(), 1);
        assert_eq!(directory.files[0].name, "test.wav");
        assert!(directory.files[0].footer.is_empty());
        assert_eq!(directory.records.last().unwrap().available, 277);
        assert_eq!(
            ufs.read_member(&directory.files[0], key, None).unwrap(),
            plain
        );
        let mut member = directory.files[0].clone();
        member.offset = u64::MAX;
        assert!(ufs.read_member(&member, key, None).is_err());
        member.offset = 328;
        member.mode = Protection::Content;
        assert!(ufs.read_member(&member, key, None).is_err());
        for size in [0, 512, 4096, 8192, 65536] {
            assert!(
                ufs.decode_directory_window(b"wrong namespace", size)
                    .is_err()
            );
        }
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn authored_linked_leaf_paths_and_missing_padding() {
        fn append(bytes: &mut Vec<u8>, payload: &[u8], declared: u64) -> u64 {
            let pointer = bytes.len() as u64 + 8;
            bytes.extend_from_slice(&declared.to_le_bytes());
            bytes.extend_from_slice(payload);
            pointer
        }
        fn named(bytes: &mut Vec<u8>, tag: u32, name: &str, key: u64) -> u64 {
            let mut payload = vec![0; if tag == FILE_TAG { 289 } else { 272 }];
            payload[..4].copy_from_slice(&tag.to_le_bytes());
            payload[4..4 + name.len()].copy_from_slice(name.as_bytes());
            crypto::transform(&mut payload[4..260], key, bytes.len() as u64 + 12);
            let length = payload.len() as u64;
            append(bytes, &payload, length)
        }
        fn descriptor(bytes: &mut Vec<u8>, folder: u64) -> u64 {
            let mut payload = vec![0; 34];
            payload[..4].copy_from_slice(&DESCRIPTOR_TAG.to_le_bytes());
            let pointer = append(bytes, &payload, 34);
            bytes[folder as usize + 260..folder as usize + 268]
                .copy_from_slice(&pointer.to_le_bytes());
            pointer
        }
        fn table(bytes: &mut Vec<u8>, entries: &[(&str, u64)], key: u64, short: bool) -> u64 {
            let pointer = bytes.len() as u64 + 8;
            let active = 24 + entries.len() * 264;
            let mut payload = vec![0; if short { active } else { 16932 }];
            payload[..4].copy_from_slice(&TABLE_TAG.to_le_bytes());
            payload[4..8].copy_from_slice(&(entries.len() as u32).to_le_bytes());
            for (i, &(name, child)) in entries.iter().enumerate() {
                let at = 8 + i * 264;
                payload[at..at + name.len()].copy_from_slice(name.as_bytes());
                crypto::transform(&mut payload[at..at + 256], key, pointer + at as u64);
                payload[at + 256..at + 264].copy_from_slice(&child.to_le_bytes());
            }
            payload[active - 16..active].fill(255);
            append(bytes, &payload, 16932)
        }
        fn point(bytes: &mut [u8], descriptor: u64, first: u64, last: u64) {
            for (field, value) in [(4, first), (12, first), (20, last)] {
                let at = descriptor as usize + field;
                bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
            }
        }
        let namespace = b"authored metadata namespace";
        let key = crypto::metadata_key(namespace, "Synthetic");
        let mut bytes = vec![0; 320];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[48..57].copy_from_slice(b"Synthetic");
        bytes[304] = 1;
        append(&mut bytes, b"uninterpreted preceding record", 30);
        let root = named(&mut bytes, DIRECTORY_TAG, "Root", key);
        bytes[40..48].copy_from_slice(&root.to_le_bytes());
        let a = named(&mut bytes, DIRECTORY_TAG, "A", key);
        let b = named(&mut bytes, DIRECTORY_TAG, "B", key);
        let a_file = named(&mut bytes, FILE_TAG, "same.wav", key);
        let a_other = named(&mut bytes, FILE_TAG, "other.wav", key);
        let b_file = named(&mut bytes, FILE_TAG, "same.wav", key);
        let root_descriptor = descriptor(&mut bytes, root);
        let a_descriptor = descriptor(&mut bytes, a);
        let b_descriptor = descriptor(&mut bytes, b);
        let root_table = table(&mut bytes, &[("A", a), ("B", b)], key, false);
        let first = table(&mut bytes, &[("same.wav", a_file)], key, false);
        let last = table(&mut bytes, &[("other.wav", a_other)], key, false);
        let short = table(&mut bytes, &[("same.wav", b_file)], key, true);
        point(&mut bytes, root_descriptor, root_table, root_table);
        point(&mut bytes, a_descriptor, first, last);
        point(&mut bytes, b_descriptor, short, short);
        bytes[first as usize + 280..first as usize + 288].copy_from_slice(&last.to_le_bytes());
        bytes[last as usize + 272..last as usize + 280].copy_from_slice(&first.to_le_bytes());
        let expected = bytes.len() as u64 + 16644;
        bytes[32..40].copy_from_slice(&expected.to_le_bytes());
        let path = std::env::temp_dir().join(format!(
            "kontra-synthetic-ufs-tree-{}.ufs",
            std::process::id()
        ));
        File::create(&path).unwrap().write_all(&bytes).unwrap();
        let ufs = Ufs::open(&path).unwrap();
        let directory = ufs.decode_directory_window(namespace, 0).unwrap();
        assert_directory_windows(&ufs, namespace, &directory);
        // Following links from the root lists the same members, and reads
        // only those kept.
        let listed = |ufs: &Ufs, namespace: &[u8], keep: fn(&str) -> bool| {
            let mut members = ufs.list_members(namespace, keep).unwrap();
            members.sort_by_key(|m| m.record_offset);
            members
                .into_iter()
                .map(|m| (m.path.unwrap(), m.size, m.offset, m.mode))
                .collect::<Vec<_>>()
        };
        let decoded = |directory: &Directory| {
            (directory.files.iter())
                .map(|m| (m.path.clone().unwrap(), m.size, m.offset, m.mode))
                .collect::<Vec<_>>()
        };
        assert_eq!(listed(&ufs, namespace, |_| true), decoded(&directory));
        assert_eq!(
            listed(&ufs, namespace, |n| n != "other.wav").len(),
            directory.files.len() - 1
        );
        assert!(ufs.list_members(&[], |_| true).is_err());
        assert_eq!(
            directory
                .files
                .iter()
                .map(|m| m.path.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["A/same.wav", "A/other.wav", "B/same.wav"]
        );
        assert_eq!(directory.directories[1].child_count, Some(2));
        assert_eq!(directory.records.last().unwrap().available, 288);
        assert_eq!(directory.warnings.len(), 1);
        // Clear directory names use the same framing and need no namespace.
        let mut clear = bytes.clone();
        clear[304] = 0;
        for pointer in [root, a, b, a_file, a_other, b_file] {
            let at = pointer as usize + 4;
            crypto::transform(&mut clear[at..at + 256], key, pointer + 4);
        }
        for pointer in [root_table, first, last, short] {
            let count = u32_le(&clear[pointer as usize + 4..pointer as usize + 8]);
            for i in 0..count as usize {
                let at = pointer as usize + 8 + i * 264;
                crypto::transform(&mut clear[at..at + 256], key, at as u64);
            }
        }
        File::create(&path).unwrap().write_all(&clear).unwrap();
        let clear_bank = Ufs::open(&path).unwrap();
        assert!(!clear_bank.header.encoded_names);
        let clear_directory = clear_bank.decode_directory_window(&[], 0).unwrap();
        assert_directory_windows(&clear_bank, &[], &clear_directory);
        assert_eq!(
            listed(&clear_bank, &[], |_| true),
            decoded(&clear_directory)
        );
        assert_eq!(
            clear_directory
                .files
                .iter()
                .map(|m| m.path.as_deref().unwrap())
                .collect::<Vec<_>>(),
            ["A/same.wav", "A/other.wav", "B/same.wav"]
        );
        // Zero-filled pages (an incomplete copy) are named as such, not as a namespace error.
        let mut holed = bytes.clone();
        holed[first as usize + 8..first as usize + 272].fill(0);
        File::create(&path).unwrap().write_all(&holed).unwrap();
        let error = Ufs::open(&path)
            .unwrap()
            .decode_directory(namespace)
            .unwrap_err();
        assert!(error.to_string().contains("zero-filled"), "{error}");
        File::create(&path).unwrap().write_all(&[0; 400]).unwrap();
        assert!(
            Ufs::open(&path)
                .unwrap_err()
                .to_string()
                .contains("zero-filled")
        );
        bytes[first as usize + 280..first as usize + 288].copy_from_slice(&first.to_le_bytes());
        File::create(&path).unwrap().write_all(&bytes).unwrap();
        assert!(
            Ufs::open(&path)
                .unwrap()
                .decode_directory(namespace)
                .is_err()
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn decode_directory_tree_supports_ufs2_v1_v2_v3_and_diagnostics_for_ufs1_and_ilok() {
        use std::io::Write;
        let root_dir =
            std::env::temp_dir().join(format!("kontra-ufs-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root_dir);
        std::fs::create_dir_all(&root_dir).unwrap();

        // 1. Legacy UFS1 magic gives an explicit UFS1 diagnostic.
        for magic in [b"UviFS", b"UVI S"] {
            let p = root_dir.join("legacy.ufs");
            let mut hdr = vec![0u8; 320];
            hdr[..5].copy_from_slice(magic);
            File::create(&p).unwrap().write_all(&hdr).unwrap();
            let err = Ufs::open(&p).unwrap_err().to_string();
            assert!(err.contains("UFS1"), "expected UFS1 diagnostic, got: {err}");
        }

        // 2. UFS2 v1, v2 (sequential tags 0x32534656..=0x3253465a), and v3 tree walk.
        for version in [1u32, 2, 3] {
            let file_tag = if version <= 2 { 0x3253_4656 } else { FILE_TAG };
            let dir_tag = if version <= 2 {
                0x3253_4657
            } else {
                DIRECTORY_TAG
            };
            let desc_tag = if version <= 2 {
                0x3253_4658
            } else {
                DESCRIPTOR_TAG
            };
            let tbl_tag = if version <= 2 { 0x3253_465a } else { TABLE_TAG };

            let mut bytes = vec![0u8; 320];
            bytes[..4].copy_from_slice(b"UFS2");
            bytes[4..8].copy_from_slice(&version.to_le_bytes());
            bytes[8..24].fill(version as u8);
            bytes[48..55].copy_from_slice(b"VerBank");
            bytes[304] = 0;

            let push_rec = |buf: &mut Vec<u8>, payload: &[u8]| -> u64 {
                buf.extend_from_slice(&(payload.len() as u64).to_le_bytes());
                let payload_off = buf.len() as u64;
                buf.extend_from_slice(payload);
                payload_off
            };

            let sample_body = b"hello-ufs-version-data";
            let sample_off = push_rec(&mut bytes, sample_body);

            let mut f_rec = vec![0u8; 289];
            f_rec[..4].copy_from_slice(&file_tag.to_le_bytes());
            f_rec[4..14].copy_from_slice(b"patch.uvip");
            f_rec[260..268].copy_from_slice(&(sample_body.len() as u64).to_le_bytes());
            f_rec[268..276].copy_from_slice(&sample_off.to_le_bytes());
            f_rec[276] = 0; // Clear
            let f_off = push_rec(&mut bytes, &f_rec);

            let mut ilok_rec = vec![0u8; 289];
            ilok_rec[..4].copy_from_slice(&file_tag.to_le_bytes());
            ilok_rec[4..12].copy_from_slice(b"ilok.bin");
            ilok_rec[260..268].copy_from_slice(&8u64.to_le_bytes());
            ilok_rec[268..276].copy_from_slice(&sample_off.to_le_bytes());
            ilok_rec[276] = 3; // Protection::Unknown(3) -> PACE/iLok
            let ilok_off = push_rec(&mut bytes, &ilok_rec);

            // Child table for root folder (2 entries).
            let mut tbl = vec![0u8; 24 + 2 * 264];
            tbl[..4].copy_from_slice(&tbl_tag.to_le_bytes());
            tbl[4..8].copy_from_slice(&2u32.to_le_bytes());
            tbl[8..18].copy_from_slice(b"patch.uvip");
            tbl[8 + 256..8 + 264].copy_from_slice(&f_off.to_le_bytes());
            tbl[8 + 264..8 + 264 + 8].copy_from_slice(b"ilok.bin");
            tbl[8 + 264 + 256..8 + 264 + 264].copy_from_slice(&ilok_off.to_le_bytes());
            let link_at = 8 + 2 * 264;
            tbl[link_at..link_at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            tbl[link_at + 8..link_at + 16].copy_from_slice(&u64::MAX.to_le_bytes());
            let tbl_off = push_rec(&mut bytes, &tbl);

            let mut desc = vec![0u8; 28];
            desc[..4].copy_from_slice(&desc_tag.to_le_bytes());
            desc[12..20].copy_from_slice(&tbl_off.to_le_bytes());
            desc[20..28].copy_from_slice(&tbl_off.to_le_bytes());
            let desc_off = push_rec(&mut bytes, &desc);

            let mut root_rec = vec![0u8; 272];
            root_rec[..4].copy_from_slice(&dir_tag.to_le_bytes());
            root_rec[260..268].copy_from_slice(&desc_off.to_le_bytes());
            let root_off = push_rec(&mut bytes, &root_rec);

            let phys = bytes.len() as u64;
            bytes[32..40].copy_from_slice(&phys.to_le_bytes());
            bytes[40..48].copy_from_slice(&root_off.to_le_bytes());

            let p = root_dir.join(format!("v{version}.ufs"));
            File::create(&p).unwrap().write_all(&bytes).unwrap();
            let ufs = Ufs::open(&p).unwrap();
            assert_eq!(ufs.header.version, version);
            let tree = ufs.decode_directory_tree(&[]).unwrap();
            let linear = ufs.decode_directory(&[]).unwrap();
            assert_eq!(tree.files.len(), 2);
            assert_eq!(tree.files.len(), linear.files.len());
            let clear = tree.files.iter().find(|m| m.name == "patch.uvip").unwrap();
            assert_eq!(clear.path.as_deref(), Some("patch.uvip"));
            assert_eq!(
                ufs.read_member(clear, tree.metadata_key, None).unwrap(),
                sample_body
            );
            let ilok = tree.files.iter().find(|m| m.name == "ilok.bin").unwrap();
            assert_eq!(ilok.mode, Protection::Unknown(3));
            let err = ufs
                .locate(ilok, tree.metadata_key, None)
                .unwrap_err()
                .to_string();
            if version == 3 {
                assert!(
                    err.contains("PACE/iLok"),
                    "expected PACE/iLok error, got: {err}"
                );
            }
        }
        std::fs::remove_dir_all(&root_dir).unwrap();
    }
}
