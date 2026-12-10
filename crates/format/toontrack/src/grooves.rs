//! Toontrack MIDI groove library (`midiDB` SQLite + `Midi/` folder) reader.
//!
//! Superior Drummer 3 and EZdrummer store groove catalog metadata (pack/library,
//! genre, play style, time signature, BPM, bars, part/feel, relative file path)
//! in SQLite3 `midiDB` databases alongside `Midi/*.mid` groove trees.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::sqlite::{Database, SqliteError, Table, Value};

/// A single MIDI groove entry extracted from a Toontrack `midiDB` or `Midi/` tree.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GrooveEntry {
    pub id: i64,
    pub name: String,
    pub path: String,
    pub library: Option<String>,
    pub genre: Option<String>,
    pub play_style: Option<String>,
    pub instrument: Option<String>,
    pub time_signature: Option<String>,
    pub tempo_bpm: Option<f64>,
    pub bars: Option<i64>,
    pub part: Option<String>,
    pub swing: Option<f64>,
}

/// Top-level parsed `midiDB` (or loose folder) groove catalog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MidiDb {
    pub source: PathBuf,
    pub libraries: Vec<String>,
    pub entries: Vec<GrooveEntry>,
    pub table_counts: Vec<(String, usize)>,
}

impl MidiDb {
    /// Opens and parses a Toontrack `midiDB` SQLite file from `path`.
    ///
    /// # Errors
    /// Returns [`SqliteError`] if `path` cannot be opened or is not a valid SQLite3 database.
    pub fn open(path: &Path) -> Result<Self, SqliteError> {
        let db = Database::open(path)?;
        Ok(Self::from_database(path.to_path_buf(), &db))
    }

    /// Parses a [`MidiDb`] from raw SQLite3 database bytes.
    ///
    /// # Errors
    /// Returns [`SqliteError`] on invalid SQLite3 data.
    pub fn from_bytes(source: PathBuf, bytes: Vec<u8>) -> Result<Self, SqliteError> {
        let db = Database::from_bytes(bytes)?;
        Ok(Self::from_database(source, &db))
    }

    /// Extracts normalized groove metadata from a decoded [`sqlite::Database`].
    #[must_use]
    pub fn from_database(source: PathBuf, db: &Database) -> Self {
        let tables = db.read_all_tables();
        let table_counts: Vec<(String, usize)> = tables
            .values()
            .map(|t| (t.name.clone(), t.rows.len()))
            .collect();

        let lookups = LookupTables::from_tables(&tables);
        let libraries = lookups.all_libraries();

        // Pick the primary groove/MIDI table: prefer explicit MIDI file/groove names,
        // otherwise pick the largest table that carries a name/filename/path column.
        let primary = pick_primary_table(&tables);
        let entries = primary.map_or_else(Vec::new, |t| extract_entries(t, &lookups));

        Self {
            source,
            libraries,
            entries,
            table_counts,
        }
    }
}

/// Scans `roots` for Toontrack `midiDB` SQLite files (`Database/*/midiDB`,
/// `Database/midiDB`, `midiDB`, `*/midiDB`) as well as loose `.mid` files under
/// `<root>/Midi/` if present.
#[must_use]
pub fn discover_grooves(roots: &[PathBuf]) -> Vec<MidiDb> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for root in roots {
        collect_mididb_candidates(root, &mut seen, &mut out);
        if let Some(loose) = scan_loose_midi_dir(&root.join("Midi"))
            && seen.insert(loose.source.clone())
        {
            out.push(loose);
        }
    }
    out
}

fn collect_mididb_candidates(dir: &Path, seen: &mut BTreeSet<PathBuf>, out: &mut Vec<MidiDb>) {
    let direct = [
        dir.join("midiDB"),
        dir.join("MidiDB"),
        dir.join("Database/midiDB"),
        dir.join("Database/MidiDB"),
    ];
    for p in direct {
        if p.is_file()
            && seen.insert(p.clone())
            && let Ok(db) = MidiDb::open(&p)
        {
            out.push(db);
        }
    }
    for sub in ["Database", "Midi"] {
        let db_dir = dir.join(sub);
        if let Ok(rd) = std::fs::read_dir(&db_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    for cand in [p.join("midiDB"), p.join("MidiDB")] {
                        if cand.is_file()
                            && seen.insert(cand.clone())
                            && let Ok(db) = MidiDb::open(&cand)
                        {
                            out.push(db);
                        }
                    }
                }
            }
        }
    }
}

