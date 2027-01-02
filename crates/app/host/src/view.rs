//! A part's library interface on the control side: the tree the editor
//! shows, built once the part's `on init` ran, kept current with what the
//! script changes since ([`LookFrame`]), and how a widget the user moves
//! reaches the script that owns it. A KSP script's tree is built from its
//! controls; a Lua script's from the page it made ([`crate::ui::lua`]).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
#[cfg(feature = "compat")]
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(feature = "compat")]
use kontra_engine::{ControlLook, FIRST_FONT};
use kontra_engine::{
    Engine, Faults, Key, MenuItem, Page, PageGeom, Text, WidgetGeom, WidgetLook, ir,
};
use kontra_ui_model as model;

use crate::ui::Library;
use crate::ui::lua::Page as _;
#[cfg(feature = "compat")]
use crate::ui::{Changes, Face, Live, Looks, Waves};

const MAX_PATCHES: usize = 64;
const ROOM: usize = 2;
const MIN_ROOM: usize = 4;

/// Keyboard/status fields updated together when `Changes::keys` fires.
#[derive(Clone, Debug)]
pub struct KeyState {
    pub keybed: Vec<(u8, model::Rgba)>,
    pub key_names: Vec<(u8, String)>,
    pub key_pressed: Option<Vec<u8>>,
    pub held_notes: Vec<u8>,
    pub message: String,
}

impl KeyState {
    fn from_tree(tree: &model::Interface) -> Self {
        Self {
            keybed: tree.keybed.clone(),
            key_names: tree.key_names.clone(),
            key_pressed: tree.key_pressed.clone(),
            held_notes: tree.held_notes.clone(),
            message: tree.message.clone(),
        }
    }
}

/// Fast order-sensitive signature of `Interface::paint_order` (zero heap allocation).
fn paint_order_sig(order: &Option<Vec<model::WidgetRef>>) -> Option<(usize, u64)> {
    order.as_ref().map(|v| {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for w in v {
            w.0.hash(&mut h);
        }
        (v.len(), h.finish())
    })
}

/// Computes `paint_order` diff field for `TreePatch`, catching in-place permutations
/// as well as length/structural changes.
fn paint_order_diff(
    old_sig: Option<(usize, u64)>,
    current: &Option<Vec<model::WidgetRef>>,
    same_len: bool,
) -> Option<Option<Vec<model::WidgetRef>>> {
    (paint_order_sig(current) != old_sig || !same_len).then(|| current.clone())
}

/// Widget-level diff carried by a [`TreePatch`].
#[derive(Clone, Debug)]
pub enum WidgetPatch {
    InPlace(Vec<(usize, model::Widget)>),
    ReplaceAll(Arc<model::Interface>),
}

/// Incremental update to a part's [`model::Interface`] between consecutive revisions.
#[derive(Clone, Debug)]
pub struct TreePatch {
    pub from_revision: u64,
    pub to_revision: u64,
    pub page: Option<Vec<model::Page>>,
    pub paint_order: Option<Option<Vec<model::WidgetRef>>>,
    pub keys: Option<KeyState>,
    pub assets: Vec<model::Asset>,
    pub styles: Vec<model::TextStyle>,
    pub widgets: WidgetPatch,
}

impl TreePatch {
    fn single_widget(from: u64, to: u64, idx: usize, widget: model::Widget) -> Self {
        Self {
            from_revision: from,
            to_revision: to,
            page: None,
            paint_order: None,
            keys: None,
            assets: Vec::new(),
            styles: Vec::new(),
            widgets: WidgetPatch::InPlace(vec![(idx, widget)]),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn from_diff(
        from_revision: u64,
        to_revision: u64,
        tree: &model::Interface,
        changed: Vec<usize>,
        same_len: bool,
        old_assets: usize,
        old_styles: usize,
        page: Option<Vec<model::Page>>,
        paint_order: Option<Option<Vec<model::WidgetRef>>>,
        keys: Option<KeyState>,
    ) -> Self {
        let widgets = if same_len && changed.len() <= tree.widgets.len() / 2 + 1 {
            WidgetPatch::InPlace(
                changed
                    .into_iter()
                    .filter_map(|i| Some((i, tree.widgets.get(i)?.clone())))
                    .collect(),
            )
        } else {
            WidgetPatch::ReplaceAll(Arc::new(tree.clone()))
        };
        Self {
            from_revision,
            to_revision,
            page,
            paint_order,
            keys,
            assets: tree.assets.get(old_assets..).unwrap_or_default().to_vec(),
            styles: tree.styles.get(old_styles..).unwrap_or_default().to_vec(),
            widgets,
        }
    }

    /// Applies this patch onto `tree`. Returns `Some(changed_indices)` for
    /// incremental layout resolution, or `None` when replaced in full.
    pub fn apply(&self, tree: &mut model::Interface) -> Option<Vec<usize>> {
        match &self.widgets {
            WidgetPatch::ReplaceAll(full) => {
                *tree = (**full).clone();
                None
            }
            WidgetPatch::InPlace(updates) => {
                tree.assets.extend(self.assets.iter().cloned());
                tree.styles.extend(self.styles.iter().cloned());
                if let Some(pages) = &self.page {
                    tree.pages.clone_from(pages);
                }
                if let Some(order) = &self.paint_order {
                    tree.paint_order.clone_from(order);
                }
                if let Some(keys) = &self.keys {
                    tree.keybed.clone_from(&keys.keybed);
                    tree.key_names.clone_from(&keys.key_names);
                    tree.key_pressed.clone_from(&keys.key_pressed);
                    tree.held_notes.clone_from(&keys.held_notes);
                    tree.message.clone_from(&keys.message);
                }
                let mut changed = Vec::with_capacity(updates.len());
                for (idx, widget) in updates {
                    if let Some(slot) = tree.widgets.get_mut(*idx) {
                        *slot = widget.clone();
                        changed.push(*idx);
                    }
                }
                Some(changed)
            }
        }
    }
}

/// One built performance-view script slot held inside [`View`] for instant
/// multi-slot switching (`make_perfview` in multiple KSP/Lua script slots).
struct SlotView {
    slot: usize,
    shown: Shown,
    frame: Option<Box<LookFrame>>,
}

/// The interface of a part's script(s), supporting multi-slot `make_perfview`
/// switching and Kontakt 8 `load_komplete_ui` / `load_native_ui` requests.
pub struct View {
    pub slot: u8,
    shown: Shown,
    pub revision: u64,
    pub applied_seq: u64,
    patches: VecDeque<Arc<TreePatch>>,
    pub(crate) frame: Option<Box<LookFrame>>,
    perf_slots: Vec<usize>,
    active_perf_slot: usize,
    alt_slots: Vec<SlotView>,
    #[cfg(feature = "compat")]
    library: Option<Library>,
    #[cfg(feature = "compat")]
    preferred_container: Option<String>,
    #[cfg(feature = "compat")]
    pub(crate) waves: Waves,
    #[cfg(feature = "compat")]
    komplete_ui_generation: u32,
    #[cfg(feature = "compat")]
    native_ui_generation: u32,
    diagnostics: Vec<ir::Diagnostic>,
    last_notes_mask: u128,
    last_cc4: Option<u8>,
}

/// The [`ir::Diagnostic::feature`] of an interface that failed to build.
pub const NOT_BUILT: &str = "interface not built";

/// An interface the instrument has and KONTRA could not build.
fn interface_failure(detail: String) -> ir::Diagnostic {
    ir::Diagnostic {
        impact: ir::Impact::Cosmetic,
        feature: NOT_BUILT.into(),
        detail,
    }
}

enum Shown {
    #[cfg(feature = "compat")]
    Ksp(Box<Live>),
    #[cfg(feature = "compat")]
    KompleteUi(Box<crate::komplete_ui::KompleteUiSession>),
    Lua(Box<model::Interface>),
    Direct(Box<model::Interface>),
}

impl Shown {
    fn tree(&self) -> &model::Interface {
        match self {
            #[cfg(feature = "compat")]
            Self::Ksp(live) => &live.tree,
            #[cfg(feature = "compat")]
            Self::KompleteUi(session) => &session.tree,
            Self::Lua(tree) | Self::Direct(tree) => tree,
        }
    }
}

#[cfg(feature = "compat")]
fn nui_modifiers(keys: model::UiModifiers) -> kontra_lua::nui::Modifiers {
    kontra_lua::nui::Modifiers {
        shift: keys.shift,
        control: keys.ctrl,
        alt: keys.alt,
        meta: keys.cmd,
    }
}

fn lua_own_page(engine: &Engine, at: u8) -> Option<Box<kontra_lua::Ui>> {
    engine
        .vm(at)
        .and_then(kontra_engine::Vm::own_page)
        .and_then(|p| p.downcast::<kontra_lua::Ui>().ok())
}

fn lua_page_is_empty(page: &kontra_lua::Ui) -> bool {
    page.widgets.is_empty()
        && page.background.is_none()
        && page.colour.is_none()
        && !page.performance
}

#[cfg(feature = "compat")]
fn performs(
    faces: &[Option<Face>],
    pages: &[Option<kontra_lua::Ui>],
    engine: &Engine,
    slot: usize,
) -> bool {
    let Ok(at) = u8::try_from(slot) else {
        return false;
    };
    if let Some(Some(face)) = faces.get(slot) {
        return engine.page(at).is_some_and(|page| page.performance)
            || face.has_view()
            || face.has_native();
    }
    let now = lua_own_page(engine, at);
    now.as_deref()
        .or_else(|| pages.get(slot)?.as_ref())
        .is_some_and(|page| page.performance)
}

#[cfg(not(feature = "compat"))]
fn performs(pages: &[Option<kontra_lua::Ui>], engine: &Engine, slot: usize) -> bool {
    let Ok(at) = u8::try_from(slot) else {
        return false;
    };
    let now = lua_own_page(engine, at);
    now.as_deref()
        .or_else(|| pages.get(slot)?.as_ref())
        .is_some_and(|page| page.performance)
}

#[cfg(feature = "compat")]
fn rank(
    faces: &[Option<Face>],
    pages: &[Option<kontra_lua::Ui>],
    engine: &Engine,
    slot: usize,
) -> u8 {
    let player = matches!(faces.get(slot), Some(Some(face)) if face.player);
    match (performs(faces, pages, engine, slot), player) {
        (true, false) => 0,
        (true, true) => 1,
        (false, _) => 2,
    }
}

#[cfg(not(feature = "compat"))]
fn rank(pages: &[Option<kontra_lua::Ui>], engine: &Engine, slot: usize) -> u8 {
    if performs(pages, engine, slot) { 0 } else { 2 }
}

fn candidates(count: usize, rank: impl Fn(usize) -> u8) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&slot| rank(slot));
    order
}

#[cfg(feature = "compat")]
fn collect_control_ids(faces: &[Option<Face>]) -> (u8, Vec<(String, i32)>) {
    let mut first_slot: Option<u8> = None;
    let mut ids = Vec::new();
    for (slot, face) in faces.iter().enumerate() {
        let Some(face) = face.as_ref() else {
            continue;
        };
        if first_slot.is_none() {
            first_slot = u8::try_from(slot).ok();
        }
        ids.extend(crate::komplete_ui::face_control_ids(face));
    }
    (first_slot.unwrap_or(0), ids)
}

fn open_library(path: &Path, preferred: Option<&str>) -> Library {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("nksn"))
        && let Some(preset) = crate::instrument::preset(path, &[])
    {
        return Library::open_preferring(&preset.base, preferred);
    }
    Library::open_preferring(path, preferred)
}

impl View {
    /// The script's page the editor shows, read from `engine` as its init left it.
    #[cfg(feature = "compat")]
    #[must_use]
    pub fn of(
        faces: &[Option<Face>],
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        path: Option<&Path>,
    ) -> Option<Self> {
        let (mut view, diags) = Self::of_with_diagnostics(faces, pages, engine, path);
        if let Some(v) = view.as_mut() {
            v.diagnostics.extend(diags);
        }
        view
    }

    /// Like [`View::of`], also returning honest [`ir::Diagnostic`] records when
    /// `load_komplete_ui` or `load_native_ui` requests fail (even if no fallback
    /// view was built).
    #[cfg(feature = "compat")]
    #[must_use]
    pub fn of_with_diagnostics(
        faces: &[Option<Face>],
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        path: Option<&Path>,
    ) -> (Option<Self>, Vec<ir::Diagnostic>) {
        Self::of_with_diagnostics_preferring(faces, pages, engine, path, None)
    }

