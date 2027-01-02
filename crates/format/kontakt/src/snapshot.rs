//! A snapshot (.nksn): saved script values for an instrument it names but
//! does not hold. Read as its base instrument with those values, found the
//! way Kontakt's library browser pairs them: by name, near the snapshot.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kontra_ir as ir;
use ni_file::kontakt::Chunk;
use ni_file::kontakt::objects::{BParamArrayBParFX8, Snapshot, snapshot_metadata_names};

use crate::{Error, container, translate};

const SNAPSHOT: u16 = 0x4f;
const METADATA: u16 = 0x51;
/// Directory entries the base search may read before it gives up.
const BUDGET: usize = 16_384;

/// A snapshot as a preset of its base instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub base: PathBuf,
    pub saved: Vec<Vec<String>>,
    pub effects: bool,
}

/// What a snapshot saves of the instrument besides its scripts.
pub(crate) struct Native {
    pub racks: Vec<Chunk>,
    pub files: Option<HashMap<u32, String>>,
    pub decoded_racks: Vec<BParamArrayBParFX8>,
    pub groups: Vec<Option<Group>>,
}

/// A group as a snapshot saves it.
pub(crate) struct Group {
    pub fx: BParamArrayBParFX8,
    public: [u8; 24],
    source: Vec<u8>,
    mods: Vec<Chunk>,
    pub purged: Option<bool>,
}

impl Group {
    fn of(g: ni_file::kontakt::objects::GroupSnapshot) -> Result<Self, ni_file::Error> {
        Ok(Self {
            purged: (g.version >= 2).then_some(g.trailing_flag == 1),
            public: g.public_data,
            source: g.source_record()?.to_vec(),
            mods: Vec::from(g.modulator_chunks()?),
            fx: g.fx,
        })
    }

    /// Puts its params, source and modulators into the base's `group`.
    pub(crate) fn apply(
        &mut self,
        group: &mut ni_file::kontakt::objects::Group,
    ) -> Result<(), ni_file::Error> {
        group.set_snapshot_params(&self.public)?;
        group.set_source_record(&self.source)?;
        for chunk in std::mem::take(&mut self.mods) {
            let children = &mut group.0.children;
            match children.iter_mut().find(|c| c.id == chunk.id) {
                Some(own) => *own = chunk,
                None => children.push(chunk),
            }
        }
        Ok(())
    }
}

impl Native {
    fn of(Decoded { state, files }: Decoded) -> Result<Option<Self>, ni_file::Error> {
        if state.groups.is_none() {
            return Ok(None);
        }
        let groups = state
            .group_snapshots()?
            .into_iter()
            .map(|(_, g)| Group::of(g).map(Some))
            .collect::<Result<_, _>>()?;
        Ok(Some(Self {
            racks: state.effect_children,
            files,
            decoded_racks: state.decoded_racks,
            groups,
        }))
    }
}

/// Reads the snapshot at `path` as a [`Preset`].
pub fn preset(path: &Path, known: &[PathBuf]) -> Result<Preset, Error> {
    read(path, known).map(|(preset, _)| preset)
}

/// Writes the snapshot `from` to `to` with `held` in place of the values it saved.
pub fn save(from: &Path, to: &Path, held: &[(usize, Vec<String>)]) -> Result<(), Error> {
    let decode = |what| move |e: ni_file::Error| Error::new(from, what, e);
    let (bytes, _, encrypted) = container::decoded(from)?;
    let mut chunks = ni_file::kontakt::KontaktChunks::read(std::io::Cursor::new(bytes))
        .map_err(decode("Kontakt chunks"))?;
    let state = chunks
        .0
        .iter_mut()
        .find(|c| c.id == SNAPSHOT)
        .ok_or_else(|| Error::new(from, "snapshot", "missing"))?;
    let saved = Snapshot::try_from(&*state).map_err(decode("snapshot"))?;
    let values: Vec<Vec<String>> = saved
        .persistent
        .iter()
        .enumerate()
        .map(|(slot, own)| {
            let now = held
                .iter()
                .find(|(s, _)| *s == slot)
                .map_or(&[][..], |(_, v)| v.as_slice());
            resaved(own, now)
        })
        .collect();
    *state = Snapshot::with_persistent(state, &values).map_err(decode("snapshot"))?;
    let mut stream = Vec::new();
    chunks
        .write(&mut stream)
        .map_err(decode("Kontakt chunks"))?;
    let file = std::fs::File::open(from).map_err(|e| Error::new(from, "open", e))?;
    let ni_file::NIFile::NISoundContainer(mut root) =
        ni_file::NIFile::read(std::io::BufReader::new(file)).map_err(decode("container"))?
    else {
        return Err(Error::new(from, "container", "not an NIS snapshot"));
    };
    let key = match encrypted {
        Some(true) => Some(
            crate::access::library_key(from).map_err(|e| Error::new(from, "library access", e))?,
        ),
        _ => None,
    };
    root.set_preset_chunk(&stream, key.as_deref())
        .map_err(decode("NIS preset"))?;
    let mut out = Vec::new();
    root.write(&mut out).map_err(decode("NIS container"))?;
    std::fs::write(to, out).map_err(|e| Error::new(to, "write", e))
}