fn scan_loose_midi_dir(midi_dir: &Path) -> Option<MidiDb> {
    if !midi_dir.is_dir() {
        return None;
    }
    let mut files = Vec::new();
    walk_midi_files(midi_dir, midi_dir, &mut files, 0);
    if files.is_empty() {
        return None;
    }
    let mut libraries = BTreeSet::new();
    let mut entries = Vec::with_capacity(files.len());
    for (idx, rel) in files.into_iter().enumerate() {
        let mut comps = rel.split('/');
        let lib = comps.next().map(str::to_owned);
        if let Some(l) = &lib {
            libraries.insert(l.clone());
        }
        let name = rel
            .rsplit('/')
            .next()
            .unwrap_or(rel.as_str())
            .trim_end_matches(".mid")
            .trim_end_matches(".MID")
            .to_owned();
        entries.push(GrooveEntry {
            id: (idx + 1) as i64,
            name,
            path: rel,
            library: lib,
            ..GrooveEntry::default()
        });
    }
    Some(MidiDb {
        source: midi_dir.to_path_buf(),
        libraries: libraries.into_iter().collect(),
        entries,
        table_counts: Vec::new(),
    })
}

fn walk_midi_files(base: &Path, dir: &Path, out: &mut Vec<String>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            walk_midi_files(base, &p, out, depth + 1);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("mid"))
            && let Ok(rel) = p.strip_prefix(base)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

struct LookupTables {
    libraries: BTreeMap<i64, String>,
    genres: BTreeMap<i64, String>,
    styles: BTreeMap<i64, String>,
    instruments: BTreeMap<i64, String>,
    signatures: BTreeMap<i64, String>,
    parts: BTreeMap<i64, String>,
}

impl LookupTables {
    fn from_tables(tables: &BTreeMap<String, Table>) -> Self {
        Self {
            libraries: collect_id_names(tables, &["libraries", "library", "packs", "folders"]),
            genres: collect_id_names(tables, &["genres", "genre"]),
            styles: collect_id_names(
                tables,
                &["playstyles", "playstyle", "styles", "style", "feels"],
            ),
            instruments: collect_id_names(tables, &["instruments", "instrument"]),
            signatures: collect_id_names(
                tables,
                &["timesignatures", "timesignature", "signatures", "signature"],
            ),
            parts: collect_id_names(tables, &["songparts", "parts", "part"]),
        }
    }

    fn all_libraries(&self) -> Vec<String> {
        let set: BTreeSet<String> = self.libraries.values().cloned().collect();
        set.into_iter().collect()
    }
}

fn collect_id_names(tables: &BTreeMap<String, Table>, names: &[&str]) -> BTreeMap<i64, String> {
    let mut map = BTreeMap::new();
    for candidate in names {
        let Some(tbl) = tables.get(*candidate) else {
            continue;
        };
        let label_col = tbl
            .columns
            .iter()
            .position(|c| {
                matches!(
                    c.to_ascii_lowercase().as_str(),
                    "name" | "title" | "label" | "signature" | "displayname" | "display_name"
                )
            })
            .or_else(|| (tbl.columns.len() >= 2).then_some(1));
        let Some(label_idx) = label_col else {
            continue;
        };
        let id_idx = tbl.columns.iter().position(|c| {
            let l = c.to_ascii_lowercase();
            l == "id" || l == "rowid" || l.ends_with("_id") || l.ends_with("id")
        });
        for (row_idx, row) in tbl.rows.iter().enumerate() {
            let id = id_idx
                .and_then(|i| row.get(i))
                .and_then(Value::as_i64)
                .or_else(|| tbl.rowids.get(row_idx).copied());
            let label = row.get(label_idx).and_then(Value::as_str);
            if let (Some(id), Some(label)) = (id, label)
                && !label.is_empty()
            {
                map.insert(id, label.to_owned());
            }
        }
    }
    map
}

fn pick_primary_table(tables: &BTreeMap<String, Table>) -> Option<&Table> {
    for preferred in [
        "midifiles",
        "grooves",
        "midigrooves",
        "files",
        "midi",
        "songs",
    ] {
        if let Some(t) = tables.get(preferred) {
            return Some(t);
        }
    }
    tables
        .values()
        .filter(|t| {
            t.columns.iter().any(|c| {
                matches!(
                    c.to_ascii_lowercase().as_str(),
                    "filename" | "file" | "path" | "name" | "title"
                )
            })
        })
        .max_by_key(|t| (t.columns.len(), t.rows.len()))
}

