//! Minimal read-only pure-Rust SQLite3 file reader for Toontrack metadata databases
//! (`midiDB`, `soundDB`). Zero external dependencies and zero `unsafe`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

/// A scalar value decoded from a SQLite3 record.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    /// Returns string content when `Text`, or formats `Int`/`Real` when appropriate.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Returns integer value when `Int`.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    /// Returns floating-point value when `Real` or `Int`.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Real(v) => Some(*v),
            Self::Int(n) => Some(*n as f64),
            _ => None,
        }
    }
}

/// Errors encountered while opening or decoding a SQLite3 database.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SqliteError {
    Io(String),
    InvalidHeader(&'static str),
    CorruptPage(u32, &'static str),
    TableNotFound(String),
}

impl fmt::Display for SqliteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "sqlite i/o error: {e}"),
            Self::InvalidHeader(msg) => write!(f, "invalid sqlite header: {msg}"),
            Self::CorruptPage(p, msg) => write!(f, "corrupt sqlite page {p}: {msg}"),
            Self::TableNotFound(t) => write!(f, "sqlite table not found: {t}"),
        }
    }
}

impl std::error::Error for SqliteError {}

/// Decoded table columns and rows.
#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    pub name: String,
    pub columns: Vec<String>,
    pub rowids: Vec<i64>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    /// Returns column index case-insensitively.
    #[must_use]
    pub fn col_index(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))
    }

    /// Reads cell `(row, col_name)` if present.
    #[must_use]
    pub fn cell<'a>(&self, row: &'a [Value], col_name: &str) -> Option<&'a Value> {
        self.col_index(col_name).and_then(|idx| row.get(idx))
    }
}

#[derive(Clone, Debug)]
struct SchemaEntry {
    kind: String,
    name: String,
    root_page: u32,
    sql: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// Read-only in-memory view over a `.db` / `midiDB` SQLite3 file.
#[derive(Clone, Debug)]
pub struct Database {
    bytes: Vec<u8>,
    page_size: usize,
    usable_size: usize,
    encoding: Encoding,
    schema: Vec<SchemaEntry>,
}

impl Database {
    /// Reads and parses a SQLite3 database file from disk.
    ///
    /// # Errors
    /// Returns [`SqliteError`] on I/O failure or malformed SQLite3 headers/pages.
    pub fn open(path: &Path) -> Result<Self, SqliteError> {
        let bytes = std::fs::read(path).map_err(|e| SqliteError::Io(e.to_string()))?;
        Self::from_bytes(bytes)
    }

    /// Parses a SQLite3 database from raw file bytes.
    ///
    /// # Errors
    /// Returns [`SqliteError`] when the SQLite3 header or schema page is invalid.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, SqliteError> {
        let hdr = bytes
            .get(..100)
            .ok_or(SqliteError::InvalidHeader("file smaller than 100 bytes"))?;
        if hdr.get(..16) != Some(b"SQLite format 3\0".as_slice()) {
            return Err(SqliteError::InvalidHeader("missing SQLite magic"));
        }
        let raw_ps = u16::from_be_bytes([
            *hdr.get(16).ok_or(SqliteError::InvalidHeader("page size"))?,
            *hdr.get(17).ok_or(SqliteError::InvalidHeader("page size"))?,
        ]);
        let page_size = if raw_ps == 1 {
            65_536usize
        } else {
            usize::from(raw_ps)
        };
        if page_size < 512 || !page_size.is_power_of_two() {
            return Err(SqliteError::InvalidHeader("invalid page size"));
        }
        let reserved = usize::from(*hdr.get(20).unwrap_or(&0));
        if reserved >= page_size.saturating_sub(480) {
            return Err(SqliteError::InvalidHeader("invalid reserved space"));
        }
        let usable_size = page_size - reserved;
        let enc_raw = u32::from_be_bytes([
            *hdr.get(56).unwrap_or(&0),
            *hdr.get(57).unwrap_or(&0),
            *hdr.get(58).unwrap_or(&0),
            *hdr.get(59).unwrap_or(&1),
        ]);
        let encoding = match enc_raw {
            2 => Encoding::Utf16Le,
            3 => Encoding::Utf16Be,
            _ => Encoding::Utf8,
        };
        let mut db = Self {
            bytes,
            page_size,
            usable_size,
            encoding,
            schema: Vec::new(),
        };
        db.schema = db.read_schema()?;
        Ok(db)
    }

