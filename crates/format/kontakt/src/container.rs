//! From a file to Kontakt's chunk stream: NKS (FastLZ), NIS (maybe encrypted)
//! or a monolith holding one of them.

use std::io::{Cursor, Read, Seek};
use std::path::Path;

use kontra_format::{ProtectionStatus, ProtectionSystem};
use kontra_ir as ir;
use ni_file::NIFile;
use ni_file::file_container::NIFileContainer;
use ni_file::kontakt::KontaktChunks;
use ni_file::kontakt::objects::BPatchHeader;
use ni_file::kontakt::schemas::{XMLDocument, XmlPreset};
use ni_file::nis::{
    EncryptionItem, ItemContainer, ItemData, ItemType, LibraryKey, PresetChunkItemProperties,
    SubtreeItem,
};

use crate::Error;

/// A preset larger than this is not a preset.
const MAX_PRESET: usize = 128 << 20;
const MAX_NIS_DEPTH: usize = 24;

/// Embedded sample container inside a monolith preset file.
#[derive(Clone, Debug)]
pub(crate) enum Monolith {
    /// Kontakt 5+ `/\ NI FC` file container monolith.
    FileContainer(NIFileContainer),
    /// Kontakt 2–4 NKS monolith with an embedded NKX/NKR archive starting at `archive_offset`.
    NksArchive {
        archive: ni_file::nkr::Archive,
        archive_offset: u64,
    },
}

/// The raw Kontakt chunk stream of a preset file (NKI, NKM, snapshot,
/// monolith), decompressed and decrypted.
///
/// # Errors
/// When the file is not a Kontakt container this reader understands.
pub fn chunks(path: &Path) -> Result<KontaktChunks, Error> {
    opened(path).map(|(chunks, _, _)| chunks)
}

/// Inspects whether `path` is open or requires unavailable Native Access
/// encryption keys, without decompressing or translating its full chunk stream.
///
/// # Errors
/// When the file cannot be opened or is not a recognized Kontakt container.
pub(crate) fn inspect_protection(path: &Path) -> Result<ProtectionStatus, Error> {
    if !encrypted(path)? {
        return Ok(ProtectionStatus::Open);
    }
    match crate::access::library_key(path) {
        Ok(_) => Ok(ProtectionStatus::Open),
        Err(reason) => Ok(ProtectionStatus::protected(
            ProtectionSystem::NativeAccess,
            format!("encrypted Kontakt preset requires .nicnt access data ({reason})"),
        )),
    }
}

/// Whether the preset in `path` is encrypted, read from its container alone:
/// no access data is looked up and nothing is decrypted.
///
/// # Errors
/// When the file cannot be opened or is not a recognized Kontakt container.
pub(crate) fn encrypted(path: &Path) -> Result<bool, Error> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::new(path, "open", e))?;
    encrypted_reader(&mut file, path, 0)
}

fn encrypted_reader<R: Read + Seek>(
    reader: &mut R,
    path: &Path,
    depth: usize,
) -> Result<bool, Error> {
    if depth > 3 {
        return Err(Error::new(path, "container", "nested too deep"));
    }
    let container = NIFile::read(&mut *reader).map_err(|e| Error::new(path, "container", e))?;
    match container {
        NIFile::NKSContainer(_) => Ok(false),
        NIFile::NISoundContainer(nis) => nis_encrypted(&nis, path, 0),
        NIFile::Monolith(container) => {
            let preset = monolith_preset(&container, path)?;
            let bytes = container
                .read_item(reader, preset, MAX_PRESET as u64)
                .map_err(|e| Error::new(path, "monolith preset", e))?;
            encrypted_reader(&mut Cursor::new(bytes), path, depth + 1)
        }
        _ => Err(Error::new(path, "container", "not an instrument")),
    }
}

fn nis_encrypted(container: &ItemContainer, path: &Path, depth: usize) -> Result<bool, Error> {
    if depth > MAX_NIS_DEPTH {
        return Err(Error::new(path, "NIS", "nested too deep"));
    }
    let mut saw_encrypted = false;
    let mut cur: Option<&ItemData> = Some(&container.data);
    while let Some(frame) = cur {
        match frame.header.item_type() {
            ItemType::PresetChunkItem => return Ok(false),
            ItemType::EncryptionItem => {
                match EncryptionItem::read_with_key(frame, None) {
                    Ok(item) => {
                        if let Ok((inner, _)) = item.subtree.item_lenient() {
                            match nis_encrypted(&inner, path, depth + 1) {
                                Ok(false) => return Ok(false),
                                Ok(true) => saw_encrypted = true,
                                Err(_) => {}
                            }
                        }
                    }
                    Err(_) => {
                        // Plain FastLZ decompression failed without a key: preset needs access data.
                        saw_encrypted = true;
                    }
                }
                cur = frame.child().and_then(|c| c.child());
                continue;
            }
            ItemType::SubtreeItem => {
                match SubtreeItem::read_with_key(Cursor::new(&frame.data), None) {
                    Ok(subtree) => {
                        if let Ok((inner, _)) = subtree.item_lenient() {
                            match nis_encrypted(&inner, path, depth + 1) {
                                Ok(false) => return Ok(false),
                                Ok(true) => saw_encrypted = true,
                                Err(_) => {}
                            }
                        }
                    }
                    Err(_) => {
                        saw_encrypted = true;
                    }
                }
            }
            _ => {}
        }
        cur = frame.child();
    }
    for child in &container.children {
        match nis_encrypted(child, path, depth + 1) {
            Ok(false) => return Ok(false),
            Ok(true) => saw_encrypted = true,
            Err(_) => {}
        }
    }
    if saw_encrypted {
        Ok(true)
    } else {
        Err(Error::new(path, "NIS", "not a sound preset"))
    }
}