fn first_str(tbl: &Table, row: &[Value], cols: &[&str]) -> Option<String> {
    for col in cols {
        if let Some(Value::Text(s)) = tbl.cell(row, col)
            && !s.is_empty()
        {
            return Some(s.clone());
        }
    }
    None
}

fn first_i64(tbl: &Table, row: &[Value], cols: &[&str]) -> Option<i64> {
    for col in cols {
        if let Some(v) = tbl.cell(row, col).and_then(Value::as_i64) {
            return Some(v);
        }
    }
    None
}

fn first_f64(tbl: &Table, row: &[Value], cols: &[&str]) -> Option<f64> {
    for col in cols {
        if let Some(v) = tbl.cell(row, col).and_then(Value::as_f64) {
            return Some(v);
        }
    }
    None
}

fn resolve_str_or_fk(
    tbl: &Table,
    row: &[Value],
    str_cols: &[&str],
    fk_cols: &[&str],
    map: &BTreeMap<i64, String>,
) -> Option<String> {
    if let Some(s) = first_str(tbl, row, str_cols) {
        return Some(s);
    }
    for col in fk_cols {
        if let Some(id) = tbl.cell(row, col).and_then(Value::as_i64)
            && let Some(label) = map.get(&id)
        {
            return Some(label.clone());
        }
    }
    None
}

