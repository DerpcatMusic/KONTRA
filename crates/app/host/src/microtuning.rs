//! Host loader for Master Editor Microtuning / Scala (`.scl` and `.kbm`) files.
//!
//! Parses `.scl` and optional `.kbm` files off the audio thread, compiles them
//! into a zero-allocation [`kontra_engine::MicrotuningTable`], and installs the
//! table onto an [`kontra_engine::Engine`].

use std::fmt;
use std::path::Path;

use kontra_engine::{Engine, MicrotuningTable, ScalaError};

/// Errors returned when loading Scala microtuning files from disk or text.
#[derive(Debug)]
pub enum MicrotuningLoadError {
    Io(std::io::Error),
    Scala(ScalaError),
}

impl fmt::Display for MicrotuningLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error reading Scala microtuning file: {e}"),
            Self::Scala(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for MicrotuningLoadError {}

impl From<std::io::Error> for MicrotuningLoadError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<ScalaError> for MicrotuningLoadError {
    fn from(e: ScalaError) -> Self {
        Self::Scala(e)
    }
}

/// Parses `.scl` and optional `.kbm` text into a compiled [`MicrotuningTable`].
pub fn load_scala_str(
    scl_text: &str,
    kbm_text: Option<&str>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    Ok(MicrotuningTable::from_scala(scl_text, kbm_text)?)
}

/// Loads `.scl` and optional `.kbm` files from disk and compiles them into a [`MicrotuningTable`].
pub fn load_scala_files(
    scl_path: &Path,
    kbm_path: Option<&Path>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    let scl_text = std::fs::read_to_string(scl_path)?;
    let kbm_text = match kbm_path {
        Some(p) => Some(std::fs::read_to_string(p)?),
        None => None,
    };
    load_scala_str(&scl_text, kbm_text.as_deref())
}

/// Compiles and installs Scala `.scl` + optional `.kbm` text onto `engine`.
pub fn install_scala_on_engine(
    engine: &mut Engine,
    scl_text: &str,
    kbm_text: Option<&str>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    let table = load_scala_str(scl_text, kbm_text)?;
    engine.set_microtuning(table);
    Ok(table)
}

/// Loads Scala `.scl` + optional `.kbm` files from disk and installs them onto `engine`.
pub fn install_scala_files_on_engine(
    engine: &mut Engine,
    scl_path: &Path,
    kbm_path: Option<&Path>,
) -> Result<MicrotuningTable, MicrotuningLoadError> {
    let table = load_scala_files(scl_path, kbm_path)?;
    engine.set_microtuning(table);
    Ok(table)
}

/// Resets `engine` microtuning back to standard 12-TET (A4 = 440 Hz).
pub fn clear_microtuning_on_engine(engine: &mut Engine) {
    engine.clear_microtuning();
}

/// Native metadata is not part of the playback IR. Recover the manifest on
/// the loader thread, reading only the requested entries of a packed preset.
pub(crate) fn preset_table(
    source: Option<&Path>,
) -> Result<Option<MicrotuningTable>, kontra_format::FormatError> {
    use kontra_format::FormatError;
    use kontra_format_native as native;
    use std::io::{BufRead, Read};

    let Some(path) = source else { return Ok(None) };
    let folder = native::is_kontra_folder(path);
    if !folder
        && !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("kontra"))
    {
        return Ok(None);
    }
    let io = |e| FormatError::io(path, e);
    let invalid = |e: &dyn fmt::Display| FormatError::malformed(path, "tuning", e.to_string());
    let manifest = |bytes: &[u8]| native::decode_bytes(bytes).map_err(|e| invalid(&e));
    let mut bundle = None;
    let (base, tuning) = if folder {
        let spec = manifest(&std::fs::read(path.join("instrument.toml")).map_err(io)?)?;
        (path, spec.metadata.and_then(|m| m.tuning))
    } else {
        let mut file = std::io::BufReader::new(std::fs::File::open(path).map_err(io)?);
        let tuning = if file
            .fill_buf()
            .map_err(io)?
            .starts_with(native::BUNDLE_MAGIC)
        {
            let reader = native::BundleReader::open(path).map_err(|e| invalid(&e))?;
            let tuning = reader
                .manifest()
                .metadata
                .as_ref()
                .and_then(|m| m.tuning.clone());
            bundle = Some(reader);
            tuning
        } else {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(io)?;
            let spec = manifest(&bytes)?;
            spec.metadata.and_then(|m| m.tuning)
        };
        (path.parent().unwrap_or(Path::new("")), tuning)
    };
    let Some(t) = tuning else { return Ok(None) };
    let mut text = |inline: Option<String>, file: Option<String>| -> Result<_, FormatError> {
        if let Some(inline) = inline {
            return Ok(Some(inline));
        }
        let Some(file) = file.filter(|p| !p.is_empty()) else {
            return Ok(None);
        };
        Ok(Some(if let Some(reader) = &mut bundle {
            String::from_utf8(reader.read_entry(&file).map_err(|e| invalid(&e))?)
                .map_err(|e| invalid(&e))?
        } else {
            let file = file.replace('\\', "/");
            if folder
                && Path::new(&file).components().any(|c| {
                    !matches!(
                        c,
                        std::path::Component::Normal(_) | std::path::Component::CurDir
                    )
                })
            {
                return Err(invalid(
                    &"expected a relative tuning path inside the preset folder",
                ));
            }
            let path = base.join(file);
            std::fs::read_to_string(&path).map_err(|e| FormatError::io(path, e))?
        }))
    };
    let scl = text(t.scl_inline, t.scl_path)?;
    let kbm = text(t.kbm_inline, t.kbm_path)?;
    if t.root_key.is_none() && t.reference_hz.is_none() && kbm.is_none() && scl.is_none() {
        return Ok(None);
    }
    if t.root_key.is_none()
        && t.reference_hz.is_none()
        && let Some(scl) = &scl
    {
        return Ok(Some(
            load_scala_str(scl, kbm.as_deref()).map_err(|e| invalid(&e))?,
        ));
    }
    let scale = scl
        .as_deref()
        .map(kontra_engine::ScalaScale::parse)
        .transpose()
        .map_err(|e| invalid(&e))?
        .unwrap_or_else(|| kontra_engine::ScalaScale::equal_temperament(12));
    let mut map = kbm
        .as_deref()
        .map(kontra_engine::ScalaMapping::parse)
        .transpose()
        .map_err(|e| invalid(&e))?
        .unwrap_or_default();
    if let Some(key) = t.root_key {
        if key > 127 {
            return Err(invalid(&"invalid tuning root key"));
        }
        map.middle_note = key;
        if t.reference_hz.is_some() {
            map.reference_note = key;
        }
    }
    if let Some(hz) = t.reference_hz {
        if !hz.is_finite() || hz <= 0.0 {
            return Err(invalid(&"invalid reference frequency"));
        }
        map.reference_freq_hz = hz;
    }
    Ok(Some(MicrotuningTable::compile(&scale, Some(&map))))
}