/// A monolith's one preset member (.nki, .nkm or .nkb).
fn monolith_preset<'a>(
    container: &'a NIFileContainer,
    path: &Path,
) -> Result<&'a ni_file::file_container::FileContainerItem, Error> {
    let is_preset = |name: &str| {
        Path::new(name).extension().is_some_and(|e| {
            ["nki", "nkm", "nkb"]
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        })
    };
    let mut presets = container.items.iter().filter(|i| is_preset(&i.filename));
    let (Some(preset), None) = (presets.next(), presets.next()) else {
        return Err(Error::new(
            path,
            "monolith",
            "not exactly one preset member",
        ));
    };
    Ok(preset)
}

/// Either a binary Kontakt 4.2–8 chunk stream or a parsed Kontakt 1–4.1 XML preset.
pub(crate) enum OpenedPreset {
    Chunks(
        KontaktChunks,
        Option<Monolith>,
        Option<bool>,
        Vec<ir::Diagnostic>,
    ),
    /// With why only its zone map is read, when that is known.
    Xml(
        XmlPreset,
        Option<String>,
        Option<Monolith>,
        Vec<ir::Diagnostic>,
    ),
}

/// Opens a Kontakt preset file, decoding either Kontakt 4.2–8 binary chunks or
/// legacy Kontakt 1–4.1 XML NKS/raw presets.
pub(crate) fn opened_or_xml(path: &Path) -> Result<OpenedPreset, Error> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::new(path, "open", e))?;
    let mut monolith = None;
    let mut encrypted = None;
    let mut diagnostics = Vec::new();
    match payload_or_xml(
        &mut file,
        path,
        0,
        &mut monolith,
        &mut encrypted,
        &mut diagnostics,
    )? {
        RawPayload::Binary(bytes) => {
            let (chunks, issues) = KontaktChunks::read_with_issues(Cursor::new(bytes))
                .map_err(|e| Error::new(path, "Kontakt chunks", e))?;
            for issue in issues {
                diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Audible,
                    feature: "trailing Kontakt chunk".into(),
                    detail: issue,
                });
            }
            Ok(OpenedPreset::Chunks(
                chunks,
                monolith,
                encrypted,
                diagnostics,
            ))
        }
        RawPayload::Xml(preset, why) => Ok(OpenedPreset::Xml(preset, why, monolith, diagnostics)),
    }
}

enum RawPayload {
    Binary(Vec<u8>),
    Xml(XmlPreset, Option<String>),
}

fn check_nis_trailing<R: Read + Seek>(
    reader: &mut R,
    nis: &ItemContainer,
    diagnostics: &mut Vec<ir::Diagnostic>,
) {
    if let Ok(pos) = reader.stream_position()
        && let Ok(end) = reader.seek(std::io::SeekFrom::End(0))
    {
        let _ = reader.seek(std::io::SeekFrom::Start(pos));
        let trailing = end.saturating_sub(pos);
        if trailing > 0 {
            diagnostics.push(ir::Diagnostic {
                impact: ir::Impact::Cosmetic,
                feature: "trailing NIS container bytes".into(),
                detail: format!("{trailing} trailing bytes after root NIS item"),
            });
        }
    }
    if !nis.trailing_data.is_empty() {
        diagnostics.push(ir::Diagnostic {
            impact: ir::Impact::Cosmetic,
            feature: "trailing NIS item bytes".into(),
            detail: format!(
                "{} trailing bytes inside root NIS item",
                nis.trailing_data.len()
            ),
        });
    }
}

