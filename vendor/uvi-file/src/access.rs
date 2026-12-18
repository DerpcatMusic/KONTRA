//! Native UFS namespaces and automatic local content preparation.
use super::{
    crypto,
    ufs::{Directory, Member, Protection, Ufs},
};
use anyhow::{Context, Result, ensure};
#[cfg(test)]
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

pub struct Namespaces {
    pub metadata: Vec<u8>,
    pub program: Vec<u8>,
}

// Native namespace tables for UFS v3 metadata and PasswordV2 programs.
const METADATA_NAMESPACE: [u8; 36] = [
    0x37, 0x35, 0x31, 0x36, 0x35, 0x30, 0x39, 0x38, 0x2d, 0x61, 0x33, 0x35, 0x32, 0x2d, 0x34, 0x65,
    0x62, 0x36, 0x2d, 0x39, 0x32, 0x34, 0x35, 0x2d, 0x33, 0x35, 0x63, 0x38, 0x34, 0x38, 0x66, 0x66,
    0x66, 0x35, 0x32, 0x32,
];
const PROGRAM_NAMESPACE: [u8; 39] = [
    0x43, 0x27, 0x33, 0x73, 0x74, 0x20, 0x64, 0x75, 0x72, 0x20, 0x64, 0x33, 0x20, 0x74, 0x72, 0x30,
    0x75, 0x76, 0x33, 0x72, 0x20, 0x31, 0x20, 0x62, 0x30, 0x6e, 0x20, 0x6d, 0x30, 0x74, 0x20, 0x64,
    0x33, 0x20, 0x70, 0x34, 0x73, 0x73, 0x33,
];

impl Namespaces {
    pub fn native() -> Self {
        Self {
            metadata: METADATA_NAMESPACE.to_vec(),
            program: PROGRAM_NAMESPACE.to_vec(),
        }
    }
}

/// Verify all PNG CRCs and critical chunk structure without decoding IDAT pixels.
pub fn validate_png(bytes: &[u8]) -> Result<usize> {
    ensure!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "Invalid PNG signature"
    );
    let mut offset = 8usize;
    let (mut chunks, mut data, mut data_ended) = (0usize, false, false);
    let (mut depth, mut color, mut palette) = (0u8, 0u8, 0usize);
    while offset < bytes.len() {
        let header = bytes
            .get(offset..offset + 8)
            .context("Truncated PNG chunk")?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        ensure!(size <= i32::MAX as usize, "Invalid PNG chunk length");
        let end = offset
            .checked_add(12)
            .and_then(|n| n.checked_add(size))
            .context("PNG chunk overflow")?;
        let chunk = bytes
            .get(offset + 4..end)
            .context("Truncated PNG chunk data")?;
        let crc = u32::from_be_bytes(chunk[chunk.len() - 4..].try_into().unwrap());
        ensure!(
            crc32fast::hash(&chunk[..chunk.len() - 4]) == crc,
            "PNG CRC mismatch"
        );
        let kind = &header[4..8];
        ensure!(
            kind.iter().all(u8::is_ascii_alphabetic),
            "Invalid PNG chunk type"
        );
        if chunks == 0 {
            ensure!(kind == b"IHDR" && size == 13, "PNG must start with IHDR");
            let ihdr = &chunk[4..17];
            ensure!(
                (1..=i32::MAX as u32).contains(&u32::from_be_bytes(ihdr[..4].try_into().unwrap()))
                    && (1..=i32::MAX as u32)
                        .contains(&u32::from_be_bytes(ihdr[4..8].try_into().unwrap())),
                "Invalid PNG dimensions"
            );
            ensure!(
                match ihdr[9] {
                    0 => matches!(ihdr[8], 1 | 2 | 4 | 8 | 16),
                    2 | 4 | 6 => matches!(ihdr[8], 8 | 16),
                    3 => matches!(ihdr[8], 1 | 2 | 4 | 8),
                    _ => false,
                },
                "Invalid PNG pixel format"
            );
            ensure!(
                ihdr[10] == 0 && ihdr[11] == 0 && ihdr[12] <= 1,
                "Invalid PNG encoding"
            );
            (depth, color) = (ihdr[8], ihdr[9]);
        } else {
            match kind {
                b"IHDR" => anyhow::bail!("Repeated PNG IHDR"),
                b"PLTE" => {
                    ensure!(
                        palette == 0 && !data && matches!(color, 2 | 3 | 6),
                        "Invalid PNG palette order or color type"
                    );
                    ensure!(
                        (3..=768).contains(&size) && size.is_multiple_of(3),
                        "Invalid PNG palette size"
                    );
                    palette = size / 3;
                    ensure!(
                        color != 3 || palette <= 1usize << depth,
                        "PNG palette exceeds bit depth"
                    );
                }
                b"IDAT" => {
                    ensure!(!data_ended, "Nonconsecutive PNG IDAT chunks");
                    ensure!(color != 3 || palette > 0, "Indexed PNG lacks palette");
                    data = true;
                }
                b"IEND" => {}
                _ => ensure!(kind[0] & 0x20 != 0, "Unknown critical PNG chunk"),
            }
        }
        data_ended |= data && kind != b"IDAT";
        chunks += 1;
        offset = end;
        if kind == b"IEND" {
            ensure!(
                size == 0 && data && offset == bytes.len(),
                "Invalid PNG end"
            );
            return Ok(chunks);
        }
    }
    anyhow::bail!("PNG has no IEND")
}