    /// Like [`View::of_with_diagnostics`], preferring `preferred_container`
    /// when opening the instrument's `.nkr` resource library.
    #[cfg(feature = "compat")]
    #[must_use]
    pub fn of_with_diagnostics_preferring(
        faces: &[Option<Face>],
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        path: Option<&Path>,
        preferred_container: Option<&str>,
    ) -> (Option<Self>, Vec<ir::Diagnostic>) {
        let mut diagnostics = Vec::new();
        let library = path.map(|p| RefCell::new(open_library(p, preferred_container)));
        let meta = |p: &str| library.as_ref()?.borrow_mut().meta(p);
        let count = faces.len().max(pages.len());
        let order = candidates(count, |slot| rank(faces, pages, engine, slot));

        let mut built_perf: Vec<SlotView> = Vec::new();
        let mut built_fallback: Option<SlotView> = None;
        for slot in order {
            let is_perf = performs(faces, pages, engine, slot);
            if !is_perf && (!built_perf.is_empty() || built_fallback.is_some()) {
                continue;
            }
            if let Some(sv) = Self::slot_view(slot, faces, pages, engine, &meta, &mut diagnostics) {
                if is_perf {
                    built_perf.push(sv);
                } else if built_fallback.is_none() {
                    built_fallback = Some(sv);
                }
            }
        }

        let mut view = if !built_perf.is_empty() {
            let perf_slots: Vec<usize> = built_perf.iter().map(|s| s.slot).collect();
            let first = built_perf.remove(0);
            let active_perf_slot = first.slot;
            let mut v = Self::build(
                u8::try_from(first.slot).unwrap_or(0),
                first.shown,
                first.frame,
            );
            v.perf_slots = perf_slots;
            v.active_perf_slot = active_perf_slot;
            v.alt_slots = built_perf;
            v.library = library.map(RefCell::into_inner);
            Some(v)
        } else if let Some(sv) = built_fallback {
            let mut v = Self::build(u8::try_from(sv.slot).unwrap_or(0), sv.shown, sv.frame);
            v.active_perf_slot = sv.slot;
            v.library = library.map(RefCell::into_inner);
            Some(v)
        } else {
            path.and_then(|p| Self::direct_for_format(p, &meta, &mut diagnostics))
        };

        // Wire Kontakt 8 `load_komplete_ui(...)` and `load_native_ui(...)` requests.
        let has_preloaded_native = faces.iter().flatten().any(Face::has_native)
            && view.as_ref().is_some_and(|v| v.tree().native_ui.is_some());
        let wants_komplete = engine.komplete_ui_request().is_some();
        let wants_native = engine.native_ui_request().is_some() && !has_preloaded_native;
        if wants_komplete || wants_native {
            let (resources, search_dir_bufs) =
                crate::komplete_ui::collect_ui_resources_preferring(path, preferred_container);
            let search_dirs: Vec<&Path> = search_dir_bufs.iter().map(PathBuf::as_path).collect();
            let (script_slot, control_ids) = collect_control_ids(faces);
            let script_count = engine.plan().scripts.len();

            if let Some(req) = engine.komplete_ui_request() {
                match crate::komplete_ui::load_komplete_ui_request(
                    engine,
                    script_slot,
                    &control_ids,
                    &resources,
                    &search_dirs,
                ) {
                    Ok(session) => {
                        let frame = LookFrame::for_komplete_ui(script_slot, script_count);
                        if let Some(v) = view.as_mut() {
                            v.shown = Shown::KompleteUi(Box::new(session));
                            v.slot = script_slot;
                            if v.frame.is_none() {
                                v.frame = Some(frame);
                            }
                            v.komplete_ui_generation = engine.komplete_ui_generation();
                        } else {
                            let mut v = Self::build(
                                script_slot,
                                Shown::KompleteUi(Box::new(session)),
                                Some(frame),
                            );
                            v.komplete_ui_generation = engine.komplete_ui_generation();
                            view = Some(v);
                        }
                    }
                    Err(e) => {
                        diagnostics.push(ir::Diagnostic {
                            impact: ir::Impact::Broken,
                            feature: "komplete_ui".into(),
                            detail: format!("{req}: {e}"),
                        });
                        if let Some(v) = view.as_mut() {
                            v.komplete_ui_generation = engine.komplete_ui_generation();
                        }
                    }
                }
            }

            if wants_native && let Some(req) = engine.native_ui_request() {
                let already_komplete = view
                    .as_ref()
                    .is_some_and(|v| matches!(v.shown, Shown::KompleteUi(_)));
                match crate::komplete_ui::load_native_ui_request(engine, &resources, &search_dirs)
                    .and_then(|manifest| {
                        crate::komplete_ui::build_native_ui_manifest(
                            &manifest,
                            script_slot,
                            &control_ids,
                        )
                    }) {
                    Ok(session) => {
                        if !already_komplete {
                            let frame = LookFrame::for_komplete_ui(script_slot, script_count);
                            if let Some(v) = view.as_mut() {
                                v.shown = Shown::KompleteUi(Box::new(session));
                                v.slot = script_slot;
                                if v.frame.is_none() {
                                    v.frame = Some(frame);
                                }
                                v.native_ui_generation = engine.native_ui_generation();
                            } else {
                                let mut v = Self::build(
                                    script_slot,
                                    Shown::KompleteUi(Box::new(session)),
                                    Some(frame),
                                );
                                v.native_ui_generation = engine.native_ui_generation();
                                view = Some(v);
                            }
                        } else if let Some(v) = view.as_mut() {
                            v.native_ui_generation = engine.native_ui_generation();
                        }
                    }
                    Err(e) => {
                        diagnostics.push(ir::Diagnostic {
                            impact: ir::Impact::Broken,
                            feature: "native_ui".into(),
                            detail: format!("{req}: {e}"),
                        });
                        if let Some(v) = view.as_mut() {
                            v.native_ui_generation = engine.native_ui_generation();
                        }
                    }
                }
            }
        }
        if let Some(v) = view.as_mut() {
            v.preferred_container = preferred_container.map(str::to_owned);
        }
        (view, diagnostics)
    }

    /// The script's page the editor shows, read from `engine` as its init left it.
    #[cfg(not(feature = "compat"))]
    #[must_use]
    pub fn of(
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        path: Option<&Path>,
    ) -> Option<Self> {
        Self::of_with_diagnostics(pages, engine, path).0
    }

    /// Like [`View::of`], returning `(Option<View>, Vec<ir::Diagnostic>)`.
    #[cfg(not(feature = "compat"))]
    #[must_use]
    pub fn of_with_diagnostics(
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        path: Option<&Path>,
    ) -> (Option<Self>, Vec<ir::Diagnostic>) {
        let mut diagnostics = Vec::new();
        let library = path.map(|p| RefCell::new(open_library(p, None)));
        let meta = |p: &str| library.as_ref()?.borrow_mut().meta(p);
        let order = candidates(pages.len(), |slot| rank(pages, engine, slot));
        let mut built_perf: Vec<SlotView> = Vec::new();
        let mut built_fallback: Option<SlotView> = None;
        for slot in order {
            let is_perf = performs(pages, engine, slot);
            if !is_perf && (!built_perf.is_empty() || built_fallback.is_some()) {
                continue;
            }
            if let Some(sv) = Self::slot_view(slot, pages, engine, &meta, &mut diagnostics) {
                if is_perf {
                    built_perf.push(sv);
                } else if built_fallback.is_none() {
                    built_fallback = Some(sv);
                }
            }
        }
        let view = if !built_perf.is_empty() {
            let perf_slots: Vec<usize> = built_perf.iter().map(|s| s.slot).collect();
            let first = built_perf.remove(0);
            let active_perf_slot = first.slot;
            let mut v = Self::build(
                u8::try_from(first.slot).unwrap_or(0),
                first.shown,
                first.frame,
            );
            v.perf_slots = perf_slots;
            v.active_perf_slot = active_perf_slot;
            v.alt_slots = built_perf;
            Some(v)
        } else if let Some(sv) = built_fallback {
            let mut v = Self::build(u8::try_from(sv.slot).unwrap_or(0), sv.shown, sv.frame);
            v.active_perf_slot = sv.slot;
            Some(v)
        } else {
            path.and_then(|p| Self::direct_for_format(p, &meta, &mut diagnostics))
        };
        (view, diagnostics)
    }

    /// Builds a direct format-owned [`View`] for formats without KSP/Lua scripts
    /// (DecentSampler `<ui>` and SFZ `<control>` CC racks).
    fn direct_for_format(
        path: &Path,
        meta: &dyn Fn(&str) -> Option<model::ImageMeta>,
        diagnostics: &mut Vec<ir::Diagnostic>,
    ) -> Option<Self> {
        if !std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let mut unreadable = |error: String| {
            diagnostics.push(interface_failure(error));
        };
        if kontra_format_decentsampler::is_dspreset(path) {
            match kontra_format_decentsampler::load_ui(path) {
                Ok(Some(spec)) => {
                    let tree = Self::decentsampler_interface(&spec, meta);
                    return Some(Self::direct(tree));
                }
                Ok(None) => {}
                Err(e) => unreadable(e.to_string()),
            }
        }
        if kontra_format_sfz::is_sfz(path) {
            match kontra_format_sfz::load_controls(path) {
                Ok(controls) if !controls.is_empty() => {
                    let title = path
                        .file_stem()
                        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                    let tree = Self::sfz_interface(&title, &controls);
                    return Some(Self::direct(tree));
                }
                Ok(_) => {}
                Err(e) => unreadable(e.to_string()),
            }
        }
        None
    }

    /// Synthesizes a compact interactive CC control rack [`model::Interface`]
    /// from parsed SFZ `<control>` opcodes (`label_ccN` / `set_ccN`).
    #[must_use]
    pub fn sfz_interface(
        title: &str,
        controls: &[kontra_format_sfz::ControlSpec],
    ) -> model::Interface {
        kontra_face::sfz::from_controls(title, controls)
    }

    /// Converts a parsed DecentSampler `<ui>` specification into a [`model::Interface`].
    #[must_use]
    pub fn decentsampler_interface(
        spec: &kontra_format_decentsampler::ui::UiSpec,
        meta: &dyn Fn(&str) -> Option<model::ImageMeta>,
    ) -> model::Interface {
        kontra_face::decentsampler::from_ui_spec(spec, meta)
    }

    #[cfg(feature = "compat")]
    #[must_use]
    pub fn with_waves(mut self, mut waves: Waves) -> Self {
        if let Shown::Ksp(live) = &mut self.shown {
            waves.fill(&mut live.tree);
        }
        for alt in &mut self.alt_slots {
            if let Shown::Ksp(live) = &mut alt.shown {
                waves.fill(&mut live.tree);
            }
        }
        self.waves = waves;
        self
    }

    /// All performing (`make_perfview`) script slot indices available on this view,
    /// in priority order (non-player slots first, then player slots).
    #[must_use]
    pub fn perf_slots(&self) -> &[usize] {
        &self.perf_slots
    }

    /// The currently active performance-view script slot index.
    #[must_use]
    pub fn active_perf_slot(&self) -> usize {
        self.active_perf_slot
    }

    /// Switches the displayed face to another built performance-view script `slot`.
    ///
    /// Returns `true` if `slot` is a valid performing slot on this view (including
    /// when already active), or `false` if `slot` has no performance view.
    pub fn set_perf_slot(&mut self, slot: usize) -> bool {
        if slot == self.active_perf_slot && self.perf_slots.contains(&slot) {
            return true;
        }
        let Some(pos) = self.alt_slots.iter().position(|s| s.slot == slot) else {
            return false;
        };
        let mut next = self.alt_slots.swap_remove(pos);
        std::mem::swap(&mut self.shown, &mut next.shown);
        std::mem::swap(&mut self.frame, &mut next.frame);
        let prev_slot = self.active_perf_slot;
        self.active_perf_slot = slot;
        self.slot = u8::try_from(slot).unwrap_or(0);
        next.slot = prev_slot;
        self.alt_slots.push(next);

        let from = self.revision;
        self.revision += 1;
        let full = Arc::new(self.tree().clone());
        self.push_patch(TreePatch {
            from_revision: from,
            to_revision: self.revision,
            page: None,
            paint_order: None,
            keys: None,
            assets: Vec::new(),
            styles: Vec::new(),
            widgets: WidgetPatch::ReplaceAll(full),
        });
        true
    }