fn extract_entries(tbl: &Table, lookups: &LookupTables) -> Vec<GrooveEntry> {
    let mut out = Vec::with_capacity(tbl.rows.len());
    for (idx, row) in tbl.rows.iter().enumerate() {
        let id = first_i64(tbl, row, &["id", "fileid", "grooveid"])
            .or_else(|| tbl.rowids.get(idx).copied())
            .unwrap_or((idx + 1) as i64);
        let path = first_str(
            tbl,
            row,
            &["path", "filepath", "relpath", "filename", "file", "name"],
        )
        .unwrap_or_default();
        let name = first_str(
            tbl,
            row,
            &["name", "title", "displayname", "filename", "path"],
        )
        .unwrap_or_else(|| path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned());
        if name.is_empty() && path.is_empty() {
            continue;
        }
        let library = resolve_str_or_fk(
            tbl,
            row,
            &["library", "pack", "folder"],
            &["libraryid", "library_id", "packid", "folderid", "folder_id"],
            &lookups.libraries,
        );
        let genre = resolve_str_or_fk(
            tbl,
            row,
            &["genre"],
            &["genreid", "genre_id"],
            &lookups.genres,
        );
        let play_style = resolve_str_or_fk(
            tbl,
            row,
            &["playstyle", "play_style", "style", "feel"],
            &["playstyleid", "play_style_id", "styleid", "style_id"],
            &lookups.styles,
        );
        let instrument = resolve_str_or_fk(
            tbl,
            row,
            &["instrument"],
            &["instrumentid", "instrument_id"],
            &lookups.instruments,
        );
        let time_signature = resolve_str_or_fk(
            tbl,
            row,
            &["timesignature", "time_signature", "sig", "signature"],
            &["timesignatureid", "time_signature_id", "signatureid"],
            &lookups.signatures,
        );
        let part = resolve_str_or_fk(
            tbl,
            row,
            &["part", "songpart", "song_part"],
            &["partid", "part_id", "songpartid"],
            &lookups.parts,
        );
        let tempo_bpm = first_f64(tbl, row, &["tempo", "bpm"]);
        let bars = first_i64(tbl, row, &["bars", "barcount", "length_bars"]);
        let swing = first_f64(tbl, row, &["swing"]);
        out.push(GrooveEntry {
            id,
            name,
            path,
            library,
            genre,
            play_style,
            instrument,
            time_signature,
            tempo_bpm,
            bars,
            part,
            swing,
        });
    }
    out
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
            page[56..60].copy_from_slice(&1u32.to_be_bytes());
            100usize
        } else {
            0usize
        };
        page[bh_off] = 0x0d;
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
    fn parses_mididb_foreign_keys_and_discovers_loose_midi() {
        let ps = 4096usize;
        let schema_rows = vec![
            (
                1,
                vec![
                    Value::Text("table".into()),
                    Value::Text("Libraries".into()),
                    Value::Text("Libraries".into()),
                    Value::Int(2),
                    Value::Text("CREATE TABLE Libraries (id INTEGER PRIMARY KEY, name TEXT)".into()),
                ],
            ),
            (
                2,
                vec![
                    Value::Text("table".into()),
                    Value::Text("Genres".into()),
                    Value::Text("Genres".into()),
                    Value::Int(3),
                    Value::Text("CREATE TABLE Genres (id INTEGER PRIMARY KEY, name TEXT)".into()),
                ],
            ),
            (
                3,
                vec![
                    Value::Text("table".into()),
                    Value::Text("PlayStyles".into()),
                    Value::Text("PlayStyles".into()),
                    Value::Int(4),
                    Value::Text("CREATE TABLE PlayStyles (id INTEGER PRIMARY KEY, name TEXT)".into()),
                ],
            ),
            (
                4,
                vec![
                    Value::Text("table".into()),
                    Value::Text("MidiFiles".into()),
                    Value::Text("MidiFiles".into()),
                    Value::Int(5),
                    Value::Text(
                        "CREATE TABLE MidiFiles (id INTEGER PRIMARY KEY, name TEXT, path TEXT, libraryId INTEGER, genreId INTEGER, playStyleId INTEGER, tempo REAL, timeSignature TEXT, bars INTEGER)".into(),
                    ),
                ],
            ),
        ];
        let mut db_bytes = build_leaf_page(ps, true, &schema_rows);
        db_bytes.extend_from_slice(&build_leaf_page(
            ps,
            false,
            &[(
                1,
                vec![Value::Null, Value::Text("Superior Drummer 3".into())],
            )],
        ));
        db_bytes.extend_from_slice(&build_leaf_page(
            ps,
            false,
            &[(10, vec![Value::Null, Value::Text("Rock".into())])],
        ));
        db_bytes.extend_from_slice(&build_leaf_page(
            ps,
            false,
            &[(20, vec![Value::Null, Value::Text("Straight 8th".into())])],
        ));
        db_bytes.extend_from_slice(&build_leaf_page(
            ps,
            false,
            &[(
                100,
                vec![
                    Value::Null,
                    Value::Text("Verse 01".into()),
                    Value::Text("Rock/Straight/Verse01.mid".into()),
                    Value::Int(1),
                    Value::Int(10),
                    Value::Int(20),
                    Value::Real(120.0),
                    Value::Text("4/4".into()),
                    Value::Int(8),
                ],
            )],
        ));

        let root = std::env::temp_dir().join(format!("kontra-mididb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Database/SD3")).unwrap();
        std::fs::create_dir_all(root.join("Midi/01_Core/Rock")).unwrap();
        std::fs::write(root.join("Database/SD3/midiDB"), &db_bytes).unwrap();
        std::fs::write(root.join("Midi/01_Core/Rock/Fill.mid"), b"MThd").unwrap();

        let found = discover_grooves(std::slice::from_ref(&root));
        std::fs::remove_dir_all(&root).unwrap();

        assert_eq!(found.len(), 2, "expected midiDB + loose Midi scan");
        let db = found
            .iter()
            .find(|g| g.source.ends_with("midiDB"))
            .expect("midiDB discovered");
        assert_eq!(db.libraries, vec!["Superior Drummer 3".to_owned()]);
        assert_eq!(db.entries.len(), 1);
        let e = &db.entries[0];
        assert_eq!(e.name, "Verse 01");
        assert_eq!(e.library.as_deref(), Some("Superior Drummer 3"));
        assert_eq!(e.genre.as_deref(), Some("Rock"));
        assert_eq!(e.play_style.as_deref(), Some("Straight 8th"));
        assert_eq!(e.tempo_bpm, Some(120.0));
        assert_eq!(e.time_signature.as_deref(), Some("4/4"));
        assert_eq!(e.bars, Some(8));

        let loose = found
            .iter()
            .find(|g| g.source.ends_with("Midi"))
            .expect("loose Midi folder discovered");
        assert_eq!(loose.entries[0].name, "Fill");
        assert_eq!(loose.entries[0].library.as_deref(), Some("01_Core"));
    }

    #[test]
    fn corpus_reads_installed_toontrack_grooves_if_present() {
        let roots = crate::format::library_roots();
        let mut scan_roots: Vec<PathBuf> = Vec::new();
        for r in &roots {
            scan_roots.push(r.clone());
            if let Some(parent) = r.parent() {
                scan_roots.push(parent.to_path_buf());
            }
        }
        let dbs = discover_grooves(&scan_roots);
        if dbs.is_empty() {
            // silent-skip-ok: midiDB / Midi packs may not be installed on CI
            eprintln!("corpus_reads_installed_toontrack_grooves_if_present: skipped (none found)");
            return;
        }
        let total: usize = dbs.iter().map(|d| d.entries.len()).sum();
        assert!(total > 0, "discovered groove DBs must yield entries");
    }
}
