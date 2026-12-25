//! Offset-seeded UVI byte transforms. Namespaces and content keys come from the caller.
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};

const MIX: u64 = 0xc6a4_a793_5bd1_e995;
const STEP: u64 = 0x5851_f42d_4c95_7f2d;
const STEP2: u64 = STEP.wrapping_mul(STEP);
const STEP3: u64 = STEP2.wrapping_mul(STEP);
const STEP4: u64 = STEP2.wrapping_mul(STEP2);
pub const PROGRAM_XML_LIMIT: usize = crate::XML_LIMIT as usize;

#[derive(Debug)]
pub struct NeedsProgramNamespace;
impl std::fmt::Display for NeedsProgramNamespace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PasswordV2 requires the native program namespace")
    }
}
impl std::error::Error for NeedsProgramNamespace {}

fn mix(value: u64) -> u64 {
    let value = value.wrapping_mul(MIX);
    (value ^ (value >> 47)).wrapping_mul(MIX)
}

/// SHA-256 a key string and fold the four little-endian digest words.
pub fn key_from_string(value: &[u8]) -> u64 {
    let digest = Sha256::digest(value);
    let mut words = digest
        .as_chunks::<8>()
        .0
        .iter()
        .copied()
        .map(u64::from_le_bytes);
    let mut key = words.next().unwrap();
    for word in words {
        key = (key ^ mix(word)).wrapping_mul(MIX);
    }
    key
}

/// Directory names use the lower-case hexadecimal digest of namespace + bank name.
pub fn metadata_key(namespace: &[u8], bank_name: &str) -> u64 {
    let mut hash = Sha256::new();
    hash.update(namespace);
    hash.update(bank_name.as_bytes());
    let mut hex = [0u8; 64];
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for (i, value) in hash.finalize().iter().enumerate() {
        hex[2 * i] = DIGITS[(value >> 4) as usize];
        hex[2 * i + 1] = DIGITS[(value & 15) as usize];
    }
    key_from_string(&hex)
}

#[inline(always)]
const fn output_word(state: u64) -> u32 {
    (((state >> 22) ^ state) >> (22 + (state >> 61))) as u32
}

#[inline(always)]
fn xor_word(chunk: &mut [u8; 4], state: u64) {
    let value = u32::from_le_bytes(*chunk) ^ output_word(state);
    *chunk = value.to_le_bytes();
}

/// 4-way unrolled PCG-XSH-RS word stream transform (16 bytes per step),
/// falling back cleanly to 4-byte word and byte tail loops.
#[inline]
fn transform_from_state(data: &mut [u8], mut state: u64) {
    let (quads, rem16) = data.as_chunks_mut::<16>();
    if !quads.is_empty() {
        let mut s0 = state;
        let mut s1 = state.wrapping_mul(STEP);
        let mut s2 = state.wrapping_mul(STEP2);
        let mut s3 = state.wrapping_mul(STEP3);
        for chunk in quads {
            let mask0 = u64::from(output_word(s0)) | (u64::from(output_word(s1)) << 32);
            s0 = s0.wrapping_mul(STEP4);
            s1 = s1.wrapping_mul(STEP4);
            let mask1 = u64::from(output_word(s2)) | (u64::from(output_word(s3)) << 32);
            s2 = s2.wrapping_mul(STEP4);
            s3 = s3.wrapping_mul(STEP4);
            if let [lo, hi] = chunk.as_chunks_mut::<8>().0 {
                *lo = (u64::from_le_bytes(*lo) ^ mask0).to_le_bytes();
                *hi = (u64::from_le_bytes(*hi) ^ mask1).to_le_bytes();
            }
        }
        state = s0;
    }
    let (words, remainder) = rem16.as_chunks_mut::<4>();
    for chunk in words {
        xor_word(chunk, state);
        state = state.wrapping_mul(STEP);
    }
    if !remainder.is_empty() {
        let word = output_word(state);
        for (byte, mask) in remainder.iter_mut().zip(word.to_le_bytes()) {
            *byte ^= mask;
        }
    }
}

/// Symmetric transform; nonce is the physical file offset for container members.
pub fn transform(data: &mut [u8], key: u64, nonce: u64) {
    let state = (mix(nonce) ^ key).wrapping_mul(MIX);
    transform_from_state(data, state);
}

/// File data restarts the cipher at every 512-byte physical block.
pub fn transform_blocks(data: &mut [u8], key: u64, physical_offset: u64) {
    for (index, block) in data.chunks_mut(512).enumerate() {
        transform(
            block,
            key,
            physical_offset.wrapping_add((index as u64) * 512),
        );
    }
}

fn pow_step(mut exp: u64) -> u64 {
    let mut acc = 1u64;
    let mut base = STEP;
    while exp > 0 {
        if (exp & 1) != 0 {
            acc = acc.wrapping_mul(base);
        }
        exp >>= 1;
        if exp > 0 {
            base = base.wrapping_mul(base);
        }
    }
    acc
}

fn transform_with_skip(mut data: &mut [u8], key: u64, nonce: u64, skip: u64) {
    let mut state = (mix(nonce) ^ key)
        .wrapping_mul(MIX)
        .wrapping_mul(pow_step(skip / 4));
    let rem_skip = (skip % 4) as usize;
    if rem_skip != 0 {
        let word = output_word(state);
        state = state.wrapping_mul(STEP);
        let mask = word.to_le_bytes();
        let head_len = (4 - rem_skip).min(data.len());
        let (head, tail) = data.split_at_mut(head_len);
        for (b, &m) in head.iter_mut().zip(mask.get(rem_skip..).unwrap_or(&[])) {
            *b ^= m;
        }
        data = tail;
    }
    transform_from_state(data, state);
}