    /// Diagnostics emitted while loading or refreshing this view (e.g., failed
    /// `load_komplete_ui` / `load_native_ui` requests).
    #[must_use]
    pub fn diagnostics(&self) -> &[ir::Diagnostic] {
        &self.diagnostics
    }

    /// Drains any accumulated view diagnostics for merging into part diagnostics.
    pub fn take_diagnostics(&mut self) -> Vec<ir::Diagnostic> {
        std::mem::take(&mut self.diagnostics)
    }

    fn slot_view(
        slot: usize,
        #[cfg(feature = "compat")] faces: &[Option<Face>],
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        meta: &dyn Fn(&str) -> Option<model::ImageMeta>,
        #[cfg_attr(not(feature = "compat"), allow(unused_variables, clippy::ptr_arg))]
        diagnostics: &mut Vec<ir::Diagnostic>,
    ) -> Option<SlotView> {
        let at = u8::try_from(slot).ok()?;
        let script_count = engine.plan().scripts.len();
        #[cfg(feature = "compat")]
        if let Some(Some(face)) = faces.get(slot) {
            let live = match Live::new(face, at, engine, meta) {
                Ok(live) => live,
                Err(e) => {
                    diagnostics.push(interface_failure(format!("slot {}: {e}", slot + 1)));
                    return None;
                }
            };
            let mut frame = LookFrame::new(at, &live, face, engine);
            frame.script_faults = vec![None; script_count].into_boxed_slice();
            return Some(SlotView {
                slot,
                shown: Shown::Ksp(Box::new(live)),
                frame: Some(frame),
            });
        }
        let now = lua_own_page(engine, at);
        let page = now.as_deref().or(pages.get(slot)?.as_ref())?;
        if lua_page_is_empty(page) {
            return None;
        }
        let mut tree = crate::ui::lua::tree(page, meta);
        let mut text = Text::EMPTY;
        for (n, w) in (0u32..).zip(0..tree.widgets.len()) {
            let Some(look) = engine.widget(at, n) else {
                continue;
            };
            let words = tree.widgets.get(w).is_some_and(|w| worded(&w.kind))
                && engine.widget_text(at, n, &mut text);
            crate::ui::lua::apply(&mut tree, w, look, words.then(|| text.as_str()));
        }
        tree.keybed = crate::ui::lua::keybed(engine.keys());
        let mut frame = LookFrame::lua(at, &tree);
        frame.script_faults = vec![None; script_count].into_boxed_slice();
        Some(SlotView {
            slot,
            shown: Shown::Lua(Box::new(tree)),
            frame: Some(frame),
        })
    }

    #[must_use]
    pub fn direct(tree: model::Interface) -> Self {
        Self::build(0, Shown::Direct(Box::new(tree)), None)
    }

    #[must_use]
    pub(crate) fn is_direct(&self) -> bool {
        matches!(self.shown, Shown::Direct(_))
    }

    /// Returns a borrowed [`LookFrame`] (e.g. after a hidden-UI telemetry-only
    /// snapshot) to its owning slot without diffing or mutating the UI tree.
    pub(crate) fn return_frame(&mut self, mut frame: Box<LookFrame>) {
        frame.telemetry_only = false;
        if frame.slot == self.slot {
            if self.frame.is_none() {
                self.frame = Some(frame);
            }
            return;
        }
        if let Some(alt) = self
            .alt_slots
            .iter_mut()
            .find(|s| u8::try_from(s.slot).ok() == Some(frame.slot))
            && alt.frame.is_none()
        {
            alt.frame = Some(frame);
        }
    }

    fn build(slot: u8, shown: Shown, frame: Option<Box<LookFrame>>) -> Self {
        Self {
            slot,
            shown,
            revision: 0,
            applied_seq: 0,
            patches: VecDeque::new(),
            frame,
            perf_slots: Vec::new(),
            active_perf_slot: usize::from(slot),
            alt_slots: Vec::new(),
            #[cfg(feature = "compat")]
            library: None,
            #[cfg(feature = "compat")]
            preferred_container: None,
            #[cfg(feature = "compat")]
            waves: Waves::default(),
            #[cfg(feature = "compat")]
            komplete_ui_generation: 0,
            #[cfg(feature = "compat")]
            native_ui_generation: 0,
            diagnostics: Vec::new(),
            last_notes_mask: 0,
            last_cc4: None,
        }
    }

    /// Returns contiguous incremental patches from `revision` to `self.revision`,
    /// or `None` if `revision` fell behind the patch window.
    #[must_use]
    pub fn patches_since(&self, revision: u64) -> Option<Vec<Arc<TreePatch>>> {
        if revision == self.revision {
            return Some(Vec::new());
        }
        let first = self.patches.front()?;
        if revision < first.from_revision || revision > self.revision {
            return None;
        }
        let mut expected = revision;
        let mut out = Vec::new();
        for p in self.patches.iter().filter(|p| p.to_revision > revision) {
            if p.from_revision != expected {
                return None;
            }
            expected = p.to_revision;
            out.push(Arc::clone(p));
        }
        (expected == self.revision).then_some(out)
    }

    fn push_patch(&mut self, patch: TreePatch) {
        if self.patches.len() >= MAX_PATCHES {
            self.patches.pop_front();
        }
        self.patches.push_back(Arc::new(patch));
    }

    fn bump_single_widget(&mut self, widget: usize, updated: model::Widget) {
        let from = self.revision;
        self.revision += 1;
        self.push_patch(TreePatch::single_widget(
            from,
            self.revision,
            widget,
            updated,
        ));
    }

    /// What every performance view of the part asks for and KONTRA cannot
    /// show, with its script slot: the hidden views count too.
    pub fn unsupported(&self) -> impl Iterator<Item = (usize, &model::Unsupported)> {
        std::iter::once((self.active_perf_slot, &self.shown))
            .chain(self.alt_slots.iter().map(|s| (s.slot, &s.shown)))
            .flat_map(|(slot, shown)| shown.tree().unsupported.iter().map(move |u| (slot, u)))
    }

    #[must_use]
    pub fn tree(&self) -> &model::Interface {
        self.shown.tree()
    }

    fn tree_mut(&mut self) -> &mut model::Interface {
        match &mut self.shown {
            #[cfg(feature = "compat")]
            Shown::Ksp(live) => &mut live.tree,
            #[cfg(feature = "compat")]
            Shown::KompleteUi(session) => &mut session.tree,
            Shown::Lua(tree) | Shown::Direct(tree) => tree,
        }
    }

    /// Brings the tree up to `frame`, keeping (or growing) the frame for the next trip.
    /// Returns `true` when the readable widget set expanded (e.g. a hidden panel became
    /// visible) so the caller should schedule one immediate follow-up `Look` refresh.
    pub(crate) fn refresh(
        &mut self,
        #[cfg(feature = "compat")] faces: &[Option<Face>],
        #[cfg(feature = "compat")] path: Option<&Path>,
        mut frame: Box<LookFrame>,
    ) -> bool {
        if frame.slot != self.slot {
            if let Some(alt) = self
                .alt_slots
                .iter_mut()
                .find(|s| u8::try_from(s.slot).ok() == Some(frame.slot))
                && alt.frame.is_none()
            {
                alt.frame = Some(frame.kept());
            }
            return false;
        }
        let whole = frame.state == Filled::Whole;
        if whole {
            self.applied_seq = self.applied_seq.max(frame.applied_seq);
        }
        #[cfg(feature = "compat")]
        {
            let req_kui = frame.komplete_ui_generation > self.komplete_ui_generation
                && !frame.komplete_ui_request.as_str().is_empty();
            let req_nui = frame.native_ui_generation > self.native_ui_generation
                && !frame.native_ui_request.as_str().is_empty();
            if req_kui || req_nui {
                let (resources, search_dir_bufs) =
                    crate::komplete_ui::collect_ui_resources_preferring(
                        path,
                        self.preferred_container.as_deref(),
                    );
                let search_dirs: Vec<&Path> =
                    search_dir_bufs.iter().map(PathBuf::as_path).collect();
                let (script_slot, control_ids) = collect_control_ids(faces);
                let mut replaced = false;
                if req_kui {
                    self.komplete_ui_generation = frame.komplete_ui_generation;
                    let req = frame.komplete_ui_request.as_str();
                    match crate::komplete_ui::load_komplete_ui_by_name(
                        req,
                        script_slot,
                        &control_ids,
                        &resources,
                        &search_dirs,
                    ) {
                        Ok(session) => {
                            self.shown = Shown::KompleteUi(Box::new(session));
                            replaced = true;
                        }
                        Err(e) => self.diagnostics.push(ir::Diagnostic {
                            impact: ir::Impact::Broken,
                            feature: "komplete_ui".into(),
                            detail: format!("{req}: {e}"),
                        }),
                    }
                }
                if req_nui {
                    self.native_ui_generation = frame.native_ui_generation;
                    let req = frame.native_ui_request.as_str();
                    match crate::komplete_ui::load_native_ui_by_name(req, &resources, &search_dirs)
                        .and_then(|manifest| {
                            crate::komplete_ui::build_native_ui_manifest(
                                &manifest,
                                script_slot,
                                &control_ids,
                            )
                        }) {
                        Ok(session) => {
                            if !replaced {
                                self.shown = Shown::KompleteUi(Box::new(session));
                                replaced = true;
                            }
                        }
                        Err(e) => self.diagnostics.push(ir::Diagnostic {
                            impact: ir::Impact::Broken,
                            feature: "native_ui".into(),
                            detail: format!("{req}: {e}"),
                        }),
                    }
                }
                if replaced {
                    let from = self.revision;
                    self.revision += 1;
                    let full = Arc::new(self.tree().clone());
                    self.push_patch(TreePatch {
                        from_revision: from,
                        to_revision: self.revision,
                        page: None,
                        paint_order: None,
                        keys: None,
                        assets: Vec::new(),
                        styles: Vec::new(),
                        widgets: WidgetPatch::ReplaceAll(full),
                    });
                    self.frame = Some(frame.kept());
                    return false;
                }
            }
        }
        let mut resync_needed = false;
        let patch = match &mut self.shown {
            Shown::Direct(_) => return false,
            #[cfg(feature = "compat")]
            Shown::KompleteUi(_) => None,
            Shown::Lua(tree) => whole.then(|| {
                let (old_assets, old_styles, old_order_sig) = (
                    tree.assets.len(),
                    tree.styles.len(),
                    paint_order_sig(&tree.paint_order),
                );
                let (changed, page_changed, resync) = frame.apply(tree);
                resync_needed = resync;
                let keybed = crate::ui::lua::keybed(&frame.keys);
                let keys = (keybed != tree.keybed).then(|| {
                    tree.keybed = keybed;
                    KeyState::from_tree(tree)
                });
                let paint_order = paint_order_diff(old_order_sig, &tree.paint_order, true);
                (!changed.is_empty() || page_changed || keys.is_some() || paint_order.is_some())
                    .then(|| {
                        let from = self.revision;
                        self.revision += 1;
                        TreePatch::from_diff(
                            from,
                            self.revision,
                            tree,
                            changed,
                            true,
                            old_assets,
                            old_styles,
                            page_changed.then(|| tree.pages.clone()),
                            paint_order,
                            keys,
                        )
                    })
            }),
            #[cfg(feature = "compat")]
            Shown::Ksp(live) => {
                let Some(face) = faces.get(usize::from(self.slot)).and_then(Option::as_ref) else {
                    return false;
                };
                let library = RefCell::new(self.library.take());
                let meta = |p: &str| {
                    let path = path?;
                    library
                        .borrow_mut()
                        .get_or_insert_with(|| {
                            open_library(path, self.preferred_container.as_deref())
                        })
                        .meta(p)
                };
                let patch = whole.then(|| {
                    let (old_len, old_assets, old_styles, old_order_sig) = (
                        live.tree.widgets.len(),
                        live.tree.assets.len(),
                        live.tree.styles.len(),
                        paint_order_sig(&live.tree.paint_order),
                    );
                    let changes: Changes = live.refresh(face, self.slot, &*frame, &meta);
                    let same_len = live.tree.widgets.len() == old_len;
                    let paint_order =
                        paint_order_diff(old_order_sig, &live.tree.paint_order, same_len);
                    (!changes.is_empty() || paint_order.is_some()).then(|| {
                        self.waves.fill(&mut live.tree);
                        let from = self.revision;
                        self.revision += 1;
                        let mut indices: Vec<usize> = changes.widgets.iter().map(|w| w.0).collect();
                        indices.sort_unstable();
                        indices.dedup();
                        TreePatch::from_diff(
                            from,
                            self.revision,
                            &live.tree,
                            indices,
                            same_len,
                            old_assets,
                            old_styles,
                            changes.page.then(|| live.tree.pages.clone()),
                            paint_order,
                            changes.keys.then(|| KeyState::from_tree(&live.tree)),
                        )
                    })
                });
                self.library = library.into_inner();
                patch
            }
        }
        .flatten();
        if let Some(patch) = patch {
            self.push_patch(patch);
        }
        self.frame = Some(frame.kept());
        resync_needed
    }

