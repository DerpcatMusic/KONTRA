//! Zero-unpack 4 KiB-aligned seekable `.kontra` v2 binary bundle container.
//!
//! Binary layout (`KTRA\x02\x00`, little-endian):
//! - `[0..64]`: fixed 64-byte [`BundleHeader`]
//! - `[4096..]`: content-addressed (SHA-256 deduplicated) asset blobs, each
//!   starting at a 4096-byte aligned file offset for direct DFD seeking
//! - trailing `manifest` (JSON [`InstrumentSpec`]), optional `ui` (JSON
//!   [`NativeUiSpec`]), and `toc` (JSON [`BundleToc`])

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use kontra_ir as ir;
use serde::{Deserialize, Serialize};

use crate::folder::{normalize_rel_str, read_manifest, safe_relative_path, write_folder};
use crate::schema::{BUNDLE_MAGIC, InstrumentSpec, NativeUiSpec};
use crate::sha256::Sha256;
use crate::{Error, check_version, to_ir_with_sample_resolver};

/// Default payload alignment in bytes (4 KiB page boundary for direct DFD I/O).
pub const BUNDLE_ALIGNMENT: u32 = 4096;

/// Fixed byte length of the v2 bundle header.
pub const BUNDLE_HEADER_SIZE: u32 = 64;

const MAX_TOC_BYTES: u64 = 16 * 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UI_BYTES: u64 = 16 * 1024 * 1024;

/// Decoded 64-byte header of a seekable `.kontra` v2 bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleHeader {
    pub flags: u16,
    pub header_size: u32,
    pub alignment: u32,
    pub toc_offset: u64,
    pub toc_len: u64,
    pub manifest_offset: u64,
    pub manifest_len: u64,
    pub ui_offset: u64,
    pub ui_len: u64,
}

