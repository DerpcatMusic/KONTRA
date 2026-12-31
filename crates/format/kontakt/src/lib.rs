//! Kontakt instruments (.nki, NKS/NIS, monoliths) read into the instrument
//! model (06-FORMATS.md). Sample files are located here and decoded by the
//! store; everything this cannot carry over is an [`ir::Diagnostic`].

use kontra_kontakt_effects::amps::{ac_box, bass_pro, hot_solo, jump, twang, van51};
use kontra_kontakt_effects::{
    amps, bite, cabinet, cat, choral, core_cell, cry_wah, delays, dstortion, dynamics, dyx,
    ep_preamps, flair, freak, fuzz, kolor, legacy_reverb, mangling, phasis, plate_reverb, psyche,
    reverb_delight, ringmod, rotator, skreamer, skreamer_deluxe, stereo_tune, supergt,
    surround_panner, tape, twin_delay, vibrato,
};

mod access;
mod aet;
#[cfg(test)]
mod audit;
mod clocked;
mod container;
mod drive;
mod effects;
mod engine_pars;
mod external;
mod ignored;
mod impulse;
mod laws;
mod legacy_xml;
mod links;
mod modulation;
mod multi;
mod ncw_codec;
pub use multi::{
    Multi, OutputStrip, Slot, is_multi, load as multi_load, scripts as multi_scripts,
    scripts_with_diagnostics as multi_scripts_with_diagnostics, slots as multi,
};
pub use ncw_codec::register_codecs;
#[cfg(test)]
mod fit;
mod held;
mod provenance;
mod raum;
mod readouts;
mod replika;
mod resources;
mod reverb;
mod samples;
mod script_knobs;
pub mod session;
mod snapshot;
pub use snapshot::{
    Base as SnapshotBase, Preset, load_onto as load_snapshot_onto, open_base as open_snapshot_base,
    preset, save as save_snapshot,
};
mod solid_knobs;
mod source_pars;
mod timed;
mod translate;
mod versatile;
mod wavetable;
mod wowflutter;

pub use container::chunks;
pub use engine_pars::{accepts, engine_pars, held, lfo_units, owner};
pub use modulation::target_route;
/// No resource a script loads, or array file it names, is larger (bytes).
pub use resources::LIMIT as RESOURCE_LIMIT;
pub use resources::Resources;
pub use reverb::{reverb, reverb_laws, reverb_networks};
pub use samples::{search_roots, set_search_roots};
pub use script_knobs::slot_types;
pub use wavetable::{mod_kinds, warp_modes};

use std::collections::BTreeSet;
use std::fmt::Display;
use std::path::{Path, PathBuf};

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, ProtectionStatus, ScanEntry,
    ScanSink,
};
use kontra_ir as ir;

/// Kontakt format implementation for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Kontakt;

impl Kontakt {
    pub const ID: FormatId = FormatId::Kontakt;
}

/// Why an instrument could not be read at all.
#[derive(Debug, thiserror::Error)]
#[error("{}: {what}: {reason}", path.display())]
pub struct Error {
    pub path: PathBuf,
    pub what: &'static str,
    pub reason: String,
    pub protection: ProtectionStatus,
}

impl Error {
    fn new(path: &Path, what: &'static str, reason: impl Display) -> Self {
        Self {
            path: path.to_path_buf(),
            what,
            reason: reason.to_string(),
            protection: ProtectionStatus::Open,
        }
    }

    fn protected(path: &Path, what: &'static str, status: ProtectionStatus) -> Self {
        let reason = status.to_string();
        Self {
            path: path.to_path_buf(),
            what,
            reason,
            protection: status,
        }
    }

    /// Returns the structured [`ProtectionStatus`] when this failure was caused
    /// by DRM / missing Native Access library keys.
    #[must_use]
    pub const fn protection(&self) -> Option<&ProtectionStatus> {
        if self.protection.is_protected() {
            Some(&self.protection)
        } else {
            None
        }
    }
}

