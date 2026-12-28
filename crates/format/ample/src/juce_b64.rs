//! Decoder for JUCE `MemoryBlock::toBase64Encoding()` payloads (`*_DBConfig.cf`
//! and encoded Ample Sound presets).

use std::fmt;

/// JUCE's 64-character Base64 alphabet: `.A-Za-z0-9+`.
const ALPHABET: &[u8; 64] = b".ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+";

/// Reason a JUCE-Base64 payload could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    MissingLengthPrefix,
    InvalidLengthPrefix,
    InvalidCharacter { offset: usize, byte: u8 },
    TrailingSingleChar,
    LengthMismatch { declared: usize, decoded: usize },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingLengthPrefix => f.write_str("missing `<len>.` JUCE base64 prefix"),
            Self::InvalidLengthPrefix => {
                f.write_str("invalid decimal length in JUCE base64 prefix")
            }
            Self::InvalidCharacter { offset, byte } => {
                write!(
                    f,
                    "invalid JUCE base64 byte 0x{byte:02x} at offset {offset}"
                )
            }
            Self::TrailingSingleChar => {
                f.write_str("dangling single character at end of JUCE base64")
            }
            Self::LengthMismatch { declared, decoded } => {
                write!(f, "declared {declared} bytes but decoded {decoded} bytes")
            }
        }
    }
}

impl std::error::Error for DecodeError {}

// All 64 ASCII bytes in `ALPHABET` are `< 256`; bounds are verified at compile time.
#[allow(clippy::indexing_slicing)]
const LUT: [u8; 256] = {
    let mut table = [0xFFu8; 256];
    let mut i = 0;
    while i < ALPHABET.len() {
        table[ALPHABET[i] as usize] = i as u8;
        i += 1;
    }
    table
};

/// Returns `true` if `head` begins with a valid `<digits>.<juce_b64...>` header.
#[must_use]
pub fn looks_like_juce_b64(head: &[u8]) -> bool {
    let Some(dot) = head.iter().position(|&b| b == b'.') else {
        return false;
    };
    if dot == 0 || dot > 12 {
        return false;
    }
    let Some(prefix) = head.get(..dot) else {
        return false;
    };
    if !prefix.iter().all(u8::is_ascii_digit) {
        return false;
    }
    let Some(body) = head.get(dot + 1..) else {
        return false;
    };
    !body.is_empty()
        && body
            .iter()
            .take(16)
            .all(|&b| LUT.get(usize::from(b)).copied().unwrap_or(0xFF) < 64)
}

/// Decodes at most `max_bytes` from `head` (best-effort prefix probe for sniffing).
#[must_use]
pub fn decode_prefix(head: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    let dot = head.iter().position(|&b| b == b'.')?;
    if dot == 0 || dot > 12 {
        return None;
    }
    let prefix = head.get(..dot)?;
    if !prefix.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let body = head.get(dot + 1..)?;
    let mut out = Vec::with_capacity(max_bytes);
    for chunk in body.chunks(4) {
        if chunk.len() < 2 || out.len() >= max_bytes {
            break;
        }
        let mut v = 0u32;
        for (k, &b) in chunk.iter().enumerate() {
            let idx = *LUT.get(usize::from(b))?;
            if idx >= 64 {
                return None;
            }
            v |= u32::from(idx) << (6 * k);
        }
        for k in 0..(chunk.len() - 1) {
            if out.len() >= max_bytes {
                break;
            }
            out.push(((v >> (8 * k)) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// Decodes a complete JUCE `MemoryBlock::toBase64Encoding()` payload into raw bytes.
///
/// # Errors
/// Returns [`DecodeError`] when the length prefix is malformed, any character is
/// outside the JUCE Base64 alphabet, or the decoded byte length does not match.
pub fn decode(input: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let trimmed = trim_ascii_whitespace(input);
    let dot = trimmed
        .iter()
        .position(|&b| b == b'.')
        .ok_or(DecodeError::MissingLengthPrefix)?;
    let prefix = trimmed.get(..dot).ok_or(DecodeError::MissingLengthPrefix)?;
    let prefix_str = std::str::from_utf8(prefix).map_err(|_| DecodeError::InvalidLengthPrefix)?;
    let declared: usize = prefix_str
        .parse()
        .map_err(|_| DecodeError::InvalidLengthPrefix)?;
    let body = trimmed
        .get(dot + 1..)
        .ok_or(DecodeError::MissingLengthPrefix)?;

    // The body bounds the allocation even if the length field is corrupt.
    let mut out = Vec::with_capacity(declared.min(body.len()));
    for (chunk_idx, chunk) in body.chunks(4).enumerate() {
        if let [a, b, c, d] = *chunk {
            let [x, y, z, w] =
                [a, b, c, d].map(|byte| LUT.get(usize::from(byte)).copied().unwrap_or(0xff));
            if (x | y | z | w) < 64 {
                out.extend_from_slice(&[x | y << 6, y >> 2 | z << 4, z >> 4 | w << 2]);
                continue;
            }
            // Decode individually below to preserve the exact error offset.
        }
        if chunk.len() == 1 {
            return Err(DecodeError::TrailingSingleChar);
        }
        let mut v = 0u32;
        for (k, &b) in chunk.iter().enumerate() {
            let idx = LUT.get(usize::from(b)).copied().unwrap_or(0xFF);
            if idx >= 64 {
                return Err(DecodeError::InvalidCharacter {
                    offset: dot + 1 + chunk_idx * 4 + k,
                    byte: b,
                });
            }
            v |= u32::from(idx) << (6 * k);
        }
        for k in 0..(chunk.len() - 1) {
            out.push(((v >> (8 * k)) & 0xFF) as u8);
        }
    }

    if out.len() != declared {
        return Err(DecodeError::LengthMismatch {
            declared,
            decoded: out.len(),
        });
    }
    Ok(out)
}

/// Encodes `bytes` into JUCE `MemoryBlock::toBase64Encoding()` representation
/// (used by tests to verify exact round-trip laws).
#[must_use]
pub fn encode(bytes: &[u8]) -> Vec<u8> {
    let mut out = format!("{}.", bytes.len()).into_bytes();
    for chunk in bytes.chunks(3) {
        let mut v = 0u32;
        for (k, &b) in chunk.iter().enumerate() {
            v |= u32::from(b) << (8 * k);
        }
        for k in 0..=chunk.len() {
            let idx = ((v >> (6 * k)) & 0x3F) as usize;
            if let Some(&ch) = ALPHABET.get(idx) {
                out.push(ch);
            }
        }
    }
    out
}

fn trim_ascii_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = bytes.split_last() {
        if last.is_ascii_whitespace() {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}
