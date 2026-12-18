//! Bounded `.h2drumkit` (`tar.gz` / `.tar`) extraction and safe tar indexing.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::UNIX_EPOCH;

use flate2::read::GzDecoder;
use kontra_format::builder::SamplePool;
use kontra_format::io::ReadAt;
use kontra_format::{FormatError, Notes};
use kontra_ir as ir;
use sha2::{Digest, Sha256};

/// Maximum decompressed `.h2drumkit` tar archive size (`512 MiB`).
pub const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const MAX_XML_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TAR_ENTRIES: usize = 16_384;
const MAX_LONGNAME_BYTES: u64 = 4096;
const MAX_PAX_BYTES: u64 = 8192;
static CACHE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub(crate) struct TarMember {
    pub path: String,
    pub offset: u64,
    pub size: u64,
}

pub(crate) enum SampleSource {
    Dir(PathBuf),
    Tar {
        tar_path: PathBuf,
        prefix: String,
        members: Vec<TarMember>,
    },
}

impl SampleSource {
    pub(crate) fn register(
        &self,
        raw: &str,
        pool: &mut SamplePool<'_>,
        notes: &mut Notes,
    ) -> (usize, u64) {
        let cleaned = normalize_rel_path(raw);
        if cleaned.is_empty() {
            notes.add(ir::Impact::Broken, "invalid sample path", raw.trim());
            return (0, 0);
        }
        match self {
            Self::Dir(base) => {
                let resolved = resolve_loose_sample(base, &cleaned);
                let (idx, hdr) = pool.add(cleaned, &resolved, notes);
                (idx, hdr.map_or(0, |h| h.frames))
            }
            Self::Tar {
                tar_path,
                prefix,
                members,
            } => {
                let candidate = if prefix.is_empty() {
                    cleaned.clone()
                } else {
                    format!("{prefix}/{cleaned}")
                };
                let base_name = cleaned.rsplit('/').next().unwrap_or(cleaned.as_str());
                let found = members
                    .iter()
                    .find(|m| m.path == candidate || m.path == cleaned)
                    .or_else(|| {
                        members.iter().find(|m| {
                            m.path.eq_ignore_ascii_case(&candidate)
                                || m.path.eq_ignore_ascii_case(&cleaned)
                        })
                    })
                    .or_else(|| {
                        members.iter().find(|m| {
                            m.path
                                .rsplit('/')
                                .next()
                                .is_some_and(|b| b.eq_ignore_ascii_case(base_name))
                        })
                    });
                let Some(m) = found else {
                    notes.add(ir::Impact::Broken, "samples not found", &cleaned);
                    return (0, 0);
                };
                let (idx, hdr) = pool.add_slice(cleaned, tar_path, m.offset, Some(m.size), notes);
                (idx, hdr.map_or(0, |h| h.frames))
            }
        }
    }
}

pub(crate) fn is_ustar_header(head: &[u8]) -> bool {
    head.get(257..262) == Some(b"ustar")
}

pub(crate) fn io_err(path: &Path, err: io::Error) -> FormatError {
    if err.kind() == io::ErrorKind::NotFound {
        FormatError::not_found(path, err.to_string())
    } else {
        FormatError::io(path, err)
    }
}

pub(crate) fn read_bounded_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, FormatError> {
    let f = File::open(path).map_err(|e| io_err(path, e))?;
    let mut out = Vec::new();
    f.take(max_bytes.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| io_err(path, e))?;
    if u64::try_from(out.len()).unwrap_or(u64::MAX) > max_bytes {
        return Err(FormatError::malformed(
            path,
            "drumkit.xml",
            "exceeds maximum allowed size",
        ));
    }
    Ok(out)
}