impl From<Error> for FormatError {
    fn from(err: Error) -> Self {
        if err.protection.is_protected() {
            return Self::protected(err.path, err.protection);
        }
        match err.what {
            "open" => Self::io(err.path, std::io::Error::other(err.reason)),
            "base instrument" => Self::not_found(err.path, err.reason),
            _ if err.reason.contains("legacy XML") => Self::unsupported(err.path, err.reason),
            _ => Self::malformed(err.path, err.what, err.reason),
        }
    }
}

/// Inspects whether the Kontakt preset at `path` is open or requires unavailable
/// Native Access encryption keys, without running a full translation.
///
/// # Errors
/// When `path` cannot be opened or is not a recognized Kontakt container.
pub fn inspect_protection(path: &Path) -> Result<ProtectionStatus, Error> {
    container::inspect_protection(path)
}

/// Whether the preset at `path` is encrypted, from its container alone: no
/// access data is looked up and nothing is decrypted.
///
/// # Errors
/// When `path` cannot be opened or is not a recognized Kontakt container.
pub fn encrypted(path: &Path) -> Result<bool, Error> {
    container::encrypted(path)
}

/// Reads the instrument at `path`; a snapshot (.nksn) is its base
/// instrument with the snapshot's saved script values.
///
/// # Errors
/// When the file is not a Kontakt instrument this can read; a sample that
/// is missing or unreadable is a diagnostic, not an error.
pub fn load(path: &Path) -> Result<ir::Instrument, Error> {
    load_known(path, &[])
}

/// A preset file's chunk stream, decompressed and decrypted, and whether it
/// was encrypted: what [`load_chunks`] takes back, so a test can damage the
/// stream inside its compression.
///
/// # Errors
/// As [`load`].
pub fn decode(path: &Path) -> Result<(Vec<u8>, Option<bool>), Error> {
    container::decoded(path).map(|(bytes, _, encrypted)| (bytes, encrypted))
}

/// The instrument of a chunk stream [`decode`] gave (damaged or not), its
/// samples resolving beside `path`.
///
/// # Errors
/// As [`load`].
pub fn load_chunks(
    path: &Path,
    bytes: Vec<u8>,
    encrypted: Option<bool>,
) -> Result<ir::Instrument, Error> {
    container::from_bytes(path, bytes, encrypted)
}

/// As [`load`], resolving a snapshot's base against `known` when needed.
pub fn load_known(path: &Path, known: &[std::path::PathBuf]) -> Result<ir::Instrument, Error> {
    register_codecs();
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
    {
        return snapshot::load(path, known);
    }
    let opened = kontra_format::timing::measure(kontra_format::timing::Stage::Read, || {
        container::opened_or_xml(path)
    })?;
    kontra_format::timing::measure(kontra_format::timing::Stage::Translate, || match opened {
        container::OpenedPreset::Chunks(chunks, monolith, encrypted, container_notes) => {
            let mut out = instrument_of(path, &chunks, monolith, encrypted)?;
            out.diagnostics.extend(container_notes);
            Ok(out)
        }
        container::OpenedPreset::Xml(preset, why, monolith, container_notes) => {
            let mut out = translate_xml_preset(path, preset, why, monolith)?;
            out.diagnostics.extend(container_notes);
            Ok(out)
        }
    })
}