fn payload_or_xml<R: Read + Seek>(
    reader: &mut R,
    path: &Path,
    depth: usize,
    monolith: &mut Option<Monolith>,
    encrypted: &mut Option<bool>,
    diagnostics: &mut Vec<ir::Diagnostic>,
) -> Result<RawPayload, Error> {
    if depth > 3 {
        return Err(Error::new(path, "container", "nested too deep"));
    }
    let start = reader
        .stream_position()
        .map_err(|e| Error::new(path, "container", e))?;
    let mut sniff = [0u8; 64];
    let n = reader
        .read(&mut sniff)
        .map_err(|e| Error::new(path, "container", e))?;
    reader
        .seek(std::io::SeekFrom::Start(start))
        .map_err(|e| Error::new(path, "container", e))?;
    if looks_like_xml(sniff.get(..n).unwrap_or_default()) {
        let mut raw = Vec::new();
        reader
            .take(MAX_PRESET as u64)
            .read_to_end(&mut raw)
            .map_err(|e| Error::new(path, "XML preset", e))?;
        let preset = XMLDocument::from_bytes(&raw)
            .parse_preset()
            .ok_or_else(|| Error::new(path, "XML preset", "unrecognized Kontakt XML document"))?;
        return Ok(RawPayload::Xml(preset, None));
    }
    let container = NIFile::read(&mut *reader).map_err(|e| Error::new(path, "container", e))?;
    match container {
        NIFile::NKSContainer(nks) => {
            if depth == 0
                && let Some((archive_offset, archive)) = nks.monolith_archive_with_offset()
            {
                *monolith = Some(Monolith::NksArchive {
                    archive,
                    archive_offset,
                });
            }
            match &nks.header {
                BPatchHeader::BPatchHeaderV42(h) => {
                    let expected = h.decompressed_length as usize;
                    if expected > MAX_PRESET {
                        return Err(Error::new(path, "NKS preset", "too large"));
                    }
                    let bytes = kontra_fastlz::expand(&nks.compressed_data, expected)
                        .map_err(|e| Error::new(path, "NKS preset", e))?;
                    Ok(RawPayload::Binary(bytes))
                }
                BPatchHeader::BPatchHeaderV1(_) | BPatchHeader::BPatchHeaderV2(_) => {
                    // Kontakt 2 to 4.1: rewritten whole (scripts, envelopes, loops,
                    // modulation) where every part of it is known; the plain zone
                    // map below is for what is not.
                    let mut why = None;
                    if matches!(&nks.header, BPatchHeader::BPatchHeaderV2(_))
                        && let Ok(xml) = XMLDocument::from_compressed_data(&nks.compressed_data)
                    {
                        match crate::legacy_xml::chunk_stream(xml.as_str()) {
                            Ok(bytes) => return Ok(RawPayload::Binary(bytes)),
                            Err(e) => why = Some(e),
                        }
                    }
                    let bytes = nks
                        .decompressed_preset()
                        .map_err(|e| Error::new(path, "NKS XML preset", e))?;
                    let preset =
                        XMLDocument::from_bytes(&bytes)
                            .parse_preset()
                            .ok_or_else(|| {
                                Error::new(
                                    path,
                                    "NKS XML preset",
                                    "unrecognized Kontakt XML document",
                                )
                            })?;
                    Ok(RawPayload::Xml(preset, why))
                }
            }
        }
        NIFile::NISoundContainer(nis) => {
            let bytes = nis_payload(&nis, path, 0, encrypted, diagnostics)?;
            check_nis_trailing(reader, &nis, diagnostics);
            Ok(RawPayload::Binary(bytes))
        }
        NIFile::Monolith(container) => {
            let preset = monolith_preset(&container, path)?;
            let bytes = container
                .read_item(reader, preset, MAX_PRESET as u64)
                .map_err(|e| Error::new(path, "monolith preset", e))?;
            if depth == 0 {
                *monolith = Some(Monolith::FileContainer(container));
            }
            payload_or_xml(
                &mut Cursor::new(bytes),
                path,
                depth + 1,
                &mut None,
                encrypted,
                diagnostics,
            )
        }
        _ => Err(Error::new(path, "container", "not an instrument")),
    }
}

fn looks_like_xml(head: &[u8]) -> bool {
    let trimmed = head
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .and_then(|i| head.get(i..))
        .unwrap_or_default();
    trimmed.starts_with(b"<?xml")
        || trimmed.starts_with(b"<K2_")
        || trimmed.starts_with(b"<Program")
}

/// [`chunks`], and the file's own monolith table when it is one: the file
/// opens once for both.
pub(crate) fn opened(path: &Path) -> Result<Opened<KontaktChunks>, Error> {
    let (chunks, monolith, encrypted, _) = opened_with_notes(path)?;
    Ok((chunks, monolith, encrypted))
}

pub(crate) type OpenedWithNotes = (
    KontaktChunks,
    Option<Monolith>,
    Option<bool>,
    Vec<ir::Diagnostic>,
);

/// Like [`opened`], also returning container-level diagnostics (e.g. trailing
/// NIS bytes or trailing corrupt Kontakt chunks).
pub(crate) fn opened_with_notes(path: &Path) -> Result<OpenedWithNotes, Error> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::new(path, "open", e))?;
    let mut monolith = None;
    let mut encrypted = None;
    let mut diagnostics = Vec::new();
    let bytes = payload(
        &mut file,
        path,
        0,
        &mut monolith,
        &mut encrypted,
        &mut diagnostics,
    )?;
    let (chunks, issues) = KontaktChunks::read_with_issues(Cursor::new(bytes))
        .map_err(|e| Error::new(path, "Kontakt chunks", e))?;
    for issue in issues {
        diagnostics.push(ir::Diagnostic {
            impact: ir::Impact::Audible,
            feature: "trailing Kontakt chunk".into(),
            detail: issue,
        });
    }
    Ok((chunks, monolith, encrypted, diagnostics))
}

/// What a file opens to: its chunks (or their bytes), its own monolith
/// table when it is one, and whether it was encrypted.
pub(crate) type Opened<T> = (T, Option<Monolith>, Option<bool>);