/// Transforms `data` at container `offset` within a member starting at `origin`,
/// restarting the word-stream cipher every `block_size` bytes from `origin`.
pub fn transform_range(data: &mut [u8], key: u64, origin: u64, block_size: u64, offset: u64) {
    if block_size == 0 || data.is_empty() {
        return;
    }
    let Some(mut into) = offset.checked_sub(origin) else {
        return;
    };
    let mut rest = data;
    while !rest.is_empty() {
        let start = (into / block_size) * block_size;
        let skip = into - start;
        let rem_in_block = usize::try_from(block_size - (into - start)).unwrap_or(rest.len());
        let take = rem_in_block.min(rest.len());
        let (head, tail) = rest.split_at_mut(take);
        transform_with_skip(head, key, origin.wrapping_add(start), skip);
        rest = tail;
        let Some(next_into) = into.checked_add(take as u64) else {
            break;
        };
        into = next_into;
    }
}

fn recovery_base(task: usize, first_word: u32) -> (u64, u32) {
    let mut h = 0u32;
    let mut upper = task as u64;
    while upper >= 1 << (7 - h) {
        upper -= 1 << (7 - h);
        h += 1;
    }
    let shift = 22 + h;
    let y = u64::from(first_word) | (upper << 32) | (u64::from(h) << (61 - shift));
    ((y ^ (y >> 22)) << shift, shift)
}

/// Recover a candidate stream key from four known plaintext/ciphertext words.
/// The caller must verify the complete member before trusting the candidate.
/// Search is bounded to 255 tasks (2^32 candidates) and at most eight workers.
pub fn recover_key(cipher: &[u8; 16], plain: &[u8; 16], physical_offset: u64) -> Result<u64> {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
    let mut expected = [0u32; 4];
    for (i, word) in expected.iter_mut().enumerate() {
        let at = i * 4;
        *word = u32::from_le_bytes(cipher[at..at + 4].try_into().unwrap())
            ^ u32::from_le_bytes(plain[at..at + 4].try_into().unwrap());
    }
    let inverse = (0..6).fold(1u64, |v, _| {
        v.wrapping_mul(2u64.wrapping_sub(MIX.wrapping_mul(v)))
    });
    let next = AtomicUsize::new(0);
    let done = AtomicBool::new(false);
    let found_key = AtomicU64::new(0);
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let output = |state: u64| (((state >> 22) ^ state) >> (22 + (state >> 61))) as u32;
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let task = next.fetch_add(1, Relaxed);
                    if task >= 255 || done.load(Relaxed) {
                        break;
                    }
                    let (base, shift) = recovery_base(task, expected[0]);
                    let mut state1 = base.wrapping_mul(STEP);
                    for low in 0..1u64 << shift {
                        if done.load(Relaxed) {
                            break;
                        }
                        if output(state1) == expected[1] {
                            let state2 = state1.wrapping_mul(STEP);
                            if output(state2) == expected[2]
                                && output(state2.wrapping_mul(STEP)) == expected[3]
                                && output(base | low) == expected[0]
                            {
                                let key = (base | low).wrapping_mul(inverse) ^ mix(physical_offset);
                                if !done.swap(true, Relaxed) {
                                    found_key.store(key, Relaxed);
                                }
                                break;
                            }
                        }
                        state1 = state1.wrapping_add(STEP);
                    }
                }
            });
        }
    });
    ensure!(done.load(Relaxed), "No matching UVI stream state found");
    Ok(found_key.load(Relaxed))
}