fn split_var(v: &str) -> (&str, Option<&str>) {
    match v.split_once(' ') {
        Some((name, rest)) => (name, Some(rest)),
        None => (v, None),
    }
}

fn bare_var(n: &str) -> &str {
    n.trim_start_matches(['$', '%', '~', '?', '@', '!'])
}

/// A slot's saved values, `own`, each taking its value from the matching entry in `now`.
fn resaved(own: &[String], now: &[String]) -> Vec<String> {
    own.iter()
        .map(|v| {
            let (name, _) = split_var(v);
            let found = now
                .iter()
                .find(|h| split_var(h).0.eq_ignore_ascii_case(name))
                .or_else(|| {
                    now.iter()
                        .find(|h| bare_var(split_var(h).0).eq_ignore_ascii_case(bare_var(name)))
                });
            match found {
                Some(h) => match split_var(h).1 {
                    Some(rest) => format!("{name} {rest}"),
                    None => name.to_owned(),
                },
                None => v.clone(),
            }
        })
        .collect()
}

struct Decoded {
    state: Snapshot,
    files: Option<HashMap<u32, String>>,
}

fn read(path: &Path, known: &[PathBuf]) -> Result<(Preset, Decoded), Error> {
    let (mut decoded, names) = decode(path)?;
    let base = base(path, &names, known)?;
    let preset = Preset {
        name: path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned()),
        base: std::path::absolute(&base).unwrap_or(base),
        saved: std::mem::take(&mut decoded.state.persistent),
        effects: decoded.state.groups.is_some(),
    };
    Ok((preset, decoded))
}

fn decode(path: &Path) -> Result<(Decoded, (String, String)), Error> {
    let decode = |what| move |e: ni_file::Error| Error::new(path, what, e);
    let chunks = container::chunks(path)?;
    let state = chunks
        .find_first(SNAPSHOT)
        .ok_or_else(|| Error::new(path, "snapshot", "missing"))?;
    let state = Snapshot::try_from(state).map_err(decode("snapshot"))?;
    let names = chunks
        .find_first(METADATA)
        .ok_or_else(|| Error::new(path, "snapshot metadata", "missing"))?;
    let names = snapshot_metadata_names(names).map_err(decode("snapshot metadata"))?;
    let files = if state.groups.is_some() {
        crate::impulse::file_tables(&chunks)
            .transpose()
            .map_err(decode("snapshot file table"))?
            .map(|(_, files)| files)
    } else {
        None
    };
    Ok((Decoded { state, files }, names))
}

/// Decoded base instrument container retained across snapshot switches.
pub struct Base {
    path: PathBuf,
    chunks: ni_file::kontakt::KontaktChunks,
    monolith: Option<crate::container::Monolith>,
    encrypted: Option<bool>,
    container_notes: Vec<ir::Diagnostic>,
}

impl Base {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Opens and decodes a base `.nki` once for repeated [`load_onto`] snapshot swaps.
pub fn open_base(path: &Path) -> Result<Base, Error> {
    crate::register_codecs();
    let (chunks, monolith, encrypted, container_notes) = container::opened_with_notes(path)?;
    Ok(Base {
        path: std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()),
        chunks,
        monolith,
        encrypted,
        container_notes,
    })
}