/// Translates a parsed Kontakt 1–4.1 XML preset (`<K2_Program>` / `<Program>` /
/// first program of `<K2_Bank>` or `<K2_Multi>`) into [`ir::Instrument`].
fn translate_xml_preset(
    path: &Path,
    preset: ni_file::kontakt::schemas::XmlPreset,
    why: Option<String>,
    monolith: Option<container::Monolith>,
) -> Result<ir::Instrument, Error> {
    let Some(program) = preset.programs.into_iter().next() else {
        return Err(Error::new(
            path,
            "XML preset",
            "Kontakt XML preset contains no program",
        ));
    };
    let name = if !program.name.is_empty() {
        program.name
    } else if !preset.name.is_empty() {
        preset.name
    } else {
        path.file_stem().map_or_else(
            || "Kontakt XML".into(),
            |s| s.to_string_lossy().into_owned(),
        )
    };
    let mut resolver =
        samples::Resolver::new(path, monolith).map_err(|e| Error::new(path, "XML samples", e))?;
    let mut diagnostics = Vec::new();
    if let Some(why) = why {
        diagnostics.push(ir::Diagnostic {
            impact: ir::Impact::Audible,
            feature: "xml_zone_map_only".into(),
            detail: format!("Only the zone map and group levels are read: {why}"),
        });
    }
    let mut groups: Vec<ir::Group> = program
        .groups
        .into_iter()
        .map(|g| {
            let mut group = ir::Group {
                name: if g.name.is_empty() {
                    "Group 1".into()
                } else {
                    g.name
                },
                ..ir::Group::DEFAULT
            };
            if let Some(v) = g.volume
                && v.is_finite()
                && v > 0.0
            {
                group.volume_db = 20.0 * v.log10();
            }
            if let Some(p) = g.pan
                && p.is_finite()
            {
                group.pan = p.clamp(-1.0, 1.0);
            }
            if let Some(t) = g.tune
                && t.is_finite()
            {
                group.tune = f64::from(t);
            }
            group
        })
        .collect();
    if groups.is_empty() {
        groups.push(ir::Group {
            name: "Group 1".into(),
            ..ir::Group::DEFAULT
        });
    }
    let mut samples_out = Vec::new();
    for (zone_idx, z) in program.zones.into_iter().enumerate() {
        let group_idx = z.group_index.filter(|&idx| idx < groups.len()).unwrap_or(0);
        let sample_idx = samples_out.len();
        let sample = match resolver.resolve(&z.sample_file) {
            Ok(Some(loc)) => ir::Sample {
                name: z.sample_file.clone(),
                file: loc.file,
                offset: loc.offset,
                len: loc.size,
                channels: 2,
                frames: 0,
                rate: 44_100,
                keystream: loc.keystream,
                raw: None,
            },
            Ok(None) => {
                diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Audible,
                    feature: "xml_missing_sample".into(),
                    detail: format!("XML zone sample not found: {}", z.sample_file),
                });
                ir::Sample {
                    name: z.sample_file.clone(),
                    file: path
                        .parent()
                        .unwrap_or_else(|| Path::new("."))
                        .join(&z.sample_file),
                    offset: 0,
                    len: None,
                    channels: 2,
                    frames: 0,
                    rate: 44_100,
                    keystream: None,
                    raw: None,
                }
            }
            Err(err) => {
                diagnostics.push(ir::Diagnostic {
                    impact: ir::Impact::Audible,
                    feature: "xml_sample_error".into(),
                    detail: format!("XML zone sample error ({}): {err}", z.sample_file),
                });
                ir::Sample {
                    name: z.sample_file.clone(),
                    file: PathBuf::from(&z.sample_file),
                    offset: 0,
                    len: None,
                    channels: 2,
                    frames: 0,
                    rate: 44_100,
                    keystream: None,
                    raw: None,
                }
            }
        };
        samples_out.push(sample);
        let root = z.root_key.unwrap_or(60).min(127);
        let low_key = z.low_key.unwrap_or(0).min(127);
        let high_key = z.high_key.unwrap_or(127).min(127).max(low_key);
        let low_vel = z.low_vel.unwrap_or(1).clamp(1, 127);
        let high_vel = z.high_vel.unwrap_or(127).clamp(low_vel, 127);
        let volume_db = z
            .volume
            .filter(|v| v.is_finite() && *v > 0.0)
            .map_or(0.0, |v| 20.0 * v.log10());
        let pan = z
            .pan
            .filter(|p| p.is_finite())
            .map_or(0.0, |p| p.clamp(-1.0, 1.0));
        let tune = z.tune.filter(|t| t.is_finite()).map_or(0.0, f64::from);
        let zone = ir::Zone {
            id: zone_idx as u32,
            sample: sample_idx,
            keys: low_key..=high_key,
            velocities: low_vel..=high_vel,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root,
            tune,
            volume_db,
            pan,
            start: 0,
            end: 0,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };
        if let Some(g) = groups.get_mut(group_idx) {
            g.zones.push(zone);
        }
    }
    Ok(ir::Instrument {
        name,
        source_path: Some(path.to_path_buf()),
        samples: samples_out,
        groups,
        diagnostics,
        ..ir::Instrument::DEFAULT
    })
}

