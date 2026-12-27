//! Host loader and live session for Kontakt 8 Komplete UI (`.kscript` / JSON)
//! and `load_native_ui(...)` manifests.
//!
//! Resolves paths requested by KSP `load_komplete_ui` / `load_native_ui` from
//! in-memory resource containers or disk directories, compiles them into live
//! [`kontra_ui_model::Interface`] widget trees, and forwards user edits to
//! bound [`kontra_engine::Engine`] controls or MIDI CCs.

use std::fmt;
use std::path::{Component, Path, PathBuf};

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
    NativeUi(String),
}

impl fmt::Display for KompleteUiLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRequest => write!(f, "engine has no active Komplete UI / Native UI request"),
            Self::NotFound(req) => write!(f, "UI manifest not found: {req}"),
            Self::Io(e) => write!(f, "I/O error reading UI manifest: {e}"),
            Self::Parse(e) => write!(f, "{e}"),
            Self::NativeUi(msg) => write!(f, "native UI error: {msg}"),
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

/// Collects candidate UI resource entries (`.kscript`, `.json`, `.nui`, `.lua`)
/// from an instrument's resource containers and nearby disk directories.
#[must_use]
pub fn collect_ui_resources(path: Option<&Path>) -> (Vec<(String, Vec<u8>)>, Vec<PathBuf>) {
    collect_ui_resources_preferring(path, None)
}

/// Like [`collect_ui_resources`], preferring `preferred_container` (e.g. a
/// `0x3d` `FileName` reference from the preset header) when multiple `.nkr`
/// resource containers sit beside the instrument.
#[must_use]
pub fn collect_ui_resources_preferring(
    path: Option<&Path>,
    preferred_container: Option<&str>,
) -> (Vec<(String, Vec<u8>)>, Vec<PathBuf>) {
    let mut resources = Vec::new();
    let mut search_dirs = Vec::new();
    let Some(path) = path else {
        return (resources, search_dirs);
    };
    let mut push_dir = |dir: PathBuf| {
        if dir.is_dir() && !search_dirs.contains(&dir) {
            search_dirs.push(dir);
        }
    };
    if let Some(parent) = path.parent() {
        push_dir(parent.to_path_buf());
        if let Some(grand) = parent.parent() {
            push_dir(grand.to_path_buf());
            if let Some(great) = grand.parent() {
                push_dir(great.to_path_buf());
            }
        }
    }
    let mut container =
        kontra_format_kontakt::Resources::open_preferring(path, preferred_container);
    if let Some(rc_dir) = container.container_folder() {
        push_dir(rc_dir);
    }
    for member in container.member_names() {
        let is_ui_text = Path::new(&member.replace(['|', '\\'], "/"))
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("kscript")
                    || ext.eq_ignore_ascii_case("json")
                    || ext.eq_ignore_ascii_case("nui")
                    || ext.eq_ignore_ascii_case("lua")
            });
        if !is_ui_text {
            continue;
        }
        let norm = member.replace(['|', '\\'], "/");
        if let Some(bytes) = container.read(&norm) {
            resources.push((norm, bytes));
        }
    }
    (resources, search_dirs)
}