/// The chunk stream's bytes, the monolith table and whether it was encrypted.
pub(crate) fn decoded(path: &Path) -> Result<Opened<Vec<u8>>, Error> {
    let mut file = std::fs::File::open(path).map_err(|e| Error::new(path, "open", e))?;
    let mut monolith = None;
    let mut encrypted = None;
    let mut diagnostics = Vec::new();
    let bytes = payload(
        &mut file,
        path,
        0,
        &mut monolith,
        &mut encrypted,
        &mut diagnostics,
    )?;
    Ok((bytes, monolith, encrypted))
}

/// The instrument of an already decoded chunk stream, as `path` names it
/// (its samples resolve beside that file).
pub(crate) fn from_bytes(
    path: &Path,
    bytes: Vec<u8>,
    encrypted: Option<bool>,
) -> Result<ir::Instrument, Error> {
    let (chunks, issues) = KontaktChunks::read_with_issues(Cursor::new(bytes))
        .map_err(|e| Error::new(path, "Kontakt chunks", e))?;
    let mut out = crate::instrument_of(path, &chunks, None, encrypted)?;
    for issue in issues {
        out.diagnostics.push(ir::Diagnostic {
            impact: ir::Impact::Audible,
            feature: "trailing Kontakt chunk".into(),
            detail: issue,
        });
    }
    Ok(out)
}

fn payload<R: Read + Seek>(
    reader: &mut R,
    path: &Path,
    depth: usize,
    monolith: &mut Option<Monolith>,
    encrypted: &mut Option<bool>,
    diagnostics: &mut Vec<ir::Diagnostic>,
) -> Result<Vec<u8>, Error> {
    if depth > 3 {
        return Err(Error::new(path, "container", "nested too deep"));
    }
    let container = NIFile::read(&mut *reader).map_err(|e| Error::new(path, "container", e))?;
    match container {
        NIFile::NKSContainer(nks) => {
            if depth == 0
                && let Some((archive_offset, archive)) = nks.monolith_archive_with_offset()
            {
                *monolith = Some(Monolith::NksArchive {
                    archive,
                    archive_offset,
                });
            }
            match &nks.header {
                BPatchHeader::BPatchHeaderV42(h) => {
                    let expected = h.decompressed_length as usize;
                    if expected > MAX_PRESET {
                        return Err(Error::new(path, "NKS preset", "too large"));
                    }
                    kontra_fastlz::expand(&nks.compressed_data, expected)
                        .map_err(|e| Error::new(path, "NKS preset", e))
                }
                // Kontakt 2 to 4.1.
                BPatchHeader::BPatchHeaderV2(_) => {
                    XMLDocument::from_compressed_data(&nks.compressed_data)
                        .map_err(|e| e.to_string())
                        .and_then(|xml| crate::legacy_xml::chunk_stream(xml.as_str()))
                        .map_err(|e| Error::new(path, "NKS preset", e))
                }
                _ => Err(Error::new(
                    path,
                    "NKS preset",
                    "Kontakt 1 legacy XML instruments are not read",
                )),
            }
        }
        NIFile::NISoundContainer(nis) => {
            let bytes = nis_payload(&nis, path, 0, encrypted, diagnostics)?;
            check_nis_trailing(reader, &nis, diagnostics);
            Ok(bytes)
        }
        NIFile::Monolith(container) => {
            let preset = monolith_preset(&container, path)?;
            let bytes = container
                .read_item(reader, preset, MAX_PRESET as u64)
                .map_err(|e| Error::new(path, "monolith preset", e))?;
            if depth == 0 {
                *monolith = Some(Monolith::FileContainer(container));
            }
            payload(
                &mut Cursor::new(bytes),
                path,
                depth + 1,
                &mut None,
                encrypted,
                diagnostics,
            )
        }
        _ => Err(Error::new(path, "container", "not an instrument")),
    }
}

fn nis_payload(
    container: &ItemContainer,
    path: &Path,
    depth: usize,
    encrypted: &mut Option<bool>,
    diagnostics: &mut Vec<ir::Diagnostic>,
) -> Result<Vec<u8>, Error> {
    let mut cached_key: Option<Result<std::sync::Arc<dyn LibraryKey>, Error>> = None;
    nis_walk_payload(
        container,
        path,
        depth,
        encrypted,
        diagnostics,
        &mut cached_key,
    )
}

fn load_cached_key(
    path: &Path,
    cached: &mut Option<Result<std::sync::Arc<dyn LibraryKey>, Error>>,
) -> Result<std::sync::Arc<dyn LibraryKey>, Error> {
    let entry = cached.get_or_insert_with(|| {
        crate::access::library_key(path).map_err(|e| {
            Error::protected(
                path,
                "library access",
                ProtectionStatus::protected(
                    ProtectionSystem::NativeAccess,
                    format!("encrypted Kontakt preset requires .nicnt access data ({e})"),
                ),
            )
        })
    });
    match entry {
        Ok(k) => Ok(std::sync::Arc::clone(k)),
        Err(e) => Err(Error {
            path: e.path.clone(),
            what: e.what,
            reason: e.reason.clone(),
            protection: e.protection.clone(),
        }),
    }
}