pub(crate) fn open_tar_source(
    path: &Path,
    file_len: u64,
    modified: Option<std::time::SystemTime>,
    is_gzip: bool,
) -> Result<(Vec<u8>, SampleSource), FormatError> {
    let tar_path = if is_gzip {
        ensure_cached_tar(path, file_len, modified)?
    } else {
        path.to_path_buf()
    };
    let tar_file = File::open(&tar_path).map_err(|e| io_err(&tar_path, e))?;
    let tar_len = tar_file.metadata().map_err(|e| io_err(&tar_path, e))?.len();
    let members = index_tar(path, &tar_file, tar_len)?;
    let xml_m = members
        .iter()
        .find(|m| {
            m.path
                .rsplit('/')
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case("drumkit.xml"))
        })
        .ok_or_else(|| FormatError::malformed(path, "h2drumkit", "missing drumkit.xml"))?;
    if xml_m.size > MAX_XML_BYTES {
        return Err(FormatError::malformed(
            path,
            "drumkit.xml",
            "XML exceeds 16 MiB limit",
        ));
    }
    let xml_len = usize::try_from(xml_m.size)
        .map_err(|_| FormatError::malformed(path, "drumkit.xml", "XML size overflow"))?;
    let mut buf = vec![0u8; xml_len];
    tar_file
        .read_exact_at(xml_m.offset, &mut buf)
        .map_err(|e| io_err(&tar_path, e))?;
    let prefix = xml_m
        .path
        .rsplit_once('/')
        .map_or_else(String::new, |(d, _)| d.to_owned());
    Ok((
        buf,
        SampleSource::Tar {
            tar_path,
            prefix,
            members,
        },
    ))
}

pub(crate) fn normalize_rel_path(raw: &str) -> String {
    if raw.contains('\0') {
        return String::new();
    }
    let unified = raw.trim().replace('\\', "/");
    let mut parts = Vec::new();
    for seg in unified.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                let _ = parts.pop();
            }
            other if other.contains([':', '\0']) => return String::new(),
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn resolve_loose_sample(base: &Path, rel: &str) -> PathBuf {
    let direct = base.join(rel);
    if direct.is_file() {
        return direct;
    }
    if let (Some(parent), Some(want)) =
        (direct.parent(), direct.file_name().and_then(|n| n.to_str()))
        && let Ok(entries) = std::fs::read_dir(parent)
    {
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(want))
            {
                return entry.path();
            }
        }
    }
    direct
}

