//! `ttfs`: the archive an SD3 library keeps files in (RIFF-less form `ttfs`):
//! its text configs (`Configs`) and packed sound banks (`StackPack`).
//!
//! Layout measured on `SL-Perc`, `SL-SD3_Electronic` and `SL-Dummy`: the
//! 4-byte tag `ttfs`, 12 reserved bytes, then a directory table: `u32`
//! count, then per member `u32 offset, u32 size, name\0`. A member of size
//! 0 is a directory: its offset is that of a nested table of the same form
//! (`StackPack`: root `Sounds` at `0x23`, holding `soundb0.obw` and
//! `soundstats`). `Configs` archives hold one flat table of the text files
//! an SD2 library keeps loose (`uberconf`, `micconf`, `padconf`, …).

use std::io;

use kontra_format::io::ReadAt;

/// Where the root table's count sits.
const ROOT_TABLE: u64 = 16;

/// Nesting deeper than this is a corrupt (or cyclic) archive.
const MAX_DEPTH: usize = 16;

/// One file of an archive, located in it, not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// `/`-separated path from the root (`Sounds/soundb0.obw`).
    pub path: String,
    /// Byte offset of the file's first byte in the archive.
    pub offset: u64,
    pub size: u64,
}

/// Every file of the archive in `r`, directories walked in table order,
/// without reading any file's bytes (a pack may hold gigabytes of sound).
///
/// # Errors
/// `InvalidData` when the tag is wrong, a table is cut short, a directory
/// nests too deep or into itself, or a file lies outside `len` bytes.
pub fn index(r: &impl ReadAt, len: u64) -> io::Result<Vec<Member>> {
    let mut tag = [0; 4];
    r.read_exact_at(0, &mut tag)
        .map_err(|_| invalid("not a ttfs archive"))?;
    if &tag != b"ttfs" {
        return Err(invalid("not a ttfs archive"));
    }
    let mut out = Vec::new();
    let mut open = Vec::new();
    table(r, len, ROOT_TABLE, "", &mut open, &mut out)?;
    Ok(out)
}

fn table(
    r: &impl ReadAt,
    len: u64,
    at: u64,
    prefix: &str,
    open: &mut Vec<u64>,
    out: &mut Vec<Member>,
) -> io::Result<()> {
    if open.len() >= MAX_DEPTH || open.contains(&at) {
        return Err(invalid("ttfs directory nests into itself"));
    }
    open.push(at);
    let count = u32_at(r, at)?;
    let mut pos = at + 4;
    for _ in 0..count {
        let offset = u64::from(u32_at(r, pos)?);
        let size = u64::from(u32_at(r, pos + 4)?);
        let name = cstr_at(r, pos + 8)?;
        pos += 8 + name.len() as u64 + 1;
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if size == 0 {
            table(r, len, offset, &path, open, out)?;
        } else {
            if offset.checked_add(size).is_none_or(|end| end > len) {
                return Err(invalid("member outside the archive"));
            }
            out.push(Member { path, offset, size });
        }
    }
    open.pop();
    Ok(())
}

/// The files of a `ttfs` archive held in memory, as (path, bytes).
///
/// # Errors
/// As [`index`].
pub fn read(bytes: &[u8]) -> io::Result<Vec<(String, Vec<u8>)>> {
    index(&bytes, bytes.len() as u64)?
        .into_iter()
        .map(|m| {
            let start = usize::try_from(m.offset).map_err(|_| invalid("member offset"))?;
            let end = usize::try_from(m.offset + m.size).map_err(|_| invalid("member size"))?;
            let body = bytes
                .get(start..end)
                .ok_or_else(|| invalid("member outside the archive"))?;
            Ok((m.path, body.to_vec()))
        })
        .collect()
}

fn u32_at(r: &impl ReadAt, at: u64) -> io::Result<u32> {
    let mut b = [0; 4];
    r.read_exact_at(at, &mut b)
        .map_err(|_| invalid("ttfs cut short"))?;
    Ok(u32::from_le_bytes(b))
}