/// One plain ZIP entry is an observed UVIP wrapper; no archive files are extracted.
fn unpack_program_zip(bytes: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    ensure!(
        bytes.len() <= PROGRAM_XML_LIMIT,
        "UVI ZIP program exceeds resource limit"
    );
    ensure!(
        bytes.len() >= 30 && bytes.starts_with(b"PK\x03\x04"),
        "Invalid UVI ZIP local header"
    );
    let word = |at| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
    let dword = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let (version, flags, method) = (word(4), word(6), word(8));
    let has_descriptor = flags & 0x0008 != 0;
    ensure!(
        matches!(version, 10 | 20) && flags & !(0x0800 | 0x0008) == 0,
        "Unsupported UVI ZIP version, encryption or flags"
    );
    ensure!(
        matches!(method, 0 | 8) && (method == 0 || version == 20),
        "Unsupported UVI ZIP compression method"
    );
    let (local_crc, local_compressed, local_uncompressed) =
        (dword(14), dword(18) as usize, dword(22) as usize);
    let name_end = 30 + word(26) as usize;
    let data_at = name_end + word(28) as usize;
    let name = bytes
        .get(30..name_end)
        .context("Truncated UVI ZIP filename")?;
    let name_text = std::str::from_utf8(name).context("Invalid UVI ZIP filename")?;
    let lower = name_text.to_ascii_lowercase();
    ensure!(
        !name_text.is_empty()
            && !name_text.contains(['\0', '/', '\\', ':'])
            && (lower.ends_with(".uvip")
                || lower.ends_with(".uvim")
                || lower.ends_with(".m5p")
                || lower.ends_with(".xml")),
        "Unsafe or unsupported UVI ZIP program filename"
    );
    let (crc, compressed, uncompressed, data_end, central_at) = if has_descriptor {
        // Locate End of Central Directory (no comment or short comment) to find central header.
        let eocd_pos = bytes
            .windows(4)
            .rposition(|w| w == b"PK\x05\x06")
            .context("Missing UVI ZIP end record")?;
        ensure!(eocd_pos + 22 <= bytes.len(), "Truncated UVI ZIP end record");
        let central_off = dword(eocd_pos + 16) as usize;
        let central = bytes
            .get(central_off..central_off + 46)
            .context("Truncated UVI ZIP central header")?;
        ensure!(
            central.starts_with(b"PK\x01\x02"),
            "Invalid UVI ZIP central header"
        );
        let cd = |at| u32::from_le_bytes(central[at..at + 4].try_into().unwrap());
        let (c_crc, c_comp, c_uncomp) = (cd(16), cd(20) as usize, cd(24) as usize);
        let d_end = data_at
            .checked_add(c_comp)
            .context("UVI ZIP data span overflow")?;
        ensure!(
            d_end <= central_off && central_off - d_end <= 16,
            "Unexpected UVI ZIP data descriptor gap"
        );
        (c_crc, c_comp, c_uncomp, d_end, central_off)
    } else {
        let d_end = data_at
            .checked_add(local_compressed)
            .context("UVI ZIP data span overflow")?;
        (
            local_crc,
            local_compressed,
            local_uncompressed,
            d_end,
            d_end,
        )
    };
    ensure!(
        compressed <= PROGRAM_XML_LIMIT && uncompressed <= PROGRAM_XML_LIMIT,
        "UVI ZIP program exceeds resource limit"
    );
    let encoded = bytes
        .get(data_at..data_end)
        .context("Truncated UVI ZIP program data")?;
    let central = bytes
        .get(central_at..central_at + 46)
        .context("Truncated UVI ZIP central header")?;
    ensure!(
        central.starts_with(b"PK\x01\x02"),
        "UVI ZIP must contain exactly one program entry"
    );
    let cw = |at| u16::from_le_bytes(central[at..at + 2].try_into().unwrap());
    let cd = |at| u32::from_le_bytes(central[at..at + 4].try_into().unwrap());
    ensure!(
        cw(6) == version
            && cw(8) == flags
            && cw(10) == method
            && cd(16) == crc
            && cd(20) as usize == compressed
            && cd(24) as usize == uncompressed
            && cw(34) == 0
            && cd(42) == 0,
        "UVI ZIP local and central headers disagree"
    );
    let attributes = cd(38);
    ensure!(
        attributes & 0x10 == 0 && matches!((attributes >> 16) & 0xf000, 0 | 0x8000),
        "UVI ZIP program is not a regular file"
    );
    let central_name_end = central_at + 46 + cw(28) as usize;
    ensure!(
        bytes.get(central_at + 46..central_name_end) == Some(name),
        "UVI ZIP filenames disagree"
    );
    let end_at = central_name_end + cw(30) as usize + cw(32) as usize;
    let end = bytes
        .get(end_at..end_at + 22)
        .context("Truncated UVI ZIP end record")?;
    let ew = |at| u16::from_le_bytes(end[at..at + 2].try_into().unwrap());
    let ed = |at| u32::from_le_bytes(end[at..at + 4].try_into().unwrap());
    ensure!(
        end.starts_with(b"PK\x05\x06")
            && ew(4) == 0
            && ew(6) == 0
            && ew(8) == 1
            && ew(10) == 1
            && ed(12) as usize == end_at - central_at
            && ed(16) as usize == central_at
            && end_at + 22 + ew(20) as usize == bytes.len(),
        "Unsupported or inconsistent UVI ZIP directory"
    );
    let decoded = if method == 0 {
        ensure!(compressed == uncompressed, "Stored UVI ZIP size mismatch");
        encoded.to_vec()
    } else {
        let mut decoder = flate2::bufread::DeflateDecoder::new(encoded);
        let mut decoded = Vec::new();
        (&mut decoder)
            .take(uncompressed as u64 + 1)
            .read_to_end(&mut decoded)
            .context("Invalid UVI ZIP deflate stream")?;
        ensure!(
            decoder.total_in() == compressed as u64,
            "UVI ZIP deflate span mismatch"
        );
        decoded
    };
    ensure!(
        decoded.len() == uncompressed && crc32fast::hash(&decoded) == crc,
        "UVI ZIP program size or CRC mismatch"
    );
    Ok(decoded)
}

/// Decode the binary state frame emitted by the UVI4 native state writer.
/// This identifies framing, not a particular UVIP/UVIM file-extension variant.
fn unpack_binary_state(bytes: &[u8]) -> Result<Vec<u8>> {
    use flate2::{Decompress, FlushDecompress, Status};
    ensure!(bytes.len() >= 12, "Truncated UVI4 binary state header");
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    ensure!(
        version == 1,
        "Unsupported UVI4 binary state version {version}"
    );
    let expected = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    ensure!(
        expected <= PROGRAM_XML_LIMIT,
        "UVI4 binary state exceeds XML resource limit"
    );
    let mut decoded = Vec::new();
    decoded
        .try_reserve_exact(expected + 1)
        .context("Allocating UVI4 binary state")?;
    let mut decoder = Decompress::new(true);
    let status = decoder
        .decompress_vec(&bytes[12..], &mut decoded, FlushDecompress::Finish)
        .context("Invalid UVI4 binary state zlib stream")?;
    ensure!(
        status == Status::StreamEnd && decoder.total_in() == (bytes.len() - 12) as u64,
        "Incomplete or trailing UVI4 binary state zlib stream"
    );
    ensure!(
        decoded.len() == expected,
        "UVI4 binary state XML length mismatch"
    );
    Ok(decoded)
}

/// Decode UTF-8 XML, the single-entry ZIP wrapper or the native binary state frame.
pub fn decode_program_bytes(bytes: &[u8], namespace: &[u8]) -> Result<String> {
    ensure!(
        bytes.len() <= PROGRAM_XML_LIMIT,
        "UVI Program bytes exceed resource limit"
    );
    let decoded;
    let bytes = if bytes.starts_with(b"PK\x03\x04") {
        decoded = unpack_program_zip(bytes)?;
        decoded.as_slice()
    } else if bytes.starts_with(b"UVI4") {
        decoded = unpack_binary_state(bytes)?;
        decoded.as_slice()
    } else {
        bytes
    };
    let text = std::str::from_utf8(bytes).context("Decoded UVI program is not UTF-8")?;
    decode_program(text, namespace)
}

#[cfg(test)]
#[test]
fn native_binary_state_framing_is_bounded_and_exact() {
    use std::io::Write;
    fn frame(xml: &[u8], declared: u32) -> Vec<u8> {
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(xml).unwrap();
        let mut frame = b"UVI4".to_vec();
        frame.extend(1u32.to_le_bytes());
        frame.extend(declared.to_le_bytes());
        frame.extend(encoder.finish().unwrap());
        frame
    }
    let xml = b"<UVI4><Program Name=\"Authored state\"/></UVI4>";
    let valid = frame(xml, xml.len() as u32);
    assert_eq!(
        decode_program_bytes(&valid, &[]).unwrap(),
        std::str::from_utf8(xml).unwrap()
    );
    for end in 0..valid.len() {
        assert!(
            decode_program_bytes(&valid[..end], &[]).is_err(),
            "truncated at {end}"
        );
    }
    for declared in [0, xml.len() as u32 - 1, xml.len() as u32 + 1, u32::MAX] {
        assert!(decode_program_bytes(&frame(xml, declared), &[]).is_err());
    }
    let mut bad = valid.clone();
    bad[4] = 2;
    assert!(decode_program_bytes(&bad, &[]).is_err());
    let mut bad = valid.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(decode_program_bytes(&bad, &[]).is_err());
    let mut bad = valid.clone();
    bad.push(0);
    assert!(decode_program_bytes(&bad, &[]).is_err());
    let mut bad = valid.clone();
    bad.extend(&valid[12..]);
    assert!(decode_program_bytes(&bad, &[]).is_err());
    assert!(decode_program_bytes(&frame(&[b'x'; 4096], 1), &[]).is_err());
    assert!(decode_program_bytes(&frame(b"not XML", 7), &[]).is_err());
}

