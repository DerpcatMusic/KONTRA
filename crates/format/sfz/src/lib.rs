//! SFZ instruments (sfzformat.com) read into the instrument model
//! (06-FORMATS.md). Sample files are opened for their header only; what SFZ
//! says that the IR cannot carry is an [`ir::Diagnostic`].

mod laws;
mod mods;
mod parse;
mod translate;

use std::fmt::Display;
use std::path::{Path, PathBuf};

use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, ProtectionStatus, ScanEntry,
    ScanSink, scan_dir,
};
use kontra_ir as ir;

/// SFZ format implementation for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Sfz;

impl Sfz {
    pub const ID: FormatId = FormatId::Sfz;
}

/// Why an instrument could not be read at all.
#[derive(Debug, thiserror::Error)]
#[error("{}: {what}: {reason}", path.display())]
pub struct Error {
    pub path: PathBuf,
    pub what: &'static str,
    pub reason: String,
}

impl Error {
    fn new(path: &Path, what: &'static str, reason: impl Display) -> Self {
        Self {
            path: path.to_path_buf(),
            what,
            reason: reason.to_string(),
        }
    }
}

/// Reads the SFZ file at `path`; the instrument is named after the file.
///
/// # Errors
/// When the file cannot be read. A sample that is missing or unreadable is a
/// diagnostic, not an error.
pub fn load(path: &Path) -> Result<ir::Instrument, Error> {
    load_with_error(path, |err| Error::new(path, "read", err))
}

fn load_with_error<E>(
    path: &Path,
    map_io: impl FnOnce(std::io::Error) -> E,
) -> Result<ir::Instrument, E> {
    let text = parse::read(path).map_err(map_io)?;
    let base = path.parent().unwrap_or(Path::new("."));
    let mut instrument = parse(&text, base);
    instrument.name = path
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    instrument.source_path = Some(path.to_path_buf());
    Ok(instrument)
}

/// A `<control>` CC declaration (`label_ccN` / `set_ccN` / `set_hdccN`).
#[derive(Clone, Debug, PartialEq)]
pub struct ControlSpec {
    pub cc: u8,
    pub label: String,
    /// Initial MIDI CC value in `0.0..=127.0`.
    pub initial: f64,
}

/// Reads SFZ `text`; sample paths resolve from `base_dir`.
pub fn parse(text: &str, base_dir: &Path) -> ir::Instrument {
    translate::instrument(&parse::document(text, base_dir), base_dir)
}

/// Extracts `<control>` CC controls (`label_ccN`, `set_ccN`, `set_hdccN`) from SFZ `text`.
#[must_use]
pub fn parse_controls(text: &str, base_dir: &Path) -> Vec<ControlSpec> {
    translate::controls(&parse::document(text, base_dir))
}

/// Reads an SFZ file from disk and extracts its `<control>` CC controls.
///
/// # Errors
/// Returns [`Error`] if the file cannot be read.
pub fn load_controls(path: &Path) -> Result<Vec<ControlSpec>, Error> {
    let text = parse::read(path).map_err(|err| Error::new(path, "read", err))?;
    let base = path.parent().unwrap_or(Path::new("."));
    Ok(parse_controls(&text, base))
}

/// Returns `true` if `path` has the `.sfz` extension.
#[must_use]
pub fn is_sfz(path: &Path) -> bool {
    is_sfz_extension(path)
}

fn is_sfz_extension(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("sfz"))
}

fn has_sfz_header(head: &[u8], with_ext: bool) -> bool {
    let lower = kontra_format::head_text(head).to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    // Without the extension, the first token past `//` comments must be SFZ
    // structure, so a tag quoted in another format's text is not a header.
    let mut start = lower.trim_start();
    while let Some(comment) = start.strip_prefix("//") {
        start = comment
            .split_once('\n')
            .map_or("", |(_, rest)| rest)
            .trim_start();
    }
    let structural = with_ext
        || ["<", "#include", "#define"]
            .iter()
            .any(|t| start.starts_with(t));
    let strong = ["<region>", "<control>", "<global>", "<master>"]
        .iter()
        .any(|tag| lower.contains(tag));
    if structural && strong {
        return true;
    }
    with_ext
        && ["<group>", "sample=", "#include", "#define", "//"]
            .iter()
            .any(|tok| lower.contains(tok))
}

