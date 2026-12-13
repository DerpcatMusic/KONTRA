//! Host loader and live session for Kontakt 8 Komplete UI (`.kscript` / JSON)
//! and `load_native_ui(...)` manifests.
//!
//! Resolves paths requested by KSP `load_komplete_ui` / `load_native_ui` from
//! in-memory resource containers or disk directories, compiles them into live
//! [`kontra_ui_model::Interface`] widget trees, and forwards user edits to
//! bound [`kontra_engine::Engine`] controls or MIDI CCs.

use std::fmt;
use std::path::{Component, Path};

use kontra_engine::{Engine, Event, Timed};
use kontra_face::{Face, KompleteUiError, build_komplete_ui};
use kontra_ui_model as ui;

/// Errors returned when resolving or loading a Komplete UI or Native UI request.
#[derive(Debug)]
pub enum KompleteUiLoadError {
    NoRequest,
    NotFound(String),
    Io(std::io::Error),
    Parse(KompleteUiError),
}

impl fmt::Display for KompleteUiLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRequest => write!(f, "engine has no active Komplete UI / Native UI request"),
            Self::NotFound(req) => write!(f, "UI manifest not found: {req}"),
            Self::Io(e) => write!(f, "I/O error reading UI manifest: {e}"),
            Self::Parse(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for KompleteUiLoadError {}

impl From<std::io::Error> for KompleteUiLoadError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<KompleteUiError> for KompleteUiLoadError {
    fn from(e: KompleteUiError) -> Self {
        Self::Parse(e)
    }
}

/// Resolved Native UI manifest produced in response to `load_native_ui(path)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeUiManifest {
    pub requested: String,
    pub resolved_path: String,
    pub source: String,
    pub modules: Vec<(String, String)>,
}

/// Live interactive Komplete UI session backed by a compiled [`kontra_ui_model::Interface`].
#[derive(Clone, Debug)]
pub struct KompleteUiSession {
    pub requested: String,
    pub resolved_path: String,
    pub script_slot: u8,
    pub tree: ui::Interface,
}

impl KompleteUiSession {
    /// Finds a widget by name (case-insensitive) and returns its reference.
    #[must_use]
    pub fn find_widget(&self, name: &str) -> Option<ui::WidgetRef> {
        self.tree
            .widgets
            .iter()
            .position(|w| w.name.eq_ignore_ascii_case(name))
            .map(ui::WidgetRef)
    }

    /// Applies an interactive user edit to widget `name`, updating the widget's
    /// live [`ui::Value`] and forwarding the edit to the bound [`Engine`] control
    /// or MIDI CC.
    ///
    /// Returns `true` when the widget was found and updated.
    pub fn apply_widget_value(&mut self, name: &str, value: f64, engine: &mut Engine) -> bool {
        let Some(wref) = self.find_widget(name) else {
            return false;
        };
        let Some(w) = self.tree.widgets.get_mut(wref.0) else {
            return false;
        };
        let clamped = match w.range() {
            Some(r) => value.clamp(r.min, r.max),
            None => value,
        };
        w.value = Some(match w.kind {
            ui::Kind::Button { .. } | ui::Kind::Switch | ui::Kind::Menu { .. } => {
                ui::Value::Integer(clamped.round() as i32)
            }
            _ => ui::Value::Real(clamped),
        });

        // Forward to the bound KSP control ID or MIDI CC on the live Engine.
        if let Some(cid) = w.source_id {
            engine.set_control(self.script_slot, cid, clamped.round() as i64);
        } else if let ui::Binding::Cc { cc } = w.binding {
            let norm = match w.range() {
                Some(r) if (r.max - r.min).abs() > f64::EPSILON => {
                    ((clamped - r.min) / (r.max - r.min)).clamp(0.0, 1.0)
                }
                _ => clamped.clamp(0.0, 1.0),
            };
            let cc_val = (norm * 127.0).round().clamp(0.0, 127.0) as u8;
            let ev = Event::midi1(0xB0, cc & 0x7F, cc_val);
            let mut scratch = [[0.0f32; 2]; 1];
            let at = engine.now();
            engine.process(&mut scratch, &[Timed { at, body: ev }]);
        }
        true
    }
}

/// Extracts `(name, control_id)` bindings from a KSP [`Face`] so Komplete UI
/// widgets can bind directly to live script UI controls.
#[must_use]
pub fn face_control_ids(face: &Face) -> Vec<(String, i32)> {
    face.control_ids()
}