    #[must_use]
    pub fn widget(&self, widget: usize) -> Option<(u8, u32)> {
        let Shown::Lua(_) = self.shown else {
            return None;
        };
        let id = self.tree().widgets.get(widget)?.source_id?;
        Some((self.slot, u32::try_from(id).ok()?))
    }

    pub fn tap(&mut self, widget: usize, value: f64) -> Option<Vec<(u8, i32, i64)>> {
        Some(
            self.tap_writes(widget, value)?
                .into_iter()
                .map(|(slot, id, _cell, v)| (slot, id, v))
                .collect(),
        )
    }

    pub fn tap_writes(&mut self, widget: usize, value: f64) -> Option<Vec<(u8, i32, u32, i64)>> {
        #[cfg(feature = "compat")]
        {
            let Shown::Ksp(live) = &mut self.shown else {
                return None;
            };
            let set = live.tap_writes(widget, value)?;
            if let Some(w) = live.tree.widgets.get(widget).cloned() {
                self.bump_single_widget(widget, w);
            } else {
                self.revision += 1;
            }
            Some(set)
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = (widget, value);
            None
        }
    }

    pub fn double_tap(
        &mut self,
        widget: usize,
        position: [f64; 2],
        keys: model::UiModifiers,
    ) -> Option<Vec<(u8, i32, u32, i64)>> {
        #[cfg(feature = "compat")]
        {
            let Shown::Ksp(live) = &mut self.shown else {
                return None;
            };
            live.double_tap(widget, position, nui_modifiers(keys))
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = (widget, position, keys);
            None
        }
    }

    pub fn drag(
        &mut self,
        widget: usize,
        phase: kontra_lua::nui::DragPhase,
        position: [f64; 2],
        start_position: [f64; 2],
        delta: [f64; 2],
        keys: model::UiModifiers,
    ) -> Option<Vec<(u8, i32, u32, i64)>> {
        #[cfg(feature = "compat")]
        {
            let Shown::Ksp(live) = &mut self.shown else {
                return None;
            };
            live.drag(
                widget,
                phase,
                position,
                start_position,
                delta,
                nui_modifiers(keys),
            )
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = (widget, phase, position, start_position, delta, keys);
            None
        }
    }

    #[must_use]
    pub fn has_nui_meters(&self) -> bool {
        #[cfg(feature = "compat")]
        {
            matches!(&self.shown, Shown::Ksp(live) if live.has_meters())
        }
        #[cfg(not(feature = "compat"))]
        {
            false
        }
    }

    /// Updates radio-exclusive keyswitch buttons (`Kind::Button { momentary: false }`
    /// bound to `Binding::Note`) when any pressed note matches a keyswitch key.
    fn sync_radio_keyswitches(tree: &mut model::Interface, notes: &[u8]) -> Vec<usize> {
        let active_key = notes.iter().rev().copied().find(|&note| {
            tree.widgets.iter().any(|w| {
                matches!(w.kind, model::Kind::Button { momentary: false })
                    && matches!(w.binding, model::Binding::Note { key, .. } if key == note)
            })
        });
        let Some(active_key) = active_key else {
            return Vec::new();
        };
        let mut dirty = Vec::new();
        for (idx, w) in tree.widgets.iter_mut().enumerate() {
            let model::Kind::Button { momentary: false } = w.kind else {
                continue;
            };
            let model::Binding::Note { key, .. } = w.binding else {
                continue;
            };
            let on = key == active_key;
            let next_val = Some(model::Value::Integer(i32::from(on)));
            let next_init = if on { 1.0 } else { 0.0 };
            if w.value != next_val || (w.initial_value - next_init).abs() > f64::EPSILON {
                w.value = next_val;
                w.initial_value = next_init;
                dirty.push(idx);
            }
        }
        dirty
    }

    /// Syncs a live MIDI keyswitch note onto radio-exclusive `Binding::Note`
    /// keyswitch buttons (Ample Sound, SFZ), pushing an incremental patch if
    /// any button changed.
    pub fn sync_active_keyswitch(&mut self, note: u8) -> bool {
        let dirty = Self::sync_radio_keyswitches(self.tree_mut(), &[note]);
        if dirty.is_empty() {
            return false;
        }
        let from = self.revision;
        self.revision += 1;
        let updates = dirty
            .into_iter()
            .filter_map(|i| Some((i, self.tree().widgets.get(i)?.clone())))
            .collect();
        self.push_patch(TreePatch {
            from_revision: from,
            to_revision: self.revision,
            page: None,
            paint_order: None,
            keys: None,
            assets: Vec::new(),
            styles: Vec::new(),
            widgets: WidgetPatch::InPlace(updates),
        });
        true
    }

    /// Feeds live active MIDI notes into direct faces that visualize note state
    /// (Ample Sound fretboard canvas & keyswitch bar, SFZ keyswitches, and
    /// Toontrack/SD3 pedal strips), pushing an incremental patch whenever any
    /// widget changes.
    pub fn sync_active_notes(&mut self, notes: &[u8]) -> bool {
        let mut changed = false;
        if self.tree().held_notes != notes {
            self.tree_mut().held_notes = notes.to_vec();
            changed = true;
        }
        let mut dirty_widgets = Self::sync_radio_keyswitches(self.tree_mut(), notes);
        #[cfg(feature = "compat")]
        {
            if let Some(idx) = kontra_face::ample::update_fretboard(self.tree_mut(), notes) {
                dirty_widgets.push(idx);
            }
            dirty_widgets.extend(kontra_face::toontrack::animate_kit(
                self.tree_mut(),
                notes,
                None,
            ));
        }
        if !dirty_widgets.is_empty() {
            dirty_widgets.sort_unstable();
            dirty_widgets.dedup();
            let from = self.revision;
            self.revision += 1;
            let updates = dirty_widgets
                .into_iter()
                .filter_map(|i| Some((i, self.tree().widgets.get(i)?.clone())))
                .collect();
            let keys = changed.then(|| KeyState::from_tree(self.tree()));
            self.push_patch(TreePatch {
                from_revision: from,
                to_revision: self.revision,
                page: None,
                paint_order: None,
                keys,
                assets: Vec::new(),
                styles: Vec::new(),
                widgets: WidgetPatch::InPlace(updates),
            });
            return true;
        }
        if changed {
            let from = self.revision;
            self.revision += 1;
            let keys = KeyState::from_tree(self.tree());
            self.push_patch(TreePatch {
                from_revision: from,
                to_revision: self.revision,
                page: None,
                paint_order: None,
                keys: Some(keys),
                assets: Vec::new(),
                styles: Vec::new(),
                widgets: WidgetPatch::InPlace(Vec::new()),
            });
        }
        changed
    }

    /// Syncs live held MIDI note mask + CC4 from audio [`Meters`] onto direct faces
    /// (Ample fretboard + SD3 pedal/hi-hat strips), skipping all work when unchanged.
    pub fn sync_live_midi(&mut self, notes_mask: u128, cc4: u8) -> bool {
        if !matches!(self.shown, Shown::Direct(_)) {
            return false;
        }
        let mut dirty = false;
        if notes_mask != self.last_notes_mask {
            self.last_notes_mask = notes_mask;
            let mut notes = [0u8; 128];
            let mut len = 0usize;
            let mut m = notes_mask;
            while m != 0 {
                let bit = m.trailing_zeros() as u8;
                if let Some(slot) = notes.get_mut(len) {
                    *slot = bit;
                    len += 1;
                }
                m &= m - 1;
            }
            dirty |= self.sync_active_notes(notes.get(..len).unwrap_or(&[]));
        }
        if self.last_cc4 != Some(cc4) {
            self.last_cc4 = Some(cc4);
            dirty |= self.set_kit_state(f64::from(cc4) / 127.0);
        }
        dirty
    }

    /// Drives continuous state-animation strips on a Toontrack/SD3 kit view
    /// (e.g. hi-hat CC4 openness in `0.0..=1.0`), pushing an incremental patch.
    pub fn set_kit_state(&mut self, cc4_openness: f64) -> bool {
        #[cfg(feature = "compat")]
        {
            let dirty =
                kontra_face::toontrack::animate_kit(self.tree_mut(), &[], Some(cc4_openness));
            if dirty.is_empty() {
                return false;
            }
            let from = self.revision;
            self.revision += 1;
            let updates = dirty
                .into_iter()
                .filter_map(|i| Some((i, self.tree().widgets.get(i)?.clone())))
                .collect();
            self.push_patch(TreePatch {
                from_revision: from,
                to_revision: self.revision,
                page: None,
                paint_order: None,
                keys: None,
                assets: Vec::new(),
                styles: Vec::new(),
                widgets: WidgetPatch::InPlace(updates),
            });
            true
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = cc4_openness;
            false
        }
    }

    /// Feeds live `[L, R]` audio peak levels (index 0 = Main, 1.. = buses) into a
    /// `native_ui` page, pushing an incremental [`TreePatch`] only if any widget changed.
    pub fn set_meters(&mut self, levels: &[[f64; 2]], path: Option<&Path>) -> bool {
        #[cfg(feature = "compat")]
        {
            let Shown::Ksp(live) = &mut self.shown else {
                return false;
            };
            if !live.has_meters() {
                return false;
            }
            let library = RefCell::new(self.library.take());
            let meta = |p: &str| {
                let path = path?;
                library
                    .borrow_mut()
                    .get_or_insert_with(|| open_library(path, self.preferred_container.as_deref()))
                    .meta(p)
            };
            let (old_len, old_assets, old_styles, old_order_len) = (
                live.tree.widgets.len(),
                live.tree.assets.len(),
                live.tree.styles.len(),
                live.tree.paint_order.as_ref().map(Vec::len),
            );
            let dirty = live.set_meters(levels, &meta);
            self.library = library.into_inner();
            if dirty.is_empty() {
                return false;
            }
            let from = self.revision;
            self.revision += 1;
            let mut indices: Vec<usize> = dirty.into_iter().map(|w| w.0).collect();
            indices.sort_unstable();
            indices.dedup();
            let same_len = live.tree.widgets.len() == old_len;
            let paint_order = (live.tree.paint_order.as_ref().map(Vec::len) != old_order_len
                || !same_len)
                .then(|| live.tree.paint_order.clone());
            let patch = TreePatch::from_diff(
                from,
                self.revision,
                &live.tree,
                indices,
                same_len,
                old_assets,
                old_styles,
                None,
                paint_order,
                None,
            );
            self.push_patch(patch);
            true
        }
        #[cfg(not(feature = "compat"))]
        {
            let _ = (levels, path);
            false
        }
    }

    #[must_use]
    pub fn param(
        &self,
        widget: usize,
        value: f64,
    ) -> Option<(kontra_engine::ir::Scope, kontra_engine::ir::ParamAddr, f32)> {
        let w = self.tree().widgets.get(widget)?;
        let model::Binding::Param(binding) = w.binding else {
            return None;
        };
        Some((
            binding.scope,
            binding.addr,
            binding.to_physical(value, w.range()),
        ))
    }

    pub(crate) fn apply_param_value(
        &mut self,
        widget: usize,
        value: f64,
    ) -> Option<(kontra_engine::ir::Scope, kontra_engine::ir::ParamAddr, f32)> {
        let (next, param_val) = {
            let w = self.tree().widgets.get(widget)?;
            let next = match w.value {
                Some(model::Value::Integer(_)) => model::Value::Integer(value.round() as i32),
                _ => model::Value::Real(value),
            };
            // Normalize multi-item `Kind::Menu` / multi-state `<button>` indices across
            // `0..=(len - 1)` instead of letting `ParamBinding::to_physical` clamp `1..N` onto `1.0`.
            let pv = match &w.kind {
                model::Kind::Menu { items } if items.len() > 1 => {
                    let max_idx = (items.len() - 1) as f64;
                    (value / max_idx).clamp(0.0, 1.0)
                }
                _ => match next {
                    model::Value::Integer(v) => f64::from(v),
                    _ => value,
                },
            };
            (next, pv)
        };
        let param = self.param(widget, param_val)?;
        let updated = {
            let w = self.tree_mut().widgets.get_mut(widget)?;
            (w.value.as_ref() != Some(&next)).then(|| {
                w.value = Some(next);
                w.clone()
            })
        };
        if let Some(w) = updated {
            self.bump_single_widget(widget, w);
        }
        Some(param)
    }