/// The instrument of a chunk stream: its program, or for a multi (`.nkm`)
/// or instrument bank (`.nkb`) the one [`multi`] picks where a single
/// instrument is asked for, the rest named in its diagnostics.
pub(crate) fn instrument_of(
    path: &Path,
    chunks: &ni_file::kontakt::KontaktChunks,
    monolith: Option<container::Monolith>,
    encrypted: Option<bool>,
) -> Result<ir::Instrument, Error> {
    if multi::is_multi_stream(chunks) {
        return multi::instrument(path, chunks, monolith, encrypted);
    }
    translate::instrument(path, chunks, monolith, &[], encrypted, None)
}

fn is_kontakt_extension(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["nki", "nkm", "nksn", "nkb"]
            .iter()
            .any(|ext| e.eq_ignore_ascii_case(ext))
    })
}

fn has_kontakt_magic(head: &[u8]) -> bool {
    if head.get(12..16) == Some(b"hsin") {
        return true;
    }
    let Some(magic_bytes) = head.get(..4).and_then(|s| <[u8; 4]>::try_from(s).ok()) else {
        return false;
    };
    let magic = u32::from_le_bytes(magic_bytes);
    matches!(
        magic,
        0x5EE5_6EB3
            | 0xB36E_E55E
            | 0x1290_A87F
            | 0x7FA8_9012
            | 0x5343_8710
            | 0x1087_4353
            | 0xAB85_EF01
            | 0x01EF_85AB
            | 0x74B5_A69B
            | 0x9BA6_B574
            | 0x5AE5_D6A4
            | 0xA4D6_E55A
            | 0x2F5C_204E
            | 0x4E20_5C2F
    )
}

impl Format for Kontakt {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        let ext = is_kontakt_extension(path);
        let magic = has_kontakt_magic(head);
        match (ext, magic) {
            (true, true) => Confidence::Exact,
            (false, true) => Confidence::Header,
            (true, false) => Confidence::Extension,
            (false, false) => Confidence::None,
        }
    }

    fn protection(&self, path: &Path) -> Result<ProtectionStatus, FormatError> {
        inspect_protection(path).map_err(FormatError::from)
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        if root.is_file() {
            if is_kontakt_extension(root) {
                emit_scan_file(root, out);
            }
            return Ok(());
        }
        let mut visited = BTreeSet::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let key = dir.canonicalize().unwrap_or_else(|_| dir.clone());
            if !visited.insert(key) {
                continue;
            }
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) => {
                    out.issue(&dir, e.to_string(), ProtectionStatus::Open);
                    continue;
                }
            };
            let mut paths = Vec::new();
            for entry in entries {
                match entry {
                    Ok(entry) => paths.push(entry.path()),
                    Err(e) => out.issue(&dir, e.to_string(), ProtectionStatus::Open),
                }
            }
            paths.sort();
            for path in paths {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default();
                if name.starts_with('.') {
                    continue;
                }
                let meta = match std::fs::metadata(&path) {
                    Ok(meta) => meta,
                    Err(e) => {
                        out.issue(&path, e.to_string(), ProtectionStatus::Open);
                        continue;
                    }
                };
                if meta.is_dir() {
                    if !matches!(
                        name.as_str(),
                        "samples" | "documentation" | "documents" | "docs" | "resources"
                    ) {
                        stack.push(path);
                    }
                } else if meta.is_file() && is_kontakt_extension(&path) {
                    emit_scan_file(&path, out);
                }
            }
        }
        Ok(())
    }

    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        let path = entry.full_path();
        load_known(&path, &cx.options.known_instruments).map_err(FormatError::from)
    }
}