fn tar_cache_hex(archive: &Path, file_len: u64, modified: Option<std::time::SystemTime>) -> String {
    let abs = std::path::absolute(archive).unwrap_or_else(|_| archive.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(abs.to_string_lossy().as_bytes());
    hasher.update(file_len.to_le_bytes());
    let nanos = modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0u128, |d| d.as_nanos());
    hasher.update(nanos.to_le_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for &b in digest.get(..8).unwrap_or(&[]) {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

fn ensure_cached_tar(
    archive: &Path,
    file_len: u64,
    modified: Option<std::time::SystemTime>,
) -> Result<PathBuf, FormatError> {
    let cache_dir = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("kontra/hydrogen");
    std::fs::create_dir_all(&cache_dir).map_err(|e| io_err(&cache_dir, e))?;

    let hex = tar_cache_hex(archive, file_len, modified);
    let stem: String = archive
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(32)
        .collect();
    let dst = cache_dir.join(format!("{stem}-{hex}.tar"));
    if dst.is_file() {
        return Ok(dst);
    }

    let seq = CACHE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = cache_dir.join(format!("{stem}-{hex}.tmp-{}-{seq}", std::process::id()));
    let src = File::open(archive).map_err(|e| io_err(archive, e))?;
    let mut decoder = GzDecoder::new(src).take(MAX_ARCHIVE_BYTES.saturating_add(1));
    let res = (|| -> Result<u64, io::Error> {
        let mut out = File::create(&tmp)?;
        let mut buf = [0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = decoder.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(u64::try_from(n).unwrap_or(0));
            if total > MAX_ARCHIVE_BYTES {
                return Ok(total);
            }
            if let Some(chunk) = buf.get(..n) {
                out.write_all(chunk)?;
            }
        }
        out.flush()?;
        Ok(total)
    })();

    let total = res.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        FormatError::malformed(archive, "h2drumkit gzip", e.to_string())
    })?;
    if total > MAX_ARCHIVE_BYTES {
        let _ = std::fs::remove_file(&tmp);
        return Err(FormatError::malformed(
            archive,
            "h2drumkit archive",
            "decompressed archive exceeds 512 MiB limit",
        ));
    }
    if let Err(e) = std::fs::rename(&tmp, &dst) {
        let _ = std::fs::remove_file(&tmp);
        if !dst.is_file() {
            return Err(io_err(&dst, e));
        }
    }
    Ok(dst)
}

fn index_tar(origin: &Path, file: &File, file_len: u64) -> Result<Vec<TarMember>, FormatError> {
    let mut members = Vec::new();
    let mut pos = 0u64;
    let mut pending_name: Option<String> = None;
    let mut entries_seen = 0usize;

    while let Some(hdr_end) = pos.checked_add(512) {
        if hdr_end > file_len {
            break;
        }
        let mut hdr = [0u8; 512];
        file.read_exact_at(pos, &mut hdr)
            .map_err(|e| io_err(origin, e))?;
        if hdr.iter().all(|&b| b == 0) {
            break;
        }
        if entries_seen >= MAX_TAR_ENTRIES {
            return Err(FormatError::malformed(
                origin,
                "h2drumkit tar",
                "archive exceeds maximum tar entry count",
            ));
        }
        entries_seen = entries_seen.saturating_add(1);
        let size = parse_tar_size(hdr.get(124..136).unwrap_or(&[])).ok_or_else(|| {
            FormatError::malformed(origin, "h2drumkit tar", "invalid member size")
        })?;
        let data_offset = hdr_end;
        let data_end = data_offset
            .checked_add(size)
            .filter(|&end| end <= file_len)
            .ok_or_else(|| {
                FormatError::malformed(origin, "h2drumkit tar", "truncated tar member")
            })?;
        match hdr.get(156).copied().unwrap_or(b'0') {
            b'L' => {
                if size > MAX_LONGNAME_BYTES {
                    return Err(FormatError::malformed(
                        origin,
                        "h2drumkit tar",
                        "GNU longname header exceeds 4 KiB limit",
                    ));
                }
                let mut raw = vec![0u8; usize::try_from(size).unwrap_or(0)];
                file.read_exact_at(data_offset, &mut raw)
                    .map_err(|e| io_err(origin, e))?;
                pending_name = Some(trim_nul_str(&raw));
            }
            b'x' => {
                if size > MAX_PAX_BYTES {
                    return Err(FormatError::malformed(
                        origin,
                        "h2drumkit tar",
                        "PAX extended header exceeds 8 KiB limit",
                    ));
                }
                let mut raw = vec![0u8; usize::try_from(size).unwrap_or(0)];
                file.read_exact_at(data_offset, &mut raw)
                    .map_err(|e| io_err(origin, e))?;
                let pax_path = parse_pax_path(&raw)
                    .map_err(|msg| FormatError::malformed(origin, "h2drumkit tar", msg))?;
                if let Some(p) = pax_path {
                    pending_name = (!p.is_empty()).then_some(p);
                }
            }
            b'g' => {
                if size > MAX_PAX_BYTES {
                    return Err(FormatError::malformed(
                        origin,
                        "h2drumkit tar",
                        "PAX global header exceeds 8 KiB limit",
                    ));
                }
                let mut raw = vec![0u8; usize::try_from(size).unwrap_or(0)];
                file.read_exact_at(data_offset, &mut raw)
                    .map_err(|e| io_err(origin, e))?;
                let _ = parse_pax_path(&raw)
                    .map_err(|msg| FormatError::malformed(origin, "h2drumkit tar", msg))?;
            }
            b'0' | 0 => {
                let raw_name = pending_name.take().unwrap_or_else(|| ustar_path(&hdr));
                let norm = normalize_rel_path(&raw_name);
                if !norm.is_empty() {
                    members.push(TarMember {
                        path: norm,
                        offset: data_offset,
                        size,
                    });
                }
            }
            _ => pending_name = None,
        }
        pos = size
            .checked_add(511)
            .map(|n| n & !511)
            .and_then(|padded| data_offset.checked_add(padded))
            .unwrap_or(data_end);
    }
    Ok(members)
}

fn parse_tar_size(field: &[u8]) -> Option<u64> {
    if let Some(&first) = field.first()
        && (first & 0x80) != 0
    {
        let mut acc = u64::from(first & 0x7F);
        for &b in field.get(1..).unwrap_or(&[]) {
            acc = acc.checked_shl(8)?.checked_add(u64::from(b))?;
        }
        return Some(acc);
    }
    let text = trim_nul_str(field);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        Some(0)
    } else {
        u64::from_str_radix(trimmed, 8).ok()
    }
}

fn trim_nul_str(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(bytes.get(..end).unwrap_or(&[])).into_owned()
}

fn ustar_path(hdr: &[u8]) -> String {
    let name = trim_nul_str(hdr.get(0..100).unwrap_or(&[]));
    let prefix = if is_ustar_header(hdr) {
        trim_nul_str(hdr.get(345..500).unwrap_or(&[]))
    } else {
        String::new()
    };
    if prefix.is_empty() {
        name
    } else {
        format!("{prefix}/{name}")
    }
}