fn nis_walk_payload(
    container: &ItemContainer,
    path: &Path,
    depth: usize,
    encrypted: &mut Option<bool>,
    diagnostics: &mut Vec<ir::Diagnostic>,
    cached_key: &mut Option<Result<std::sync::Arc<dyn LibraryKey>, Error>>,
) -> Result<Vec<u8>, Error> {
    if depth > MAX_NIS_DEPTH {
        return Err(Error::new(path, "NIS", "nested too deep"));
    }
    let mut last_err: Option<Error> = None;

    let mut cur: Option<&ItemData> = Some(&container.data);
    while let Some(frame) = cur {
        match frame.header.item_type() {
            ItemType::PresetChunkItem => {
                let chunk = PresetChunkItemProperties::try_from(frame)
                    .map_err(|e| Error::new(path, "NIS preset chunk", e))?;
                if encrypted.is_none() {
                    *encrypted = Some(false);
                }
                return Ok(chunk.0);
            }
            ItemType::EncryptionItem => {
                // Try plain FastLZ first before loading any Native Access key.
                let subtree_res = match EncryptionItem::read_with_key(frame, None) {
                    Ok(item) => {
                        if encrypted.is_none() {
                            *encrypted = Some(false);
                        }
                        Ok(item.subtree)
                    }
                    Err(_) => {
                        let key = load_cached_key(path, cached_key)?;
                        *encrypted = Some(true);
                        EncryptionItem::read_with_key(frame, Some(key.as_ref()))
                            .map(|item| item.subtree)
                            .map_err(|e| Error::new(path, "NIS preset", e))
                    }
                };
                match subtree_res {
                    Ok(subtree) => {
                        let (inner, trailing) = subtree
                            .item_lenient()
                            .map_err(|e| Error::new(path, "NIS preset", e))?;
                        if trailing > 0 {
                            diagnostics.push(ir::Diagnostic {
                                impact: ir::Impact::Cosmetic,
                                feature: "trailing NIS subtree bytes".into(),
                                detail: format!("{trailing} trailing bytes after preset subtree"),
                            });
                        }
                        match nis_walk_payload(
                            &inner,
                            path,
                            depth + 1,
                            encrypted,
                            diagnostics,
                            cached_key,
                        ) {
                            Ok(bytes) => return Ok(bytes),
                            Err(e) => last_err = Some(e),
                        }
                    }
                    Err(e) => {
                        if e.protection.is_protected() {
                            return Err(e);
                        }
                        last_err = Some(e);
                    }
                }
                cur = frame.child().and_then(|c| c.child());
                continue;
            }
            ItemType::SubtreeItem => {
                let subtree_res = match SubtreeItem::read_with_key(Cursor::new(&frame.data), None) {
                    Ok(st) => Ok(st),
                    Err(_) => match load_cached_key(path, cached_key) {
                        Ok(key) => {
                            *encrypted = Some(true);
                            SubtreeItem::read_with_key(Cursor::new(&frame.data), Some(key.as_ref()))
                                .map_err(|e| Error::new(path, "NIS subtree", e))
                        }
                        Err(e) => Err(e),
                    },
                };
                match subtree_res {
                    Ok(subtree) => {
                        let (inner, trailing) = subtree
                            .item_lenient()
                            .map_err(|e| Error::new(path, "NIS subtree", e))?;
                        if trailing > 0 {
                            diagnostics.push(ir::Diagnostic {
                                impact: ir::Impact::Cosmetic,
                                feature: "trailing NIS subtree bytes".into(),
                                detail: format!("{trailing} trailing bytes after nested subtree"),
                            });
                        }
                        match nis_walk_payload(
                            &inner,
                            path,
                            depth + 1,
                            encrypted,
                            diagnostics,
                            cached_key,
                        ) {
                            Ok(bytes) => return Ok(bytes),
                            Err(e) => last_err = Some(e),
                        }
                    }
                    Err(e) => {
                        if e.protection.is_protected() {
                            return Err(e);
                        }
                        last_err = Some(e);
                    }
                }
            }
            _ => {}
        }
        cur = frame.child();
    }

    for child in &container.children {
        match nis_walk_payload(child, path, depth + 1, encrypted, diagnostics, cached_key) {
            Ok(bytes) => return Ok(bytes),
            Err(e) => {
                if e.protection.is_protected() {
                    return Err(e);
                }
                last_err = Some(e);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| Error::new(path, "NIS", "not a sound preset")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn structured(
        id: u16,
        version: u16,
        public: &[u8],
        private: &[u8],
        children: &[Vec<u8>],
    ) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(1); // structured flag
        body.extend_from_slice(&version.to_le_bytes());
        body.extend_from_slice(&(private.len() as u32).to_le_bytes());
        body.extend_from_slice(private);
        body.extend_from_slice(&(public.len() as u32).to_le_bytes());
        body.extend_from_slice(public);
        let child_bytes: Vec<u8> = children.iter().flatten().copied().collect();
        body.extend_from_slice(&(child_bytes.len() as u32).to_le_bytes());
        body.extend_from_slice(&child_bytes);

        let mut chunk = Vec::new();
        chunk.extend_from_slice(&id.to_le_bytes());
        chunk.extend_from_slice(&(body.len() as u32).to_le_bytes());
        chunk.extend_from_slice(&body);
        chunk
    }

    fn utf16_len_str(s: &str) -> Vec<u8> {
        let units: Vec<u16> = s.encode_utf16().collect();
        let mut out = (units.len() as u32).to_le_bytes().to_vec();
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    /// Wraps a raw Kontakt chunk stream in a minimal uncompressed FastLZ NKS v4.2 container.
    fn nks_v42(chunk_stream: &[u8]) -> Vec<u8> {
        // FastLZ level 1 literal runs (max 32 bytes per run, header byte = len - 1).
        let mut compressed = Vec::new();
        for piece in chunk_stream.chunks(32) {
            compressed.push((piece.len() - 1) as u8);
            compressed.extend_from_slice(piece);
        }
        let mut out = Vec::new();
        // NKS container header: magic (4), compressed_len (4), header_version (2 > 271 => v42)
        out.extend_from_slice(&0x7FA8_9012u32.to_le_bytes()); // Kontakt42LittleEndian
        out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        out.extend_from_slice(&272u16.to_le_bytes());
        // BPatchHeaderV42 (212 bytes)
        let mut hdr = vec![0u8; 212];
        hdr[0..4].copy_from_slice(&0xEA37_631Au32.to_le_bytes()); // v42 header magic
        hdr[4..6].copy_from_slice(&0u16.to_le_bytes()); // patch type NKI
        hdr[10..14].copy_from_slice(b"KtN4"); // app signature
        hdr[14..18].copy_from_slice(&1_700_000_000u32.to_le_bytes()); // unix timestamp
        hdr[176..180].copy_from_slice(&(chunk_stream.len() as u32).to_le_bytes()); // decompressed_length (followed by 32 padding bytes)
        out.extend_from_slice(&hdr);
        out.extend_from_slice(&compressed);
        // BPatchMetaInfoHeader footer: magic (4), u_a (1), u_b (1), u_c (2)
        out.extend_from_slice(&0xB00E_E1AEu32.to_le_bytes());
        out.extend_from_slice(&[1, 1, 0, 0]);
        out
    }

    /// Wraps members in a modern NI FileContainer monolith (intentionally sharing
    /// duplicate `index = 0` across items to verify `read_item` handling).
    fn file_container(members: &[(&str, &[u8])]) -> Vec<u8> {
        let total: u64 = members.iter().map(|(_, d)| d.len() as u64).sum();
        let mut out = b"/\\ NI FC MTD  /\\".to_vec();
        out.extend_from_slice(&[0u8; 256]);
        out.extend_from_slice(&(members.len() as u64).to_le_bytes());
        out.extend_from_slice(&total.to_le_bytes());
        out.extend_from_slice(b"/\\ NI FC TOC  /\\");
        out.extend_from_slice(&[0u8; 600]);
        let mut end = 0u64;
        for (name, data) in members {
            end += data.len() as u64;
            out.extend_from_slice(&0u64.to_le_bytes()); // duplicate index = 0
            out.extend_from_slice(&[0u8; 16]);
            let mut fname: Vec<u8> = name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            fname.resize(600, 0);
            out.extend_from_slice(&fname);
            out.extend_from_slice(&0u64.to_le_bytes());
            out.extend_from_slice(&end.to_le_bytes());
        }
        out.extend_from_slice(&0xF1F1_F1F1_F1F1_F1F1u64.to_le_bytes());
        out.extend_from_slice(&[0u8; 16]);
        out.extend_from_slice(b"/\\ NI FC TOC  /\\");
        out.extend_from_slice(&[0u8; 592]);
        for (_, data) in members {
            out.extend_from_slice(data);
        }
        out
    }

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let id = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "kontra_container_test_{label}_{}_{}",
                std::process::id(),
                id
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn authored_file_container_monolith_resolves_preset_and_embedded_sample() {
        // Minimal valid Kontakt program (0x28 v0xa8) with 1 empty group and 1 zone referencing mono.wav.
        let mut prog_pub = utf16_len_str("MonoTest");
        prog_pub.extend_from_slice(&0u32.to_le_bytes()); // num_bytes_samples_total
        prog_pub.extend_from_slice(&[0u8; 256]); // padded program public tail

        let mut grp_pub = utf16_len_str("G0");
        grp_pub.extend_from_slice(&1.0f32.to_le_bytes()); // volume
        grp_pub.extend_from_slice(&0.0f32.to_le_bytes()); // pan
        grp_pub.extend_from_slice(&1.0f32.to_le_bytes()); // tune
        grp_pub.extend_from_slice(&[1, 0, 0, 0, 0]);
        grp_pub.extend_from_slice(&[0u8; 96]);
        let group_chunk = structured(0x04, 0x74, &grp_pub, &[], &[]);

        // GroupList (0x33): u32 count = 1, then group chunk
        let mut gl_body = 1u32.to_le_bytes().to_vec();
        gl_body.extend_from_slice(&group_chunk);
        let mut group_list = 0x33u16.to_le_bytes().to_vec();
        group_list.extend_from_slice(&(gl_body.len() as u32).to_le_bytes());
        group_list.extend_from_slice(&gl_body);

        // Empty ZoneList (0x34): u32 count = 0
        let mut zone_list = 0x34u16.to_le_bytes().to_vec();
        zone_list.extend_from_slice(&4u32.to_le_bytes());
        zone_list.extend_from_slice(&0u32.to_le_bytes());

        let program = structured(0x28, 0xa8, &prog_pub, &[], &[group_list, zone_list]);
        let nki_bytes = nks_v42(&program);
        let wav_bytes = b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x01\x00\x01\x00\x80\xbb\x00\x00\x00\x77\x01\x00\x02\x00\x10\x00data\x00\x00\x00\x00";
        let monolith =
            file_container(&[("Patch.nki", &nki_bytes), ("Samples|mono.wav", wav_bytes)]);

        let dir = TempDir::new("mono");
        let path = dir.0.join("Bundle.nki");
        std::fs::write(&path, &monolith).unwrap();

        assert_eq!(inspect_protection(&path).unwrap(), ProtectionStatus::Open);
        let (chunks, table, encrypted) = opened(&path).unwrap();
        assert_eq!(encrypted, None);
        assert!(chunks.find_first(0x28).is_some());
        let table = table.expect("monolith table preserved");
        match &table {
            Monolith::FileContainer(fc) => assert_eq!(fc.items.len(), 2),
            other => panic!("expected FileContainer monolith, got {other:?}"),
        }

        // Verify monolith sample resolution via Resolver.
        let mut resolver = crate::samples::Resolver::new(&path, Some(table)).unwrap();
        let loc = resolver
            .resolve("Samples/mono.wav")
            .unwrap()
            .expect("embedded sample resolved");
        assert_eq!(loc.size, Some(wav_bytes.len() as u64));
        assert!(loc.offset > 0);
    }

    #[test]
    fn legacy_nks_v1_monolith_returns_unsupported_error_without_panicking() {
        // Legacy NKS v1 header (magic 0x5E70AC54 / Kontakt1LittleEndian 0xB36EE55E).
        let mut legacy = Vec::new();
        legacy.extend_from_slice(&0xB36E_E55Eu32.to_le_bytes()); // Kontakt1LittleEndian
        legacy.extend_from_slice(&0u32.to_le_bytes());
        legacy.extend_from_slice(&0u16.to_le_bytes());
        legacy.extend_from_slice(&[0u8; 32]); // BPatchHeaderV1 body
        let monolith = file_container(&[("Legacy.nki", &legacy)]);

        let dir = TempDir::new("legacy");
        let path = dir.0.join("LegacyMono.nki");
        std::fs::write(&path, &monolith).unwrap();

        let err = opened(&path).unwrap_err();
        assert!(
            err.reason.contains("legacy XML") || err.what == "container",
            "unexpected error: {err}"
        );
        assert!(inspect_protection(&path).is_err());
    }

    fn nis_layer(id: u32, data: Vec<u8>, inner: Option<ItemData>) -> ItemData {
        ItemData {
            header: ni_file::nis::ItemDataHeader {
                length: 0,
                domain_id: *b"NISD",
                item_id: id,
                version: 1,
            },
            inner: inner.map(Box::new),
            data,
        }
    }

    fn nis_item(data: ItemData, children: Vec<ItemContainer>) -> ItemContainer {
        let child_headers = vec![[0u8; 12]; children.len()];
        ItemContainer {
            header: ni_file::nis::ItemHeader {
                length: 0,
                magic: b"hsin".to_vec(),
                header_flags: 0,
                reserved: 0,
                uuid: vec![0; 16],
            },
            data,
            children,
            child_headers,
            trailing_data: vec![],
        }
    }

    fn nis_preset_chunk(payload: &[u8]) -> ItemContainer {
        let mut data = Vec::new();
        data.extend_from_slice(&1u32.to_le_bytes()); // version
        data.extend_from_slice(&0u32.to_le_bytes()); // checksum
        data.extend_from_slice(&1u32.to_le_bytes()); // version
        data.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        data.extend_from_slice(payload);
        let base = nis_layer(1, 1u32.to_le_bytes().to_vec(), None);
        nis_item(nis_layer(0x6d, data, Some(base)), vec![])
    }

    #[test]
    fn nis_recursive_walk_handles_non_first_child_mislabeled_flag_and_trailing_bytes() {
        let payload = structured(0x28, 0x90, &[], &[], &[]);
        // Append corrupt trailing bytes after valid Program chunk (0x28).
        let mut stream = payload.clone();
        stream.extend_from_slice(&[0x99, 0x00, 0xff, 0x00, 0x00, 0x00, 0x01]);
        let inner_preset = nis_preset_chunk(&stream);
        let mut inner_bytes = Vec::new();
        inner_preset.write(&mut inner_bytes).unwrap();

        let mut subtree_bytes = Vec::new();
        SubtreeItem {
            inner_data: inner_bytes,
        }
        .write_with_key(&mut subtree_bytes, true, None)
        .unwrap();

        // Mark EncryptionItem byte 4 = 1 even though the FastLZ payload is plain!
        let mut enc_data = 1u32.to_le_bytes().to_vec();
        enc_data.push(1); // misleading is_encrypted = true
        let base = nis_layer(1, 1u32.to_le_bytes().to_vec(), None);
        let enc_item = nis_item(
            nis_layer(
                0x74,
                enc_data,
                Some(nis_layer(0x73, subtree_bytes, Some(base.clone()))),
            ),
            vec![],
        );
        // Put an unrelated child FIRST and the preset SECOND under RepositoryRoot.
        let dummy_child = nis_item(base.clone(), vec![]);
        let root = nis_item(
            nis_layer(0x76, vec![], Some(base)),
            vec![dummy_child, enc_item],
        );

        let mut file_bytes = Vec::new();
        root.write(&mut file_bytes).unwrap();
        // Append trailing bytes after the root NIS item.
        file_bytes.extend_from_slice(b"TRAILING");

        let dir = TempDir::new("nis_walk");
        let path = dir.0.join("nested.nki");
        std::fs::write(&path, &file_bytes).unwrap();

        // Plain FastLZ succeeds despite byte 4 == 1, so encrypted() reports false.
        assert!(!encrypted(&path).unwrap());
        let OpenedPreset::Chunks(chunks, _, enc, diags) = opened_or_xml(&path).unwrap() else {
            panic!("expected binary chunks");
        };
        assert_eq!(enc, Some(false));
        assert!(chunks.find_first(0x28).is_some());
        assert!(
            diags
                .iter()
                .any(|d| d.feature == "trailing NIS container bytes"),
            "expected trailing NIS diagnostic, got {diags:?}"
        );
        assert!(
            diags.iter().any(|d| d.feature == "trailing Kontakt chunk"),
            "expected trailing Kontakt chunk diagnostic, got {diags:?}"
        );
    }

    #[test]
    fn k2_k4_nks_monolith_wires_embedded_nkr_archive_into_resolver() {
        // Build a minimal 1-member NKX directory containing "Samples/mono.wav".
        let sample_payload = b"RIFF\x24\x00\x00\x00WAVEfmt ";
        let name = "mono.wav";
        let name_utf16: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let dirent_size = (8 + name_utf16.len()) as u16;
        let member_offset = 22 + dirent_size as u32;

        let mut archive_bytes = Vec::new();
        archive_bytes.extend_from_slice(&0x5e70_ac54u32.to_le_bytes());
        archive_bytes.extend_from_slice(&0x110u16.to_le_bytes());
        archive_bytes.extend_from_slice(&0u32.to_le_bytes());
        archive_bytes.extend_from_slice(&0u32.to_le_bytes());
        archive_bytes.extend_from_slice(&1u32.to_le_bytes()); // count = 1
        archive_bytes.extend_from_slice(&0u32.to_le_bytes());
        archive_bytes.extend_from_slice(&dirent_size.to_le_bytes());
        archive_bytes.extend_from_slice(&(member_offset ^ 0x1f4e_0c8d).to_le_bytes());
        archive_bytes.extend_from_slice(&2u16.to_le_bytes()); // file
        archive_bytes.extend_from_slice(&name_utf16);
        assert_eq!(archive_bytes.len(), member_offset as usize);
        // Plain 27-byte member header (0x4916e63c, version 0x110, key_index 0xff).
        archive_bytes.extend_from_slice(&0x4916_e63cu32.to_le_bytes());
        archive_bytes.extend_from_slice(&0x110u16.to_le_bytes());
        archive_bytes.extend_from_slice(&0u32.to_le_bytes());
        archive_bytes.extend_from_slice(&0xffu32.to_le_bytes());
        archive_bytes.extend_from_slice(&[0u8; 5]);
        archive_bytes.extend_from_slice(&(sample_payload.len() as u64).to_le_bytes());
        archive_bytes.extend_from_slice(sample_payload);

        // Build an NKS v4.2 monolith header + FastLZ-compressed chunk + embedded archive.
        let chunk_bytes = structured(0x28, 0x90, &[], &[], &[]);
        let mut nki = nks_v42(&chunk_bytes);
        // Set `is_monolith` byte inside the v4.2 header (10-byte prefix + 196).
        nki[10 + 196] = 1;
        let archive_abs_offset = nki.len() as u64;
        nki.extend_from_slice(&archive_bytes);

        let dir = TempDir::new("k4_mono");
        let path = dir.0.join("MonoK4.nki");
        std::fs::write(&path, &nki).unwrap();

        let OpenedPreset::Chunks(chunks, monolith, _, _) = opened_or_xml(&path).unwrap() else {
            panic!("expected chunks");
        };
        assert!(chunks.find_first(0x28).is_some());
        assert!(matches!(monolith, Some(Monolith::NksArchive { .. })));

        let mut resolver = crate::samples::Resolver::new(&path, monolith).unwrap();
        let loc = resolver
            .resolve("mono.wav")
            .unwrap()
            .expect("embedded NKS monolith sample must resolve");
        assert_eq!(loc.offset, archive_abs_offset + member_offset as u64 + 27);
        assert_eq!(loc.size, Some(sample_payload.len() as u64));
        let disk = std::fs::read(&path).unwrap();
        let off = loc.offset as usize;
        assert_eq!(&disk[off..off + sample_payload.len()], sample_payload);
    }
}