    /// Updates a Falcon XML macro-page widget on a script-free [`Shown::Direct`] view
    /// and returns `(macro_id, value)` for the engine's `ir::Source::Macro` channel.
    pub(crate) fn apply_direct_macro(&mut self, widget: usize, value: f64) -> Option<(u16, f32)> {
        if !matches!(self.shown, Shown::Direct(_)) || self.tree().source != model::Source::FalconLua
        {
            return None;
        }
        let (macro_id, next, out_val) = {
            let w = self.tree().widgets.get(widget)?;
            let macro_id = u16::try_from(w.source_id?).ok()?;
            match &w.kind {
                model::Kind::Button { .. } | model::Kind::Switch => {
                    let on = value > 0.5;
                    (
                        macro_id,
                        model::Value::Integer(i32::from(on)),
                        if on { 1.0 } else { 0.0 },
                    )
                }
                model::Kind::Menu { .. } => {
                    let v = value.round() as i32;
                    (macro_id, model::Value::Integer(v), f64::from(v))
                }
                model::Kind::Knob { range, .. }
                | model::Kind::Slider { range, .. }
                | model::Kind::ValueEdit { range, .. } => {
                    let v = value.clamp(range.min, range.max);
                    (macro_id, model::Value::Real(v), v)
                }
                _ => return None,
            }
        };
        let updated = {
            let w = self.tree_mut().widgets.get_mut(widget)?;
            (w.value.as_ref() != Some(&next)).then(|| {
                w.value = Some(next);
                w.clone()
            })
        };
        if let Some(w) = updated {
            self.bump_single_widget(widget, w);
        }
        Some((macro_id, out_val as f32))
    }

    /// Switches active tab panels on a multi-tab DecentSampler direct face (`ds_tab_btn_{i}`).
    pub(crate) fn apply_direct_tab_switch(&mut self, widget: usize) -> bool {
        if !matches!(self.shown, Shown::Direct(_)) {
            return false;
        }
        let Some(tab_idx) = self
            .tree()
            .widgets
            .get(widget)
            .and_then(|w| w.name.strip_prefix("ds_tab_btn_"))
            .and_then(|s| s.parse::<usize>().ok())
        else {
            return false;
        };
        let mut updates = Vec::new();
        for (idx, w) in self.tree_mut().widgets.iter_mut().enumerate() {
            if let Some(p_idx) = w
                .name
                .strip_prefix("ds_tab_panel_")
                .and_then(|s| s.parse::<usize>().ok())
            {
                let hide = p_idx != tab_idx;
                if w.hidden != hide {
                    w.hidden = hide;
                    updates.push((idx, w.clone()));
                }
            } else if let Some(b_idx) = w
                .name
                .strip_prefix("ds_tab_btn_")
                .and_then(|s| s.parse::<usize>().ok())
            {
                let active = b_idx == tab_idx;
                let next_val = Some(model::Value::Integer(i32::from(active)));
                let next_bg = Some(if active {
                    model::Rgba::rgb(0x004a_7ca8)
                } else {
                    model::Rgba::rgb(0x0028_2c34)
                });
                if w.value != next_val || w.colors.background != next_bg {
                    w.value = next_val;
                    w.colors.background = next_bg;
                    updates.push((idx, w.clone()));
                }
            }
        }
        if !updates.is_empty() {
            let from = self.revision;
            self.revision += 1;
            self.push_patch(TreePatch {
                from_revision: from,
                to_revision: self.revision,
                page: None,
                paint_order: None,
                keys: None,
                assets: Vec::new(),
                styles: Vec::new(),
                widgets: WidgetPatch::InPlace(updates),
            });
        }
        true
    }