fn emit_scan_file(path: &Path, out: &mut dyn ScanSink) {
    let name = path
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    // Follow file symlinks so `.nicnt` lookup walks the real library's ancestors.
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    match inspect_protection(&resolved) {
        Ok(protection) => out.entry(ScanEntry {
            format: FormatId::Kontakt,
            path: path.to_path_buf(),
            name,
            protection,
        }),
        Err(err) => out.issue(path, err.to_string(), err.protection),
    }
}

#[cfg(test)]
mod xml_tests {
    use super::*;

    #[test]
    fn an_instrument_read_only_for_its_zones_says_what_stopped_it() {
        let xml = br#"<?xml version="1.0"?>
<K2_Program name="Old"><Groups><Group name="A"/></Groups></K2_Program>"#;
        let load = |why: Option<&str>| {
            let preset = ni_file::kontakt::schemas::XMLDocument::from_bytes(xml)
                .parse_preset()
                .unwrap();
            let why = why.map(str::to_owned);
            translate_xml_preset(Path::new("Old.nki"), preset, why, None).unwrap()
        };
        assert!(load(None).diagnostics.is_empty());
        let told = load(Some("<Strange> is not read")).diagnostics;
        assert_eq!(told.len(), 1);
        assert!(told[0].detail.contains("<Strange> is not read"));
    }

    #[test]
    fn legacy_xml_nki_parses_k2_program_groups_and_zones() {
        let dir = std::env::temp_dir().join(format!("kontra-xml-nki-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Samples")).unwrap();
        let wav = dir.join("Samples/Pad_C3.wav");
        std::fs::write(&wav, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();

        let xml_body = br#"<?xml version="1.0" encoding="ISO-8859-1"?>
<K2_Program name="Legacy K2 Pad">
  <Groups>
    <Group name="Strings">
      <Value name="volume" value="0.5"/>
      <Value name="pan" value="-0.25"/>
      <Value name="tune" value="2.0"/>
    </Group>
  </Groups>
  <Zones>
    <Zone groupIdx="0">
      <Sample file="Samples/Pad_C3.wav"/>
      <Value name="rootKey" value="60"/>
      <Value name="lowKey" value="48"/>
      <Value name="highKey" value="72"/>
      <Value name="lowVelocity" value="10"/>
      <Value name="highVelocity" value="120"/>
    </Zone>
  </Zones>
</K2_Program>"#;

        let nki = dir.join("LegacyPad.nki");
        std::fs::write(&nki, xml_body).unwrap();
        let inst = load(&nki).expect("K1-4.1 XML .nki must load instead of hard-rejecting");
        assert_eq!(inst.name, "Legacy K2 Pad");
        assert_eq!(inst.groups.len(), 1);
        assert_eq!(inst.groups[0].name, "Strings");
        assert!((inst.groups[0].pan + 0.25).abs() < 1e-5);
        assert!((inst.groups[0].tune - 2.0).abs() < 1e-5);
        assert_eq!(inst.groups[0].zones.len(), 1);
        let z = &inst.groups[0].zones[0];
        assert_eq!(z.root, 60);
        assert_eq!(z.keys, 48..=72);
        assert_eq!(z.velocities, 10..=120);
        assert_eq!(inst.samples.len(), 1);
        assert_eq!(
            inst.samples[0].file.canonicalize().unwrap(),
            wav.canonicalize().unwrap()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sniff_recognizes_k2_to_k4_nkm_and_nkb_magics() {
        for (ext, magic) in [
            ("multi.nkm", 0xAB85_EF01u32),
            ("multi_be.nkm", 0x01EF_85ABu32),
            ("bank.nkb", 0x74B5_A69Bu32),
            ("bank_be.nkb", 0x9BA6_B574u32),
        ] {
            let head = magic.to_le_bytes();
            assert_eq!(
                Kontakt.sniff(Path::new(ext), &head),
                Confidence::Exact,
                "magic {magic:#010x} must sniff as Exact"
            );
            assert!(ni_file::nks::detect::NKSFileType::detect(magic).is_some());
        }
    }
}