fn is_png_candidate(m: &Member) -> bool {
    m.mode == Protection::Content
        && (45..=16 << 20).contains(&m.size)
        && m.name.to_ascii_lowercase().ends_with(".png")
}

fn is_xml_candidate(m: &Member) -> bool {
    let lower = m.name.to_ascii_lowercase();
    m.mode == Protection::Content
        && (32..=16 << 20).contains(&m.size)
        && (lower.ends_with(".uvip")
            || lower.ends_with(".uvim")
            || lower.ends_with(".m5p")
            || lower.ends_with(".xml"))
}

fn is_wav_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".wav")
}

fn is_aiff_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".aif") || lower.ends_with(".aiff")
}

fn is_wav_candidate(m: &Member) -> bool {
    m.mode == Protection::Content
        && (44..=u64::from(u32::MAX)).contains(&m.size)
        && is_wav_name(&m.name)
}

fn is_aiff_candidate(m: &Member) -> bool {
    m.mode == Protection::Content
        && (54..=u64::from(u32::MAX)).contains(&m.size)
        && is_aiff_name(&m.name)
}

/// Whether `files` contains at least one mode-2 member with a verifiable
/// standard header (PNG, XML/UVIP/UVIM/M5P, WAV, or AIFF).
pub fn has_verifiable_content(files: &[Member]) -> bool {
    files.iter().any(|m| {
        is_png_candidate(m) || is_xml_candidate(m) || is_wav_candidate(m) || is_aiff_candidate(m)
    })
}

/// Like [`has_verifiable_content`], but also probes a bounded number of deferred
/// (`offset == 0`) WAV/AIFF members from a lazy directory tree so audio-only
/// verifiable mode-2 banks are not misclassified as locked.
pub fn has_verifiable_content_in(bank: &Ufs, files: &[Member]) -> bool {
    if has_verifiable_content(files) {
        return true;
    }
    let mut probed = 0usize;
    for member in files {
        if member.offset != 0 || !(is_wav_name(&member.name) || is_aiff_name(&member.name)) {
            continue;
        }
        probed += 1;
        if let Ok(resolved) = bank.resolve_member(member)
            && (is_wav_candidate(&resolved) || is_aiff_candidate(&resolved))
        {
            return true;
        }
        if probed >= 4 {
            break;
        }
    }
    false
}

fn read_member_slice(
    bank: &Ufs,
    member: &Member,
    key: u64,
    rel_offset: u64,
    len: usize,
) -> Result<Vec<u8>> {
    ensure!(
        rel_offset
            .checked_add(len as u64)
            .is_some_and(|end| end <= member.size),
        "Slice exceeds member size"
    );
    let block_start = (rel_offset / 512) * 512;
    let block_end = (rel_offset + len as u64)
        .div_ceil(512)
        .saturating_mul(512)
        .min(member.size);
    let mut buf = vec![0u8; (block_end - block_start) as usize];
    bank.read_exact_at(member.offset + block_start, &mut buf)?;
    crypto::transform_blocks(&mut buf, key, member.offset + block_start);
    let start = (rel_offset - block_start) as usize;
    Ok(buf[start..start + len].to_vec())
}