    /// Updates a `Binding::Cc` widget (e.g. SFZ `<control>` knob) and returns `(cc, value_0_127)`.
    pub(crate) fn apply_cc_value(&mut self, widget: usize, value: f64) -> Option<(u8, u8)> {
        let (cc, clamped, cc_val) = {
            let w = self.tree().widgets.get(widget)?;
            let model::Binding::Cc { cc } = w.binding else {
                return None;
            };
            let (lo, hi) = w.range().map_or((0.0, 127.0), |r| (r.min, r.max));
            let c = value.clamp(lo.min(hi), lo.max(hi));
            let norm = if (hi - lo).abs() > 1e-9 {
                ((c - lo) / (hi - lo)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (cc, c, (norm * 127.0).round().clamp(0.0, 127.0) as u8)
        };
        let next = model::Value::Real(clamped);
        let updated = {
            let w = self.tree_mut().widgets.get_mut(widget)?;
            (w.value.as_ref() != Some(&next)).then(|| {
                w.value = Some(next);
                w.clone()
            })
        };
        if let Some(w) = updated {
            self.bump_single_widget(widget, w);
        }
        Some((cc, cc_val))
    }

    #[must_use]
    pub fn control(&self, widget: usize, value: f64) -> Option<(u8, i32, i64)> {
        if matches!(self.shown, Shown::Direct(_)) {
            return None;
        }
        let w = self.tree().widgets.get(widget)?;
        let id = w.source_id?;
        let value = match w.value {
            Some(model::Value::Real(_) | model::Value::Reals(_)) => value.to_bits() as i64,
            _ => value.round() as i64,
        };
        Some((self.slot, id, value))
    }
}

struct Look {
    id: (u8, i32),
    present: bool,
    value: Option<i64>,
    generation: u32,
    pars: Vec<(i32, i32)>,
    texts: Vec<(i32, Text)>,
    menu: Vec<MenuItem>,
}

type CellRead<T> = ((u8, u32), T);

type ArrayRead = (u32, bool, Box<[f64]>);

#[derive(Clone)]
struct MenuRead {
    n: u32,
    revision: Option<u32>,
    fresh: bool,
    items: Vec<Text>,
}

/// What a part's [`Live`] reads of its script, copied out of the engine on the audio thread.
pub struct LookFrame {
    pub(crate) part: usize,
    pub(crate) generation: u64,
    pub(crate) applied_seq: u64,
    pub(crate) ui_epoch: u64,
    pub(crate) telemetry_epoch: u64,
    pub(crate) telemetry_only: bool,
    /// A headless frame has no UI buffers. Never recycle it as a view frame.
    pub(crate) faults_only: bool,
    slot: u8,
    looks: Box<[Look]>,
    cells: Box<[CellRead<Option<i64>>]>,
    strings: Box<[CellRead<Text>]>,
    page: Option<Page>,
    widgets: Box<[Option<WidgetLook>]>,
    geoms: Box<[Option<WidgetGeom>]>,
    lua_page: Option<PageGeom>,
    reads: Vec<u32>,
    texts: Box<[(u32, bool, Text)]>,
    images: Box<[(u32, bool, Text)]>,
    arrays: Box<[ArrayRead]>,
    menus: Box<[MenuRead]>,
    fonts: Arc<[String]>,
    keys: Vec<Key>,
    pressed_support: bool,
    message: Text,
    lua_rev: Option<u64>,
    lua_geom_rev: Option<u64>,
    lua_page_rev: Option<u64>,
    pub(crate) komplete_ui_generation: u32,
    pub(crate) komplete_ui_request: Text,
    pub(crate) native_ui_generation: u32,
    pub(crate) native_ui_request: Text,
    pub(crate) script_faults: Box<[Option<Faults>]>,
    pub(crate) runtime_gaps: kontra_engine::RuntimeGapSnapshot,
    state: Filled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Filled {
    No,
    Whole,
    Overflowed,
}

fn sort_dedup<T: Ord>(v: &mut Vec<T>) {
    v.sort_unstable();
    v.dedup();
}

impl LookFrame {
    fn empty(slot: u8) -> Self {
        Self {
            part: 0,
            generation: 0,
            applied_seq: 0,
            ui_epoch: 0,
            telemetry_epoch: 0,
            telemetry_only: false,
            faults_only: false,
            slot,
            looks: Box::default(),
            cells: Box::default(),
            strings: Box::default(),
            page: None,
            widgets: Box::default(),
            geoms: Box::default(),
            lua_page: None,
            reads: Vec::new(),
            texts: Box::default(),
            images: Box::default(),
            arrays: Box::default(),
            menus: Box::default(),
            fonts: Arc::from([]),
            keys: Vec::new(),
            pressed_support: false,
            message: Text::EMPTY,
            lua_rev: None,
            lua_geom_rev: None,
            lua_page_rev: None,
            komplete_ui_generation: 0,
            komplete_ui_request: Text::EMPTY,
            native_ui_generation: 0,
            native_ui_request: Text::EMPTY,
            script_faults: Box::default(),
            runtime_gaps: kontra_engine::RuntimeGapSnapshot::default(),
            state: Filled::No,
        }
    }

    /// Pre-allocated frame for viewless scripted parts or Komplete UI sessions
    /// that still need runtime `load_komplete_ui` / `load_native_ui` requests
    /// and live `script_faults()` snapshots without audio-thread allocation.
    pub(crate) fn for_komplete_ui(slot: u8, script_count: usize) -> Box<Self> {
        Box::new(Self {
            script_faults: vec![None; script_count].into_boxed_slice(),
            ..Self::empty(slot)
        })
    }

    /// Pre-allocated frame for a part with scripts but no UI view, carrying
    /// live `script_faults()` and `runtime_gaps()` back from the audio thread.
    pub(crate) fn faults_only(script_count: usize) -> Box<Self> {
        let mut frame = Self::for_komplete_ui(0, script_count);
        frame.telemetry_only = true;
        frame.faults_only = true;
        frame
    }

    /// Control-thread helper to grow `script_faults` storage after hot-adding a script slot.
    pub(crate) fn ensure_script_slots(&mut self, script_count: usize) {
        if self.script_faults.len() != script_count {
            self.script_faults = vec![None; script_count].into_boxed_slice();
        }
    }

    /// Whether the last [`Self::fill`] completed without overflowing any buffer.
    #[must_use]
    pub(crate) fn is_whole(&self) -> bool {
        self.state == Filled::Whole
    }

    #[cfg(feature = "compat")]
    fn new(slot: u8, live: &Live, face: &Face, now: &dyn Looks) -> Box<Self> {
        let (ids, cells, strings) = live.reads(face);
        let mut ids: Vec<_> = ids.into_iter().map(|id| (slot, id)).collect();
        let mut cells: Vec<_> = cells.into_iter().map(|c| (slot, c)).collect();
        let mut strings: Vec<_> = strings.into_iter().map(|c| (slot, c)).collect();
        for (owner, id, storage) in live.sibling_reads(face) {
            ids.push((owner, id));
            match storage {
                kontra_ksp::Cells::Int { base, len } | kontra_ksp::Cells::Real { base, len } => {
                    cells.extend((base..base + len).map(|c| (owner, c)))
                }
                kontra_ksp::Cells::Text { base, .. } => strings.push((owner, base)),
                _ => {}
            }
        }
        sort_dedup(&mut ids);
        sort_dedup(&mut cells);
        sort_dedup(&mut strings);
        let looks = ids
            .into_iter()
            .map(|id| {
                let l = now.control_look(id.0, id.1);
                let cap = |n: usize| (n * ROOM).max(MIN_ROOM);
                Look {
                    id,
                    present: false,
                    value: None,
                    generation: 0,
                    pars: Vec::with_capacity(cap(l.as_ref().map_or(0, |l| l.pars.len()))),
                    texts: Vec::with_capacity(cap(l.as_ref().map_or(0, |l| l.texts.len()))),
                    menu: Vec::with_capacity(cap(l.as_ref().map_or(0, |l| l.menu.len()))),
                }
            })
            .collect();
        Box::new(Self {
            looks,
            cells: cells.into_iter().map(|c| (c, None)).collect(),
            strings: strings.into_iter().map(|c| (c, Text::EMPTY)).collect(),
            fonts: (FIRST_FONT..)
                .map_while(|id| now.font(slot, id).map(str::to_owned))
                .collect(),
            keys: now.keys().to_vec(),
            pressed_support: now.pressed_support(),
            message: Text::from_str_cut(now.message()).0,
            ..Self::empty(slot)
        })
    }

    fn lua(slot: u8, tree: &model::Interface) -> Box<Self> {
        let indexed = || (0u32..).zip(&tree.widgets);
        Box::new(Self {
            widgets: vec![None; tree.widgets.len()].into(),
            geoms: vec![None; tree.widgets.len()].into(),
            reads: readable(tree),
            texts: indexed()
                .filter(|(_, w)| worded(&w.kind) || matches!(w.kind, model::Kind::Menu { .. }))
                .map(|(n, _)| (n, false, Text::EMPTY))
                .collect(),
            images: indexed()
                .filter(|(_, w)| w.images.iter().any(|i| i.role == model::Role::Background))
                .map(|(n, _)| (n, false, Text::EMPTY))
                .collect(),
            arrays: indexed()
                .filter_map(|(n, w)| match &w.kind {
                    model::Kind::Table { cells, .. } => {
                        Some((n, false, cells.clone().into_boxed_slice()))
                    }
                    model::Kind::Xy { cursors, .. } => {
                        let init = match &w.value {
                            Some(model::Value::Reals(v)) if !v.is_empty() => v.clone(),
                            _ => vec![0.5; ((*cursors).max(1) as usize) * 2],
                        };
                        Some((n, false, init.into_boxed_slice()))
                    }
                    _ => None,
                })
                .collect(),
            menus: indexed()
                .filter_map(|(n, w)| match &w.kind {
                    model::Kind::Menu { items } => Some(MenuRead {
                        n,
                        revision: None,
                        fresh: false,
                        items: Vec::with_capacity((items.len() * ROOM).max(MIN_ROOM)),
                    }),
                    _ => None,
                })
                .collect(),
            keys: Vec::with_capacity(128),
            ..Self::empty(slot)
        })
    }

    fn apply(&mut self, tree: &mut model::Interface) -> (Vec<usize>, bool, bool) {
        let mut texts = self.texts.iter().filter(|t| t.1).peekable();
        let mut changed = Vec::new();
        let mut page_changed = false;
        if let Some(pg) = self.lua_page.take()
            && let Some(p) = tree.pages.first_mut()
        {
            let next_size = model::Size {
                width: pg.width,
                height: pg.height,
            };
            if p.size != next_size {
                p.size = next_size;
                page_changed = true;
            }
        }
        for (n, geom) in self.geoms.iter_mut().enumerate() {
            let Some(g) = geom.take() else { continue };
            let Some(w) = tree.widgets.get_mut(n) else {
                continue;
            };
            let next_rect = model::Rect {
                x: g.x,
                y: g.y,
                width: if g.sized[0] { g.width } else { w.rect.width },
                height: if g.sized[1] { g.height } else { w.rect.height },
            };
            let mut dirty = false;
            if w.rect != next_rect {
                w.rect = next_rect;
                dirty = true;
            }
            if w.z != g.z {
                w.z = g.z;
                dirty = true;
            }
            if let Some(vp) = g.viewport
                && w.viewport != Some(vp)
            {
                w.viewport = Some(vp);
                dirty = true;
            }
            if dirty {
                changed.push(n);
            }
        }
        for m in self.menus.iter().filter(|m| m.fresh) {
            if let Some(model::Kind::Menu { items }) =
                tree.widgets.get_mut(m.n as usize).map(|w| &mut w.kind)
            {
                let now: Vec<model::MenuItem> = (1..)
                    .zip(&m.items)
                    .map(|(value, text)| model::MenuItem {
                        text: text.as_str().to_owned(),
                        value,
                        visible: true,
                    })
                    .collect();
                if *items != now {
                    *items = now;
                    changed.push(m.n as usize);
                }
            }
        }
        for (n, look) in self.widgets.iter_mut().enumerate() {
            let text = texts.next_if(|t| t.0 as usize == n).map(|t| t.2.as_str());
            if let Some(look) = look.take()
                && crate::ui::lua::apply(tree, n, look, text)
            {
                changed.push(n);
            }
        }
        for (n, _, path) in self.images.iter().filter(|i| i.1) {
            if crate::ui::lua::picture(tree, *n as usize, path.as_str()) {
                changed.push(*n as usize);
            }
        }
        for (n, has, cells) in &self.arrays {
            if *has
                && let Some(w) = tree.widgets.get_mut(*n as usize)
                && !matches!(&w.value, Some(model::Value::Reals(old)) if old.as_slice() == cells.as_ref())
            {
                w.value = Some(model::Value::Reals(cells.to_vec()));
                changed.push(*n as usize);
            }
        }
        let reads = readable(tree);
        let resync = reads != self.reads;
        if resync {
            self.reads = reads;
            // A hidden panel may have just become visible with children mutated in the
            // same callback (`rev` unchanged); clear `lua_rev` so the follow-up look
            // refreshes every newly-readable child.
            self.lua_rev = None;
        }
        sort_dedup(&mut changed);
        (changed, page_changed, resync)
    }

    /// Copies the reads out of `engine`; on the audio thread, in place.
    pub(crate) fn fill(&mut self, engine: &Engine) {
        for (i, dst) in self.script_faults.iter_mut().enumerate() {
            *dst = u8::try_from(i)
                .ok()
                .and_then(|s| engine.vm(s))
                .map(kontra_engine::Vm::faults);
        }
        self.runtime_gaps.clone_from(engine.runtime_gaps());
        if self.telemetry_only {
            self.state = Filled::Whole;
            return;
        }
        let mut whole = true;
        for l in &mut *self.looks {
            let Some(c) = engine.control_look(l.id.0, l.id.1) else {
                l.present = false;
                continue;
            };
            l.value = c.value;
            if !l.present || l.generation != c.generation {
                let copied = copy(&mut l.pars, c.pars)
                    & copy(&mut l.texts, c.texts)
                    & copy(&mut l.menu, c.menu);
                if !copied {
                    // Do not record an incomplete look as current: the grown
                    // frame must copy every control again from scratch.
                    l.present = false;
                    l.generation = 0;
                    whole = false;
                    continue;
                }
            }
            l.present = true;
            l.generation = c.generation;
        }
        for (cell, value) in &mut *self.cells {
            *value = engine.script_cell_in(cell.0, cell.1 as usize);
        }
        for (cell, text) in &mut *self.strings {
            *text = engine
                .vm(cell.0)
                .and_then(|vm| vm.text(cell.1 as usize))
                .copied()
                .unwrap_or(Text::EMPTY);
        }
        self.page = engine.page(self.slot).copied();
        let vm = engine.vm(self.slot);
        whole &= copy(&mut self.keys, engine.keys());
        self.pressed_support = engine.key_pressed_support();
        self.message = Text::from_str_cut(engine.last_message()).0;
        self.komplete_ui_generation = engine.komplete_ui_generation();
        self.komplete_ui_request = Text::from_str_cut(engine.komplete_ui_request().unwrap_or("")).0;
        self.native_ui_generation = engine.native_ui_generation();
        self.native_ui_request = Text::from_str_cut(engine.native_ui_request().unwrap_or("")).0;
        let (lua_rev, lua_geom_rev, lua_page_rev) =
            vm.map_or((0, 0, 0), kontra_engine::Vm::ui_revisions);
        let mut geom_changed = false;
        let mut page_changed = false;
        if !self.geoms.is_empty() {
            geom_changed = lua_geom_rev > 0 && self.lua_geom_rev != Some(lua_geom_rev);
            if geom_changed {
                if let Some(vm) = vm {
                    for (n, slot) in self.geoms.iter_mut().enumerate() {
                        *slot = u32::try_from(n).ok().and_then(|i| vm.widget_geom(i));
                    }
                }
            } else {
                for slot in &mut *self.geoms {
                    *slot = None;
                }
            }
            page_changed = lua_page_rev > 0 && self.lua_page_rev != Some(lua_page_rev);
            if page_changed {
                self.lua_page = vm.and_then(kontra_engine::Vm::page_geom);
            } else {
                self.lua_page = None;
            }
        }
        let lua_unchanged =
            !self.widgets.is_empty() && lua_rev > 0 && self.lua_rev == Some(lua_rev);
        if lua_unchanged {
            for look in &mut *self.widgets {
                *look = None;
            }
            for (_, has, _) in &mut *self.texts {
                *has = false;
            }
            for (_, has, _) in &mut *self.images {
                *has = false;
            }
            for (_, has, _) in &mut *self.arrays {
                *has = false;
            }
            for m in &mut *self.menus {
                m.fresh = false;
            }
        } else {
            for &n in &self.reads {
                if let Some(look) = self.widgets.get_mut(n as usize) {
                    *look = engine.widget(self.slot, n);
                }
            }
            let reads = &self.reads;
            let visible = |n: &u32| reads.binary_search(n).is_ok();
            for (n, has, text) in &mut *self.texts {
                *has = visible(n) && engine.widget_text(self.slot, *n, text);
            }
            for (n, has, path) in &mut *self.images {
                *has = visible(n) && engine.widget_image(self.slot, *n, path);
            }
            for (n, has, cells) in &mut *self.arrays {
                *has = visible(n) && vm.is_some_and(|vm| vm.widget_cells(*n, cells));
            }
            for m in &mut *self.menus {
                m.fresh = false;
                let look = visible(&m.n)
                    .then(|| self.widgets.get(m.n as usize).copied().flatten())
                    .flatten();
                let (Some(look), Some(vm)) = (look, vm) else {
                    continue;
                };
                if m.revision == Some(look.items) {
                    continue;
                }
                m.items.clear();
                let mut text = Text::EMPTY;
                let mut fits = true;
                while vm.widget_item(m.n, m.items.len() as u32, &mut text) {
                    if m.items.len() == m.items.capacity() {
                        fits = false;
                        break;
                    }
                    m.items.push(text);
                }
                whole &= fits;
                m.fresh = fits;
                m.revision = fits.then_some(look.items);
            }
            if whole && !self.widgets.is_empty() && lua_rev > 0 {
                self.lua_rev = Some(lua_rev);
            }
        }
        if whole {
            if geom_changed {
                self.lua_geom_rev = Some(lua_geom_rev);
            }
            if page_changed {
                self.lua_page_rev = Some(lua_page_rev);
            }
        }
        self.state = if whole {
            Filled::Whole
        } else {
            Filled::Overflowed
        };
    }

    fn kept(self: Box<Self>) -> Box<Self> {
        match self.state {
            Filled::Overflowed => self.grown(),
            Filled::No | Filled::Whole => self,
        }
    }

    fn grown(&self) -> Box<Self> {
        Box::new(Self {
            looks: self
                .looks
                .iter()
                .map(|l| Look {
                    id: l.id,
                    present: false,
                    value: None,
                    generation: 0,
                    pars: Vec::with_capacity(l.pars.capacity() * 2),
                    texts: Vec::with_capacity(l.texts.capacity() * 2),
                    menu: Vec::with_capacity(l.menu.capacity() * 2),
                })
                .collect(),
            cells: self.cells.clone(),
            strings: self.strings.clone(),
            widgets: self.widgets.clone(),
            geoms: self.geoms.clone(),
            reads: self.reads.clone(),
            arrays: self.arrays.clone(),
            menus: self
                .menus
                .iter()
                .map(|m| MenuRead {
                    revision: None,
                    fresh: false,
                    items: Vec::with_capacity(m.items.capacity() * 2),
                    ..*m
                })
                .collect(),
            texts: self.texts.clone(),
            images: self.images.clone(),
            fonts: Arc::clone(&self.fonts),
            keys: {
                let mut keys = Vec::with_capacity(self.keys.capacity().saturating_mul(2));
                keys.extend_from_slice(&self.keys);
                keys
            },
            script_faults: self.script_faults.clone(),
            runtime_gaps: self.runtime_gaps.clone(),
            telemetry_epoch: 0,
            telemetry_only: false,
            faults_only: false,
            state: Filled::No,
            ..*self
        })
    }

    pub(crate) fn unfilled(&mut self) {
        (
            self.applied_seq,
            self.ui_epoch,
            self.telemetry_epoch,
            self.state,
        ) = (0, 0, 0, Filled::No);
    }

    #[cfg(feature = "compat")]
    fn lookup<'a, T>(&self, slot: u8, list: &'a [CellRead<T>], n: usize) -> Option<&'a T> {
        let key = (slot, u32::try_from(n).ok()?);
        let at = list.binary_search_by_key(&key, |c| c.0).ok()?;
        Some(&list.get(at)?.1)
    }
}

fn worded(kind: &model::Kind) -> bool {
    matches!(
        kind,
        model::Kind::Label
            | model::Kind::ValueEdit { .. }
            | model::Kind::Knob { .. }
            | model::Kind::FileSelector { .. }
            | model::Kind::TextEdit
    )
}

fn readable(tree: &model::Interface) -> Vec<u32> {
    (0u32..)
        .zip(&tree.widgets)
        .filter_map(|(n, w)| w.parent.is_none_or(|p| tree.visible(p)).then_some(n))
        .collect()
}

fn copy<T: Copy>(to: &mut Vec<T>, from: &[T]) -> bool {
    if from.len() > to.capacity() {
        return false;
    }
    to.clear();
    to.extend_from_slice(from);
    true
}

#[cfg(feature = "compat")]
impl Looks for LookFrame {
    fn exposed_controls(&self, slot: u8) -> bool {
        slot != self.slot && self.looks.binary_search_by_key(&slot, |l| l.id.0).is_ok()
    }