impl BundleHeader {
    /// Serializes this header into its canonical 64-byte little-endian form.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; 64] {
        let mut buf = [0u8; 64];
        if let Some(s) = buf.get_mut(0..6) {
            s.copy_from_slice(BUNDLE_MAGIC);
        }
        if let Some(s) = buf.get_mut(6..8) {
            s.copy_from_slice(&self.flags.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(8..12) {
            s.copy_from_slice(&self.header_size.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(12..16) {
            s.copy_from_slice(&self.alignment.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(16..24) {
            s.copy_from_slice(&self.toc_offset.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(24..32) {
            s.copy_from_slice(&self.toc_len.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(32..40) {
            s.copy_from_slice(&self.manifest_offset.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(40..48) {
            s.copy_from_slice(&self.manifest_len.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(48..56) {
            s.copy_from_slice(&self.ui_offset.to_le_bytes());
        }
        if let Some(s) = buf.get_mut(56..64) {
            s.copy_from_slice(&self.ui_len.to_le_bytes());
        }
        buf
    }

    /// Parses and bounds-checks a 64-byte header against `file_len`.
    pub fn parse(bytes: &[u8], file_len: u64) -> Result<Self, Error> {
        if bytes.len() < BUNDLE_HEADER_SIZE as usize {
            return Err(Error::Bundle("truncated v2 bundle header".into()));
        }
        if !bytes.starts_with(BUNDLE_MAGIC) {
            return Err(Error::Bundle("invalid v2 bundle magic".into()));
        }
        let read_u16 = |off: usize| -> Result<u16, Error> {
            let arr: [u8; 2] = bytes
                .get(off..off + 2)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| Error::Bundle("truncated header field".into()))?;
            Ok(u16::from_le_bytes(arr))
        };
        let read_u32 = |off: usize| -> Result<u32, Error> {
            let arr: [u8; 4] = bytes
                .get(off..off + 4)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| Error::Bundle("truncated header field".into()))?;
            Ok(u32::from_le_bytes(arr))
        };
        let read_u64 = |off: usize| -> Result<u64, Error> {
            let arr: [u8; 8] = bytes
                .get(off..off + 8)
                .and_then(|s| s.try_into().ok())
                .ok_or_else(|| Error::Bundle("truncated header field".into()))?;
            Ok(u64::from_le_bytes(arr))
        };

        let flags = read_u16(6)?;
        if flags != 0 {
            return Err(Error::Bundle(format!(
                "unsupported bundle flags: {flags:#x}"
            )));
        }
        let header_size = read_u32(8)?;
        if header_size != BUNDLE_HEADER_SIZE {
            return Err(Error::Bundle(format!(
                "unsupported header_size {header_size} (expected {BUNDLE_HEADER_SIZE})"
            )));
        }
        let alignment = read_u32(12)?;
        if alignment < 512 || !alignment.is_power_of_two() {
            return Err(Error::Bundle(format!(
                "invalid bundle alignment {alignment} (must be power-of-two >= 512)"
            )));
        }
        let toc_offset = read_u64(16)?;
        let toc_len = read_u64(24)?;
        let manifest_offset = read_u64(32)?;
        let manifest_len = read_u64(40)?;
        let ui_offset = read_u64(48)?;
        let ui_len = read_u64(56)?;

        check_region("toc", toc_offset, toc_len, MAX_TOC_BYTES, file_len)?;
        check_region(
            "manifest",
            manifest_offset,
            manifest_len,
            MAX_MANIFEST_BYTES,
            file_len,
        )?;
        if ui_len > 0 {
            check_region("ui", ui_offset, ui_len, MAX_UI_BYTES, file_len)?;
        }

        Ok(Self {
            flags,
            header_size,
            alignment,
            toc_offset,
            toc_len,
            manifest_offset,
            manifest_len,
            ui_offset,
            ui_len,
        })
    }
}

fn check_region(
    label: &str,
    offset: u64,
    len: u64,
    max_len: u64,
    file_len: u64,
) -> Result<(), Error> {
    if len == 0 {
        return Err(Error::Bundle(format!("bundle {label} region is empty")));
    }
    if len > max_len {
        return Err(Error::Bundle(format!(
            "bundle {label} length {len} exceeds safety limit {max_len}"
        )));
    }
    let end = offset
        .checked_add(len)
        .ok_or_else(|| Error::Bundle(format!("bundle {label} offset overflow")))?;
    if offset < u64::from(BUNDLE_HEADER_SIZE) || end > file_len {
        return Err(Error::Bundle(format!(
            "bundle {label} range {offset}..{end} out of file bounds ({file_len} bytes)"
        )));
    }
    Ok(())
}

/// Asset category recorded in [`BundleToc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BundleEntryKind {
    Sample,
    Impulse,
    Script,
    Artwork,
    Tuning,
    Preset,
    Data,
}

/// One content-addressed, 4 KiB-aligned payload entry in a `.kontra` v2 bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleEntry {
    pub path: String,
    pub kind: BundleEntryKind,
    /// Lowercase 64-character SHA-256 hex digest of the entry's raw bytes.
    pub sha256: String,
    /// Byte offset inside the `.kontra` bundle file (aligned to [`BundleHeader::alignment`]).
    pub offset: u64,
    /// Exact byte length of the asset payload.
    pub len: u64,
}

/// Table of contents embedded inside a `.kontra` v2 bundle.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleToc {
    pub version: u16,
    #[serde(default)]
    pub entries: Vec<BundleEntry>,
}

/// Result of zero-unpack loading a `.kontra` v2 bundle into [`ir::Instrument`].
#[derive(Clone, Debug)]
pub struct LoadedBundle {
    pub instrument: ir::Instrument,
    pub spec: InstrumentSpec,
    pub ui: Option<NativeUiSpec>,
    pub toc: BundleToc,
}

/// Seekable reader over an on-disk `.kontra` v2 bundle file.
pub struct BundleReader {
    file: File,
    file_len: u64,
    header: BundleHeader,
    toc: BundleToc,
    manifest: InstrumentSpec,
    ui: Option<NativeUiSpec>,
    by_path: BTreeMap<String, usize>,
}

impl BundleReader {
    /// Opens a `.kontra` v2 bundle, validating header, manifest, optional UI,
    /// and every TOC entry's bounds and alignment without loading audio payloads.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let mut hdr_bytes = [0u8; BUNDLE_HEADER_SIZE as usize];
        file.read_exact(&mut hdr_bytes)
            .map_err(|_| Error::Bundle("truncated v2 bundle header".into()))?;
        let header = BundleHeader::parse(&hdr_bytes, file_len)?;

        let manifest_bytes =
            read_exact_region(&mut file, header.manifest_offset, header.manifest_len)?;
        let manifest: InstrumentSpec = check_version(serde_json::from_slice(&manifest_bytes)?)?;

        let ui = if header.ui_len > 0 {
            let ui_bytes = read_exact_region(&mut file, header.ui_offset, header.ui_len)?;
            Some(serde_json::from_slice(&ui_bytes)?)
        } else {
            manifest.ui.clone()
        };

        let toc_bytes = read_exact_region(&mut file, header.toc_offset, header.toc_len)?;
        let toc: BundleToc = serde_json::from_slice(&toc_bytes)?;
        validate_toc(&toc, &header, file_len)?;

        let mut by_path = BTreeMap::new();
        for (idx, entry) in toc.entries.iter().enumerate() {
            by_path.insert(normalize_rel_str(&entry.path), idx);
        }

        Ok(Self {
            file,
            file_len,
            header,
            toc,
            manifest,
            ui,
            by_path,
        })
    }

    #[must_use]
    pub const fn header(&self) -> &BundleHeader {
        &self.header
    }

    #[must_use]
    pub fn toc(&self) -> &BundleToc {
        &self.toc
    }

    #[must_use]
    pub fn manifest(&self) -> &InstrumentSpec {
        &self.manifest
    }

    #[must_use]
    pub fn ui(&self) -> Option<&NativeUiSpec> {
        self.ui.as_ref()
    }

    /// Looks up a TOC entry by normalized virtual path.
    #[must_use]
    pub fn entry(&self, virtual_path: &str) -> Option<&BundleEntry> {
        let key = normalize_rel_str(virtual_path);
        let &idx = self.by_path.get(&key)?;
        self.toc.entries.get(idx)
    }

    /// Reads an entire entry payload into memory by virtual path.
    pub fn read_entry(&mut self, virtual_path: &str) -> Result<Vec<u8>, Error> {
        let entry = self
            .entry(virtual_path)
            .cloned()
            .ok_or_else(|| Error::Bundle(format!("bundle entry not found: `{virtual_path}`")))?;
        read_exact_region(&mut self.file, entry.offset, entry.len)
    }

    /// Performs a direct zero-unpack seek and reads up to `buf.len()` bytes
    /// starting at `rel_offset` within `virtual_path`.
    pub fn read_entry_range(
        &mut self,
        virtual_path: &str,
        rel_offset: u64,
        buf: &mut [u8],
    ) -> Result<usize, Error> {
        let entry = self
            .entry(virtual_path)
            .cloned()
            .ok_or_else(|| Error::Bundle(format!("bundle entry not found: `{virtual_path}`")))?;
        if rel_offset >= entry.len {
            return Ok(0);
        }
        let avail = (entry.len - rel_offset) as usize;
        let to_read = buf.len().min(avail);
        let abs_offset = entry
            .offset
            .checked_add(rel_offset)
            .ok_or_else(|| Error::Bundle("seek offset overflow".into()))?;
        if abs_offset.saturating_add(to_read as u64) > self.file_len {
            return Err(Error::Bundle("entry range exceeds bundle EOF".into()));
        }
        self.file.seek(SeekFrom::Start(abs_offset))?;
        let Some(dst) = buf.get_mut(..to_read) else {
            return Ok(0);
        };
        self.file.read_exact(dst)?;
        Ok(to_read)
    }

    /// Streams every entry from disk and verifies its SHA-256 digest against
    /// the TOC, returning the list of virtual paths whose checksums failed.
    pub fn verify_checksums(&mut self) -> Result<Vec<String>, Error> {
        let entries = self.toc.entries.clone();
        let mut mismatched = Vec::new();
        let mut buf = [0u8; 65_536];
        for entry in &entries {
            self.file.seek(SeekFrom::Start(entry.offset))?;
            let mut hasher = Sha256::new();
            let mut remaining = entry.len;
            while remaining > 0 {
                let want = (remaining as usize).min(buf.len());
                let Some(slice) = buf.get_mut(..want) else {
                    break;
                };
                self.file.read_exact(slice)?;
                hasher.update(slice);
                remaining -= want as u64;
            }
            let got = crate::sha256::to_hex(&hasher.finalize());
            if got != entry.sha256 {
                mismatched.push(entry.path.clone());
            }
        }
        Ok(mismatched)
    }
}

fn validate_toc(toc: &BundleToc, header: &BundleHeader, file_len: u64) -> Result<(), Error> {
    if toc.version == 0 || toc.version > crate::FORMAT_VERSION {
        return Err(Error::UnsupportedVersion(toc.version));
    }
    let align = u64::from(header.alignment);
    for entry in &toc.entries {
        let _ = safe_relative_path(&entry.path)?;
        if entry.len > 0 && !entry.offset.is_multiple_of(align) {
            return Err(Error::Bundle(format!(
                "entry `{}` offset {} is not {}-byte aligned",
                entry.path, entry.offset, header.alignment
            )));
        }
        let end = entry
            .offset
            .checked_add(entry.len)
            .ok_or_else(|| Error::Bundle(format!("entry `{}` offset overflow", entry.path)))?;
        if entry.offset < u64::from(header.header_size) || end > file_len {
            return Err(Error::Bundle(format!(
                "entry `{}` range {}..{end} out of bundle bounds ({file_len})",
                entry.path, entry.offset
            )));
        }
    }
    Ok(())
}

fn read_exact_region(file: &mut File, offset: u64, len: u64) -> Result<Vec<u8>, Error> {
    let size = usize::try_from(len)
        .map_err(|_| Error::Bundle(format!("region length {len} exceeds platform usize")))?;
    file.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; size];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

/// Decodes just the embedded [`InstrumentSpec`] manifest from raw `.kontra` v2
/// bundle bytes (used by [`crate::decode_bytes`]).
pub fn decode_bundle_manifest_bytes(bytes: &[u8]) -> Result<InstrumentSpec, Error> {
    let file_len = bytes.len() as u64;
    let header = BundleHeader::parse(bytes, file_len)?;
    let start = usize::try_from(header.manifest_offset)
        .map_err(|_| Error::Bundle("manifest offset out of range".into()))?;
    let end = usize::try_from(header.manifest_offset + header.manifest_len)
        .map_err(|_| Error::Bundle("manifest end out of range".into()))?;
    let slice = bytes
        .get(start..end)
        .ok_or_else(|| Error::Bundle("truncated bundle manifest".into()))?;
    check_version(serde_json::from_slice(slice)?)
}

/// Loads a `.kontra` v2 bundle directly into an [`ir::Instrument`] without
/// unpacking any sample or impulse audio to disk.
///
/// Every [`ir::Sample`] points directly at `path` with its 4 KiB-aligned
/// `(offset, Some(len))` so the streaming engine can DFD-stream straight from
/// the bundle.
pub fn load_bundle(path: &Path) -> Result<LoadedBundle, Error> {
    let reader = BundleReader::open(path)?;
    let spec = reader.manifest().clone();
    let ui = reader.ui().cloned();
    let toc = reader.toc().clone();

    let mut entry_map = BTreeMap::new();
    for entry in &toc.entries {
        entry_map.insert(normalize_rel_str(&entry.path), (entry.offset, entry.len));
    }

    let bundle_path = path.to_path_buf();
    let mut instrument =
        to_ir_with_sample_resolver(&spec, |raw, explicit_off, explicit_len, pool, notes| {
            let key = normalize_rel_str(raw);
            if let Some(&(base_off, base_len)) = entry_map.get(&key) {
                let eff_off = base_off.saturating_add(explicit_off);
                let eff_len = match explicit_len {
                    Some(l) => Some(l.min(base_len.saturating_sub(explicit_off))),
                    None => Some(base_len.saturating_sub(explicit_off)),
                };
                pool.add_slice(raw.to_owned(), &bundle_path, eff_off, eff_len, notes)
            } else {
                let missing = bundle_path.join(raw);
                pool.add_slice(raw.to_owned(), &missing, explicit_off, explicit_len, notes)
            }
        })?;

    if instrument.name.is_empty()
        && let Some(stem) = path.file_stem()
    {
        instrument.name = stem.to_string_lossy().into_owned();
    }
    instrument.source_path = Some(path.to_path_buf());

    Ok(LoadedBundle {
        instrument,
        spec,
        ui,
        toc,
    })
}

fn align_up(pos: u64, align: u64) -> u64 {
    let rem = pos % align;
    if rem == 0 { pos } else { pos + (align - rem) }
}

fn pad_to_alignment(file: &mut File, pos: &mut u64, align: u64) -> Result<(), Error> {
    let target = align_up(*pos, align);
    if target > *pos {
        let mut remaining = target - *pos;
        let zeros = [0u8; 4096];
        while remaining > 0 {
            let chunk = (remaining as usize).min(zeros.len());
            if let Some(slice) = zeros.get(..chunk) {
                file.write_all(slice)?;
            }
            remaining -= chunk as u64;
        }
        *pos = target;
    }
    Ok(())
}

fn resolve_source_asset(base_dir: &Path, raw: &str) -> PathBuf {
    let norm = raw.trim().replace('\\', "/");
    let p = Path::new(&norm);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

/// Packs an [`InstrumentSpec`], optional [`NativeUiSpec`], and all referenced
/// on-disk assets (resolved relative to `base_dir`) into a single 4 KiB-aligned
/// content-addressed seekable `.kontra` v2 bundle at `out_path`.
pub fn pack_bundle(
    out_path: &Path,
    spec: &InstrumentSpec,
    ui: Option<&NativeUiSpec>,
    base_dir: &Path,
) -> Result<BundleToc, Error> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    // Ship resolved data, never the author's builder text.
    let mut linked;
    let spec = if matches!(spec.builder, Some(crate::BuilderSpec::Entry(_))) {
        linked = spec.clone();
        crate::folder::read_builder(&mut linked, base_dir)?;
        &linked
    } else {
        spec
    };
    let mut manifest = crate::builder::resolve(spec)?.into_owned();
    manifest.version = crate::schema::DATA_VERSION;
    let effective_ui = ui.cloned().or_else(|| manifest.ui.take());

    // Materialize any external script sources into manifest so the bundle is self-contained.
    for script in &mut manifest.scripts {
        if script.source.is_empty()
            && let Some(rel) = script.source_path.as_deref()
        {
            let src_file = resolve_source_asset(base_dir, rel);
            if src_file.is_file() {
                script.source = fs::read_to_string(&src_file)?;
            }
        }
    }

    // Collect every unique asset reference `(virtual_path, kind, source_path)`.
    let mut assets: BTreeMap<String, (BundleEntryKind, PathBuf)> = BTreeMap::new();
    let mut register = |raw: &mut String, kind: BundleEntryKind| {
        let norm = normalize_rel_str(raw);
        if norm.is_empty() {
            return;
        }
        let src = resolve_source_asset(base_dir, &norm);
        let virt = if Path::new(&norm).is_absolute() {
            let folder = match kind {
                BundleEntryKind::Sample => "samples",
                BundleEntryKind::Impulse => "impulses",
                BundleEntryKind::Artwork => "artwork",
                BundleEntryKind::Tuning => "tuning",
                BundleEntryKind::Script => "scripts",
                BundleEntryKind::Preset => "presets",
                BundleEntryKind::Data => "data",
            };
            let leaf = src
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("asset.bin");
            format!("{folder}/{leaf}")
        } else {
            norm
        };
        *raw = virt.clone();
        assets.entry(virt).or_insert((kind, src));
    };

    for g in &mut manifest.groups {
        if let Some(gen_spec) = g.generator.as_mut()
            && let Some(s) = gen_spec.sample_path_mut()
        {
            register(s, BundleEntryKind::Sample);
        }
        for z in &mut g.zones {
            register(&mut z.sample, BundleEntryKind::Sample);
        }
    }
    for imp in &mut manifest.impulses {
        register(&mut imp.sample, BundleEntryKind::Impulse);
    }
    for resp in &mut manifest.responses {
        register(&mut resp.sample, BundleEntryKind::Impulse);
    }
    if let Some(meta) = manifest.metadata.as_mut() {
        if let Some(art) = meta.artwork_path.as_mut() {
            register(art, BundleEntryKind::Artwork);
        }
        if let Some(tuning) = meta.tuning.as_mut() {
            if let Some(scl) = tuning.scl_path.as_mut() {
                register(scl, BundleEntryKind::Tuning);
            }
            if let Some(kbm) = tuning.kbm_path.as_mut() {
                register(kbm, BundleEntryKind::Tuning);
            }
        }
    }

    let mut file = File::create(out_path)?;
    // Reserve header bytes.
    let placeholder = [0u8; BUNDLE_HEADER_SIZE as usize];
    file.write_all(&placeholder)?;
    let mut pos = u64::from(BUNDLE_HEADER_SIZE);
    let align = u64::from(BUNDLE_ALIGNMENT);

    // Content-addressed deduplication map: sha256 -> (offset, len).
    let mut written_hashes: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut entries = Vec::with_capacity(assets.len());

    for (virt_path, (kind, src_path)) in assets {
        let safe = safe_relative_path(&virt_path)?;
        let clean_virt = safe.to_string_lossy().replace('\\', "/");
        let bytes = fs::read(&src_path).map_err(|e| {
            Error::Bundle(format!(
                "cannot read asset `{}` ({}): {e}",
                clean_virt,
                src_path.display()
            ))
        })?;
        let sha256 = Sha256::hex(&bytes);
        let (offset, len) = if let Some(&existing) = written_hashes.get(&sha256) {
            existing
        } else {
            pad_to_alignment(&mut file, &mut pos, align)?;
            let start = pos;
            file.write_all(&bytes)?;
            let len = bytes.len() as u64;
            pos += len;
            written_hashes.insert(sha256.clone(), (start, len));
            (start, len)
        };
        entries.push(BundleEntry {
            path: clean_virt,
            kind,
            sha256,
            offset,
            len,
        });
    }

    let manifest_bytes = serde_json::to_vec(&manifest)?;
    let manifest_offset = pos;
    let manifest_len = manifest_bytes.len() as u64;
    file.write_all(&manifest_bytes)?;
    pos += manifest_len;

    let (ui_offset, ui_len) = if let Some(ui_spec) = &effective_ui {
        let ui_bytes = serde_json::to_vec(ui_spec)?;
        let off = pos;
        let len = ui_bytes.len() as u64;
        file.write_all(&ui_bytes)?;
        pos += len;
        (off, len)
    } else {
        (0, 0)
    };

    let toc = BundleToc {
        version: crate::schema::DATA_VERSION,
        entries,
    };
    let toc_bytes = serde_json::to_vec(&toc)?;
    let toc_offset = pos;
    let toc_len = toc_bytes.len() as u64;
    file.write_all(&toc_bytes)?;

    let header = BundleHeader {
        flags: 0,
        header_size: BUNDLE_HEADER_SIZE,
        alignment: BUNDLE_ALIGNMENT,
        toc_offset,
        toc_len,
        manifest_offset,
        manifest_len,
        ui_offset,
        ui_len,
    };
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&header.to_bytes())?;
    file.flush()?;

    Ok(toc)
}

/// Packs an unpacked `*.kontra.d/` creator folder into a single seekable
/// `.kontra` v2 bundle.
pub fn pack_folder_to_bundle(folder_dir: &Path, out_path: &Path) -> Result<BundleToc, Error> {
    let (spec, ui) = read_manifest(folder_dir)?;
    pack_bundle(out_path, &spec, ui.as_ref(), folder_dir)
}

/// Unpacks a `.kontra` v2 bundle back into a human-editable `*.kontra.d/` folder.
pub fn unpack_bundle_to_folder(bundle_path: &Path, out_dir: &Path) -> Result<(), Error> {
    let mut reader = BundleReader::open(bundle_path)?;
    fs::create_dir_all(out_dir)?;

    let entries = reader.toc().entries.clone();
    for entry in &entries {
        let safe = safe_relative_path(&entry.path)?;
        let dst = out_dir.join(safe);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = reader.read_entry(&entry.path)?;
        fs::write(&dst, bytes)?;
    }

    let manifest = reader.manifest().clone();
    let ui = reader.ui().cloned();
    write_folder(out_dir, &manifest, ui.as_ref(), None)?;
    Ok(())
}