/// Resolves and compiles a Komplete UI request by explicit `requested` name,
/// searching `resources` first and then `search_dirs` on disk.
pub fn load_komplete_ui_by_name(
    requested: &str,
    script_slot: u8,
    control_ids: &[(String, i32)],
    resources: &[(String, Vec<u8>)],
    search_dirs: &[&Path],
) -> Result<KompleteUiSession, KompleteUiLoadError> {
    let (resolved_path, source) = resolve_text_resource(
        requested,
        &["kscript", "json"],
        &["Resources/komplete_ui", "Resources/scripts", "komplete_ui"],
        resources,
        search_dirs,
    )?;
    let tree = build_komplete_ui(&source, script_slot, control_ids)?;
    Ok(KompleteUiSession {
        requested: requested.to_owned(),
        resolved_path,
        script_slot,
        tree,
    })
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
        .ok_or(KompleteUiLoadError::NoRequest)?;
    load_komplete_ui_by_name(requested, script_slot, control_ids, resources, search_dirs)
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

/// Resolves a `load_native_ui(...)` manifest by explicit `requested` name from
/// in-memory `resources` or disk `search_dirs`.
pub fn load_native_ui_by_name(
    requested: &str,
    resources: &[(String, Vec<u8>)],
    search_dirs: &[&Path],
) -> Result<NativeUiManifest, KompleteUiLoadError> {
    let (resolved_path, source) = resolve_text_resource(
        requested,
        &["nui", "lua", "kscript", "json"],
        &["native_ui", "Resources/native_ui", "Resources/scripts"],
        resources,
        search_dirs,
    )?;
    let mut modules: Vec<(String, String)> = resources
        .iter()
        .filter_map(|(k, bytes)| {
            let norm = k.replace('\\', "/");
            let rel = norm
                .strip_prefix("native_ui/")
                .or_else(|| norm.strip_prefix("Resources/native_ui/"))?;
            Some((rel.to_owned(), String::from_utf8_lossy(bytes).into_owned()))
        })
        .collect();
    // If resolved from disk inside a directory, include sibling `.nui`/`.lua` modules.
    let resolved = Path::new(&resolved_path);
    if resolved.is_file()
        && let Some(dir) = resolved.parent()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("nui") || e.eq_ignore_ascii_case("lua"))
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
                && !modules.iter().any(|(k, _)| k.eq_ignore_ascii_case(name))
                && let Ok(text) = std::fs::read_to_string(&p)
            {
                modules.push((name.to_owned(), text));
            }
        }
    }
    Ok(NativeUiManifest {
        requested: requested.to_owned(),
        resolved_path,
        source,
        modules,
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
        .ok_or(KompleteUiLoadError::NoRequest)?;
    load_native_ui_by_name(requested, resources, search_dirs)
}

/// Builds a live [`KompleteUiSession`] from a resolved [`NativeUiManifest`].
///
/// `.kscript` / `.json` manifests compile through [`build_komplete_ui`]; `.nui` /
/// `.lua` manifests compile and render through [`kontra_lua::nui::load`] into a
/// validated [`kontra_ui_model::Interface`].
pub fn build_native_ui_manifest(
    manifest: &NativeUiManifest,
    script_slot: u8,
    control_ids: &[(String, i32)],
) -> Result<KompleteUiSession, KompleteUiLoadError> {
    let ext = Path::new(&manifest.resolved_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if ext.eq_ignore_ascii_case("kscript") || ext.eq_ignore_ascii_case("json") {
        let tree = build_komplete_ui(&manifest.source, script_slot, control_ids)?;
        return Ok(KompleteUiSession {
            requested: manifest.requested.clone(),
            resolved_path: manifest.resolved_path.clone(),
            script_slot,
            tree,
        });
    }

    let entry = manifest
        .requested
        .trim()
        .replace('\\', "/")
        .trim_start_matches('/')
        .to_owned();
    let entry_stem = strip_nui_ext(&entry);
    let mut modules = manifest.modules.clone();
    let has_entry = modules.iter().any(|(path, _)| {
        let norm = path.replace('\\', "/");
        strip_nui_ext(&norm).eq_ignore_ascii_case(entry_stem)
    });
    if !has_entry {
        modules.push((format!("{entry_stem}.nui"), manifest.source.clone()));
    }
    let mut page = kontra_lua::nui::load(&modules, entry_stem)
        .map_err(|d| KompleteUiLoadError::NativeUi(format!("{}: {}", d.module, d.message)))?;
    let root = page
        .render(&[])
        .map_err(|d| KompleteUiLoadError::NativeUi(format!("{}: {}", d.module, d.message)))?;

    let mut tree = ui::Interface {
        source: ui::Source::Ksp { slot: script_slot },
        performance: true,
        z_order: ui::ZOrder::Global,
        picture_sizing: ui::PictureSizing::IntrinsicWhenUnstretched,
        stock_skin: ui::StockSkin::Kontakt,
        text_policy: ui::TextPolicy::KONTAKT,
        table_style: ui::TableStyle::KONTAKT,
        pages: vec![ui::Page {
            name: manifest.requested.clone(),
            size: ui::Size {
                width: 800.0,
                height: 450.0,
            },
            height_rows: None,
            background: ui::Background {
                color: Some(ui::Rgba::rgb(0x1e_20_24)),
                ..ui::Background::default()
            },
        }],
        native_ui: Some(ui::NativeUi {
            entry: manifest.requested.clone(),
        }),
        ..ui::Interface::default()
    };
    if let Some(node) = root {
        let mut id_map = std::collections::HashMap::with_capacity(control_ids.len() * 2);
        for (name, id) in control_ids {
            id_map.insert(name.to_ascii_lowercase(), *id);
            let bare = name.trim_start_matches(['$', '%', '@', '~', '?', '!']);
            id_map.insert(bare.to_ascii_lowercase(), *id);
        }
        let mut cursor_y = 12.0;
        lower_nui_node(&node, &id_map, &mut tree, 12.0, &mut cursor_y);
    }
    tree.validate()
        .map_err(|e| KompleteUiLoadError::NativeUi(e.to_string()))?;
    Ok(KompleteUiSession {
        requested: manifest.requested.clone(),
        resolved_path: manifest.resolved_path.clone(),
        script_slot,
        tree,
    })
}

fn strip_nui_ext(path: &str) -> &str {
    for ext in [".nui", ".lua"] {
        if let Some(n) = path.len().checked_sub(ext.len())
            && path.get(n..).is_some_and(|s| s.eq_ignore_ascii_case(ext))
            && let Some(stem) = path.get(..n)
        {
            return stem;
        }
    }
    path
}

fn lower_nui_node(
    node: &kontra_lua::nui::Node,
    id_map: &std::collections::HashMap<String, i32>,
    tree: &mut ui::Interface,
    x: f64,
    cursor_y: &mut f64,
) {
    let prop_str = |key: &str| match node.prop(key) {
        Some(kontra_lua::nui::Prop::Text(s)) => Some(s.as_str()),
        _ => None,
    };
    let prop_num = |key: &str| node.prop(key).and_then(kontra_lua::nui::Prop::number);
    let kind_lc = node.kind.to_ascii_lowercase();
    let bind_id = prop_str("id")
        .or_else(|| prop_str("bind"))
        .or_else(|| prop_str("control"))
        .and_then(|name| {
            let bare = name.trim_start_matches(['$', '%', '@', '~', '?', '!']);
            id_map
                .get(&name.to_ascii_lowercase())
                .or_else(|| id_map.get(&bare.to_ascii_lowercase()))
                .copied()
        });
    match kind_lc.as_str() {
        "text" | "label" => {
            let text = prop_str("text")
                .or_else(|| prop_str("value"))
                .unwrap_or("")
                .to_owned();
            let name = prop_str("id")
                .map(str::to_owned)
                .unwrap_or_else(|| format!("nui_label_{}", tree.widgets.len()));
            let rect = ui::Rect {
                x,
                y: *cursor_y,
                width: prop_num("width").unwrap_or(180.0).max(1.0),
                height: prop_num("height").unwrap_or(22.0).max(1.0),
            };
            *cursor_y += rect.height + 6.0;
            let mut w = ui::Widget::new(name, ui::PageRef(0), rect, ui::Kind::Label);
            w.text = text;
            w.source_id = bind_id;
            tree.widgets.push(w);
        }
        "knob" | "slider" | "button" | "toggle" | "switch" => {
            let name = prop_str("id")
                .or_else(|| prop_str("label"))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("nui_{kind_lc}_{}", tree.widgets.len()));
            let min = prop_num("min").unwrap_or(0.0);
            let max = prop_num("max").unwrap_or(1.0).max(min + f64::EPSILON);
            let default = prop_num("default").unwrap_or(min).clamp(min, max);
            let val = prop_num("value").unwrap_or(default).clamp(min, max);
            let range = ui::Range {
                min,
                max,
                default,
                step: None,
            };
            let display = ui::Display {
                ratio: 1.0,
                unit: prop_str("unit").unwrap_or("").to_owned(),
                format: ui::ValueFormat::FixedPrecision,
            };
            let kind = match kind_lc.as_str() {
                "knob" => ui::Kind::Knob { range, display },
                "slider" => ui::Kind::Slider {
                    range,
                    orientation: ui::Orientation::Horizontal,
                },
                "button" => ui::Kind::Button { momentary: true },
                _ => ui::Kind::Switch,
            };
            let rect = ui::Rect {
                x,
                y: *cursor_y,
                width: prop_num("width").unwrap_or(80.0).max(1.0),
                height: prop_num("height").unwrap_or(32.0).max(1.0),
            };
            *cursor_y += rect.height + 6.0;
            let mut w = ui::Widget::new(name, ui::PageRef(0), rect, kind);
            w.text = prop_str("label")
                .or_else(|| prop_str("text"))
                .unwrap_or("")
                .to_owned();
            w.value = Some(
                if matches!(kind_lc.as_str(), "button" | "toggle" | "switch") {
                    ui::Value::Integer(val.round() as i32)
                } else {
                    ui::Value::Real(val)
                },
            );
            w.initial_value = val;
            w.source_id = bind_id;
            tree.widgets.push(w);
        }
        _ => {
            for child in &node.children {
                lower_nui_node(child, id_map, tree, x, cursor_y);
            }
        }
    }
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