    fn control_look(&self, slot: u8, id: i32) -> Option<ControlLook<'_>> {
        let n = self
            .looks
            .binary_search_by_key(&(slot, id), |l| l.id)
            .ok()?;
        let l = self.looks.get(n).filter(|l| l.present)?;
        Some(ControlLook {
            value: l.value,
            pars: &l.pars,
            texts: &l.texts,
            menu: &l.menu,
            generation: l.generation,
        })
    }

    fn script_cell_in(&self, slot: u8, n: usize) -> Option<i64> {
        *self.lookup(slot, &self.cells, n)?
    }

    fn script_text_in(&self, slot: u8, n: usize) -> Option<&str> {
        Some(self.lookup(slot, &self.strings, n)?.as_str())
    }

    fn page(&self, slot: u8) -> Option<&Page> {
        self.page.as_ref().filter(|_| slot == self.slot)
    }

    fn font(&self, slot: u8, id: i32) -> Option<&str> {
        let n = usize::try_from(id.checked_sub(FIRST_FONT)?).ok()?;
        self.fonts
            .get(n)
            .filter(|_| slot == self.slot)
            .map(String::as_str)
    }

    fn keys(&self) -> &[Key] {
        &self.keys
    }

    fn pressed_support(&self) -> bool {
        self.pressed_support
    }

    fn message(&self) -> &str {
        self.message.as_str()
    }
}