fn validate_wav_member(bank: &Ufs, member: &Member, key: u64) -> Result<()> {
    let head = read_member_slice(bank, member, key, 0, 12)?;
    ensure!(&head[..4] == b"RIFF" && &head[8..12] == b"WAVE", "Not WAV");
    let riff_len = u32::from_le_bytes(head[4..8].try_into().unwrap()) as u64;
    ensure!(riff_len + 8 == member.size, "WAV RIFF size mismatch");
    let mut pos = 12u64;
    let (mut has_fmt, mut has_data) = (false, false);
    for _ in 0..64 {
        if pos + 8 > member.size {
            break;
        }
        let ch = read_member_slice(bank, member, key, pos, 8)?;
        let fourcc = &ch[..4];
        let size = u32::from_le_bytes(ch[4..8].try_into().unwrap()) as u64;
        let data_pos = pos + 8;
        ensure!(
            data_pos
                .checked_add(size)
                .is_some_and(|end| end <= member.size),
            "Truncated WAV chunk"
        );
        if fourcc == b"fmt " {
            ensure!((16..=65536).contains(&size), "Invalid WAV fmt size");
            let fmt = read_member_slice(bank, member, key, data_pos, 16)?;
            let tag = u16::from_le_bytes(fmt[0..2].try_into().unwrap());
            let channels = u16::from_le_bytes(fmt[2..4].try_into().unwrap());
            let rate = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
            let byte_rate = u32::from_le_bytes(fmt[8..12].try_into().unwrap());
            let block_align = u16::from_le_bytes(fmt[12..14].try_into().unwrap());
            let bits = u16::from_le_bytes(fmt[14..16].try_into().unwrap());
            ensure!(
                matches!(tag, 1 | 3 | 6 | 7 | 17 | 0xfffe)
                    && (1..=16).contains(&channels)
                    && (8_000..=384_000).contains(&rate)
                    && (8..=64).contains(&bits),
                "Invalid WAV fmt parameters"
            );
            if matches!(tag, 1 | 3) {
                let expected_align = channels.saturating_mul(bits / 8);
                ensure!(
                    block_align == expected_align
                        && byte_rate == rate.saturating_mul(u32::from(block_align)),
                    "Inconsistent WAV fmt rates"
                );
            }
            has_fmt = true;
        } else if fourcc == b"data" {
            has_data = true;
        }
        pos = data_pos + size + (size & 1);
        if pos >= member.size {
            break;
        }
    }
    ensure!(
        has_fmt && has_data && pos >= member.size,
        "Incomplete WAV structure"
    );
    Ok(())
}

fn validate_aiff_member(bank: &Ufs, member: &Member, key: u64) -> Result<()> {
    let head = read_member_slice(bank, member, key, 0, 12)?;
    ensure!(&head[..4] == b"FORM" && &head[8..12] == b"AIFF", "Not AIFF");
    let form_len = u32::from_be_bytes(head[4..8].try_into().unwrap()) as u64;
    ensure!(form_len + 8 == member.size, "AIFF FORM size mismatch");
    let mut pos = 12u64;
    let (mut has_comm, mut has_ssnd) = (false, false);
    for _ in 0..64 {
        if pos + 8 > member.size {
            break;
        }
        let ch = read_member_slice(bank, member, key, pos, 8)?;
        let fourcc = &ch[..4];
        let size = u32::from_be_bytes(ch[4..8].try_into().unwrap()) as u64;
        let data_pos = pos + 8;
        ensure!(
            data_pos
                .checked_add(size)
                .is_some_and(|end| end <= member.size),
            "Truncated AIFF chunk"
        );
        if fourcc == b"COMM" {
            ensure!(size == 18, "Invalid AIFF COMM size");
            let comm = read_member_slice(bank, member, key, data_pos, 18)?;
            let channels = u16::from_be_bytes(comm[0..2].try_into().unwrap());
            let bits = u16::from_be_bytes(comm[6..8].try_into().unwrap());
            ensure!(
                (1..=16).contains(&channels) && (8..=32).contains(&bits),
                "Invalid AIFF COMM parameters"
            );
            has_comm = true;
        } else if fourcc == b"SSND" {
            has_ssnd = true;
        }
        pos = data_pos + size + (size & 1);
        if pos >= member.size {
            break;
        }
    }
    ensure!(
        has_comm && has_ssnd && pos >= member.size,
        "Incomplete AIFF structure"
    );
    Ok(())
}

fn select_candidates<'a>(
    directory: &'a Directory,
    pred: impl Fn(&Member) -> bool,
) -> Vec<&'a Member> {
    let mut found: Vec<_> = directory.files.iter().filter(|m| pred(m)).collect();
    found.sort_by_key(|m| m.size);
    found.truncate(8);
    found
}