impl Format for Sfz {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        let ext = is_sfz_extension(path);
        let header = has_sfz_header(head, ext);
        match (ext, header) {
            (true, true) => Confidence::Exact,
            (false, true) => Confidence::Header,
            (true, false) => Confidence::Extension,
            (false, false) => Confidence::None,
        }
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        scan_dir(root, out, |path, sink| {
            if is_sfz_extension(path) {
                let name = path
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                sink.entry(ScanEntry {
                    format: Self::ID,
                    path: path.to_path_buf(),
                    name,
                    protection: ProtectionStatus::Open,
                });
            }
        })
    }

    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        let path = entry.full_path();
        let inst = load_with_error(&path, |err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                FormatError::not_found(&path, err.to_string())
            } else {
                FormatError::io(&path, err)
            }
        })?;
        cx.diag.record_diagnostics(&inst.diagnostics);
        Ok(inst)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use kontra_format::{LoadOptions, Notes, Registry, ScanCollector};

    #[test]
    fn sfz_format_sniffs_scans_and_loads_via_registry() {
        let mut reg = Registry::new();
        reg.register(Sfz);

        let (fmt, conf) = reg
            .sniff(Path::new("Patch.sfz"), b"<region> sample=a.wav")
            .unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Sfz, Confidence::Exact));
        let (fmt, conf) = reg
            .sniff(Path::new("Patch.txt"), b"<region> sample=a.wav")
            .unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Sfz, Confidence::Header));
        let (fmt, conf) = reg.sniff(Path::new("Patch.sfz"), b"").unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Sfz, Confidence::Extension));
        assert!(reg.sniff(Path::new("Other.txt"), b"hello").is_none());
        // A quoted tag in another format's text is not a header.
        assert!(
            reg.sniff(Path::new("p.kontra"), b"name = \"<region>\"\nversion = 1")
                .is_none()
        );
        let (_, conf) = reg
            .sniff(
                Path::new("Patch.txt"),
                b"// piano\n<control>\n<region> sample=a.wav",
            )
            .unwrap();
        assert_eq!(conf, Confidence::Header);
        // A read that cuts a character short keeps the text before it.
        let mut cut = b"<region> sample=a.wav".to_vec();
        cut.extend_from_slice(&"\u{e9}".as_bytes()[..1]);
        let (_, conf) = reg.sniff(Path::new("Patch.txt"), &cut).unwrap();
        assert_eq!(conf, Confidence::Header);

        let root = std::env::temp_dir().join(format!("kontra-sfz-fmt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let mut collector = ScanCollector::default();
        let err = reg
            .scan(&root.join("nonexistent"), &mut collector)
            .unwrap_err();
        assert!(matches!(err, FormatError::NotFound { .. }));

        std::fs::create_dir_all(root.join("Samples")).unwrap();
        let patch = root.join("Lead.sfz");
        std::fs::write(&patch, "<region> sample=missing.wav key=60\n").unwrap();
        std::fs::write(root.join("Samples/ignored.sfz"), "<region> sample=a.wav\n").unwrap();

        reg.scan(&root, &mut collector).unwrap();
        assert_eq!(collector.entries.len(), 1);
        assert_eq!(collector.entries[0].path, patch);
        assert_eq!(collector.entries[0].format, FormatId::Sfz);

        let mut notes = Notes::default();
        let opts = LoadOptions::default();
        let mut cx = LoadCx::new(&mut notes, &opts);
        let inst = reg.load(&patch, &mut cx).unwrap();
        assert_eq!(inst.name, "Lead");
        let diags = notes.finish();
        assert!(
            diags.iter().any(|d| d.feature == "samples not found"),
            "missing sample diagnostic should be forwarded to cx.diag: {diags:?}"
        );

        let mut notes = Notes::default();
        let mut cx = LoadCx::new(&mut notes, &opts);
        let missing_err = reg.load(&root.join("missing.sfz"), &mut cx).unwrap_err();
        assert!(matches!(missing_err, FormatError::NotFound { .. }));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn parses_sfz_control_labels_and_initial_values_without_unmapped_notes() {
        let text = "\
<control>
label_cc1=Dynamics
set_cc1=90
label_cc74=Brightness
set_hdcc74=0.5
set_cc11=100
<region> sample=a.wav key=60
";
        let controls = parse_controls(text, Path::new("."));
        assert_eq!(controls.len(), 3);
        assert_eq!(controls[0].cc, 1);
        assert_eq!(controls[0].label, "Dynamics");
        assert!((controls[0].initial - 90.0).abs() < 1e-6);
        assert_eq!(controls[1].cc, 11);
        assert_eq!(controls[1].label, "CC 11");
        assert!((controls[1].initial - 100.0).abs() < 1e-6);
        assert_eq!(controls[2].cc, 74);
        assert_eq!(controls[2].label, "Brightness");
        assert!((controls[2].initial - 63.5).abs() < 1e-6);

        let inst = parse(text, Path::new("."));
        assert!(
            !inst
                .diagnostics
                .iter()
                .any(|d| d.feature.contains("label_cc")
                    || d.feature.contains("set_cc")
                    || d.feature.contains("set_hdcc")),
            "control CC opcodes must not produce unmapped diagnostics: {:?}",
            inst.diagnostics
        );
    }
}