/// Whether the parts' interfaces are on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interfaces {
    Shown,
    Hidden,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Airy Soul (Conflux): the folded Chords player's `make_perfview` page
    /// (slot 3) must not win over the synth's own Creator Tools view (slot 4).
    #[test]
    fn the_instruments_own_view_wins_over_a_folded_players() {
        let ranks = [2, 2, 2, 1, 0, 2];
        assert_eq!(candidates(6, |s| ranks[s]), [4, 3, 0, 1, 2, 5]);
    }

    #[cfg(feature = "compat")]
    #[test]
    #[ignore = "set KONTRA_NATIVE_MULTI to the installed multi's instrument slot"]
    fn installed_native_page_copies_exposed_controls() {
        use kontra_stream::{Store, StoreConfig};
        let path = std::path::PathBuf::from(std::env::var_os("KONTRA_NATIVE_MULTI").unwrap());
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let loaded = crate::instrument::load(&path, 48000, &mut store).unwrap();
        let mut engine = Engine::new(std::sync::Arc::new(loaded.plan), store.client(), 48000);
        let mut view = View::of(&loaded.faces, &loaded.pages, &engine, Some(&path)).unwrap();
        let slot = loaded
            .faces
            .iter()
            .position(|f| f.as_ref().is_some_and(Face::has_native))
            .unwrap();
        if view.active_perf_slot() != slot {
            assert!(view.set_perf_slot(slot));
        }
        assert!(
            view.tree().unsupported.is_empty(),
            "{:?}",
            view.tree().unsupported
        );
        let mut frame = view.frame.take().unwrap();
        frame.fill(&engine);
        assert!(frame.is_whole());
        let mut checked = 0;
        for look in &frame.looks {
            let (owner, id) = look.id;
            if owner == frame.slot {
                continue;
            }
            assert!(frame.exposed_controls(owner));
            assert_eq!(
                frame.control_look(owner, id).unwrap().value,
                engine.control_look(owner, id).unwrap().value
            );
            checked += 1;
        }
        assert!(checked > 0);
        view.refresh(&loaded.faces, Some(&path), frame);
        let taps: Vec<_> = view
            .tree()
            .widgets
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.hidden && w.name.starts_with("native_ui tap"))
            .map(|(i, _)| i)
            .collect();
        let mut routed = 0;
        for tap in taps {
            for press in [1., 0.] {
                for (owner, id, cell, value) in view.tap_writes(tap, press).unwrap_or_default() {
                    if usize::from(owner) == slot {
                        continue;
                    }
                    engine.set_click(owner, id, [false; 3], cell);
                    engine.set_control(owner, id, value);
                    routed += 1;
                }
            }
        }
        let mut frame = view.frame.take().unwrap();
        frame.fill(&engine);
        assert!(frame.is_whole());
        view.refresh(&loaded.faces, Some(&path), frame);
        eprintln!("page {slot}, {checked} exposed controls, {routed} sibling writes");
        assert!(routed > 0);
    }

    #[test]
    fn copied_table_cells_update_the_live_tree() {
        let page = kontra_lua::compile(r#"Table{"curve", 2, 0, 0, 1, false}"#, &[], &[])
            .unwrap()
            .ui;
        let mut tree = crate::ui::lua::tree(&page, &|_| None);
        let mut frame = LookFrame::lua(0, &tree);
        frame.arrays[0].1 = true;
        frame.arrays[0].2.copy_from_slice(&[0.25, 0.75]);
        assert!(!frame.apply(&mut tree).0.is_empty());
        assert_eq!(
            tree.widgets[0].value,
            Some(model::Value::Reals(vec![0.25, 0.75]))
        );
        assert!(frame.apply(&mut tree).0.is_empty());
    }

    #[test]
    fn an_outgrown_ksp_frame_grows_buffers_and_forgets_partial_looks() {
        let mut frame = LookFrame::empty(0);
        frame.looks = vec![Look {
            id: (0, 1),
            present: true,
            value: Some(1),
            generation: 3,
            pars: Vec::with_capacity(2),
            texts: Vec::with_capacity(2),
            menu: Vec::with_capacity(2),
        }]
        .into_boxed_slice();
        frame.keys = Vec::with_capacity(2);
        frame.state = Filled::Overflowed;
        let frame = Box::new(frame).kept();
        assert!(frame.state == Filled::No);
        assert_eq!(frame.keys.capacity(), 4);
        assert!(!frame.looks[0].present);
        assert_eq!(frame.looks[0].generation, 0);
        assert_eq!(frame.looks[0].pars.capacity(), 4);
        assert_eq!(frame.looks[0].texts.capacity(), 4);
        assert_eq!(frame.looks[0].menu.capacity(), 4);
    }

    #[test]
    fn an_outgrown_lua_frame_comes_back_with_more_room() {
        let page = kontra_lua::compile(r#"Menu{"m", {"a"}}"#, &[], &[])
            .unwrap()
            .ui;
        let tree = crate::ui::lua::tree(&page, &|_| None);
        let mut frame = LookFrame::lua(0, &tree);
        let room = frame.menus[0].items.capacity();
        frame.state = Filled::Overflowed;
        let frame = frame.kept();
        assert_eq!(frame.menus[0].items.capacity(), room * 2);
        assert!(frame.state == Filled::No);
    }

    #[test]
    fn copied_menu_items_replace_the_dropdown() {
        let page = kontra_lua::compile(r#"Menu{"m", {"a"}}"#, &[], &[])
            .unwrap()
            .ui;
        let mut tree = crate::ui::lua::tree(&page, &|_| None);
        let mut frame = LookFrame::lua(0, &tree);
        let menu = &mut frame.menus[0];
        menu.items
            .extend([Text::from_str_cut("a").0, Text::from_str_cut("b").0]);
        menu.fresh = true;
        assert!(!frame.apply(&mut tree).0.is_empty());
        let model::Kind::Menu { items } = &tree.widgets[0].kind else {
            panic!("a menu");
        };
        let texts: Vec<_> = items.iter().map(|i| (i.text.as_str(), i.value)).collect();
        assert_eq!(texts, [("a", 1), ("b", 2)]);
        assert!(frame.apply(&mut tree).0.is_empty());
    }

    #[test]
    fn lua_rev_resyncs_newly_revealed_panel_child_mutated_in_same_callback() {
        use crate::rack::{Rack, Store, StoreConfig, ir};

        let source = r#"
            local tab = Panel{"Tab", bounds={0, 0, 200, 100}, visible=false}
            local child = tab:Knob{"Cutoff", 0.2, 0, 1, pos={10, 10}}
            local show = OnOffButton{"Show", false, pos={0, 110}}
            show.changed = function(self)
                child.value = 0.85
                tab.visible = true
            end
        "#;
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 64);
        let mut inst = ir::Instrument::DEFAULT;
        inst.scripts.push(ir::Script {
            name: "main".into(),
            slot: 0,
            dialect: ir::Dialect::Lua,
            source: source.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        rack.load_ir(0, inst, None).unwrap();
        for _ in 0..2 {
            rack.tick();
            audio.process(64, &[]);
        }
        rack.tick();
        let view0 = rack.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
        assert!(view0.tree().widgets[0].hidden);
        assert_eq!(view0.tree().widgets[1].value, Some(model::Value::Real(0.2)));

        // Trigger show button (widget 2): mutates child.value = 0.85 AND tab.visible = true in one callback.
        rack.control(0, 2, None, 1.0, model::UiModifiers::default());
        // Pass 1: LookFrame reads tab (visible=true), expands reads -> sets look_needed=true & resets lua_rev.
        // Pass 2: follow-up LookFrame reads newly-revealed child (0.85) even with unchanged rev.
        for _ in 0..4 {
            audio.process(64, &[]);
            rack.tick();
        }
        let view = rack.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
        assert!(!view.tree().widgets[0].hidden);
        assert_eq!(
            view.tree().widgets[1].value,
            Some(model::Value::Real(0.85)),
            "newly-revealed child mutated in same callback must not remain stale"
        );
    }

    #[test]
    fn lua_runtime_geometry_z_viewport_and_page_size_sync_via_look_frame() {
        use crate::rack::{Rack, Store, StoreConfig, ir};

        let source = r#"
            setSize(400, 200)
            local a = Label{"A", bounds={10, 20, 80, 30}}
            local b = Panel{"B", bounds={100, 20, 120, 60}}
            local go = OnOffButton{"Go", false, pos={0, 0}}
            go.changed = function(self)
                a:setBounds(55, 65, 140, 44)
                a:toFront()
                b.viewX = 12
                b.viewY = 34
                setSize(640, 360)
            end
        "#;
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, mut audio) = Rack::new(48_000, store, 64);
        let mut inst = ir::Instrument::DEFAULT;
        inst.scripts.push(ir::Script {
            name: "main".into(),
            slot: 0,
            dialect: ir::Dialect::Lua,
            source: source.into(),
            saved: Vec::new(),
            data: Vec::new(),
            links: Vec::new(),
            container: None,
            player: false,
            midi_channel: None,
        });
        rack.load_ir(0, inst, None).unwrap();
        for _ in 0..2 {
            rack.tick();
            audio.process(64, &[]);
        }
        rack.tick();
        let view0 = rack.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
        let rev_before = view0.revision;
        assert_eq!(
            view0.tree().pages[0].size,
            model::Size {
                width: 400.0,
                height: 200.0
            }
        );

        rack.control(0, 2, None, 1.0, model::UiModifiers::default());
        for _ in 0..4 {
            audio.process(64, &[]);
            rack.tick();
        }
        let view = rack.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
        assert_eq!(
            view.tree().pages[0].size,
            model::Size {
                width: 640.0,
                height: 360.0
            }
        );
        assert_eq!(
            view.tree().widgets[0].rect,
            model::Rect::new(55, 65, 140, 44)
        );
        assert!(
            view.tree().widgets[0].z > view.tree().widgets[1].z,
            "toFront must raise widget z above siblings"
        );
        assert_eq!(view.tree().widgets[1].viewport, Some([12, 34]));
        let patches = view.patches_since(rev_before).unwrap();
        assert!(
            patches.iter().any(|p| p.page.is_some()),
            "runtime setSize must publish page in TreePatch"
        );
    }

    #[test]
    fn in_place_paint_order_permutation_publishes_in_tree_patch() {
        let mut base = model::Interface::default();
        base.pages.push(model::Page {
            size: model::Size {
                width: 200.0,
                height: 100.0,
            },
            ..Default::default()
        });
        base.widgets.push(model::Widget::new(
            "a",
            model::PageRef(0),
            model::Rect::new(0, 0, 50, 50),
            model::Kind::Label,
        ));
        base.widgets.push(model::Widget::new(
            "b",
            model::PageRef(0),
            model::Rect::new(10, 10, 50, 50),
            model::Kind::Label,
        ));
        base.paint_order = Some(vec![model::WidgetRef(0), model::WidgetRef(1)]);

        let old_sig = paint_order_sig(&base.paint_order);
        let mut updated = base.clone();
        // In-place Z-order swap: identical widget count & identical paint_order.len() == 2!
        updated.paint_order = Some(vec![model::WidgetRef(1), model::WidgetRef(0)]);
        let diff_order = paint_order_diff(old_sig, &updated.paint_order, true);
        assert_eq!(
            diff_order,
            Some(Some(vec![model::WidgetRef(1), model::WidgetRef(0)])),
            "in-place paint_order permutation must publish even when lengths match"
        );
        let patch =
            TreePatch::from_diff(0, 1, &updated, vec![], true, 0, 0, None, diff_order, None);
        let mut client = base.clone();
        patch.apply(&mut client);
        assert_eq!(client.paint_order, updated.paint_order);
        // Unchanged order must produce None.
        let sig2 = paint_order_sig(&updated.paint_order);
        assert_eq!(paint_order_diff(sig2, &updated.paint_order, true), None);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn falcon_macro_page_direct_view_updates_widget_and_returns_macro_id() {
        let xml = r#"<Program Name="Pad">
            <ControlSignalSources>
                <ConstantModulation Name="Macro 1" DisplayName="Cutoff" Public="1" Value="0.25" Style="Knob"/>
            </ControlSignalSources>
        </Program>"#;
        let mp = kontra_format_uvi::parse_macro_page(xml).unwrap();
        let tree = crate::ui::lua::macro_page(&mp, &|_| None);
        let mut view = View::direct(tree);
        assert_eq!(view.tree().widgets[0].value, Some(model::Value::Real(0.25)));
        let rev_before = view.revision;
        assert_eq!(view.apply_direct_macro(0, 0.75), Some((0, 0.75)));
        assert_eq!(view.tree().widgets[0].value, Some(model::Value::Real(0.75)));
        assert!(view.revision > rev_before);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn falcon_infopage_nested_and_layer_macros_route_through_apply_direct_macro() {
        let xml = r#"<Program Name="Pad">
            <ControlSignalSources>
                <ConstantModulation Name="Macro 1" DisplayName="Cutoff" Public="1" Value="0.25"/>
            </ControlSignalSources>
            <Layers>
                <Layer Name="L1">
                    <ControlSignalSources>
                        <ConstantModulation Name="LayerTone" DisplayName="Tone" Public="1" Value="0.4"/>
                    </ControlSignalSources>
                </Layer>
            </Layers>
            <InfoPage Width="640" Height="360">
                <Group X="10" Y="10">
                    <Knob Name="CutoffKnob" Connection="Macro 1" X="10" Y="10" Width="64" Height="64"/>
                    <Knob Name="ToneKnob" Connection="LayerTone" X="90" Y="10" Width="64" Height="64"/>
                </Group>
            </InfoPage>
        </Program>"#;
        let mp = kontra_format_uvi::parse_macro_page(xml).unwrap();
        let tree = crate::ui::lua::macro_page(&mp, &|_| None);
        let mut view = View::direct(tree);
        assert_eq!(view.tree().widgets.len(), 2);
        assert_eq!(view.apply_direct_macro(0, 0.8), Some((0, 0.8)));
        assert_eq!(view.apply_direct_macro(1, 0.9), Some((128, 0.9)));
    }

    #[test]
    fn decentsampler_and_sfz_direct_views_load_via_view_of_and_route_params() {
        let dir = std::env::temp_dir().join(format!("kontra_view_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        let ds_path = dir.join("Felt.dspreset");
        std::fs::write(
            &ds_path,
            r#"<DecentSampler>
                <ui width="812" height="375">
                    <tab name="Main">
                        <labeled-knob x="40" y="60" width="80" height="96" label="Cutoff"
                            minValue="0" maxValue="1" value="0.5">
                            <binding type="effect" level="group" position="0" effectIndex="0"
                                parameter="FX_FILTER_FREQUENCY"
                                translationOutputMin="100" translationOutputMax="10000"/>
                        </labeled-knob>
                    </tab>
                </ui>
                <groups/>
            </DecentSampler>"#,
        )
        .unwrap();

        let sfz_path = dir.join("Strings.sfz");
        std::fs::write(
            &sfz_path,
            "<control>\nlabel_cc1=Dynamics\nset_cc1=80\nlabel_cc11=Expression\nset_cc11=100\n<region> sample=a.wav\n",
        )
        .unwrap();

        let mut store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (plan, _) = kontra_prepare::prepare(
            &kontra_engine::ir::Instrument::DEFAULT,
            48_000,
            &mut store,
            &|_| Err(std::io::Error::other("unused")),
        );
        let engine = Engine::new(Arc::new(plan), store.client(), 48_000);

        #[cfg(feature = "compat")]
        let mut ds_view =
            View::of(&[], &[], &engine, Some(&ds_path)).expect("DecentSampler View::direct");
        #[cfg(not(feature = "compat"))]
        let mut ds_view =
            View::of(&[], &engine, Some(&ds_path)).expect("DecentSampler View::direct");
        assert!(ds_view.tree().performance);
        assert_eq!(ds_view.tree().widgets.len(), 1);
        let (scope, addr, hz) = ds_view
            .apply_param_value(0, 1.0)
            .expect("DecentSampler knob routes to ParamAddr");
        assert_eq!(scope, kontra_engine::ir::Scope::Group(0));
        assert_eq!(
            addr,
            kontra_engine::ir::ParamAddr::FilterCutoff { insert: 0 }
        );
        assert!((hz - 10_000.0).abs() < 1.0);

        #[cfg(feature = "compat")]
        let sfz_view = View::of(&[], &[], &engine, Some(&sfz_path)).expect("SFZ View::direct");
        #[cfg(not(feature = "compat"))]
        let sfz_view = View::of(&[], &engine, Some(&sfz_path)).expect("SFZ View::direct");
        assert!(sfz_view.tree().performance);
        assert!(
            sfz_view
                .tree()
                .widgets
                .iter()
                .any(|w| w.name == "sfz_cc_1" && w.text == "Dynamics")
        );
        assert!(
            sfz_view
                .tree()
                .widgets
                .iter()
                .any(|w| w.name == "sfz_cc_11" && w.text == "Expression")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "compat")]
    #[test]
    fn sync_live_midi_updates_ample_keyswitch_radio_buttons_and_fretboard() {
        use kontra_engine::ir;
        let mut inst = ir::Instrument::DEFAULT;
        inst.name = "AGM Test".into();
        inst.default_keyswitch = Some(24);
        let make_zone = |id: u32| ir::Zone {
            id,
            sample: 0,
            keys: 40..=64,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: 52,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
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
        inst.groups = vec![
            ir::Group {
                name: "fg:Sus1".into(),
                start: vec![(ir::Join::And, ir::StartRule::Keyswitch { range: 24..=24 })],
                zones: vec![make_zone(0)],
                ..ir::Group::DEFAULT
            },
            ir::Group {
                name: "fg:PM1".into(),
                start: vec![(ir::Join::And, ir::StartRule::Keyswitch { range: 26..=26 })],
                zones: vec![make_zone(1)],
                ..ir::Group::DEFAULT
            },
        ];
        let iface = kontra_face::ample::interface_default(&inst);
        let mut view = View::direct(iface);
        let rev_before = view.revision;

        // Play keyswitch note 26 (PM) + pitched note 52 (E3).
        let mask = (1u128 << 26) | (1u128 << 52);
        assert!(view.sync_live_midi(mask, 0));
        assert!(view.revision > rev_before);
        // The face draws these itself; only a script stands in for the
        // keyboard's own held keys.
        assert_eq!(view.tree().held_notes, [26, 52]);
        assert_eq!(view.tree().key_pressed, None);

        let ks_states: Vec<(u8, i32)> = view
            .tree()
            .widgets
            .iter()
            .filter_map(|w| match (&w.binding, &w.value) {
                (model::Binding::Note { key, .. }, Some(model::Value::Integer(v)))
                    if matches!(w.kind, model::Kind::Button { momentary: false }) =>
                {
                    Some((*key, *v))
                }
                _ => None,
            })
            .collect();
        assert_eq!(ks_states, vec![(24, 0), (26, 1)]);

        // Direct `sync_active_keyswitch` back to 24 switches radio selection cleanly.
        assert!(view.sync_active_keyswitch(24));
        let ks_back: Vec<(u8, i32)> = view
            .tree()
            .widgets
            .iter()
            .filter_map(|w| match (&w.binding, &w.value) {
                (model::Binding::Note { key, .. }, Some(model::Value::Integer(v)))
                    if matches!(w.kind, model::Kind::Button { momentary: false }) =>
                {
                    Some((*key, *v))
                }
                _ => None,
            })
            .collect();
        assert_eq!(ks_back, vec![(24, 1), (26, 0)]);
    }

    #[test]
    fn view_of_skips_empty_synthesized_lua_page() {
        let empty = kontra_lua::Ui::default();
        assert!(lua_page_is_empty(&empty));
        let real = kontra_lua::compile(r#"Knob{"Cutoff", 0.5, 0, 1}"#, &[], &[])
            .unwrap()
            .ui;
        assert!(!lua_page_is_empty(&real));

        let mut store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (plan, _) = kontra_prepare::prepare(
            &kontra_engine::ir::Instrument::DEFAULT,
            48_000,
            &mut store,
            &|_| Err(std::io::Error::other("unused")),
        );
        let engine = Engine::new(Arc::new(plan), store.client(), 48_000);

        // Slot 0 is an empty synthesized script (e.g. Arpeggiator); slot 1 has the real UI.
        let pages = [Some(empty.clone()), Some(real)];
        #[cfg(feature = "compat")]
        let picked = View::of(&[], &pages, &engine, None).expect("slot 1 UI selected");
        #[cfg(not(feature = "compat"))]
        let picked = View::of(&pages, &engine, None).expect("slot 1 UI selected");
        assert_eq!(picked.slot, 1);
        assert_eq!(picked.tree().widgets.len(), 1);

        // Only empty Lua pages -> View::of returns None so Falcon macro_page fallback runs.
        let only_empty = [Some(empty)];
        #[cfg(feature = "compat")]
        assert!(View::of(&[], &only_empty, &engine, None).is_none());
        #[cfg(not(feature = "compat"))]
        assert!(View::of(&only_empty, &engine, None).is_none());
    }

    #[cfg(feature = "compat")]
    #[test]
    fn performs_recognizes_native_ui_only_face_slot() {
        let script = kontra_ksp::compile("on init\nend on", &[]).unwrap();
        let data = vec![
            ("native_ui.entry".to_owned(), b"main.nui".to_vec()),
            (
                "native_ui/main.nui".to_owned(),
                b"return { width = 400, height = 200, children = {} }".to_vec(),
            ),
        ];
        let native_face = Face::of(&script, &data);
        assert!(native_face.has_native());
        assert!(!native_face.has_view());
        let plain_face = Face::of(&script, &[]);
        assert!(!plain_face.has_native());

        let mut store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let (plan, _) = kontra_prepare::prepare(
            &kontra_engine::ir::Instrument::DEFAULT,
            48_000,
            &mut store,
            &|_| Err(std::io::Error::other("unused")),
        );
        let engine = Engine::new(Arc::new(plan), store.client(), 48_000);
        let faces = [Some(plain_face), Some(native_face)];
        assert!(!performs(&faces, &[], &engine, 0));
        assert!(performs(&faces, &[], &engine, 1));
    }
}