fn select_audio_candidates(
    bank: &Ufs,
    directory: &Directory,
    pred: impl Fn(&Member) -> bool,
    name_pred: impl Fn(&str) -> bool,
) -> Vec<Member> {
    let mut found: Vec<Member> = directory
        .files
        .iter()
        .filter(|m| m.offset != 0 && pred(m))
        .cloned()
        .collect();
    if found.len() < 8 {
        let mut probed = 0usize;
        for m in &directory.files {
            if m.offset != 0 || !name_pred(&m.name) {
                continue;
            }
            probed += 1;
            if let Ok(resolved) = bank.resolve_member(m)
                && pred(&resolved)
            {
                found.push(resolved);
                if found.len() >= 8 {
                    break;
                }
            }
            if probed >= 16 {
                break;
            }
        }
    }
    found.sort_by_key(|m| m.size);
    found.truncate(8);
    found
}

fn xml_header_patterns(name: &str) -> &'static [&'static [u8; 16]] {
    let lower = name.to_ascii_lowercase();
    if lower == "description.xml" {
        &[b"<UVI_SOUNDBANK_D", b"<?xml version=\"1"]
    } else if lower.ends_with(".uvim") {
        &[
            b"<?xml version=\"1",
            b"<UVI4>\n    <Mult",
            b"<UVI4>\r\n    <Mul",
            b"<UVI4><Multi Nam",
        ]
    } else if lower.ends_with(".xml") {
        &[
            b"<?xml version=\"1",
            b"<UVI4>\n    <Scri",
            b"<UVI_SOUNDBANK_D",
            b"<UVI4>\n    <Prog",
        ]
    } else {
        &[
            b"<?xml version=\"1",
            b"<UVI4>\n    <Prog",
            b"<UVI4>\r\n    <Pro",
            b"<UVI4><Program N",
        ]
    }
}

/// Recover a v3 mode-2 content key from verified standard headers (PNG, XML/UVIP/UVIM,
/// WAV, or AIFF) and structurally validate the decrypted member before accepting it.
/// At most eight candidate members per kind are examined.
pub fn recover_content_key(path: &Path, bank: &Ufs, directory: &Directory) -> Result<u64> {
    let pngs = select_candidates(directory, is_png_candidate);
    let xmls = select_candidates(directory, is_xml_candidate);
    let wavs = select_audio_candidates(bank, directory, is_wav_candidate, is_wav_name);
    let aiffs = select_audio_candidates(bank, directory, is_aiff_candidate, is_aiff_name);
    ensure!(
        !pngs.is_empty() || !xmls.is_empty() || !wavs.is_empty() || !aiffs.is_empty(),
        "This UVI bank has no supported mode-2 PNG, XML, WAV, or AIFF member for automatic local setup"
    );
    let mut file = File::open(path)?;
    ensure!(
        file.metadata()?.len() == bank.header.physical_size,
        "UVI bank changed during local setup"
    );
    let read_head = |file: &mut File, member: &Member| -> Result<[u8; 16]> {
        ensure!(
            member
                .offset
                .checked_add(member.size)
                .is_some_and(|end| end <= bank.header.physical_size),
            "UVI member range exceeds container"
        );
        file.seek(SeekFrom::Start(member.offset))?;
        let mut cipher = [0; 16];
        file.read_exact(&mut cipher)?;
        Ok(cipher)
    };
    for member in pngs {
        let cipher = read_head(&mut file, member)?;
        let plain = *b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        if let Ok(key) = crypto::recover_key(&cipher, &plain, member.offset)
            && let Ok(bytes) = bank.read_member(member, directory.metadata_key, Some(key))
            && validate_png(&bytes).is_ok()
        {
            return Ok(key);
        }
    }
    let try_xml = |file: &mut File, member: &Member, plain: &[u8; 16]| -> Result<Option<u64>> {
        let cipher = read_head(file, member)?;
        if let Ok(key) = crypto::recover_key(&cipher, plain, member.offset)
            && let Ok(bytes) = bank.read_member(member, directory.metadata_key, Some(key))
            && let Ok(text) = std::str::from_utf8(&bytes)
            && crate::parse_program_xml(text).is_ok()
        {
            return Ok(Some(key));
        }
        Ok(None)
    };
    // First pass: check `description.xml` and standard `<?xml` / first pattern on up to 4 candidates.
    for member in xmls.iter().take(4) {
        if let Some(first) = xml_header_patterns(&member.name).first()
            && let Some(key) = try_xml(&mut file, member, first)?
        {
            return Ok(key);
        }
    }
    // Second pass: check UVI4 XML variants (`<UVI4>\n    <Program...`, etc.) on up to 2 candidates.
    for member in xmls.iter().take(2) {
        for plain in xml_header_patterns(&member.name).iter().skip(1) {
            if let Some(key) = try_xml(&mut file, member, plain)? {
                return Ok(key);
            }
        }
    }
    for member in &wavs {
        let cipher = read_head(&mut file, member)?;
        let mut plain = [0u8; 16];
        plain[..4].copy_from_slice(b"RIFF");
        plain[4..8].copy_from_slice(&((member.size - 8) as u32).to_le_bytes());
        plain[8..16].copy_from_slice(b"WAVEfmt ");
        if let Ok(key) = crypto::recover_key(&cipher, &plain, member.offset)
            && validate_wav_member(bank, member, key).is_ok()
        {
            return Ok(key);
        }
    }
    for member in &aiffs {
        let cipher = read_head(&mut file, member)?;
        let mut plain = [0u8; 16];
        plain[..4].copy_from_slice(b"FORM");
        plain[4..8].copy_from_slice(&((member.size - 8) as u32).to_be_bytes());
        plain[8..16].copy_from_slice(b"AIFFCOMM");
        if let Ok(key) = crypto::recover_key(&cipher, &plain, member.offset)
            && validate_aiff_member(bank, member, key).is_ok()
        {
            return Ok(key);
        }
    }
    anyhow::bail!("This UVI bank could not pass automatic local content verification")
}

