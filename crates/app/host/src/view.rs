//! A part's library interface on the control side: the tree the editor
//! shows, built once the part's `on init` ran, kept current with what the
//! script changes since ([`LookFrame`]), and how a widget the user moves
//! reaches the script that owns it. A KSP script's tree is built from its
//! controls; a Lua script's from the page it made ([`crate::ui::lua`]).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::Arc;

use kontra_engine::{ControlLook, Engine, FIRST_FONT, Key, MenuItem, Page, Text, WidgetLook};
use kontra_ui_model as model;

use crate::ui::lua::Page as _;
use crate::ui::{Changes, Face, Library, Live, Looks, Waves};

const MAX_PATCHES: usize = 16;
const ROOM: usize = 2;
const MIN_ROOM: usize = 4;

/// Keyboard/status fields updated together when `Changes::keys` fires.
#[derive(Clone, Debug)]
pub struct KeyState {
    pub keybed: Vec<(u8, model::Rgba)>,
    pub key_names: Vec<(u8, String)>,
    pub key_pressed: Option<Vec<u8>>,
    pub message: String,
}

impl KeyState {
    fn from_tree(tree: &model::Interface) -> Self {
        Self {
            keybed: tree.keybed.clone(),
            key_names: tree.key_names.clone(),
            key_pressed: tree.key_pressed.clone(),
            message: tree.message.clone(),
        }
    }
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

/// The interface of a part's first script with one.
pub struct View {
    pub slot: u8,
    shown: Shown,
    pub revision: u64,
    pub applied_seq: u64,
    patches: VecDeque<Arc<TreePatch>>,
    pub(crate) frame: Option<Box<LookFrame>>,
    library: Option<Library>,
    pub(crate) waves: Waves,
}

enum Shown {
    Ksp(Box<Live>),
    Lua(Box<model::Interface>),
    Direct(Box<model::Interface>),
}

fn lua_own_page(engine: &Engine, at: u8) -> Option<Box<kontra_lua::Ui>> {
    engine
        .vm(at)
        .and_then(kontra_engine::Vm::own_page)
        .and_then(|p| p.downcast::<kontra_lua::Ui>().ok())
}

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
        return engine.page(at).is_some_and(|page| page.performance) || face.has_view();
    }
    let now = lua_own_page(engine, at);
    now.as_deref()
        .or_else(|| pages.get(slot)?.as_ref())
        .is_some_and(|page| page.performance)
}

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

fn candidates(count: usize, rank: impl Fn(usize) -> u8) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by_key(|&slot| rank(slot));
    order
}

impl View {
    /// The script's page the editor shows, read from `engine` as its init left it.
    #[must_use]
    pub fn of(
        faces: &[Option<Face>],
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        path: Option<&Path>,
    ) -> Option<Self> {
        let library = path.map(|p| RefCell::new(Library::open(p)));
        let meta = |p: &str| library.as_ref()?.borrow_mut().meta(p);
        let count = faces.len().max(pages.len());
        let mut view = candidates(count, |slot| rank(faces, pages, engine, slot))
            .into_iter()
            .find_map(|slot| Self::at_slot(slot, faces, pages, engine, &meta))?;
        view.library = library.map(RefCell::into_inner);
        Some(view)
    }

    #[must_use]
    pub fn with_waves(mut self, mut waves: Waves) -> Self {
        if let Shown::Ksp(live) = &mut self.shown {
            waves.fill(&mut live.tree);
        }
        self.waves = waves;
        self
    }

    fn at_slot(
        slot: usize,
        faces: &[Option<Face>],
        pages: &[Option<kontra_lua::Ui>],
        engine: &Engine,
        meta: &dyn Fn(&str) -> Option<model::ImageMeta>,
    ) -> Option<Self> {
        let at = u8::try_from(slot).ok()?;
        if let Some(Some(face)) = faces.get(slot) {
            let live = Live::new(face, at, engine, meta).ok()?;
            let frame = LookFrame::new(at, &live, face, engine);
            return Some(Self::build(at, Shown::Ksp(Box::new(live)), Some(frame)));
        }
        let now = lua_own_page(engine, at);
        let page = now.as_deref().or(pages.get(slot)?.as_ref())?;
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
        let frame = LookFrame::lua(at, &tree);
        Some(Self::build(at, Shown::Lua(Box::new(tree)), Some(frame)))
    }

    #[must_use]
    pub fn direct(tree: model::Interface) -> Self {
        Self::build(0, Shown::Direct(Box::new(tree)), None)
    }