#[allow(
    clippy::too_many_arguments,
    reason = "load finishing reads every part of a parsed snapshot"
)]
fn finish_load(
    base_path: &Path,
    chunks: &ni_file::kontakt::KontaktChunks,
    monolith: Option<crate::container::Monolith>,
    saved: &[Vec<String>],
    encrypted: Option<bool>,
    container_notes: &[ir::Diagnostic],
    snap_path: &Path,
    decoded: Decoded,
    name: String,
) -> Result<ir::Instrument, Error> {
    let native = Native::of(decoded).map_err(|e| Error::new(snap_path, "snapshot groups", e))?;
    let mut out = translate::instrument(base_path, chunks, monolith, saved, encrypted, native)?;
    out.diagnostics.extend(container_notes.iter().cloned());
    if !name.is_empty() {
        out.name = name;
    }
    // Kontakt loads a snapshot as its base instrument, then recalls the snapshot onto it.
    out.recalled = true;
    Ok(out)
}

/// Applies the snapshot at `path` onto an already-opened [`Base`].
pub fn load_onto(base: &Base, path: &Path, _known: &[PathBuf]) -> Result<ir::Instrument, Error> {
    crate::register_codecs();
    let (mut decoded, _) = decode(path)?;
    let saved = std::mem::take(&mut decoded.state.persistent);
    let name = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    finish_load(
        &base.path,
        &base.chunks,
        base.monolith.clone(),
        &saved,
        base.encrypted,
        &base.container_notes,
        path,
        decoded,
        name,
    )
}

pub(crate) fn load(path: &Path, known: &[PathBuf]) -> Result<ir::Instrument, Error> {
    let (preset, state) = read(path, known)?;
    let (base_chunks, monolith, encrypted, container_notes) =
        container::opened_with_notes(&preset.base)?;
    finish_load(
        &preset.base,
        &base_chunks,
        monolith,
        &preset.saved,
        encrypted,
        &container_notes,
        path,
        state,
        preset.name,
    )
}

/// Reports mismatched snapshot vs. base group counts.
pub(crate) fn unmatched(saved: usize, groups: usize, notes: &mut kontra_format::Notes) {
    for group in groups..saved {
        notes.add(
            ir::Impact::Audible,
            "snapshot group effects without a group",
            group,
        );
    }
    for group in saved..groups {
        notes.add(
            ir::Impact::Audible,
            "group without snapshot group effects",
            group,
        );
    }
}

fn binding(names: &(String, String)) -> &str {
    if names.0 == "Kontakt" && !names.1.is_empty() {
        &names.1
    } else {
        &names.0
    }
}

fn push_tier(tiers: &mut Vec<String>, candidate: &str) {
    if !candidate.is_empty() && !tiers.iter().any(|t| t.eq_ignore_ascii_case(candidate)) {
        tiers.push(candidate.to_owned());
    }
}

fn snapshots_root(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|p| {
        p.file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("Snapshots"))
    })
}

fn snapshot_stem(path: &Path) -> Option<String> {
    path.ancestors()
        .skip(1)
        .find(|p| {
            p.parent()
                .and_then(Path::file_name)
                .is_some_and(|s| s.eq_ignore_ascii_case("Snapshots"))
        })
        .and_then(Path::file_name)
        .map(|s| s.to_string_lossy().into_owned())
}

/// Ranked candidate base-instrument `.nki` stems from highest to lowest specificity:
/// 1. Immediate child directory under `Snapshots/` (`Snapshots/<InstrumentStem>/...`).
/// 2. Snapshot metadata (`0x51`) primary binding name, followed by a distinct non-`"Kontakt"`
///    `content_name` fallback when present.
/// 3. Immediate parent directory stem when `path` is outside any `Snapshots/` tree.
fn candidate_tiers(path: &Path, names: &(String, String)) -> Vec<String> {
    let mut tiers = Vec::with_capacity(4);
    if let Some(stem) = snapshot_stem(path) {
        push_tier(&mut tiers, &stem);
    }
    let primary = binding(names);
    push_tier(&mut tiers, primary);
    if !names.1.is_empty() && !names.1.eq_ignore_ascii_case("Kontakt") {
        push_tier(&mut tiers, &names.1);
    }
    if snapshots_root(path).is_none()
        && let Some(parent) = path.parent().and_then(Path::file_name)
    {
        push_tier(&mut tiers, &parent.to_string_lossy());
    }
    tiers
}