    /// Lists all `table` names registered in `sqlite_schema`.
    #[must_use]
    pub fn table_names(&self) -> Vec<String> {
        self.schema
            .iter()
            .filter(|e| e.kind.eq_ignore_ascii_case("table"))
            .map(|e| e.name.clone())
            .collect()
    }

    /// Reads every row from `table_name` (case-insensitive).
    ///
    /// # Errors
    /// Returns [`SqliteError::TableNotFound`] if the table does not exist, or
    /// [`SqliteError::CorruptPage`] on malformed B-tree/record data.
    pub fn read_table(&self, table_name: &str) -> Result<Table, SqliteError> {
        let entry = self
            .schema
            .iter()
            .find(|e| {
                e.kind.eq_ignore_ascii_case("table") && e.name.eq_ignore_ascii_case(table_name)
            })
            .ok_or_else(|| SqliteError::TableNotFound(table_name.to_owned()))?;
        let (columns, rowid_pk_col) = parse_create_table_columns(&entry.sql);
        let mut visited = BTreeSet::new();
        let mut raw_rows = Vec::new();
        self.scan_table_btree(entry.root_page, &mut visited, &mut raw_rows)?;

        let mut rowids = Vec::with_capacity(raw_rows.len());
        let mut rows = Vec::with_capacity(raw_rows.len());
        for (rowid, mut vals) in raw_rows {
            if let Some(pk_idx) = rowid_pk_col
                && matches!(vals.get(pk_idx), Some(Value::Null))
                && let Some(slot) = vals.get_mut(pk_idx)
            {
                *slot = Value::Int(rowid);
            }
            if vals.len() < columns.len() {
                vals.resize(columns.len(), Value::Null);
            }
            rowids.push(rowid);
            rows.push(vals);
        }
        Ok(Table {
            name: entry.name.clone(),
            columns,
            rowids,
            rows,
        })
    }

    /// Reads all tables in the database keyed by lowercase table name.
    #[must_use]
    pub fn read_all_tables(&self) -> BTreeMap<String, Table> {
        let mut out = BTreeMap::new();
        for name in self.table_names() {
            if name.eq_ignore_ascii_case("sqlite_sequence")
                || name.to_ascii_lowercase().starts_with("sqlite_stat")
            {
                continue;
            }
            if let Ok(t) = self.read_table(&name) {
                out.insert(name.to_ascii_lowercase(), t);
            }
        }
        out
    }

    fn page_bytes(&self, page_no: u32) -> Result<&[u8], SqliteError> {
        if page_no == 0 {
            return Err(SqliteError::CorruptPage(0, "zero page number"));
        }
        let start =
            (usize::try_from(page_no).map_err(|_| SqliteError::CorruptPage(page_no, "oob"))? - 1)
                .checked_mul(self.page_size)
                .ok_or(SqliteError::CorruptPage(page_no, "page offset overflow"))?;
        let end = start
            .checked_add(self.usable_size)
            .ok_or(SqliteError::CorruptPage(page_no, "page end overflow"))?;
        self.bytes
            .get(start..end)
            .ok_or(SqliteError::CorruptPage(page_no, "page past end of file"))
    }