#[cfg(test)]
mod tests {
    use crate::rack::{Event, Rack, Store, StoreConfig};

    #[test]
    fn native_scala_folder_and_bundle_resolve_tuning_assets() {
        let dir = std::env::temp_dir().join(format!("scala-{}.kontra.d", std::process::id()));
        let packed = dir.with_extension("packed.kontra");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("instrument.toml"),
            r#"version = 2
[metadata.tuning]
scl_path = "fifths.scl"
root_key = 60
reference_hz = 220.0
"#,
        )
        .unwrap();
        let scale = dir.join("fifths.scl");
        std::fs::write(&scale, "Fifths\n2\n3/2\n2/1\n").unwrap();
        let folder = super::preset_table(Some(&dir)).unwrap().unwrap();
        kontra_format_native::pack_folder_to_bundle(&dir, &packed).unwrap();
        std::fs::remove_file(scale).unwrap();
        assert!(super::preset_table(Some(&dir)).is_err());
        std::fs::remove_dir_all(dir).unwrap();
        let bundle = super::preset_table(Some(&packed)).unwrap().unwrap();
        std::fs::remove_file(packed).unwrap();
        assert!((folder.frequency_hz(61) - 330.0).abs() < 0.001);
        assert_eq!(folder.cent_offsets, bundle.cent_offsets);
    }

    #[test]
    fn native_scala_preset_pitches_rendered_notes() {
        let path = std::env::temp_dir().join(format!("scala-{}.kontra", std::process::id()));
        // One key above A4 is a perfect fifth in this two-degree scale.
        std::fs::write(
            &path,
            r#"version = 2
[metadata.tuning]
scl_inline = "Fifths\n2\n3/2\n2/1\n"
kbm_inline = "0\n0\n127\n69\n69\n440.0\n0\n"
[[groups]]
name = "Tone"
[groups.generator]
kind = "oscillator"
wave = "sine"
[[groups.zones]]
keys = [0, 127]
"#,
        )
        .unwrap();
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48000, store, 128);
        rack.load(0, &path).unwrap();
        std::fs::remove_file(path).unwrap();
        audio.process(
            128,
            &[(
                0,
                Event::NoteOn {
                    note: crate::rack::HostNote {
                        port: 0,
                        channel: 0,
                        key: 70,
                        id: -1,
                        clap: false,
                    },
                    velocity: 1.0,
                    tune: 0.0,
                },
            )],
        );
        let mut last = 0.0;
        let mut crossings = 0;
        for _ in 0..75 {
            audio.process(128, &[]);
            for &[left, _] in audio.output(0, 128) {
                crossings += i32::from(last <= 0.0 && left > 0.0);
                last = left;
            }
        }
        assert!(
            (131..=133).contains(&crossings),
            "{crossings} cycles in 200 ms"
        );
    }

    #[test]
    fn root_key_without_reference_hz_preserves_a440_reference() {
        let dir = std::env::temp_dir().join(format!("scala-root-{}.kontra.d", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("instrument.toml"),
            r#"version = 2
[metadata.tuning]
scl_path = "et12.scl"
root_key = 60
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("et12.scl"),
            "12-TET\n12\n100.0\n200.0\n300.0\n400.0\n500.0\n600.0\n700.0\n800.0\n900.0\n1000.0\n1100.0\n2/1\n",
        )
        .unwrap();
        let table = super::preset_table(Some(&dir)).unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            (table.frequency_hz(69) - 440.0).abs() < 0.01,
            "A4 must remain 440 Hz, got {}",
            table.frequency_hz(69)
        );
        assert!(
            (table.frequency_hz(60) - 261.6256).abs() < 0.05,
            "C4 must not be pulled up to 440 Hz, got {} Hz",
            table.frequency_hz(60)
        );
    }
}