fn decode_base64(text: &str, limit: usize) -> Result<Vec<u8>> {
    ensure!(
        text.len() <= limit.div_ceil(3) * 4 + 4096,
        "UVI base64 exceeds resource limit"
    );
    let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = STANDARD.decode(compact).context("Invalid UVI base64")?;
    ensure!(
        bytes.len() <= limit,
        "Decoded UVI data exceeds resource limit"
    );
    Ok(bytes)
}

/// Legacy `uvi::LightCrypt` 8-byte block XOR transform used by legacy `Password` programs.
pub fn light_crypt_transform_blocks(data: &mut [u8], key: &[u8]) -> Result<()> {
    ensure!(!key.is_empty(), "Empty LightCrypt key");
    let mut size = 1usize;
    let mut bits = 0u32;
    while size < key.len() {
        size = size.checked_shl(1).context("LightCrypt key too large")?;
        bits += 1;
    }
    let half = size >> 1;
    let mut table = vec![0u8; size];
    for (i, slot) in table.iter_mut().enumerate() {
        *slot = key[i % key.len()] ^ !key[(i + half) % key.len()];
    }
    let shift = 32 - bits;
    for block in data.chunks_mut(8) {
        let mut state = 0u32;
        for byte in block.iter_mut() {
            let idx = (u64::from(state) >> shift) as usize;
            *byte ^= table[idx];
            state = state.wrapping_mul(0x0bb3_8435).wrapping_add(0x3619_636b);
        }
    }
    Ok(())
}