    fn read_schema(&self) -> Result<Vec<SchemaEntry>, SqliteError> {
        let mut visited = BTreeSet::new();
        let mut rows = Vec::new();
        self.scan_table_btree(1, &mut visited, &mut rows)?;
        let mut out = Vec::with_capacity(rows.len());
        for (_, vals) in rows {
            let kind = vals
                .first()
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let name = vals
                .get(1)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let root_page = vals
                .get(3)
                .and_then(Value::as_i64)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0);
            let sql = vals
                .get(4)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if !name.is_empty() && root_page > 0 {
                out.push(SchemaEntry {
                    kind,
                    name,
                    root_page,
                    sql,
                });
            }
        }
        Ok(out)
    }

    fn scan_table_btree(
        &self,
        page_no: u32,
        visited: &mut BTreeSet<u32>,
        out: &mut Vec<(i64, Vec<Value>)>,
    ) -> Result<(), SqliteError> {
        if !visited.insert(page_no) {
            return Err(SqliteError::CorruptPage(page_no, "cycle in btree pages"));
        }
        let page = self.page_bytes(page_no)?;
        let bh_off = if page_no == 1 { 100usize } else { 0usize };
        let page_type = *page
            .get(bh_off)
            .ok_or(SqliteError::CorruptPage(page_no, "missing btree flag"))?;
        let cell_count = usize::from(u16::from_be_bytes([
            *page
                .get(bh_off + 3)
                .ok_or(SqliteError::CorruptPage(page_no, "cell count"))?,
            *page
                .get(bh_off + 4)
                .ok_or(SqliteError::CorruptPage(page_no, "cell count"))?,
        ]));
        let ptr_off = match page_type {
            0x05 => bh_off + 12,
            0x0d => bh_off + 8,
            _ => {
                return Err(SqliteError::CorruptPage(
                    page_no,
                    "unexpected non-table btree page type",
                ));
            }
        };

        for idx in 0..cell_count {
            let p_idx = ptr_off + idx * 2;
            let cell_off = usize::from(u16::from_be_bytes([
                *page
                    .get(p_idx)
                    .ok_or(SqliteError::CorruptPage(page_no, "cell ptr"))?,
                *page
                    .get(p_idx + 1)
                    .ok_or(SqliteError::CorruptPage(page_no, "cell ptr"))?,
            ]));
            if page_type == 0x05 {
                let child_bytes = page
                    .get(cell_off..cell_off + 4)
                    .ok_or(SqliteError::CorruptPage(page_no, "interior child ptr"))?;
                let child = u32::from_be_bytes([
                    *child_bytes.first().unwrap_or(&0),
                    *child_bytes.get(1).unwrap_or(&0),
                    *child_bytes.get(2).unwrap_or(&0),
                    *child_bytes.get(3).unwrap_or(&0),
                ]);
                self.scan_table_btree(child, visited, out)?;
            } else {
                let (payload_len, n1) = read_varint(page, cell_off)
                    .ok_or(SqliteError::CorruptPage(page_no, "payload len varint"))?;
                let (rowid_raw, n2) = read_varint(page, cell_off + n1)
                    .ok_or(SqliteError::CorruptPage(page_no, "rowid varint"))?;
                let rowid = rowid_raw as i64;
                let payload_len = usize::try_from(payload_len)
                    .map_err(|_| SqliteError::CorruptPage(page_no, "payload len overflow"))?;
                let payload =
                    self.read_cell_payload(page_no, page, cell_off + n1 + n2, payload_len)?;
                let vals = decode_record(&payload, self.encoding)
                    .ok_or(SqliteError::CorruptPage(page_no, "invalid record encoding"))?;
                out.push((rowid, vals));
            }
        }

        if page_type == 0x05 {
            let rc_bytes = page
                .get(bh_off + 8..bh_off + 12)
                .ok_or(SqliteError::CorruptPage(page_no, "rightmost child ptr"))?;
            let right = u32::from_be_bytes([
                *rc_bytes.first().unwrap_or(&0),
                *rc_bytes.get(1).unwrap_or(&0),
                *rc_bytes.get(2).unwrap_or(&0),
                *rc_bytes.get(3).unwrap_or(&0),
            ]);
            self.scan_table_btree(right, visited, out)?;
        }
        Ok(())
    }

    fn read_cell_payload(
        &self,
        page_no: u32,
        page: &[u8],
        start: usize,
        total_len: usize,
    ) -> Result<Vec<u8>, SqliteError> {
        let u = self.usable_size;
        let x = ((u.saturating_sub(35) * 64) / 255).saturating_sub(23);
        let inline_len = if total_len <= x {
            total_len
        } else {
            let m = ((u.saturating_sub(12) * 32) / 255).saturating_sub(23);
            let k = m + ((total_len - m) % u.saturating_sub(4).max(1));
            if k <= x { k } else { m }
        };
        let inline = page
            .get(start..start + inline_len)
            .ok_or(SqliteError::CorruptPage(
                page_no,
                "truncated inline payload",
            ))?;
        if inline_len == total_len {
            return Ok(inline.to_vec());
        }
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(inline);
        let next_bytes = page.get(start + inline_len..start + inline_len + 4).ok_or(
            SqliteError::CorruptPage(page_no, "missing overflow page ptr"),
        )?;
        let mut next = u32::from_be_bytes([
            *next_bytes.first().unwrap_or(&0),
            *next_bytes.get(1).unwrap_or(&0),
            *next_bytes.get(2).unwrap_or(&0),
            *next_bytes.get(3).unwrap_or(&0),
        ]);
        let mut seen = BTreeSet::new();
        while out.len() < total_len {
            if next == 0 || !seen.insert(next) {
                return Err(SqliteError::CorruptPage(page_no, "broken overflow chain"));
            }
            let ov = self.page_bytes(next)?;
            let next_hdr = ov
                .get(..4)
                .ok_or(SqliteError::CorruptPage(next, "truncated overflow page"))?;
            next = u32::from_be_bytes([
                *next_hdr.first().unwrap_or(&0),
                *next_hdr.get(1).unwrap_or(&0),
                *next_hdr.get(2).unwrap_or(&0),
                *next_hdr.get(3).unwrap_or(&0),
            ]);
            let want = (total_len - out.len()).min(u.saturating_sub(4));
            let chunk = ov
                .get(4..4 + want)
                .ok_or(SqliteError::CorruptPage(next, "truncated overflow data"))?;
            out.extend_from_slice(chunk);
        }
        Ok(out)
    }
}