/// Resolves and compiles the active `load_komplete_ui(...)` request recorded on
/// `engine`, searching `resources` first and then `search_dirs` on disk.
pub fn load_komplete_ui_request(
    engine: &Engine,
    script_slot: u8,
    control_ids: &[(String, i32)],
    resources: &[(String, Vec<u8>)],
    search_dirs: &[&Path],
) -> Result<KompleteUiSession, KompleteUiLoadError> {
    let requested = engine
        .komplete_ui_request()
        .ok_or(KompleteUiLoadError::NoRequest)?
        .to_owned();
    let (resolved_path, source) = resolve_text_resource(
        &requested,
        &["kscript", "json"],
        &["Resources/komplete_ui", "Resources/scripts", "komplete_ui"],
        resources,
        search_dirs,
    )?;
    let tree = build_komplete_ui(&source, script_slot, control_ids)?;
    Ok(KompleteUiSession {
        requested,
        resolved_path,
        script_slot,
        tree,
    })
}

/// Compiles a `.kscript` / JSON Komplete UI file directly from disk.
pub fn load_komplete_ui_file(
    path: &Path,
    script_slot: u8,
    control_ids: &[(String, i32)],
) -> Result<KompleteUiSession, KompleteUiLoadError> {
    let source = std::fs::read_to_string(path)?;
    let tree = build_komplete_ui(&source, script_slot, control_ids)?;
    let path_str = path.to_string_lossy().into_owned();
    Ok(KompleteUiSession {
        requested: path_str.clone(),
        resolved_path: path_str,
        script_slot,
        tree,
    })
}

/// Resolves the active `load_native_ui(...)` request recorded on `engine` from
/// in-memory `resources` or disk `search_dirs`.
pub fn load_native_ui_request(
    engine: &Engine,
    resources: &[(String, Vec<u8>)],
    search_dirs: &[&Path],
) -> Result<NativeUiManifest, KompleteUiLoadError> {
    let requested = engine
        .native_ui_request()
        .ok_or(KompleteUiLoadError::NoRequest)?
        .to_owned();
    let (resolved_path, source) = resolve_text_resource(
        &requested,
        &["lua", "kscript", "json"],
        &["native_ui", "Resources/native_ui", "Resources/scripts"],
        resources,
        search_dirs,
    )?;
    let modules = resources
        .iter()
        .filter_map(|(k, bytes)| {
            let norm = k.replace('\\', "/");
            let rel = norm
                .strip_prefix("native_ui/")
                .or_else(|| norm.strip_prefix("Resources/native_ui/"))?;
            Some((rel.to_owned(), String::from_utf8_lossy(bytes).into_owned()))
        })
        .collect();
    Ok(NativeUiManifest {
        requested,
        resolved_path,
        source,
        modules,
    })
}

fn resolve_text_resource(
    requested: &str,
    extensions: &[&str],
    prefixes: &[&str],
    resources: &[(String, Vec<u8>)],
    search_dirs: &[&Path],
) -> Result<(String, String), KompleteUiLoadError> {
    let norm_req = requested.trim().replace('\\', "/");
    if norm_req.is_empty() || norm_req.contains('\0') {
        return Err(KompleteUiLoadError::NotFound(requested.to_owned()));
    }
    if Path::new(&norm_req).components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return Err(KompleteUiLoadError::NotFound(requested.to_owned()));
    }
    let mut candidates = Vec::new();
    candidates.push(norm_req.clone());
    for ext in extensions {
        if !norm_req.ends_with(&format!(".{ext}")) {
            candidates.push(format!("{norm_req}.{ext}"));
        }
    }
    for prefix in prefixes {
        candidates.push(format!("{prefix}/{norm_req}"));
        for ext in extensions {
            if !norm_req.ends_with(&format!(".{ext}")) {
                candidates.push(format!("{prefix}/{norm_req}.{ext}"));
            }
        }
    }

    // 1. Check in-memory resource container entries (case-insensitive).
    for cand in &candidates {
        if let Some((path, bytes)) = resources
            .iter()
            .find(|(k, _)| k.replace('\\', "/").eq_ignore_ascii_case(cand))
        {
            return Ok((path.clone(), String::from_utf8_lossy(bytes).into_owned()));
        }
    }

    // 2. Check search directories on disk (strictly confined inside each canonical search dir).
    for dir in search_dirs {
        let Ok(canon_dir) = dir.canonicalize() else {
            continue;
        };
        for cand in &candidates {
            let full = dir.join(cand);
            let Ok(canon_full) = full.canonicalize() else {
                continue;
            };
            if canon_full.starts_with(&canon_dir) && canon_full.is_file() {
                let text = std::fs::read_to_string(&canon_full)?;
                return Ok((canon_full.to_string_lossy().into_owned(), text));
            }
        }
    }

    Err(KompleteUiLoadError::NotFound(requested.to_owned()))
}