/// Decode a `Password` or `PasswordV2` Program/Multi wrapper using the supplied namespace.
/// Clear `Program`/`Multi`/`UVI4` XML passes through unchanged.
pub fn decode_program(text: &str, namespace: &[u8]) -> Result<String> {
    let doc = crate::parse_program_xml(text).context("Invalid UVI Program XML")?;
    let root = doc.root_element();
    let target = if root.has_tag_name("Program") || root.has_tag_name("Multi") {
        root
    } else {
        root.children()
            .find(|n| n.has_tag_name("Program") || n.has_tag_name("Multi"))
            .context("Missing UVI Program or Multi")?
    };
    if let Some(encoded_password) = target.attribute("Password") {
        if namespace.is_empty() {
            return Err(NeedsProgramNamespace.into());
        }
        let mut password = decode_base64(encoded_password, 4096)?;
        let pad = password.len().div_ceil(8) * 8;
        password.resize(pad, 0);
        light_crypt_transform_blocks(&mut password, namespace)?;
        let end = password
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(password.len());
        ensure!(end > 0, "Invalid legacy Password or namespace");
        let inner_key = &password[..end];
        let encoded: String = target.children().filter_map(|n| n.text()).collect();
        let mut decoded = decode_base64(&encoded, PROGRAM_XML_LIMIT)?;
        ensure!(!decoded.is_empty(), "Empty encrypted UVI Program payload");
        let body_pad = decoded.len().div_ceil(8) * 8;
        decoded.resize(body_pad, 0);
        light_crypt_transform_blocks(&mut decoded, inner_key)?;
        while decoded.last() == Some(&0) {
            decoded.pop();
        }
        let decoded = String::from_utf8(decoded)
            .context("Decoded legacy UVI Program is not UTF-8; check namespace")?;
        let inner = crate::parse_program_xml(&decoded)
            .context("Decoded legacy UVI Program is not XML; check namespace")?;
        ensure!(
            inner.root_element().has_tag_name("Program")
                || inner.root_element().has_tag_name("Multi")
                || inner.root_element().has_tag_name("UVI4"),
            "Decoded UVI XML has no Program or Multi root"
        );
        return Ok(decoded);
    }
    let Some(encoded_password) = target.attribute("PasswordV2") else {
        return Ok(text.to_owned());
    };
    if namespace.is_empty() {
        return Err(NeedsProgramNamespace.into());
    }
    let mut password = decode_base64(encoded_password, 4096)?;
    transform(&mut password, key_from_string(namespace), 0);
    let end = password
        .iter()
        .position(|&b| b == 0)
        .context("Invalid PasswordV2: missing terminator")?;
    ensure!(
        end > 0 && password[end..].iter().all(|&b| b == 0),
        "Invalid PasswordV2 padding or namespace"
    );
    let key = key_from_string(&password[..end]);
    let encoded: String = target.children().filter_map(|n| n.text()).collect();
    let mut decoded = decode_base64(&encoded, PROGRAM_XML_LIMIT)?;
    ensure!(
        decoded.len().is_multiple_of(8),
        "Encrypted UVI Program is not 8-byte padded"
    );
    transform(&mut decoded, key, 0);
    while decoded.last() == Some(&0) {
        decoded.pop();
    }
    let decoded =
        String::from_utf8(decoded).context("Decoded UVI Program is not UTF-8; check namespace")?;
    let inner = crate::parse_program_xml(&decoded)
        .context("Decoded UVI Program is not XML; check namespace")?;
    ensure!(
        inner.root_element().has_tag_name("Program")
            || inner.root_element().has_tag_name("Multi")
            || inner.root_element().has_tag_name("UVI4"),
        "Decoded UVI XML has no Program or Multi root"
    );
    Ok(decoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_and_protected_programs_share_large_bounded_xml_admission() {
        let xml = format!(
            "<Program><!--{}-->{}</Program>",
            "a".repeat(17 << 20),
            "<p/>".repeat(260_000)
        );
        assert_eq!(decode_program(&xml, &[]).unwrap(), xml);
        let namespace = b"authored large-program namespace";
        let mut password = b"authored large-program password\0".to_vec();
        let mut payload = xml.as_bytes().to_vec();
        payload.resize(payload.len().div_ceil(8) * 8, 0);
        transform(
            &mut payload,
            key_from_string(&password[..password.len() - 1]),
            0,
        );
        transform(&mut password, key_from_string(namespace), 0);
        let wrapper = format!(
            "<Program PasswordV2=\"{}\">{}</Program>",
            STANDARD.encode(password),
            STANDARD.encode(payload)
        );
        assert_eq!(decode_program(&wrapper, namespace).unwrap(), xml);
        assert!(decode_program("<!DOCTYPE Program><Program/>", namespace).is_err());
    }

    #[test]
    fn authored_cipher_and_password_wrapper() {
        let key = key_from_string(b"authored UVI regression key");
        assert_eq!(key, 0xc6f3_57b6_0ad0_ec26);
        let mut known = [0u8; 16];
        transform(&mut known, key, 12345);
        assert_eq!(
            known,
            [
                0x8e, 0xf8, 0xb8, 0xa4, 0x72, 0x10, 0xb6, 0x93, 0x08, 0x93, 0x15, 0xf6, 0xab, 0x88,
                0xa4, 0x00
            ]
        );
        let plain: Vec<u8> = (0..1031).map(|i| i as u8).collect();
        let mut encrypted = plain.clone();
        transform_blocks(&mut encrypted, key, 1024);
        let mut second = plain[512..1024].to_vec();
        transform(&mut second, key, 1536);
        assert_eq!(&encrypted[512..1024], second);
        transform_blocks(&mut encrypted, key, 1024);
        assert_eq!(encrypted, plain);

        let namespace = b"authored program namespace";
        let mut password = b"authored password\0".to_vec();
        let mut program = b"<Program Name=\"Synthetic\"><Layer/></Program>".to_vec();
        program.resize(program.len().div_ceil(8) * 8, 0);
        transform(
            &mut program,
            key_from_string(&password[..password.len() - 1]),
            0,
        );
        transform(&mut password, key_from_string(namespace), 0);
        let wrapper = format!(
            "<UVI4><Program PasswordV2=\"{}\">{}</Program></UVI4>",
            STANDARD.encode(password),
            STANDARD.encode(program)
        );
        assert_eq!(
            decode_program(&wrapper, namespace).unwrap(),
            "<Program Name=\"Synthetic\"><Layer/></Program>"
        );
        assert!(decode_program(&wrapper, b"wrong namespace").is_err());
        assert!(decode_program("<Program Password=\"legacy\"/>", namespace).is_err());
    }
    #[test]
    fn wordwise_transform_preserves_bytes_tails_and_physical_block_restarts() {
        fn reference(data: &mut [u8], key: u64, offset: u64) {
            let mut state = (mix(offset) ^ key).wrapping_mul(MIX);
            for (index, byte) in data.iter_mut().enumerate() {
                let word = (((state >> 22) ^ state) >> (22 + (state >> 61))) as u32;
                *byte ^= (word >> ((index % 4) * 8)) as u8;
                if index % 4 == 3 {
                    state = state.wrapping_mul(STEP);
                }
            }
        }
        for length in [
            0, 1, 2, 3, 4, 5, 7, 8, 15, 16, 511, 512, 513, 1023, 1024, 1031,
        ] {
            for offset in [0, 1, 511, 512, 12345, u64::MAX - 513, u64::MAX] {
                for key in [0, 0x1234_5678_9abc_def0, u64::MAX] {
                    // Exercise unaligned input and protect both adjacent bytes.
                    let plain: Vec<u8> = (0..length + 2).map(|index| index as u8).collect();
                    let mut expected = plain.clone();
                    let mut actual = plain.clone();
                    reference(&mut expected[1..length + 1], key, offset);
                    transform(&mut actual[1..length + 1], key, offset);
                    assert_eq!(actual, expected);
                    transform(&mut actual[1..length + 1], key, offset);
                    assert_eq!(actual, plain);
                    let mut expected = plain.clone();
                    for (index, block) in expected[1..length + 1].chunks_mut(512).enumerate() {
                        reference(block, key, offset.wrapping_add(index as u64 * 512));
                    }
                    transform_blocks(&mut actual[1..length + 1], key, offset);
                    assert_eq!(actual, expected);
                    transform_blocks(&mut actual[1..length + 1], key, offset);
                    assert_eq!(actual, plain);
                }
            }
        }
    }

    #[test]
    fn authored_known_plaintext_recovers_key() {
        for (task, base, shift) in [
            (0, 0x002a_aef3_9dc0_0000, 22),
            (127, 0x1fea_ae8c_9dc0_0000, 22),
            (128, 0x2055_5d67_3b80_0000, 23),
            (191, 0x3fd5_5d19_3b80_0000, 23),
            (254, 0xf557_7a4e_e000_0000, 29),
        ] {
            assert_eq!(recovery_base(task, 0xaabb_ccdd), (base, shift));
        }
        let offset = 12345;
        let inverse = (0..6).fold(1u64, |v, _| {
            v.wrapping_mul(2u64.wrapping_sub(MIX.wrapping_mul(v)))
        });
        assert_eq!(MIX.wrapping_mul(inverse), 1);
        // A small authored initial state keeps the debug regression in the first task.
        let key = 0x123u64.wrapping_mul(inverse) ^ mix(offset);
        let plain = *b"Authored fixture";
        let mut cipher = plain;
        transform(&mut cipher, key, offset);
        let recovered = recover_key(&cipher, &plain, offset).unwrap();
        assert_eq!(recovered, key);
        transform(&mut cipher, recovered, offset);
        assert_eq!(cipher, plain);
    }
    #[test]
    fn authored_zip_program_requires_bounded_verified_single_regular_entry() {
        use std::io::Write;
        fn archive(plain: &[u8], method: u16, name: &[u8]) -> Vec<u8> {
            let data = if method == 8 {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(plain).unwrap();
                encoder.finish().unwrap()
            } else {
                plain.to_vec()
            };
            let crc = crc32fast::hash(plain);
            let mut local = vec![0u8; 30];
            local[..4].copy_from_slice(b"PK\x03\x04");
            local[4..6].copy_from_slice(&20u16.to_le_bytes());
            local[8..10].copy_from_slice(&method.to_le_bytes());
            local[14..18].copy_from_slice(&crc.to_le_bytes());
            local[18..22].copy_from_slice(&(data.len() as u32).to_le_bytes());
            local[22..26].copy_from_slice(&(plain.len() as u32).to_le_bytes());
            local[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
            local.extend_from_slice(name);
            local.extend_from_slice(&data);
            let central_at = local.len();
            let mut central = vec![0u8; 46];
            central[..4].copy_from_slice(b"PK\x01\x02");
            central[4..6].copy_from_slice(&20u16.to_le_bytes());
            central[6..8].copy_from_slice(&20u16.to_le_bytes());
            central[10..12].copy_from_slice(&method.to_le_bytes());
            central[16..20].copy_from_slice(&crc.to_le_bytes());
            central[20..24].copy_from_slice(&(data.len() as u32).to_le_bytes());
            central[24..28].copy_from_slice(&(plain.len() as u32).to_le_bytes());
            central[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(name);
            let central_len = central.len();
            local.extend_from_slice(&central);
            let mut end = vec![0u8; 22];
            end[..4].copy_from_slice(b"PK\x05\x06");
            end[8..10].copy_from_slice(&1u16.to_le_bytes());
            end[10..12].copy_from_slice(&1u16.to_le_bytes());
            end[12..16].copy_from_slice(&(central_len as u32).to_le_bytes());
            end[16..20].copy_from_slice(&(central_at as u32).to_le_bytes());
            local.extend_from_slice(&end);
            local
        }
        let plain = b"<UVI4><Program Name=\"Authored ZIP\"/></UVI4>";
        let namespace = b"authored metadata namespace";
        assert_eq!(
            decode_program_bytes(plain, namespace).unwrap(),
            std::str::from_utf8(plain).unwrap()
        );
        for method in [0, 8] {
            let zip = archive(plain, method, b"authored.uvip");
            assert_eq!(
                decode_program_bytes(&zip, namespace).unwrap(),
                std::str::from_utf8(plain).unwrap()
            );
            for cut in 0..zip.len() {
                assert!(decode_program_bytes(&zip[..cut], namespace).is_err());
            }
        }
        let zip = archive(plain, 0, b"authored.uvip");
        let central = 30 + b"authored.uvip".len() + plain.len();
        let end = zip.len() - 22;
        let mut bad = zip.clone();
        bad[30 + b"authored.uvip".len() + 10] ^= 1;
        assert_eq!(
            decode_program_bytes(&bad, namespace)
                .unwrap_err()
                .to_string(),
            "UVI ZIP program size or CRC mismatch"
        );
        let mut bad = zip.clone();
        bad[22..26].copy_from_slice(&((PROGRAM_XML_LIMIT + 1) as u32).to_le_bytes());
        bad[central + 24..central + 28]
            .copy_from_slice(&((PROGRAM_XML_LIMIT + 1) as u32).to_le_bytes());
        assert!(decode_program_bytes(&bad, namespace).is_err());
        let mut bad = zip.clone();
        bad[end + 8..end + 10].copy_from_slice(&2u16.to_le_bytes());
        bad[end + 10..end + 12].copy_from_slice(&2u16.to_le_bytes());
        assert!(decode_program_bytes(&bad, namespace).is_err());
        let mut bad = zip.clone();
        bad[6] = 1;
        bad[central + 8] = 1;
        assert!(decode_program_bytes(&bad, namespace).is_err());
        let mut bad = zip.clone();
        bad[central + 38..central + 42].copy_from_slice(&0xa000_0000u32.to_le_bytes());
        assert!(decode_program_bytes(&bad, namespace).is_err());
        let mut bad = zip.clone();
        bad[central + 16] ^= 1;
        assert!(decode_program_bytes(&bad, namespace).is_err());
        for name in [
            b"../unsafe.uvip".as_slice(),
            b"dir/unsafe.uvip",
            b"C:unsafe.uvip",
        ] {
            assert!(decode_program_bytes(&archive(plain, 8, name), namespace).is_err());
        }
        let mut bad = archive(plain, 8, b"authored.uvip");
        let central = bad.len() - 22 - 46 - b"authored.uvip".len();
        bad[22..26].copy_from_slice(&4u32.to_le_bytes());
        bad[central + 24..central + 28].copy_from_slice(&4u32.to_le_bytes());
        assert!(decode_program_bytes(&bad, namespace).is_err());

        // ZIP-wrapped .uvim multi with data-descriptor flag (0x0008).
        let multi_xml = b"<UVI4><Multi Name=\"Combo\"><Parts/></Multi></UVI4>";
        let mut comp =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut comp, multi_xml).unwrap();
        let deflated = comp.finish().unwrap();
        let crc = crc32fast::hash(multi_xml);
        let name = b"combo.uvim";
        let mut dd_zip = Vec::new();
        dd_zip.extend_from_slice(b"PK\x03\x04");
        dd_zip.extend_from_slice(&20u16.to_le_bytes());
        dd_zip.extend_from_slice(&0x0008u16.to_le_bytes()); // data descriptor flag
        dd_zip.extend_from_slice(&8u16.to_le_bytes());
        dd_zip.extend_from_slice(&0u32.to_le_bytes());
        dd_zip.extend_from_slice(&0u32.to_le_bytes()); // crc in descriptor
        dd_zip.extend_from_slice(&0u32.to_le_bytes()); // comp in descriptor
        dd_zip.extend_from_slice(&0u32.to_le_bytes()); // uncomp in descriptor
        dd_zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        dd_zip.extend_from_slice(name);
        dd_zip.extend_from_slice(&deflated);
        // Optional PK\x07\x08 data descriptor (16 bytes).
        dd_zip.extend_from_slice(b"PK\x07\x08");
        dd_zip.extend_from_slice(&crc.to_le_bytes());
        dd_zip.extend_from_slice(&(deflated.len() as u32).to_le_bytes());
        dd_zip.extend_from_slice(&(multi_xml.len() as u32).to_le_bytes());
        let central_off = dd_zip.len() as u32;
        dd_zip.extend_from_slice(b"PK\x01\x02");
        dd_zip.extend_from_slice(&20u16.to_le_bytes());
        dd_zip.extend_from_slice(&20u16.to_le_bytes());
        dd_zip.extend_from_slice(&0x0008u16.to_le_bytes());
        dd_zip.extend_from_slice(&8u16.to_le_bytes());
        dd_zip.extend_from_slice(&0u32.to_le_bytes());
        dd_zip.extend_from_slice(&crc.to_le_bytes());
        dd_zip.extend_from_slice(&(deflated.len() as u32).to_le_bytes());
        dd_zip.extend_from_slice(&(multi_xml.len() as u32).to_le_bytes());
        dd_zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        dd_zip.extend_from_slice(&0x81a4_0000u32.to_le_bytes());
        dd_zip.extend_from_slice(&0u32.to_le_bytes());
        dd_zip.extend_from_slice(name);
        let central_size = dd_zip.len() as u32 - central_off;
        dd_zip.extend_from_slice(b"PK\x05\x06");
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        dd_zip.extend_from_slice(&1u16.to_le_bytes());
        dd_zip.extend_from_slice(&1u16.to_le_bytes());
        dd_zip.extend_from_slice(&central_size.to_le_bytes());
        dd_zip.extend_from_slice(&central_off.to_le_bytes());
        dd_zip.extend_from_slice(&0u16.to_le_bytes());
        assert_eq!(
            decode_program_bytes(&dd_zip, namespace).unwrap(),
            std::str::from_utf8(multi_xml).unwrap()
        );
    }

    #[test]
    fn legacy_password_light_crypt_decodes_program_and_rejects_bad_namespace() {
        // Independent oracle implementing the legacy LightCrypt 8-byte block XOR transform.
        fn oracle_light_crypt(plain: &[u8], key: &[u8]) -> Vec<u8> {
            let mut pow = 1usize;
            let mut bits = 0u32;
            while pow < key.len() {
                pow *= 2;
                bits += 1;
            }
            let table: Vec<u8> = (0..pow)
                .map(|i| key[i % key.len()] ^ !key[(i + pow / 2) % key.len()])
                .collect();
            let shift = 32 - bits;
            let mut out = plain.to_vec();
            out.resize(out.len().div_ceil(8) * 8, 0);
            for block in out.chunks_mut(8) {
                let mut s: u32 = 0;
                for b in block.iter_mut() {
                    *b ^= table[(u64::from(s) >> shift) as usize];
                    s = s.wrapping_mul(0x0bb3_8435).wrapping_add(0x3619_636b);
                }
            }
            out
        }

        let namespace = b"legacy-test-namespace";
        // Non-16-byte password (a 16-byte key is invariant under repeating 8-byte XOR masks
        // because LightCrypt folds `k[i] ^ !k[i + 8]`).
        let inner_password = b"s3cr3t-legacy-pw!";
        let xml = r#"<Program Name="LegacySynth"><Layers><Layer/></Layers></Program>"#;

        let enc_pw = oracle_light_crypt(inner_password, namespace);
        let enc_body = oracle_light_crypt(xml.as_bytes(), inner_password);
        let wrapper = format!(
            "<UVI4><Program Password=\"{}\">{}</Program></UVI4>",
            STANDARD.encode(&enc_pw),
            STANDARD.encode(&enc_body)
        );

        assert_eq!(decode_program(&wrapper, namespace).unwrap(), xml);
        assert!(decode_program(&wrapper, b"wrong-ns").is_err());
        let err = decode_program(&wrapper, &[]).unwrap_err();
        assert!(err.is::<NeedsProgramNamespace>());

        // 1-byte key edge case (bits == 0, shift == 32).
        let mut one = b"12345678".to_vec();
        light_crypt_transform_blocks(&mut one, b"k").unwrap();
        assert_eq!(one, oracle_light_crypt(b"12345678", b"k"));
        light_crypt_transform_blocks(&mut one, b"k").unwrap();
        assert_eq!(one, b"12345678");
    }

    #[test]
    fn transform_range_matches_transform_blocks_across_unaligned_boundaries() {
        let plain: Vec<u8> = (0..1543u32)
            .map(|i| (i.wrapping_mul(37) + 11) as u8)
            .collect();
        let key = 0xfeed_beef_1234_5678u64;
        for origin in [328u64, 331, 4096] {
            let mut cipher = plain.clone();
            transform_blocks(&mut cipher, key, origin);
            assert_ne!(cipher, plain);
            for (from, to) in [
                (0usize, 1543usize),
                (0, 1),
                (1, 2),
                (2, 5),
                (3, 7),
                (7, 513),
                (509, 515),
                (511, 512),
                (511, 513),
                (512, 1024),
                (513, 1027),
                (100, 1100),
                (1023, 1543),
            ] {
                let mut piece = cipher[from..to].to_vec();
                transform_range(&mut piece, key, origin, 512, origin + from as u64);
                assert_eq!(piece, plain[from..to], "origin={origin} slice={from}..{to}");
            }
            // Out-of-bounds (< origin) and zero block_size are safe no-ops.
            let mut untouched = [0x5au8; 8];
            transform_range(&mut untouched, key, origin, 512, origin - 1);
            assert_eq!(untouched, [0x5au8; 8]);
            transform_range(&mut untouched, key, origin, 0, origin);
            assert_eq!(untouched, [0x5au8; 8]);
        }
    }

    #[test]
    fn transform_range_handles_large_u64_block_sizes_and_u64_max_boundary_without_wrap() {
        let key = 0x0123_4567_89ab_cdef;
        let big_block = (1u64 << 33) + 512; // > u32::MAX on 32-bit platforms
        let skip = (1u64 << 32) + 19;
        let origin = 320u64;
        let mut a = *b"SixteenBytesData";
        transform_range(&mut a, key, origin, big_block, origin + skip);
        assert_ne!(&a, b"SixteenBytesData");
        transform_range(&mut a, key, origin, big_block, origin + skip);
        assert_eq!(&a, b"SixteenBytesData");

        // Near u64::MAX: checked_add terminates cleanly at block boundary without wrapping.
        let mut near_max = [0x42u8; 16];
        transform_range(&mut near_max, key, 0, 8, u64::MAX - 7);
        let mut roundtrip = near_max;
        transform_range(&mut roundtrip, key, 0, 8, u64::MAX - 7);
        assert_eq!(roundtrip, [0x42u8; 16]);
    }

    #[test]
    fn four_way_transform_matches_scalar_oracle_for_all_lengths_0_to_2048_and_unaligned_ranges() {
        fn scalar_transform(data: &mut [u8], key: u64, nonce: u64) {
            let mut state = (mix(nonce) ^ key).wrapping_mul(MIX);
            let (words, remainder) = data.as_chunks_mut::<4>();
            for chunk in words {
                let word = (((state >> 22) ^ state) >> (22 + (state >> 61))) as u32;
                *chunk = (u32::from_le_bytes(*chunk) ^ word).to_le_bytes();
                state = state.wrapping_mul(STEP);
            }
            if !remainder.is_empty() {
                let word = (((state >> 22) ^ state) >> (22 + (state >> 61))) as u32;
                for (byte, mask) in remainder.iter_mut().zip(word.to_le_bytes()) {
                    *byte ^= mask;
                }
            }
        }

        let key = 0xa5a5_5a5a_1357_9bdfu64;
        let nonce = 0x1020_3040_5060_7080u64;
        let master: Vec<u8> = (0..2048usize)
            .map(|i| (i.wrapping_mul(73).wrapping_add(19)) as u8)
            .collect();

        // Exhaustive length sweep 0..=2048 for transform() and transform_blocks().
        for len in 0..=2048 {
            let mut expected = master[..len].to_vec();
            let mut actual = expected.clone();
            scalar_transform(&mut expected, key, nonce.wrapping_add(len as u64));
            transform(&mut actual, key, nonce.wrapping_add(len as u64));
            assert_eq!(actual, expected, "transform mismatch at len={len}");

            let mut expected_blk = master[..len].to_vec();
            let mut actual_blk = expected_blk.clone();
            for (idx, block) in expected_blk.chunks_mut(512).enumerate() {
                scalar_transform(block, key, nonce.wrapping_add((idx as u64) * 512));
            }
            transform_blocks(&mut actual_blk, key, nonce);
            assert_eq!(
                actual_blk, expected_blk,
                "transform_blocks mismatch at len={len}"
            );
        }

        // Unaligned transform_range offsets spanning block boundaries and all mod-16 alignments.
        let mut full_cipher = master.clone();
        transform_blocks(&mut full_cipher, key, nonce);
        for skip in 0..=35usize {
            for take in [0usize, 1, 3, 4, 15, 16, 17, 31, 32, 33, 511, 512, 513, 1029] {
                let end = (skip + take).min(master.len());
                let mut slice = full_cipher[skip..end].to_vec();
                transform_range(&mut slice, key, nonce, 512, nonce + skip as u64);
                assert_eq!(
                    slice,
                    master[skip..end],
                    "transform_range mismatch at skip={skip}, len={}",
                    end - skip
                );
            }
        }
    }

    #[test]
    fn bench_transform_blocks_4way_vs_scalar_oracle() {
        fn scalar_transform_blocks(data: &mut [u8], key: u64, physical_offset: u64) {
            for (index, block) in data.chunks_mut(512).enumerate() {
                let nonce = physical_offset.wrapping_add((index as u64) * 512);
                let mut state = (mix(nonce) ^ key).wrapping_mul(MIX);
                let (words, remainder) = block.as_chunks_mut::<4>();
                for chunk in words {
                    let word = (((state >> 22) ^ state) >> (22 + (state >> 61))) as u32;
                    *chunk = (u32::from_le_bytes(*chunk) ^ word).to_le_bytes();
                    state = state.wrapping_mul(STEP);
                }
                if !remainder.is_empty() {
                    let word = (((state >> 22) ^ state) >> (22 + (state >> 61))) as u32;
                    for (byte, mask) in remainder.iter_mut().zip(word.to_le_bytes()) {
                        *byte ^= mask;
                    }
                }
            }
        }

        let buf_len: usize = if cfg!(debug_assertions) {
            64 * 1024
        } else {
            16 * 1024 * 1024
        };
        let iters: usize = if cfg!(debug_assertions) { 1 } else { 8 };
        let key = std::hint::black_box(0xfeed_face_cafe_beefu64);
        let offset = std::hint::black_box(4096u64);
        let init: Vec<u8> = (0..buf_len).map(|i| (i.wrapping_mul(31)) as u8).collect();
        let mut scalar_buf = init.clone();
        let mut unrolled_buf = init;

        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            scalar_transform_blocks(std::hint::black_box(&mut scalar_buf), key, offset);
        }
        let scalar_dt = t0.elapsed();

        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            transform_blocks(std::hint::black_box(&mut unrolled_buf), key, offset);
        }
        let unrolled_dt = t1.elapsed();

        assert_eq!(scalar_buf, unrolled_buf);
        let total_mb = (buf_len * iters) as f64 / (1024.0 * 1024.0);
        eprintln!(
            "uvi transform_blocks ({total_mb:.1} MiB): scalar={:.2}ms ({:.1} MiB/s) vs 4-way={:.2}ms ({:.1} MiB/s) speedup={:.2}x",
            scalar_dt.as_secs_f64() * 1e3,
            total_mb / scalar_dt.as_secs_f64().max(1e-9),
            unrolled_dt.as_secs_f64() * 1e3,
            total_mb / unrolled_dt.as_secs_f64().max(1e-9),
            scalar_dt.as_secs_f64() / unrolled_dt.as_secs_f64().max(1e-9),
        );
    }
}