fn named_one(path: &Path, stem: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nki"))
        && path
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case(stem))
}

fn named(path: &Path, wanted: &[String]) -> bool {
    wanted.iter().any(|w| named_one(path, w))
}

fn ambiguous<P: AsRef<Path>>(path: &Path, many: &[P]) -> Error {
    let sample = many
        .iter()
        .take(3)
        .map(|p| p.as_ref().display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Error::new(
        path,
        "base instrument",
        format!("ambiguous ({} candidates, e.g. {sample})", many.len()),
    )
}

fn base(path: &Path, names: &(String, String), known: &[PathBuf]) -> Result<PathBuf, Error> {
    let tiers = candidate_tiers(path, names);
    if let Some(near) = near(path, &tiers)? {
        return Ok(near);
    }
    for tier in &tiers {
        let mut found: Vec<&PathBuf> = known.iter().filter(|p| named_one(p, tier)).collect();
        found.sort();
        found.dedup();
        match found.as_slice() {
            [] => {}
            [one] => return Ok((*one).clone()),
            many => return Err(ambiguous(path, many)),
        }
    }
    Err(Error::new(
        path,
        "base instrument",
        format!("no {:?} near it or among the libraries", tiers.join(" or ")),
    ))
}

fn near(path: &Path, tiers: &[String]) -> Result<Option<PathBuf>, Error> {
    let snap_root = snapshots_root(path);
    let library = snap_root.and_then(Path::parent);
    let folders: Vec<&Path> = match (snap_root, library) {
        (Some(sr), Some(library)) => std::iter::once(library)
            .chain(
                path.ancestors()
                    .skip(1)
                    .take_while(|d| d.starts_with(library))
                    .filter(|d| *d != library && *d != sr),
            )
            .collect(),
        _ => path.ancestors().skip(1).take(4).collect(),
    };
    let mut scanned: Vec<Option<Vec<PathBuf>>> = vec![None; folders.len()];
    let mut max_valid = folders.len();
    let mut left = BUDGET;
    for tier in tiers {
        for idx in 0..max_valid {
            let (Some(&folder), Some(slot)) = (folders.get(idx), scanned.get_mut(idx)) else {
                continue;
            };
            if slot.is_none() {
                let mut found = Vec::new();
                if find(folder, tiers, 3, &mut left, &mut found).is_err() {
                    max_valid = idx;
                    break;
                }
                found.sort();
                found.dedup();
                *slot = Some(found);
            }
            let matches: Vec<&PathBuf> = slot
                .as_deref()
                .unwrap_or_default()
                .iter()
                .filter(|p| named_one(p, tier))
                .collect();
            match matches.as_slice() {
                [] => {}
                [one] => return Ok(Some((*one).clone())),
                many => return Err(ambiguous(path, many)),
            }
        }
    }
    Ok(None)
}

fn find(
    dir: &Path,
    wanted: &[String],
    depth: usize,
    left: &mut usize,
    found: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    let mut folders = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        *left = left
            .checked_sub(1)
            .ok_or(std::io::ErrorKind::QuotaExceeded)?;
        let entry = entry?;
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            if !path
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("Snapshots"))
            {
                folders.push(path);
            }
        } else if kind.is_file() && named(&path, wanted) {
            found.push(path);
        }
    }
    if depth > 0 {
        folders.sort();
        for dir in folders {
            find(&dir, wanted, depth - 1, left, found)?;
        }
    }
    Ok(())
}