/// Parses POSIX.1-2001 PAX `<len> <key>=<val>\n` records by byte count, returning
/// the last `"path"` value if present (empty string unsets any override).
fn parse_pax_path(raw: &[u8]) -> Result<Option<String>, &'static str> {
    let mut cur = raw;
    let mut path_val: Option<String> = None;
    while let Some(&first) = cur.first() {
        if first == 0 {
            break;
        }
        let space = cur
            .iter()
            .position(|&b| b == b' ')
            .ok_or("malformed PAX record: missing length separator")?;
        let len_bytes = cur
            .get(..space)
            .filter(|s| !s.is_empty())
            .ok_or("malformed PAX record: empty length")?;
        let len_str =
            std::str::from_utf8(len_bytes).map_err(|_| "malformed PAX record: non-ASCII length")?;
        let rec_len: usize = len_str
            .parse()
            .map_err(|_| "malformed PAX record: invalid length")?;
        if rec_len <= space.saturating_add(2) || rec_len > cur.len() {
            return Err("malformed PAX record: length out of bounds");
        }
        let rec = cur
            .get(..rec_len)
            .ok_or("malformed PAX record: slice out of bounds")?;
        if rec.last() != Some(&b'\n') {
            return Err("malformed PAX record: missing trailing newline");
        }
        let kv = rec
            .get(space + 1..rec_len - 1)
            .ok_or("malformed PAX record: body out of bounds")?;
        let eq = kv
            .iter()
            .position(|&b| b == b'=')
            .ok_or("malformed PAX record: missing '='")?;
        let key = std::str::from_utf8(kv.get(..eq).unwrap_or(&[]))
            .map_err(|_| "malformed PAX record: invalid keyword")?;
        if key == "path" {
            let val = kv.get(eq + 1..).unwrap_or(&[]);
            path_val = Some(String::from_utf8_lossy(val).into_owned());
        }
        cur = cur.get(rec_len..).unwrap_or(&[]);
    }
    Ok(path_val)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rel_path_rejects_colon_drive_prefixes_and_nul_bytes() {
        assert_eq!(
            normalize_rel_path("samples\\kick/../snare.wav"),
            "samples/snare.wav"
        );
        assert_eq!(normalize_rel_path("C:/Windows/win.ini"), "");
        assert_eq!(normalize_rel_path("C:\\Samples\\kick.wav"), "");
        assert_eq!(normalize_rel_path("sub/C:alt.wav"), "");
        assert_eq!(normalize_rel_path("kick.wav:stream"), "");
        assert_eq!(normalize_rel_path("kick\0evil.wav"), "");
    }

    #[test]
    fn tar_cache_key_hashes_absolute_path_so_relative_paths_match_canonical_cwd() {
        let rel = Path::new("kit.h2drumkit");
        let abs = std::path::absolute(rel).unwrap();
        let other = Path::new("/tmp/other_cwd_dir/kit.h2drumkit");
        assert_eq!(
            tar_cache_hex(rel, 1024, None),
            tar_cache_hex(&abs, 1024, None)
        );
        assert_ne!(
            tar_cache_hex(rel, 1024, None),
            tar_cache_hex(other, 1024, None)
        );
    }

    #[test]
    fn parse_pax_path_respects_exact_byte_lengths_and_embedded_newlines() {
        let mut records = Vec::new();
        // Comment containing an embedded newline trying to spoof a `path=` record.
        let spoof_body = "comment=benign\n22 path=Kit/spoof.wav\n";
        let spoof_rec = format!("{} {spoof_body}", 3 + spoof_body.len());
        records.extend_from_slice(spoof_rec.as_bytes());
        assert_eq!(parse_pax_path(&records).unwrap(), None);

        let real_body = "path=GMRockKit/drumkit.xml\n";
        let real_rec = format!("{} {real_body}", 3 + real_body.len());
        records.extend_from_slice(real_rec.as_bytes());
        assert_eq!(
            parse_pax_path(&records).unwrap().as_deref(),
            Some("GMRockKit/drumkit.xml")
        );

        assert!(parse_pax_path(b"999 path=truncated\n").is_err());
        assert!(parse_pax_path(b"10 no_equals\n").is_err());
    }
}