fn verify_one_member(bank: &Ufs, metadata_key: u64, member: &Member, key: u64) -> bool {
    let lower = member.name.to_ascii_lowercase();
    if lower.ends_with(".png") {
        return (45..=16 << 20).contains(&member.size)
            && bank
                .read_member(member, metadata_key, Some(key))
                .is_ok_and(|b| validate_png(&b).is_ok());
    }
    if lower.ends_with(".uvip")
        || lower.ends_with(".uvim")
        || lower.ends_with(".m5p")
        || lower.ends_with(".xml")
    {
        return (16..=16 << 20).contains(&member.size)
            && bank
                .read_member(member, metadata_key, Some(key))
                .ok()
                .and_then(|b| crypto::decode_program_bytes(&b, &Namespaces::native().program).ok())
                .is_some_and(|t| crate::parse_program_xml(&t).is_ok());
    }
    if lower.ends_with(".wav") {
        return member.size >= 44 && validate_wav_member(bank, member, key).is_ok();
    }
    if lower.ends_with(".aif") || lower.ends_with(".aiff") {
        return member.size >= 54 && validate_aiff_member(bank, member, key).is_ok();
    }
    if lower.ends_with(".flac") {
        return member.size >= 42
            && read_member_slice(bank, member, key, 0, 8).is_ok_and(|h| {
                h.get(..4) == Some(b"fLaC")
                    && (h.get(4).copied().unwrap_or(1) & 0x7f) == 0
                    && h.get(5..8) == Some(&[0, 0, 34])
            });
    }
    if lower.ends_with(".ogg") {
        return member.size >= 27
            && read_member_slice(bank, member, key, 0, 5)
                .is_ok_and(|h| h.get(..5) == Some(b"OggS\0"));
    }
    if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        return member.size >= 4
            && read_member_slice(bank, member, key, 0, 3)
                .is_ok_and(|h| h.get(..3) == Some(&[0xff, 0xd8, 0xff]));
    }
    if lower.ends_with(".lua") {
        return (2..=16 << 20).contains(&member.size)
            && bank
                .read_member(member, metadata_key, Some(key))
                .is_ok_and(|b| {
                    b.starts_with(b"\x1bLua")
                        || (!b.contains(&0) && std::str::from_utf8(&b).is_ok())
                });
    }
    false
}

/// Validates a candidate mode-2 `key` against mode-2 members in `directory`
/// (resolving deferred entries if needed) before trusting a base bank's key
/// for a companion `.ufs.patch`.
pub fn verify_content_key(bank: &Ufs, directory: &Directory, key: u64) -> bool {
    let mut candidates: Vec<Member> = directory
        .files
        .iter()
        .filter(|m| m.offset != 0 && m.mode == Protection::Content && m.size > 0)
        .take(4)
        .cloned()
        .collect();
    if candidates.is_empty() {
        let mut probed = 0usize;
        for m in &directory.files {
            if m.offset != 0 {
                continue;
            }
            probed += 1;
            if let Ok(resolved) = bank.resolve_member(m)
                && resolved.mode == Protection::Content
                && resolved.size > 0
            {
                candidates.push(resolved);
                if candidates.len() >= 4 {
                    break;
                }
            }
            if probed >= 32 {
                break;
            }
        }
    }
    !candidates.is_empty()
        && candidates
            .iter()
            .all(|m| verify_one_member(bank, directory.metadata_key, m, key))
}