    fn build(slot: u8, shown: Shown, frame: Option<Box<LookFrame>>) -> Self {
        Self {
            slot,
            shown,
            revision: 0,
            applied_seq: 0,
            patches: VecDeque::new(),
            frame,
            library: None,
            waves: Waves::default(),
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

    #[must_use]
    pub fn tree(&self) -> &model::Interface {
        match &self.shown {
            Shown::Ksp(live) => &live.tree,
            Shown::Lua(tree) | Shown::Direct(tree) => tree,
        }
    }

    fn tree_mut(&mut self) -> &mut model::Interface {
        match &mut self.shown {
            Shown::Ksp(live) => &mut live.tree,
            Shown::Lua(tree) | Shown::Direct(tree) => tree,
        }
    }

    /// Brings the tree up to `frame`, keeping (or growing) the frame for the next trip.
    pub(crate) fn refresh(
        &mut self,
        faces: &[Option<Face>],
        path: Option<&Path>,
        mut frame: Box<LookFrame>,
    ) {
        let whole = frame.state == Filled::Whole;
        if whole {
            self.applied_seq = self.applied_seq.max(frame.applied_seq);
        }
        let patch = match &mut self.shown {
            Shown::Direct(_) => return,
            Shown::Lua(tree) => whole.then(|| {
                let (old_assets, old_styles) = (tree.assets.len(), tree.styles.len());
                let changed = frame.apply(tree);
                let keybed = crate::ui::lua::keybed(&frame.keys);
                let keys = (keybed != tree.keybed).then(|| {
                    tree.keybed = keybed;
                    KeyState::from_tree(tree)
                });
                (!changed.is_empty() || keys.is_some()).then(|| {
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
                        None,
                        None,
                        keys,
                    )
                })
            }),
            Shown::Ksp(live) => {
                let Some(face) = faces.get(usize::from(self.slot)).and_then(Option::as_ref) else {
                    return;
                };
                let library = RefCell::new(self.library.take());
                let meta = |p: &str| {
                    let path = path?;
                    library
                        .borrow_mut()
                        .get_or_insert_with(|| Library::open(path))
                        .meta(p)
                };
                let patch = whole.then(|| {
                    let (old_len, old_assets, old_styles, old_order_len) = (
                        live.tree.widgets.len(),
                        live.tree.assets.len(),
                        live.tree.styles.len(),
                        live.tree.paint_order.as_ref().map(Vec::len),
                    );
                    let changes: Changes = live.refresh(face, self.slot, &*frame, &meta);
                    (!changes.is_empty()).then(|| {
                        self.waves.fill(&mut live.tree);
                        let from = self.revision;
                        self.revision += 1;
                        let mut indices: Vec<usize> = changes.widgets.iter().map(|w| w.0).collect();
                        indices.sort_unstable();
                        indices.dedup();
                        let same_len = live.tree.widgets.len() == old_len;
                        let paint_order = (live.tree.paint_order.as_ref().map(Vec::len)
                            != old_order_len
                            || !same_len)
                            .then(|| live.tree.paint_order.clone());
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
        let Shown::Ksp(live) = &mut self.shown else {
            return None;
        };
        let slot = self.slot;
        let set = live.tap(widget, value)?;
        if let Some(w) = live.tree.widgets.get(widget).cloned() {
            self.bump_single_widget(widget, w);
        } else {
            self.revision += 1;
        }
        Some(set.into_iter().map(|(id, v)| (slot, id, v)).collect())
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
        let (next, value) = match self.tree().widgets.get(widget)?.value {
            Some(model::Value::Integer(_)) => {
                let v = value.round() as i32;
                (model::Value::Integer(v), f64::from(v))
            }
            _ => (model::Value::Real(value), value),
        };
        let param = self.param(widget, value)?;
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

    #[must_use]
    pub fn control(&self, widget: usize, value: f64) -> Option<(u8, i32, i64)> {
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
    id: i32,
    present: bool,
    value: Option<i64>,
    generation: u32,
    pars: Vec<(i32, i32)>,
    texts: Vec<(i32, Text)>,
    menu: Vec<MenuItem>,
}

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
    slot: u8,
    looks: Box<[Look]>,
    cells: Box<[(u32, Option<i64>)]>,
    strings: Box<[(u32, Text)]>,
    page: Option<Page>,
    widgets: Box<[Option<WidgetLook>]>,
    reads: Vec<u32>,
    texts: Box<[(u32, bool, Text)]>,
    images: Box<[(u32, bool, Text)]>,
    arrays: Box<[ArrayRead]>,
    menus: Box<[MenuRead]>,
    fonts: Arc<[String]>,
    keys: Vec<Key>,
    pressed_support: bool,
    message: Text,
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
            slot,
            looks: Box::default(),
            cells: Box::default(),
            strings: Box::default(),
            page: None,
            widgets: Box::default(),
            reads: Vec::new(),
            texts: Box::default(),
            images: Box::default(),
            arrays: Box::default(),
            menus: Box::default(),
            fonts: Arc::from([]),
            keys: Vec::new(),
            pressed_support: false,
            message: Text::EMPTY,
            state: Filled::No,
        }
    }

    fn new(slot: u8, live: &Live, face: &Face, now: &dyn Looks) -> Box<Self> {
        let (mut ids, mut cells, mut strings) = live.reads(face);
        sort_dedup(&mut ids);
        sort_dedup(&mut cells);
        sort_dedup(&mut strings);
        let looks = ids
            .into_iter()
            .map(|id| {
                let l = now.control_look(slot, id);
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

    fn apply(&mut self, tree: &mut model::Interface) -> Vec<usize> {
        let mut texts = self.texts.iter().filter(|t| t.1).peekable();
        let mut changed = Vec::new();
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
        self.reads.clear();
        self.reads.extend(reads);
        sort_dedup(&mut changed);
        changed
    }

    /// Copies the reads out of `engine`; on the audio thread, in place.
    pub(crate) fn fill(&mut self, engine: &Engine) {
        let mut whole = true;
        for l in &mut *self.looks {
            let Some(c) = engine.control_look(self.slot, l.id) else {
                l.present = false;
                continue;
            };
            l.value = c.value;
            if !l.present || l.generation != c.generation {
                whole &= copy(&mut l.pars, c.pars)
                    & copy(&mut l.texts, c.texts)
                    & copy(&mut l.menu, c.menu);
            }
            l.present = true;
            l.generation = c.generation;
        }
        for (cell, value) in &mut *self.cells {
            *value = engine.script_cell_in(self.slot, *cell as usize);
        }
        let vm = engine.vm(self.slot);
        for (cell, text) in &mut *self.strings {
            *text = vm
                .and_then(|vm| vm.text(*cell as usize))
                .copied()
                .unwrap_or(Text::EMPTY);
        }
        self.page = engine.page(self.slot).copied();
        whole &= copy(&mut self.keys, engine.keys());
        self.pressed_support = engine.pressed_support();
        self.message = Text::from_str_cut(engine.last_message()).0;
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
            keys: self.keys.clone(),
            state: Filled::No,
            ..*self
        })
    }

    pub(crate) fn unfilled(&mut self) {
        (self.applied_seq, self.ui_epoch, self.state) = (0, 0, Filled::No);
    }

    fn lookup<'a, T>(&self, slot: u8, list: &'a [(u32, T)], n: usize) -> Option<&'a T> {
        let key = u32::try_from(n).ok().filter(|_| slot == self.slot)?;
        let at = list.binary_search_by_key(&key, |c| c.0).ok()?;
        Some(&list.get(at)?.1)
    }
}

fn worded(kind: &model::Kind) -> bool {
    matches!(
        kind,
        model::Kind::Label | model::Kind::ValueEdit { .. } | model::Kind::Knob { .. }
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

impl Looks for LookFrame {
    fn control_look(&self, slot: u8, id: i32) -> Option<ControlLook<'_>> {
        if slot != self.slot {
            return None;
        }
        let n = self.looks.binary_search_by_key(&id, |l| l.id).ok()?;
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

    #[test]
    fn copied_table_cells_update_the_live_tree() {
        let page = kontra_lua::compile(r#"Table{"curve", 2, 0, 0, 1, false}"#, &[], &[])
            .unwrap()
            .ui;
        let mut tree = crate::ui::lua::tree(&page, &|_| None);
        let mut frame = LookFrame::lua(0, &tree);
        frame.arrays[0].1 = true;
        frame.arrays[0].2.copy_from_slice(&[0.25, 0.75]);
        assert!(!frame.apply(&mut tree).is_empty());
        assert_eq!(
            tree.widgets[0].value,
            Some(model::Value::Reals(vec![0.25, 0.75]))
        );
        assert!(frame.apply(&mut tree).is_empty());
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
        assert!(!frame.apply(&mut tree).is_empty());
        let model::Kind::Menu { items } = &tree.widgets[0].kind else {
            panic!("a menu");
        };
        let texts: Vec<_> = items.iter().map(|i| (i.text.as_str(), i.value)).collect();
        assert_eq!(texts, [("a", 1), ("b", 2)]);
        assert!(frame.apply(&mut tree).is_empty());
    }
}
