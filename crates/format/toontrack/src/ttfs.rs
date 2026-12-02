//! `Configs`: the archive an SD3 library keeps its text configs in (RIFF-less
//! form `ttfs`). Layout measured on `SL-Perc`, `SL-SD3_Electronic` and
//! `SL-Dummy`: the 4-byte tag `ttfs`, 12 reserved bytes, `u32` count, then
//! per member `u32 offset, u32 size, name\0`; the members are the same text
//! files an SD2 library keeps loose (`uberconf`, `micconf`, `padconf`, …).

use std::io;

/// The members of a `ttfs` archive, as (name, bytes).
///
/// # Errors
/// `InvalidData` when the tag is wrong or a member lies outside the file.
pub fn read(bytes: &[u8]) -> io::Result<Vec<(String, Vec<u8>)>> {
    if bytes.get(..4) != Some(b"ttfs") {
        return Err(invalid("not a ttfs archive"));
    }
    let count = u32_at(bytes, 16)?;
    let mut at = 20;
    let mut out = Vec::new();
    for _ in 0..count {
        let offset = u32_at(bytes, at)? as usize;
        let size = u32_at(bytes, at + 4)? as usize;
        let rest = bytes
            .get(at + 8..)
            .ok_or_else(|| invalid("member table cut short"))?;
        let len = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| invalid("member name without its end"))?;
        let name = String::from_utf8_lossy(rest.get(..len).unwrap_or_default()).into_owned();
        at += 8 + len + 1;
        let body = offset
            .checked_add(size)
            .and_then(|end| bytes.get(offset..end))
            .ok_or_else(|| invalid("member outside the archive"))?;
        out.push((name, body.to_vec()));
    }
    Ok(out)
}

fn u32_at(bytes: &[u8], at: usize) -> io::Result<u32> {
    bytes
        .get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| invalid("ttfs cut short"))
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// Writes an archive in the measured layout (for tests and fixtures).
#[must_use]
pub fn write(members: &[(&str, &[u8])]) -> Vec<u8> {
    let table: usize = members.iter().map(|(n, _)| 8 + n.len() + 1).sum();
    let mut offset = 20 + table;
    let mut out = b"ttfs".to_vec();
    out.extend([0; 12]);
    out.extend(u32::try_from(members.len()).unwrap_or(0).to_le_bytes());
    for (name, body) in members {
        out.extend(u32::try_from(offset).unwrap_or(0).to_le_bytes());
        out.extend(u32::try_from(body.len()).unwrap_or(0).to_le_bytes());
        out.extend(name.as_bytes());
        out.push(0);
        offset += body.len();
    }
    for (_, body) in members {
        out.extend(*body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn members_round_trip() {
        let members: [(&str, &[u8]); 2] = [("uberconf", b"autofix\n"), ("micconf", b"mic {\n}\n")];
        let got = read(&write(&members)).unwrap();
        let want: Vec<(String, Vec<u8>)> = members
            .iter()
            .map(|(n, b)| ((*n).to_owned(), b.to_vec()))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn a_member_past_the_end_is_an_error() {
        let mut bytes = write(&[("a", b"xyz")]);
        bytes.truncate(bytes.len() - 1);
        assert!(read(&bytes).is_err());
        assert!(read(b"RIFF").is_err());
    }
}