/// JSON type errors can echo private field values; journal only their category.
pub fn failure_reason(error: &anyhow::Error) -> String {
    if error.chain().any(|cause| cause.is::<serde_json::Error>()) {
        "Invalid private UVI access record".into()
    } else {
        format!("{error:#}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_namespace_tables_have_expected_lengths_and_fingerprint() {
        let namespaces = Namespaces::native();
        assert_eq!(namespaces.metadata.len(), 36);
        assert_eq!(namespaces.program.len(), 39);
        let mut tables = namespaces.metadata;
        tables.extend_from_slice(&namespaces.program);
        assert_eq!(
            format!("{:x}", Sha256::digest(tables)),
            "88663074fcbe71717bd48265d9bd978723ea2075493baabe904d936ec79d713f"
        );
    }

    #[test]
    fn access_failure_reason_does_not_echo_private_json_values() {
        let error = serde_json::from_slice::<u64>(br#""private-value-marker""#)
            .err()
            .unwrap();
        let error = anyhow::Error::new(error).context("Invalid local content-state file");
        assert_eq!(failure_reason(&error), "Invalid private UVI access record");
        let error = anyhow::anyhow!("Content-state file must be private (chmod 600)");
        assert_eq!(failure_reason(&error), error.to_string());
        // The cause is the reason a bank fails; keep it, not just the outer context.
        let error = anyhow::anyhow!("Expected UFS2 container").context("Opening UFS bank");
        assert_eq!(
            failure_reason(&error),
            "Opening UFS bank: Expected UFS2 container"
        );
    }

    fn authored_png() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |kind: &[u8; 4], data: &[u8]| {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = png.len();
            png.extend_from_slice(kind);
            png.extend_from_slice(data);
            let crc = crc32fast::hash(&png[start..]);
            png.extend_from_slice(&crc.to_be_bytes());
        };
        chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 0, 0, 0, 0]);
        chunk(b"IDAT", &[0x78, 1, 1, 2, 0, 0xfd, 0xff, 0, 0, 0, 2, 0, 1]);
        chunk(b"IEND", &[]);
        png
    }

    #[test]
    fn content_recovery_is_verified_and_creates_no_access_files() {
        let root =
            std::env::temp_dir().join(format!("kontra-authored-access-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("authored.ufs");
        let plain = authored_png();
        let mixed = 328u64.wrapping_mul(0xc6a4_a793_5bd1_e995);
        let key = (mixed ^ (mixed >> 47)).wrapping_mul(0xc6a4_a793_5bd1_e995);
        // Authored zero initial stream state keeps debug recovery bounded to task 0.
        let mut encrypted = plain.clone();
        crypto::transform_blocks(&mut encrypted, key, 328);
        let mut bytes = vec![0; 320];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[8..24].fill(1);
        bytes[48..57].copy_from_slice(b"Synthetic");
        bytes.extend_from_slice(&(encrypted.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&encrypted);
        let size = bytes.len() as u64;
        bytes[32..40].copy_from_slice(&size.to_le_bytes());
        std::fs::write(&path, &bytes).unwrap();
        let bank = Ufs::open(&path).unwrap();
        let mut directory = Directory {
            files: vec![Member {
                record_offset: 999,
                name: "authored.png".into(),
                path: Some("authored.png".into()),
                parent: None,
                size: plain.len() as u64,
                offset: 328,
                mode: Protection::Content,
                footer: Vec::new(),
            }],
            directories: Vec::new(),
            records: Vec::new(),
            warnings: Vec::new(),
            metadata_key: 0,
        };
        let recovered = recover_content_key(&path, &bank, &directory).unwrap();
        let decoded = bank
            .read_member(&directory.files[0], directory.metadata_key, Some(recovered))
            .unwrap();
        assert_eq!(decoded, plain);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        // Complete CRC validation rejects a damaged encrypted member.
        bytes[328 + 45] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(recover_content_key(&path, &bank, &directory).is_err());
        directory.files[0].name = "unsupported.bin".into();
        assert!(recover_content_key(&path, &bank, &directory).is_err());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn complete_png_requires_all_crcs_and_end_marker() {
        let png = authored_png();
        assert_eq!(validate_png(&png).unwrap(), 3);
        let mut corrupt = png.clone();
        corrupt[45] ^= 1;
        assert!(validate_png(&corrupt).is_err());
        assert!(validate_png(&png[..png.len() - 1]).is_err());
        let mut extra = png;
        extra.push(0);
        assert!(validate_png(&extra).is_err());
    }
    #[test]
    fn complete_png_rejects_crc_correct_invalid_pixel_formats() {
        for (depth, color) in [(7, 0), (8, 1), (4, 2), (16, 3), (1, 4), (4, 6)] {
            let mut png = authored_png();
            png[24] = depth;
            png[25] = color;
            let crc = crc32fast::hash(&png[12..29]);
            png[29..33].copy_from_slice(&crc.to_be_bytes());
            assert!(
                validate_png(&png).is_err(),
                "Accepted depth {depth}, color {color}"
            );
        }
    }
    #[test]
    fn complete_png_requires_critical_chunk_structure() {
        fn png(depth: u8, color: u8, chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            let mut append = |kind: &[u8; 4], data: &[u8]| {
                png.extend_from_slice(&(data.len() as u32).to_be_bytes());
                let start = png.len();
                png.extend_from_slice(kind);
                png.extend_from_slice(data);
                let crc = crc32fast::hash(&png[start..]);
                png.extend_from_slice(&crc.to_be_bytes());
            };
            append(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, depth, color, 0, 0, 0]);
            for &(kind, data) in chunks {
                append(kind, data);
            }
            png
        }
        let palette = [0; 3];
        for chunks in [
            vec![(b"IDAT", &[][..]), (b"IEND", &[][..])],
            vec![
                (b"PLTE", &palette[..]),
                (b"PLTE", &palette[..]),
                (b"IDAT", &[][..]),
                (b"IEND", &[][..]),
            ],
            vec![
                (b"IDAT", &[][..]),
                (b"PLTE", &palette[..]),
                (b"IEND", &[][..]),
            ],
            vec![(b"PLTE", &[][..]), (b"IDAT", &[][..]), (b"IEND", &[][..])],
            vec![
                (b"PLTE", &[0; 4][..]),
                (b"IDAT", &[][..]),
                (b"IEND", &[][..]),
            ],
            vec![
                (b"PLTE", &[0; 771][..]),
                (b"IDAT", &[][..]),
                (b"IEND", &[][..]),
            ],
        ] {
            assert!(validate_png(&png(8, 3, &chunks)).is_err());
        }
        assert!(
            validate_png(&png(
                1,
                3,
                &[(b"PLTE", &[0; 9]), (b"IDAT", &[]), (b"IEND", &[])]
            ))
            .is_err()
        );
        for color in [0, 4] {
            assert!(
                validate_png(&png(
                    8,
                    color,
                    &[(b"PLTE", &palette), (b"IDAT", &[]), (b"IEND", &[])]
                ))
                .is_err()
            );
        }
        for kind in [b"IHDR", b"ABCD", b"x1XX"] {
            assert!(
                validate_png(&png(8, 0, &[(kind, &[]), (b"IDAT", &[]), (b"IEND", &[])])).is_err()
            );
        }
        assert!(
            validate_png(&png(
                8,
                0,
                &[
                    (b"IDAT", &[]),
                    (b"tEXt", &[]),
                    (b"IDAT", &[]),
                    (b"IEND", &[])
                ]
            ))
            .is_err()
        );
        assert!(validate_png(&png(8, 0, &[(b"IEND", &[])])).is_err());
        assert!(validate_png(&png(8, 0, &[(b"IDAT", &[]), (b"IEND", &[0])])).is_err());
        assert!(
            validate_png(&png(
                8,
                0,
                &[(b"IDAT", &[]), (b"IEND", &[]), (b"IEND", &[])]
            ))
            .is_err()
        );
        for (depth, color) in [(1, 3), (8, 2), (16, 6)] {
            assert_eq!(
                validate_png(&png(
                    depth,
                    color,
                    &[
                        (b"PLTE", &palette),
                        (b"IDAT", &[]),
                        (b"IDAT", &[]),
                        (b"IEND", &[])
                    ]
                ))
                .unwrap(),
                5
            );
        }
        // Unknown ancillary and future reserved-bit chunks are ignored by decoder policy.
        assert_eq!(
            validate_png(&png(
                8,
                0,
                &[
                    (b"zzzz", &[]),
                    (b"IDAT", &[]),
                    (b"IDAT", &[]),
                    (b"tEXt", &[]),
                    (b"IEND", &[])
                ]
            ))
            .unwrap(),
            6
        );
        let mut oversized = png(8, 0, &[(b"IDAT", &[]), (b"IEND", &[])]);
        oversized[16..20].copy_from_slice(&0x8000_0000u32.to_be_bytes());
        let crc = crc32fast::hash(&oversized[12..29]);
        oversized[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(validate_png(&oversized).is_err());
    }

    fn build_single_mode2_ufs(path: &Path, member_name: &str, plain: &[u8]) -> u64 {
        let mixed = 328u64.wrapping_mul(0xc6a4_a793_5bd1_e995);
        let key = (mixed ^ (mixed >> 47)).wrapping_mul(0xc6a4_a793_5bd1_e995);
        let mut encrypted = plain.to_vec();
        crypto::transform_blocks(&mut encrypted, key, 328);

        let mut bytes = vec![0u8; 320];
        bytes[..4].copy_from_slice(b"UFS2");
        bytes[4..8].copy_from_slice(&3u32.to_le_bytes());
        bytes[8..24].fill(5);
        bytes[48..54].copy_from_slice(b"NoPng!");
        bytes[304] = 0;

        // Payload record at 320 (data starts at 328).
        bytes.extend_from_slice(&(encrypted.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&encrypted);

        // File metadata record.
        let mut meta = vec![0u8; 289];
        meta[..4].copy_from_slice(&0x6758_50e4u32.to_le_bytes());
        meta[4..4 + member_name.len()].copy_from_slice(member_name.as_bytes());
        meta[260..268].copy_from_slice(&(plain.len() as u64).to_le_bytes());
        meta[268..276].copy_from_slice(&328u64.to_le_bytes());
        meta[276] = 2; // Protection::Content
        bytes.extend_from_slice(&(meta.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&meta);

        let size = bytes.len() as u64;
        bytes[32..40].copy_from_slice(&size.to_le_bytes());
        std::fs::write(path, &bytes).unwrap();
        key
    }

    #[test]
    fn mode2_key_recovery_succeeds_without_png_using_xml_and_wav() {
        let root = std::env::temp_dir().join(format!("kontra-access-nopng-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        // 1. Mode-2 XML (.uvip) with NO PNG anywhere in the bank.
        let xml_bank = root.join("xml_only.ufs");
        let xml = b"<?xml version=\"1.0\"?><Program Name=\"NoPngXml\"/>";
        let expected_xml_key = build_single_mode2_ufs(&xml_bank, "patch.uvip", xml);
        let ufs = Ufs::open(&xml_bank).unwrap();
        let dir = ufs.decode_directory(&[]).unwrap();
        assert!(has_verifiable_content(&dir.files));
        let got_key = recover_content_key(&xml_bank, &ufs, &dir).unwrap();
        assert_eq!(got_key, expected_xml_key);
        let recovered = ufs
            .read_member(&dir.files[0], dir.metadata_key, Some(got_key))
            .unwrap();
        assert_eq!(recovered, xml);

        // 2. Mode-2 PCM WAV with NO PNG anywhere in the bank.
        let wav_bank = root.join("wav_only.ufs");
        let mut wav = Vec::new();
        let pcm = [0u8; 64];
        let riff_size = (36 + pcm.len()) as u32;
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&riff_size.to_le_bytes());
        wav.extend_from_slice(b"WAVE");
        wav.extend_from_slice(b"fmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
        wav.extend_from_slice(&48_000u32.to_le_bytes());
        wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
        wav.extend_from_slice(&4u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        wav.extend_from_slice(&pcm);

        let expected_wav_key = build_single_mode2_ufs(&wav_bank, "sample.wav", &wav);
        let ufs = Ufs::open(&wav_bank).unwrap();
        let dir = ufs.decode_directory(&[]).unwrap();
        assert!(has_verifiable_content(&dir.files));
        let got_key = recover_content_key(&wav_bank, &ufs, &dir).unwrap();
        assert_eq!(got_key, expected_wav_key);
        let recovered = ufs
            .read_member(&dir.files[0], dir.metadata_key, Some(got_key))
            .unwrap();
        assert_eq!(recovered, wav);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