fn read_varint(buf: &[u8], off: usize) -> Option<(u64, usize)> {
    let mut acc = 0u64;
    for i in 0..9usize {
        let b = *buf.get(off + i)?;
        if i == 8 {
            acc = (acc << 8) | u64::from(b);
            return Some((acc, 9));
        }
        acc = (acc << 7) | u64::from(b & 0x7f);
        if (b & 0x80) == 0 {
            return Some((acc, i + 1));
        }
    }
    None
}

fn read_signed_be(buf: &[u8]) -> Option<i64> {
    if buf.is_empty() || buf.len() > 8 {
        return None;
    }
    let sign = (*buf.first()? & 0x80) != 0;
    let mut raw = if sign { u64::MAX } else { 0u64 };
    for &b in buf {
        raw = (raw << 8) | u64::from(b);
    }
    Some(raw as i64)
}

fn decode_text(bytes: &[u8], enc: Encoding) -> String {
    match enc {
        Encoding::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Encoding::Utf16Le => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            String::from_utf16_lossy(&units)
        }
        Encoding::Utf16Be => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_be_bytes)
                .collect();
            String::from_utf16_lossy(&units)
        }
    }
}

fn decode_record(payload: &[u8], enc: Encoding) -> Option<Vec<Value>> {
    let (hdr_len, start) = read_varint(payload, 0)?;
    let hdr_len = usize::try_from(hdr_len).ok()?;
    if hdr_len > payload.len() || hdr_len < start {
        return None;
    }
    let mut serials = Vec::new();
    let mut pos = start;
    while pos < hdr_len {
        let (st, n) = read_varint(payload, pos)?;
        serials.push(st);
        pos += n;
    }
    let mut data_pos = hdr_len;
    let mut out = Vec::with_capacity(serials.len());
    for st in serials {
        let val = match st {
            0 => Value::Null,
            1..=4 => {
                let len = st as usize;
                let s = payload.get(data_pos..data_pos + len)?;
                data_pos += len;
                Value::Int(read_signed_be(s)?)
            }
            5 => {
                let s = payload.get(data_pos..data_pos + 6)?;
                data_pos += 6;
                Value::Int(read_signed_be(s)?)
            }
            6 => {
                let s = payload.get(data_pos..data_pos + 8)?;
                data_pos += 8;
                Value::Int(read_signed_be(s)?)
            }
            7 => {
                let s = payload.get(data_pos..data_pos + 8)?;
                data_pos += 8;
                Value::Real(f64::from_be_bytes([
                    *s.first()?,
                    *s.get(1)?,
                    *s.get(2)?,
                    *s.get(3)?,
                    *s.get(4)?,
                    *s.get(5)?,
                    *s.get(6)?,
                    *s.get(7)?,
                ]))
            }
            8 => Value::Int(0),
            9 => Value::Int(1),
            10 | 11 => Value::Null,
            n if n >= 12 && n % 2 == 0 => {
                let len = usize::try_from((n - 12) / 2).ok()?;
                let s = payload.get(data_pos..data_pos + len)?;
                data_pos += len;
                Value::Blob(s.to_vec())
            }
            n => {
                let len = usize::try_from((n - 13) / 2).ok()?;
                let s = payload.get(data_pos..data_pos + len)?;
                data_pos += len;
                Value::Text(decode_text(s, enc))
            }
        };
        out.push(val);
    }
    Some(out)
}