/// The instrument's saved values with a snapshot's over them by variable.
pub(crate) fn over(own: Vec<String>, snapshot: &[String]) -> Vec<String> {
    let matches = |a: &str, b: &str| {
        let (ka, kb) = (split_var(a).0, split_var(b).0);
        ka.eq_ignore_ascii_case(kb) || bare_var(ka).eq_ignore_ascii_case(bare_var(kb))
    };
    own.into_iter()
        .filter(|v| !snapshot.iter().any(|s| matches(s, v)))
        .chain(snapshot.iter().cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_base_loads_a_separate_snapshot_without_discovery() {
        use ni_file::kontakt::{Chunk, KontaktChunks};
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/glide-time.nki");
        let opened = open_base(&fixture).unwrap();
        let ni_file::NIFile::NISoundContainer(mut container) =
            ni_file::NIFile::read(std::fs::File::open(&fixture).unwrap()).unwrap()
        else {
            panic!("fixture must be NIS");
        };
        let mut state = vec![0, 3, 0];
        state.extend(3u32.to_le_bytes());
        for _ in 0..5 {
            state.extend(0u32.to_le_bytes());
        }
        let mut meta = vec![0, 1, 0];
        meta.extend((-1i32).to_le_bytes());
        for name in ["NoSuchBaseForSnapshotTest", ""] {
            meta.extend((name.len() as u32).to_le_bytes());
            for ch in name.encode_utf16() {
                meta.extend(ch.to_le_bytes());
            }
        }
        let mut chunks = KontaktChunks(vec![
            Chunk {
                id: SNAPSHOT,
                data: state,
            },
            Chunk {
                id: METADATA,
                data: meta,
            },
        ]);
        let dir =
            std::env::temp_dir().join(format!("kontra-snapshot-open-base-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Detached.nksn");
        for extra_table in [false, true] {
            if extra_table {
                // Script-only snapshots inherit all effects from the base.
                // An unsupported v4 file table must not prevent recall.
                chunks.0.push(Chunk {
                    id: 0x4b,
                    data: vec![4, 0],
                });
            }
            let mut bytes = Vec::new();
            chunks.write(&mut bytes).unwrap();
            container.set_preset_chunk(&bytes, None).unwrap();
            let mut file = std::fs::File::create(&path).unwrap();
            container.write(&mut file).unwrap();
            drop(file);
            assert!(preset(&path, &[]).is_err());
            let loaded = load_onto(&opened, &path, &[]).unwrap();
            assert_eq!(loaded.name, "Detached");
            assert_eq!(loaded.source_path, std::path::absolute(&fixture).ok());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_saved_value_takes_the_held_one_by_its_bare_name() {
        let own = [
            "$Level 1".to_owned(),
            "%table 1 2".to_owned(),
            "$gone 3".to_owned(),
        ];
        let now = ["level 7".to_owned(), "$TABLE 4 5".to_owned()];
        assert_eq!(resaved(&own, &now), ["$Level 7", "%table 4 5", "$gone 3"]);
    }

    #[test]
    fn a_saved_value_prefers_its_own_sigil_before_bare_name() {
        let own = ["$Tuning 0".to_owned(), "%Tuning 1 2".to_owned()];
        let now = ["%tuning 3 4".to_owned(), "$tuning 5".to_owned()];
        assert_eq!(resaved(&own, &now), ["$Tuning 5", "%Tuning 3 4"]);
    }

    #[test]
    fn an_empty_saved_text_keeps_its_space_delimiter() {
        let own = ["@label Hello".to_owned(), "@kept ".to_owned()];
        let now = ["@LABEL ".to_owned()];
        assert_eq!(resaved(&own, &now), ["@label ", "@kept "]);
    }

    #[test]
    fn a_snapshot_keeps_the_instruments_values_it_does_not_save() {
        let own = ["$power 1", "$cutoff 10", "@name Init"].map(String::from);
        let snapshot = ["$cutoff 64", "@name Big Foot"].map(String::from);
        let values = over(own.to_vec(), &snapshot);
        assert_eq!(values, ["$power 1", "$cutoff 64", "@name Big Foot"]);
        assert_eq!(over(own.to_vec(), &[]), own);
    }

    #[test]
    fn each_group_a_snapshot_and_its_instrument_do_not_share_is_noted() {
        let noted = |saved, groups| {
            let mut notes = kontra_format::Notes::default();
            unmatched(saved, groups, &mut notes);
            let found = notes.finish();
            found
                .iter()
                .map(|d| format!("{}: {}", d.feature, d.detail))
                .collect::<Vec<_>>()
        };
        assert!(noted(3, 3).is_empty());
        assert_eq!(
            noted(5, 3),
            ["snapshot group effects without a group: 2× (examples: 3; 4)"]
        );
        assert_eq!(
            noted(2, 3),
            ["group without snapshot group effects: 1× (first: 2)"]
        );
    }

    #[test]
    fn a_snapshots_group_effects_that_do_not_decode_are_an_error_not_none() {
        let state = |groups: Option<Vec<u8>>| Decoded {
            files: None,
            state: Snapshot {
                groups: groups.map(|data| Chunk { id: 0x50, data }),
                version: 1,
                group_count: 2,
                effect_children: Vec::new(),
                decoded_racks: Vec::new(),
                persistent: Vec::new(),
            },
        };
        assert!(matches!(Native::of(state(None)), Ok(None)), "script-only");
        // It says two groups and holds none of them.
        assert!(Native::of(state(Some(2u32.to_le_bytes().to_vec()))).is_err());
    }

    #[test]
    fn a_template_name_binds_by_its_second_name() {
        let named = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(binding(&named("Kontakt", "Strings")), "Strings");
        assert_eq!(binding(&named("Kontakt", "")), "Kontakt");
        assert_eq!(binding(&named("Piano", "Other")), "Piano");
    }

    #[test]
    fn a_snapshot_finds_its_base_by_its_folder_and_never_guesses() {
        let root = std::env::temp_dir().join(format!("kontra-snapshot-{}", std::process::id()));
        let snap = root.join("Snapshots/Lib/Factory/a.nksn");
        let inst = root.join("Instruments");
        std::fs::create_dir_all(snap.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::write(inst.join("lib.nki"), b"").unwrap();
        let names = ("Kontakt".to_owned(), String::new());
        assert_eq!(base(&snap, &names, &[]).unwrap(), inst.join("lib.nki"));
        std::fs::create_dir_all(root.join("More")).unwrap();
        std::fs::write(root.join("More/Lib.nki"), b"").unwrap();
        assert!(base(&snap, &names, &[]).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_user_snapshot_finds_its_base_among_the_known_by_name() {
        let root =
            std::env::temp_dir().join(format!("kontra-user-snapshot-{}", std::process::id()));
        let snap = root.join("User Content/Strings/Mine.nksn");
        std::fs::create_dir_all(snap.parent().unwrap()).unwrap();
        let known = |names: &[&str]| -> Vec<PathBuf> {
            names
                .iter()
                .map(|n| PathBuf::from(format!("/libs/{n}")))
                .collect()
        };
        let names = ("Strings".to_owned(), String::new());
        let found = base(&snap, &names, &known(&["Piano/Piano.nki", "S/strings.NKI"]));
        assert_eq!(found.unwrap(), PathBuf::from("/libs/S/strings.NKI"));
        // Its folder names it too; two of a name is not a guess.
        let names = ("Kontakt".to_owned(), String::new());
        assert!(base(&snap, &names, &known(&["S/Strings.nki"])).is_ok());
        assert!(base(&snap, &names, &known(&["A/Strings.nki", "B/Strings.nki"])).is_err());
        assert!(base(&snap, &names, &[]).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn snapshots_subfolder_disambiguates_sibling_single_and_main_nkis() {
        let root = std::env::temp_dir().join(format!(
            "kontra-mallet-flux-disambig-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let inst = root.join("Instruments");
        let snap = root.join("Snapshots/Mallet Flux Single/Celesta Reverse.nksn");
        let nested = root.join("Snapshots/Mallet Flux Single/Pads/Warm.nksn");
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::create_dir_all(snap.parent().unwrap()).unwrap();
        std::fs::create_dir_all(nested.parent().unwrap()).unwrap();

        let main_nki = inst.join("Mallet Flux.nki");
        let single_nki = inst.join("Mallet Flux Single.nki");
        std::fs::write(&main_nki, b"").unwrap();
        std::fs::write(&single_nki, b"").unwrap();

        // Metadata 0x51 names "Mallet Flux", while Snapshots/<InstrumentStem>/ names "Mallet Flux Single".
        let names = ("Mallet Flux".to_owned(), "Mallet Flux".to_owned());
        assert_eq!(base(&snap, &names, &[]).unwrap(), single_nki);
        assert_eq!(base(&nested, &names, &[]).unwrap(), single_nki);

        // Also applies the same tier ranking in the global `known` fallback when no local NKI sits nearby.
        let detached_root = std::env::temp_dir().join(format!(
            "kontra-mallet-flux-detached-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&detached_root);
        let detached_snap =
            detached_root.join("Snapshots/Mallet Flux Single/Leads/Celesta Reverse.nksn");
        std::fs::create_dir_all(detached_snap.parent().unwrap()).unwrap();
        let known = vec![main_nki.clone(), single_nki.clone()];
        assert_eq!(base(&detached_snap, &names, &known).unwrap(), single_nki);

        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&detached_root).unwrap();
    }

    #[test]
    fn genuine_same_tier_ambiguity_still_returns_ambiguous_error() {
        let root =
            std::env::temp_dir().join(format!("kontra-same-tier-ambiguous-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let inst_a = root.join("Instruments/A");
        let inst_b = root.join("Instruments/B");
        let snap = root.join("Snapshots/Mallet Flux Single/Celesta Reverse.nksn");
        std::fs::create_dir_all(&inst_a).unwrap();
        std::fs::create_dir_all(&inst_b).unwrap();
        std::fs::create_dir_all(snap.parent().unwrap()).unwrap();
        std::fs::write(inst_a.join("Mallet Flux Single.nki"), b"").unwrap();
        std::fs::write(inst_b.join("Mallet Flux Single.nki"), b"").unwrap();
        std::fs::write(inst_a.join("Mallet Flux.nki"), b"").unwrap();

        let names = ("Mallet Flux".to_owned(), String::new());
        let err = base(&snap, &names, &[]).unwrap_err().to_string();
        assert!(
            err.contains("ambiguous"),
            "expected ambiguous error, got: {err}"
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn metadata_primary_and_content_names_form_distinct_ranked_tiers() {
        let root =
            std::env::temp_dir().join(format!("kontra-meta-tier-fallback-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let snap = root.join("User Content/Custom/Patch.nksn");
        std::fs::create_dir_all(snap.parent().unwrap()).unwrap();

        let known_both = vec![
            PathBuf::from("/libs/MF/Mallet Flux.nki"),
            PathBuf::from("/libs/MF/Mallet Flux Single.nki"),
        ];
        let names = ("Mallet Flux Single".to_owned(), "Mallet Flux".to_owned());
        assert_eq!(
            base(&snap, &names, &known_both).unwrap(),
            PathBuf::from("/libs/MF/Mallet Flux Single.nki")
        );

        let known_fallback = vec![PathBuf::from("/libs/MF/Mallet Flux.nki")];
        assert_eq!(
            base(&snap, &names, &known_fallback).unwrap(),
            PathBuf::from("/libs/MF/Mallet Flux.nki")
        );

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn over_matches_variable_names_case_insensitively() {
        let own = vec!["$Level 1".to_owned(), "$Keep 2".to_owned()];
        let snap = vec!["$LEVEL 9".to_owned()];
        assert_eq!(over(own, &snap), ["$Keep 2", "$LEVEL 9"]);
    }

    #[test]
    fn find_skips_snapshots_subdirs_so_more_than_16384_nksn_files_do_not_exhaust_budget() {
        let root = std::env::temp_dir().join(format!(
            "kontra-snapshot-budget-skip-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        // Place the base `.nki` in `Z_Instruments` (sorts lexicographically AFTER `Snapshots`)
        // to prove `find()` skips descending into `Snapshots` rather than relying on `'I' < 'S'`.
        let inst_dir = root.join("Z_Instruments");
        std::fs::create_dir_all(&inst_dir).unwrap();
        let target_nki = inst_dir.join("Huge Synth.nki");
        std::fs::write(&target_nki, b"").unwrap();

        for bank_idx in 0..34 {
            let sub = root.join(format!("Snapshots/Huge Synth/Bank{bank_idx:02}"));
            std::fs::create_dir_all(&sub).unwrap();
            for p_idx in 0..500 {
                std::fs::write(sub.join(format!("P{p_idx:03}.nksn")), b"").unwrap();
            }
        }
        // 34 * 500 = 17,000 `.nksn` files (> BUDGET = 16,384).
        let snap_in_tree = root.join("Snapshots/Huge Synth/Bank00/P000.nksn");
        let names = ("Huge Synth".to_owned(), String::new());
        assert_eq!(base(&snap_in_tree, &names, &[]).unwrap(), target_nki);

        // Also test a snapshot outside `Snapshots/` whose ancestor scan walks `root`.
        let custom_dir = root.join("A_Custom");
        std::fs::create_dir_all(&custom_dir).unwrap();
        let snap_outside = custom_dir.join("User.nksn");
        std::fs::write(&snap_outside, b"").unwrap();
        assert_eq!(base(&snap_outside, &names, &[]).unwrap(), target_nki);

        std::fs::remove_dir_all(&root).unwrap();
    }
}