/// A `\0`-ended name at `at` (names are short; read in small chunks).
fn cstr_at(r: &impl ReadAt, at: u64) -> io::Result<String> {
    let mut name = Vec::new();
    let mut chunk = [0u8; 64];
    loop {
        let n = r.read_at(at + name.len() as u64, &mut chunk)?;
        let got = chunk.get(..n).unwrap_or_default();
        if let Some(end) = got.iter().position(|&b| b == 0) {
            name.extend_from_slice(got.get(..end).unwrap_or_default());
            return Ok(String::from_utf8_lossy(&name).into_owned());
        }
        if n == 0 || name.len() > 4096 {
            return Err(invalid("member name without its end"));
        }
        name.extend_from_slice(got);
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_owned())
}

/// Writes a flat archive in the measured layout (for tests and fixtures).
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

    /// The first 0x50 bytes of SL-SD3_Electronic's `StackPack` (11 319 020
    /// bytes), as dumped from the installed file: root `Sounds` (size 0) at
    /// 0x23 holds `soundb0.obw` at 0x50 (0xac5d50 bytes) and `soundstats`
    /// at 0xac5da0 (0x5949 bytes), which together end the file exactly.
    const STACKPACK_HEAD: [u8; 0x50] = [
        0x74, 0x74, 0x66, 0x73, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
        0x01, 0, 0, 0, 0x23, 0, 0, 0, 0, 0, 0, 0, b'S', b'o', b'u', b'n', //
        b'd', b's', 0, 0x02, 0, 0, 0, 0x50, 0, 0, 0, 0x50, 0x5d, 0xac, 0, b's', //
        b'o', b'u', b'n', b'd', b'b', b'0', b'.', b'o', b'b', b'w', 0, 0xa0, 0x5d, 0xac, 0,
        0x49, //
        0x59, 0, 0, b's', b'o', b'u', b'n', b'd', b's', b't', b'a', b't', b's', 0, 0, 0,
    ];
    const STACKPACK_LEN: u64 = 11_319_020;

    #[test]
    fn a_directory_member_holds_a_nested_table() {
        let got = index(&STACKPACK_HEAD.as_slice(), STACKPACK_LEN).unwrap();
        assert_eq!(
            got,
            [
                Member {
                    path: "Sounds/soundb0.obw".into(),
                    offset: 0x50,
                    size: 0xac_5d50,
                },
                Member {
                    path: "Sounds/soundstats".into(),
                    offset: 0xac_5da0,
                    size: 0x5949,
                },
            ]
        );
        // The two files tile the archive after the tables, up to 3 trailing
        // 4-byte alignment pad bytes at the end of the file.
        assert_eq!(got[0].offset + got[0].size, got[1].offset);
        assert_eq!(got[1].offset + got[1].size + 3, STACKPACK_LEN);
    }

    #[test]
    fn a_directory_pointing_at_itself_is_an_error() {
        let mut bytes = STACKPACK_HEAD.to_vec();
        // `Sounds` points back at the root table.
        bytes[20] = 0x10;
        assert!(index(&bytes.as_slice(), STACKPACK_LEN).is_err());
    }

    #[test]
    fn the_installed_stackpack_indexes_and_its_bank_parses() {
        let Some(dir) = crate::format::installed_library("SL-SD3_ELECTRONIC") else {
            return;
        };
        let path = dir.join("StackPack");
        let Ok(file) = std::fs::File::open(&path) else {
            return;
        };
        let len = file.metadata().unwrap().len();
        let members = index(&file, len).unwrap();
        let names: Vec<_> = members.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(names, ["Sounds/soundb0.obw", "Sounds/soundstats"]);
        let bank = &members[0];
        let slice = kontra_format::io::SliceReader::new(&file, bank.offset, bank.size);
        let parsed = crate::bank::read(&slice).unwrap();
        assert!(!parsed.hits.is_empty());
    }
}