/// Extracts ordered column names from a `CREATE TABLE ... (...)` DDL string,
/// along with the index of any `INTEGER PRIMARY KEY` alias for `rowid`.
fn parse_create_table_columns(sql: &str) -> (Vec<String>, Option<usize>) {
    let Some(open) = sql.find('(') else {
        return (Vec::new(), None);
    };
    let Some(close) = sql.rfind(')') else {
        return (Vec::new(), None);
    };
    let body = sql.get(open + 1..close).unwrap_or("");
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut in_quote: Option<char> = None;
    let mut start = 0usize;
    for (idx, ch) in body.char_indices() {
        if let Some(q) = in_quote {
            if ch == q {
                in_quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' | '`' => in_quote = Some(ch),
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                if let Some(seg) = body.get(start..idx) {
                    parts.push(seg.trim());
                }
                start = idx + 1;
            }
            _ => {}
        }
    }
    if let Some(tail) = body.get(start..) {
        parts.push(tail.trim());
    }

    let mut cols = Vec::new();
    let mut rowid_pk = None;
    for def in parts {
        let lower = def.to_ascii_lowercase();
        let trimmed = lower.trim_start();
        if trimmed.starts_with("primary key")
            || trimmed.starts_with("unique")
            || trimmed.starts_with("constraint")
            || trimmed.starts_with("foreign key")
            || trimmed.starts_with("check")
        {
            continue;
        }
        let Some(name) = extract_leading_ident(def) else {
            continue;
        };
        let col_idx = cols.len();
        if lower.contains("integer") && lower.contains("primary key") {
            rowid_pk = Some(col_idx);
        }
        cols.push(name);
    }
    (cols, rowid_pk)
}

fn extract_leading_ident(s: &str) -> Option<String> {
    let s = s.trim_start();
    let first = s.chars().next()?;
    let (close, skip) = match first {
        '"' => ('"', 1),
        '`' => ('`', 1),
        '[' => (']', 1),
        '\'' => ('\'', 1),
        _ => {
            let end = s
                .find(|c: char| c.is_whitespace() || c == '(' || c == ',')
                .unwrap_or(s.len());
            return (!s.is_empty()).then(|| s.get(..end).unwrap_or("").to_owned());
        }
    };
    let rest = s.get(skip..)?;
    let end = rest.find(close)?;
    Some(rest.get(..end)?.to_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn put_varint(out: &mut Vec<u8>, mut v: u64) {
        if v < 0x80 {
            out.push(v as u8);
            return;
        }
        let mut buf = [0u8; 9];
        let mut n = 0usize;
        while v > 0 && n < 8 {
            buf[n] = (v & 0x7f) as u8;
            v >>= 7;
            n += 1;
        }
        for i in (0..n).rev() {
            let byte = if i == 0 { buf[i] } else { buf[i] | 0x80 };
            out.push(byte);
        }
    }

    fn encode_record(values: &[Value]) -> Vec<u8> {
        let mut hdr = Vec::new();
        let mut body = Vec::new();
        for v in values {
            match v {
                Value::Null => put_varint(&mut hdr, 0),
                Value::Int(0) => put_varint(&mut hdr, 8),
                Value::Int(1) => put_varint(&mut hdr, 9),
                Value::Int(n) => {
                    put_varint(&mut hdr, 6);
                    body.extend_from_slice(&n.to_be_bytes());
                }
                Value::Real(f) => {
                    put_varint(&mut hdr, 7);
                    body.extend_from_slice(&f.to_be_bytes());
                }
                Value::Text(s) => {
                    put_varint(&mut hdr, (s.len() as u64) * 2 + 13);
                    body.extend_from_slice(s.as_bytes());
                }
                Value::Blob(b) => {
                    put_varint(&mut hdr, (b.len() as u64) * 2 + 12);
                    body.extend_from_slice(b);
                }
            }
        }
        // Header length varint (single byte < 127 in tests).
        let hdr_len = hdr.len() + 1;
        let mut rec = Vec::with_capacity(hdr_len + body.len());
        put_varint(&mut rec, hdr_len as u64);
        rec.extend_from_slice(&hdr);
        rec.extend_from_slice(&body);
        rec
    }

    fn build_leaf_page(page_size: usize, is_page1: bool, rows: &[(i64, Vec<Value>)]) -> Vec<u8> {
        let mut page = vec![0u8; page_size];
        let bh_off = if is_page1 {
            page[..16].copy_from_slice(b"SQLite format 3\0");
            page[16..18].copy_from_slice(&(page_size as u16).to_be_bytes());
            page[18] = 1;
            page[19] = 1;
            page[20] = 0;
            page[21] = 64;
            page[22] = 32;
            page[23] = 32;
            page[56..60].copy_from_slice(&1u32.to_be_bytes()); // UTF-8
            100usize
        } else {
            0usize
        };
        page[bh_off] = 0x0d; // leaf table b-tree
        page[bh_off + 3..bh_off + 5].copy_from_slice(&(rows.len() as u16).to_be_bytes());

        let mut cursor = page_size;
        for (idx, (rowid, vals)) in rows.iter().enumerate() {
            let rec = encode_record(vals);
            let mut cell = Vec::new();
            put_varint(&mut cell, rec.len() as u64);
            put_varint(&mut cell, *rowid as u64);
            cell.extend_from_slice(&rec);
            cursor -= cell.len();
            page[cursor..cursor + cell.len()].copy_from_slice(&cell);
            let ptr_off = bh_off + 8 + idx * 2;
            page[ptr_off..ptr_off + 2].copy_from_slice(&(cursor as u16).to_be_bytes());
        }
        page[bh_off + 5..bh_off + 7].copy_from_slice(&(cursor as u16).to_be_bytes());
        page
    }

    #[test]
    fn decodes_minimal_sqlite3_database_and_integer_pk() {
        let ps = 4096usize;
        let schema_row = vec![
            Value::Text("table".into()),
            Value::Text("MidiFiles".into()),
            Value::Text("MidiFiles".into()),
            Value::Int(2),
            Value::Text(
                "CREATE TABLE MidiFiles (id INTEGER PRIMARY KEY, name TEXT, tempo REAL, sig TEXT)"
                    .into(),
            ),
        ];
        let mut db_bytes = build_leaf_page(ps, true, &[(1, schema_row)]);
        let table_rows = vec![
            (
                10,
                vec![
                    Value::Null,
                    Value::Text("Beat_01.mid".into()),
                    Value::Real(124.5),
                    Value::Text("4/4".into()),
                ],
            ),
            (
                11,
                vec![
                    Value::Null,
                    Value::Text("Fill_02.mid".into()),
                    Value::Real(96.0),
                    Value::Text("3/4".into()),
                ],
            ),
        ];
        db_bytes.extend_from_slice(&build_leaf_page(ps, false, &table_rows));

        let db = Database::from_bytes(db_bytes).unwrap();
        assert_eq!(db.table_names(), vec!["MidiFiles".to_owned()]);
        let tbl = db.read_table("midifiles").unwrap();
        assert_eq!(tbl.columns, ["id", "name", "tempo", "sig"]);
        assert_eq!(tbl.rows.len(), 2);
        assert_eq!(tbl.cell(&tbl.rows[0], "id"), Some(&Value::Int(10)));
        assert_eq!(
            tbl.cell(&tbl.rows[0], "name"),
            Some(&Value::Text("Beat_01.mid".into()))
        );
        assert_eq!(tbl.cell(&tbl.rows[0], "tempo"), Some(&Value::Real(124.5)));
        assert_eq!(
            tbl.cell(&tbl.rows[1], "sig"),
            Some(&Value::Text("3/4".into()))
        );
    }
}
