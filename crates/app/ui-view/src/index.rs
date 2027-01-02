//! Persistent structural index of one library [`PageRef`], built once when
//! structural widget fields change and shared across input reading, pointer
//! hit/hover resolution, swap-tray metadata, and page planning so heavy
//! 10k-widget interfaces (such as UVI Augmented Orchestra) avoid repeated
//! full-tree scans and `draw_order` allocations every frame.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_ui_model::{self as model, Interface, Kind, PageRef, Role, WidgetRef};
use morf::dsl::Id;

use crate::{has_alpha_hit, hovers, stable_memo_id, surface, takes_input};

/// A detected KSP virtualized list: a vertical stack of uniform-height visible
/// rows paired with an adjacent tall vertical `Kind::Slider` scrollbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VirtualList {
    /// Bounding box of the list rows (bridging the small gap to the scrollbar) in page coordinates.
    pub bbox: model::Rect,
    /// Adjacent tall vertical `Kind::Slider` scrollbar widget.
    pub scrollbar: WidgetRef,
    /// Number of uniform-height visible rows detected in the stack.
    pub visible_rows: usize,
}

/// Per-widget cached planning/placement metadata keyed by mutable widget state
/// so dragging a single widget avoids O(N_visible) pre-memo planning and
/// picture HashMap lookups for untouched widgets.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CachedWidgetSlot {
    pub state_sig: u64,
    pub deps_key: u64,
    pub hidden: bool,
    pub rect: model::Rect,
    pub x: f64,
    pub y: f64,
    pub place_x: f64,
    pub place_y: f64,
    pub shift_x: f64,
    pub shift_y: f64,
    pub box_w: f64,
    pub box_h: f64,
}

impl CachedWidgetSlot {
    /// A widget that draws nothing in this state.
    pub const fn hidden(state_sig: u64) -> Self {
        Self {
            state_sig,
            deps_key: 0,
            hidden: true,
            rect: model::Rect::new(0, 0, 0, 0),
            x: 0.0,
            y: 0.0,
            place_x: 0.0,
            place_y: 0.0,
            shift_x: 0.0,
            shift_y: 0.0,
            box_w: 0.0,
            box_h: 0.0,
        }
    }
}

/// A group closes after this many widgets, counting those of folded panels.
const GROUP_MAX: usize = 64;
/// One widget in this many closes its group, picked by its own stable id: a
/// widget added or removed then reshapes the group it is in and no other.
const GROUP_MEAN: u64 = 24;

/// Widgets next to each other in paint order, drawn under one memo. A change
/// rebuilds, lays out and diffs its own group; the others are spliced.
#[derive(Clone, Debug, Default)]
pub(crate) struct Group {
    pub id: u64,
    /// Slots drawn straight into the group.
    pub slots: Vec<u32>,
    /// Every slot the group draws, with those inside its folded panels.
    pub covers: Vec<u32>,
}

/// One layer of a page or of a panel, back to front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layer {
    Group(u32),
    /// A scroll view, or a panel too big to fold: its own layers go inside.
    Region(u32),
}

/// What the last frame knew about every widget, so the next frame looks only
/// at what moved since.
#[derive(Clone, Debug, Default)]
pub(crate) struct WidgetRenderCache {
    pub page_key: u64,
    pub slots: Vec<Option<CachedWidgetSlot>>,
    /// State of each slot, and the key of each group, both current at `rev`
    /// once the `touched` widgets are looked at again.
    pub sigs: Vec<u64>,
    pub group_keys: Vec<u64>,
    pub rev: Option<u64>,
    pub touched: Vec<WidgetRef>,
    /// Slots the pointer lit in the last frame.
    pub pointed: Vec<u32>,
    /// Reusable scratch buffers for `IndexedPage::sync` (zero per-frame heap allocations).
    pub prev_pointed: Vec<u32>,
    pub look_at: Vec<u32>,
    pub stale: Vec<usize>,
}

static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);

/// Cached structural projection of a single page of an [`Interface`].
#[derive(Debug)]
pub struct PageIndex {
    pub face: usize,
    pub page: PageRef,
    widget_count: usize,
    z_order: model::ZOrder,
    paint_order_len: Option<usize>,
    page_size: (u64, u64),
    /// Visible widgets on `page` in exact paint order.
    pub visible_order: Vec<WidgetRef>,
    /// Precomputed `tree.page_rect(n)` parallel to [`Self::visible_order`].
    pub page_rects: Vec<model::Rect>,
    /// Precomputed stable MORF memo IDs parallel to [`Self::visible_order`].
    pub(crate) memo_ids: Vec<u64>,
    /// Precomputed clipping/scrolling host ancestor parallel to [`Self::visible_order`].
    pub(crate) hosts: Vec<Option<WidgetRef>>,
    /// Precomputed rect relative to `hosts[i]` (or `page_rects[i]` when `None`).
    pub(crate) host_rel_rects: Vec<model::Rect>,
    /// `0` = normal, `1` = clip panel, `2` = scroll view; parallel to [`Self::visible_order`].
    pub(crate) region_kinds: Vec<u8>,
    /// Direct children of each host (`None` = the page), as slots in paint order.
    pub(crate) children: HashMap<Option<WidgetRef>, Vec<u32>>,
    /// The layers of the page and of every unfolded region.
    pub(crate) layers: HashMap<Option<WidgetRef>, Vec<Layer>>,
    pub(crate) groups: Vec<Group>,
    /// Group of each slot (`u32::MAX` = its host is not drawn).
    pub(crate) group_of: Vec<u32>,
    /// Slot of each visible widget.
    slot_of: HashMap<WidgetRef, u32>,
    pub(crate) meter_slots: Vec<u32>,
    /// Slots that spell each menu's words (KONTRA's look).
    pub(crate) spelled_by: HashMap<WidgetRef, Vec<u32>>,
    /// How far each scroll view's content reaches.
    pub(crate) contents: HashMap<WidgetRef, model::Size>,
    /// Names this index and its asset table: equal asset numbers of another
    /// instrument, or of another script slot, are other pictures.
    pub(crate) asset_key: u64,
    epoch: u64,
    /// All widgets on `page` matching `hovers(w)` (visible AND hidden so newly
    /// hidden hover targets still emit `Set::Value(0.)`).
    pub hover_watchers: Vec<WidgetRef>,
    /// Precomputed `native_ui ` gesture surface redirection parallel to
    /// [`Self::visible_order`] (empty when no `native_ui ` overlays exist).
    pub gesture_surfaces: Vec<WidgetRef>,
    /// O(1) lookup from `morf::Id` to `WidgetRef` for visible pointer-reactive
    /// widgets (hover and active press states).
    pub surface_to_widget: HashMap<Id, WidgetRef>,
    /// O(1) lookup from `morf::Id` to `WidgetRef` for visible
    /// `Kind::ValueEdit { arrows: true }` widgets.
    pub value_edit_arrows: HashMap<Id, WidgetRef>,
    /// Detected visible KSP virtualized lists (uniform rows + adjacent tall scrollbar).
    pub virtual_lists: Vec<VirtualList>,
    /// True if any widget on `page` uses `HitShape::Alpha`.
    pub any_alpha: bool,
    /// Visible alpha-hit widgets on `page` in reverse paint order (top-first).
    pub alpha_widgets_rev: Vec<WidgetRef>,
    /// True if any visible widget on `page` is a `Kind::LevelMeter`.
    pub has_meter: bool,
    /// Hidden rebuild-bound swap menus on the tree (for `part.rs` swap tray).
    pub tray_menus: Vec<usize>,
    /// Whether any swap menu in [`Self::tray_menus`] has associated indicator widgets.
    pub tray_has_indicators: bool,
    /// Incremental per-widget render cache invalidated automatically on structural
    /// rebuilds or page-wide scale/DPR/arrival/presentation changes.
    pub(crate) render_cache: Mutex<WidgetRenderCache>,
    built: bool,
}

impl Clone for PageIndex {
    fn clone(&self) -> Self {
        Self {
            face: self.face,
            page: self.page,
            widget_count: self.widget_count,
            z_order: self.z_order,
            paint_order_len: self.paint_order_len,
            page_size: self.page_size,
            visible_order: self.visible_order.clone(),
            page_rects: self.page_rects.clone(),
            memo_ids: self.memo_ids.clone(),
            hosts: self.hosts.clone(),
            host_rel_rects: self.host_rel_rects.clone(),
            region_kinds: self.region_kinds.clone(),
            children: self.children.clone(),
            layers: self.layers.clone(),
            groups: self.groups.clone(),
            group_of: self.group_of.clone(),
            slot_of: self.slot_of.clone(),
            meter_slots: self.meter_slots.clone(),
            spelled_by: self.spelled_by.clone(),
            contents: self.contents.clone(),
            asset_key: self.asset_key,
            epoch: self.epoch,
            hover_watchers: self.hover_watchers.clone(),
            gesture_surfaces: self.gesture_surfaces.clone(),
            surface_to_widget: self.surface_to_widget.clone(),
            value_edit_arrows: self.value_edit_arrows.clone(),
            virtual_lists: self.virtual_lists.clone(),
            any_alpha: self.any_alpha,
            alpha_widgets_rev: self.alpha_widgets_rev.clone(),
            has_meter: self.has_meter,
            tray_menus: self.tray_menus.clone(),
            tray_has_indicators: self.tray_has_indicators,
            render_cache: Mutex::new(WidgetRenderCache::default()),
            built: self.built,
        }
    }
}

impl Default for PageIndex {
    fn default() -> Self {
        Self {
            face: 0,
            page: PageRef(0),
            widget_count: 0,
            z_order: model::ZOrder::default(),
            paint_order_len: None,
            page_size: (0, 0),
            visible_order: Vec::new(),
            page_rects: Vec::new(),
            memo_ids: Vec::new(),
            hosts: Vec::new(),
            host_rel_rects: Vec::new(),
            region_kinds: Vec::new(),
            children: HashMap::new(),
            layers: HashMap::new(),
            groups: Vec::new(),
            group_of: Vec::new(),
            slot_of: HashMap::new(),
            meter_slots: Vec::new(),
            spelled_by: HashMap::new(),
            contents: HashMap::new(),
            asset_key: 0,
            epoch: NEXT_EPOCH.fetch_add(1, Ordering::Relaxed),
            hover_watchers: Vec::new(),
            gesture_surfaces: Vec::new(),
            surface_to_widget: HashMap::new(),
            value_edit_arrows: HashMap::new(),
            virtual_lists: Vec::new(),
            any_alpha: false,
            alpha_widgets_rev: Vec::new(),
            has_meter: false,
            tray_menus: Vec::new(),
            tray_has_indicators: false,
            render_cache: Mutex::new(WidgetRenderCache::default()),
            built: false,
        }
    }
}

impl PageIndex {
    /// Builds a fresh structural index for `(face, tree, page)`.
    #[must_use]
    pub fn build(face: usize, tree: &Interface, page: PageRef) -> Self {
        let mut idx = Self::default();
        idx.rebuild(face, tree, page);
        idx
    }

    /// Cheap O(1) check whether key structural dimensions differ from `tree`.
    #[must_use]
    pub fn needs_sync(&self, face: usize, tree: &Interface, page: PageRef) -> bool {
        let page_size = tree.pages.get(page.0).map_or((0, 0), |p| {
            (p.size.width.to_bits(), p.shown_height().to_bits())
        });
        !self.built
            || self.face != face
            || self.page != page
            || self.widget_count != tree.widgets.len()
            || self.z_order != tree.z_order
            || self.paint_order_len != tree.paint_order.as_ref().map(Vec::len)
            || self.page_size != page_size
    }

    /// Rebuilds every cached table from `(face, tree, page)`.
    pub fn rebuild(&mut self, face: usize, tree: &Interface, page: PageRef) {
        self.face = face;
        self.page = page;
        self.widget_count = tree.widgets.len();
        self.z_order = tree.z_order;
        self.paint_order_len = tree.paint_order.as_ref().map(Vec::len);
        self.page_size = tree.pages.get(page.0).map_or((0, 0), |p| {
            (p.size.width.to_bits(), p.shown_height().to_bits())
        });

        let old_ids = std::mem::take(&mut self.memo_ids);
        self.visible_order = tree.draw_order_visible(page);
        self.page_rects.clear();
        self.page_rects.reserve(self.visible_order.len());
        self.memo_ids.reserve(self.visible_order.len());
        self.hosts.clear();
        self.hosts.reserve(self.visible_order.len());
        self.host_rel_rects.clear();
        self.host_rel_rects.reserve(self.visible_order.len());
        self.region_kinds.clear();
        self.region_kinds.reserve(self.visible_order.len());
        self.surface_to_widget.clear();
        self.value_edit_arrows.clear();
        self.alpha_widgets_rev.clear();
        self.has_meter = false;

        // Counted over hidden widgets too: showing one of several alike must
        // not rename the others.
        let mut memo_seen = HashMap::<u64, u32>::new();
        let ids: Vec<u64> = (tree.widgets.iter())
            .map(|w| {
                if w.page == page {
                    stable_memo_id(face, w, &mut memo_seen)
                } else {
                    0
                }
            })
            .collect();
        let mut clip_panels = HashSet::<WidgetRef>::new();
        for &n in &self.visible_order {
            let raw = tree.page_rect(n);
            self.page_rects.push(raw);
            let Some(w) = tree.widgets.get(n.0) else {
                self.memo_ids.push(0);
                self.hosts.push(None);
                self.host_rel_rects.push(raw);
                self.region_kinds.push(0);
                continue;
            };
            self.memo_ids.push(ids.get(n.0).copied().unwrap_or(0));
            let host = {
                let mut at = w.parent;
                let mut found = None;
                for _ in 0..tree.widgets.len() {
                    let Some(parent_ref) = at else {
                        break;
                    };
                    if clip_panels.contains(&parent_ref) {
                        found = Some(parent_ref);
                        break;
                    }
                    at = tree.widgets.get(parent_ref.0).and_then(|pw| pw.parent);
                }
                found.or_else(|| tree.scroller(n))
            };
            let rel = match host {
                Some(h) => tree.rect_in_ancestor(n, h),
                None => raw,
            };
            self.hosts.push(host);
            self.host_rel_rects.push(rel);
            let is_scroll = w.viewport.is_some();
            // KSP / `.nckp` faces use `ZOrder::Global` where `ui_panel` never clips
            // children and children participate directly in global `draw_order` / `Z_LAYER`.
            let is_clip = tree.z_order != model::ZOrder::Global
                && matches!(w.kind, Kind::Panel)
                && raw.width > 0.
                && raw.height > 0.;
            if is_scroll || is_clip {
                clip_panels.insert(n);
            }
            self.region_kinds.push(if is_scroll {
                2
            } else if is_clip {
                1
            } else {
                0
            });
            if matches!(w.kind, Kind::LevelMeter { .. }) {
                self.has_meter = true;
            }
            if has_alpha_hit(w) {
                self.alpha_widgets_rev.push(n);
            } else if is_pointer_reactive(w) {
                let s = surface(face, n.0);
                self.surface_to_widget.insert(Id::from(s.as_str()), n);
            }
            if matches!(w.kind, Kind::ValueEdit { arrows: true, .. }) {
                let s = surface(face, n.0);
                self.value_edit_arrows.insert(Id::from(s.as_str()), n);
            }
        }
        self.alpha_widgets_rev.reverse();
        self.virtual_lists = detect_virtual_lists(tree, &self.visible_order, &self.page_rects);

        self.hover_watchers.clear();
        self.tray_menus.clear();
        self.any_alpha = !self.alpha_widgets_rev.is_empty();
        for (i, w) in tree.widgets.iter().enumerate() {
            if w.page == page {
                if hovers(w) {
                    self.hover_watchers.push(WidgetRef(i));
                }
                if !self.any_alpha && has_alpha_hit(w) {
                    self.any_alpha = true;
                }
            }
            if w.hidden
                && matches!(w.kind, Kind::Menu { .. })
                && matches!(w.binding, model::Binding::Rebuild { .. })
            {
                self.tray_menus.push(i);
            }
        }
        self.tray_has_indicators = compute_tray_has_indicators(tree, &self.tray_menus);
        self.gesture_surfaces = compute_gesture_surfaces(tree, &self.visible_order);
        self.asset_key = asset_key(self.epoch, tree);
        self.group_layers(tree);
        self.carry_cache(&old_ids);
        self.built = true;
    }

    /// Records that only `widgets` changed between content revisions `from`
    /// and `to`. Without this (or after a gap) the next frame looks at every
    /// widget again.
    pub fn note_touched(&self, from: u64, to: u64, widgets: impl IntoIterator<Item = WidgetRef>) {
        let Ok(mut cache) = self.render_cache.lock() else {
            return;
        };
        if cache.rev != Some(from) {
            return;
        }
        cache.touched.extend(widgets);
        // A page that is not drawn must not collect its changes for ever.
        cache.rev = (cache.touched.len() <= self.visible_order.len().max(GROUP_MAX)).then_some(to);
    }

    pub(crate) fn slot_of(&self, w: WidgetRef) -> Option<u32> {
        self.slot_of.get(&w).copied()
    }

    /// Keeps what the last index knew of each widget, found by its stable id:
    /// a signature covers the widget's place, so a moved one still redraws.
    fn carry_cache(&mut self, old_ids: &[u64]) {
        let cache =
            (self.render_cache.get_mut()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut old: HashMap<u64, CachedWidgetSlot> = (old_ids.iter().copied())
            .zip(cache.slots.drain(..))
            .filter_map(|(id, slot)| Some((id, slot?)))
            .collect();
        cache
            .slots
            .extend(self.memo_ids.iter().map(|id| old.remove(id)));
        cache.rev = None;
        cache.touched.clear();
        cache.pointed.clear();
        cache.prev_pointed.clear();
        cache.look_at.clear();
        cache.stale.clear();
    }

    /// Splits the page, and every region too big to fold, into groups.
    fn group_layers(&mut self, tree: &Interface) {
        self.children.clear();
        self.slot_of.clear();
        self.meter_slots.clear();
        self.spelled_by.clear();
        self.contents.clear();
        for (i, (&n, &host)) in (0u32..).zip(self.visible_order.iter().zip(&self.hosts)) {
            self.children.entry(host).or_default().push(i);
            self.slot_of.insert(n, i);
            let Some(w) = tree.widgets.get(n.0) else {
                continue;
            };
            if matches!(w.kind, Kind::LevelMeter { .. }) {
                self.meter_slots.push(i);
            }
            if let Some(menu) = w.spells {
                self.spelled_by.entry(menu).or_default().push(i);
            }
            if w.viewport.is_some() {
                self.contents.insert(n, tree.content(n));
            }
        }
        self.layers.clear();
        let mut groups = std::mem::take(&mut self.groups);
        groups.clear();
        let mut hosts = vec![None];
        while let Some(host) = hosts.pop() {
            let mut layers = Vec::new();
            let mut group = Group::default();
            let groups = &mut groups;
            let mut metered = false;
            for &slot in self.children.get(&host).map_or(&[][..], Vec::as_slice) {
                let id = self.memo_ids.get(slot as usize).copied().unwrap_or(0);
                let covers = self.cover(slot);
                let meter = self.meter_slots.binary_search(&slot).is_ok();
                let adds = covers.as_ref().map_or(1, Vec::len);
                // Meters move on every frame, so they redraw without company.
                if meter != metered || group.covers.len() + adds > GROUP_MAX {
                    close(groups, &mut group, &mut layers);
                }
                metered = meter;
                if group.slots.is_empty() {
                    group.id = id;
                }
                group.slots.push(slot);
                if let Some(covers) = covers {
                    group.covers.extend(covers);
                    if id.is_multiple_of(GROUP_MEAN) {
                        close(groups, &mut group, &mut layers);
                    }
                } else {
                    group.covers.push(slot);
                    close(groups, &mut group, &mut layers);
                    layers.push(Layer::Region(slot));
                    hosts.push(self.visible_order.get(slot as usize).copied());
                }
            }
            close(groups, &mut group, &mut layers);
            self.layers.insert(host, layers);
        }
        self.groups = groups;
        self.group_of.clear();
        self.group_of.resize(self.visible_order.len(), u32::MAX);
        for (g, group) in (0u32..).zip(&self.groups) {
            for &slot in &group.covers {
                if let Some(of) = self.group_of.get_mut(slot as usize) {
                    *of = g;
                }
            }
        }
    }

    /// `slot` and all it holds, or `None` if it must stand alone: a scroll
    /// view moves by itself, a panel with a meter redraws often, and a big
    /// panel is split further.
    fn cover(&self, slot: u32) -> Option<Vec<u32>> {
        let mut covers = Vec::new();
        let mut next = vec![slot];
        while let Some(s) = next.pop() {
            covers.push(s);
            let meter = s != slot && self.meter_slots.binary_search(&s).is_ok();
            if covers.len() > GROUP_MAX || meter {
                return None;
            }
            match self.region_kinds.get(s as usize) {
                Some(0) => {}
                Some(1) => {
                    let n = self.visible_order.get(s as usize).copied();
                    next.extend(self.children.get(&n).into_iter().flatten().copied());
                }
                _ => return None,
            }
        }
        Some(covers)
    }
}

/// Ends `group`, if it holds anything, as the next layer.
fn close(groups: &mut Vec<Group>, group: &mut Group, layers: &mut Vec<Layer>) {
    if !group.slots.is_empty() {
        layers.push(Layer::Group(groups.len() as u32));
        groups.push(std::mem::take(group));
    }
}

/// Fingerprint of the pictures `tree`'s asset numbers stand for.
fn asset_key(epoch: u64, tree: &Interface) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    epoch.hash(&mut h);
    for a in &tree.assets {
        a.path.hash(&mut h);
        match a.kind {
            model::AssetKind::Image(m) => {
                let (size, edges) = (
                    m.size.map(|s| [s.width, s.height].map(f64::to_bits)),
                    m.margins,
                );
                (m.frames, m.axis as u8, m.alpha, size, m.stretch).hash(&mut h);
                (edges.top, edges.bottom, edges.left, edges.right).hash(&mut h);
            }
            model::AssetKind::BitmapFont => 1u8.hash(&mut h),
            model::AssetKind::TrueTypeFont => 2u8.hash(&mut h),
        }
    }
    let mut fits: Vec<_> = tree
        .image_fits
        .iter()
        .map(|(a, f)| (a.0, *f as u8))
        .collect();
    fits.sort_unstable();
    fits.hash(&mut h);
    h.finish()
}

/// Detects visible KSP virtualized lists on `page` (for non-indexed callers).
#[must_use]
pub fn detect_virtual_lists_for_page(tree: &Interface, page: PageRef) -> Vec<VirtualList> {
    let visible = tree.draw_order_visible(page);
    let rects: Vec<model::Rect> = visible.iter().map(|&n| tree.page_rect(n)).collect();
    detect_virtual_lists(tree, &visible, &rects)
}

/// Detects visible KSP virtualized lists: a tall vertical `Kind::Slider`
/// (`h > 2.5 * w`) adjacent horizontally (within 56 px) to a vertical stack of
/// `>= 4` uniform-height visible `Kind::Button` or `Kind::Label` rows spanning
/// a matching Y range.
fn detect_virtual_lists(
    tree: &Interface,
    visible_order: &[WidgetRef],
    page_rects: &[model::Rect],
) -> Vec<VirtualList> {
    const MAX_GAP_PX: f64 = 56.0;
    const MIN_OVERLAP_GAP_PX: f64 = -8.0;
    const MIN_ROWS: usize = 4;
    const UNIFORM_TOL_PX: f64 = 3.0;

    let mut scrollbars: Vec<(WidgetRef, model::Rect)> = Vec::new();
    for (&n, &r) in visible_order.iter().zip(page_rects) {
        let Some(w) = tree.widgets.get(n.0) else {
            continue;
        };
        if matches!(w.kind, Kind::Slider { .. })
            && takes_input(w)
            && r.width > 0.0
            && r.height > 2.5 * r.width
        {
            scrollbars.push((n, r));
        }
    }
    if scrollbars.is_empty() {
        return Vec::new();
    }

    let mut rows: Vec<(WidgetRef, model::Rect)> = Vec::new();
    for (&n, &r) in visible_order.iter().zip(page_rects) {
        let Some(w) = tree.widgets.get(n.0) else {
            continue;
        };
        if matches!(w.kind, Kind::Button { .. } | Kind::Label) && r.width > 0.0 && r.height > 0.0 {
            rows.push((n, r));
        }
    }
    if rows.len() < MIN_ROWS {
        return Vec::new();
    }

    let mut out = Vec::new();
    for (sb_ref, sr) in scrollbars {
        // Cluster adjacent uniform rows on the left or right of `sr`.
        struct Cluster {
            left: bool,
            ref_x: f64,
            ref_w: f64,
            ref_h: f64,
            gap: f64,
            rects: Vec<model::Rect>,
        }
        let mut clusters: Vec<Cluster> = Vec::new();
        for &(row_ref, rr) in &rows {
            if row_ref == sb_ref {
                continue;
            }
            let y_pad = rr.height.max(24.0);
            if rr.y < sr.y - y_pad || rr.y + rr.height > sr.y + sr.height + y_pad {
                continue;
            }
            let gap_left = sr.x - (rr.x + rr.width);
            let gap_right = rr.x - (sr.x + sr.width);
            let side = if (MIN_OVERLAP_GAP_PX..=MAX_GAP_PX).contains(&gap_left) {
                Some((true, gap_left.max(0.0)))
            } else if (MIN_OVERLAP_GAP_PX..=MAX_GAP_PX).contains(&gap_right) {
                Some((false, gap_right.max(0.0)))
            } else {
                None
            };
            let Some((left, gap)) = side else {
                continue;
            };
            if let Some(c) = clusters.iter_mut().find(|c| {
                c.left == left
                    && (c.ref_x - rr.x).abs() <= UNIFORM_TOL_PX
                    && (c.ref_w - rr.width).abs() <= UNIFORM_TOL_PX
                    && (c.ref_h - rr.height).abs() <= UNIFORM_TOL_PX
            }) {
                c.rects.push(rr);
            } else {
                clusters.push(Cluster {
                    left,
                    ref_x: rr.x,
                    ref_w: rr.width,
                    ref_h: rr.height,
                    gap,
                    rects: vec![rr],
                });
            }
        }

        let mut best: Option<(usize, f64, model::Rect)> = None;
        for mut c in clusters {
            if c.rects.len() < MIN_ROWS {
                continue;
            }
            c.rects.sort_by(|a, b| a.y.total_cmp(&b.y));
            // Deduplicate overlaid rows (e.g. a label drawn on top of a button at the same Y).
            let mut distinct: Vec<model::Rect> = Vec::with_capacity(c.rects.len());
            for r in c.rects {
                if distinct
                    .last()
                    .is_none_or(|prev| (r.y - prev.y).abs() > UNIFORM_TOL_PX)
                {
                    distinct.push(r);
                }
            }
            if distinct.len() < MIN_ROWS {
                continue;
            }
            let min_x = distinct.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
            let max_x = distinct
                .iter()
                .map(|r| r.x + r.width)
                .fold(f64::NEG_INFINITY, f64::max);
            let min_y = distinct.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
            let max_y = distinct
                .iter()
                .map(|r| r.y + r.height)
                .fold(f64::NEG_INFINITY, f64::max);
            let overlap_top = min_y.max(sr.y);
            let overlap_bot = max_y.min(sr.y + sr.height);
            let overlap = (overlap_bot - overlap_top).max(0.0);
            if overlap < sr.height * 0.5 && overlap < c.ref_h * (MIN_ROWS as f64 - 0.5) {
                continue;
            }
            // Bridge the small horizontal margin between the rows and the scrollbar edge.
            let (bx0, bx1) = if c.left {
                (min_x, max_x.max(sr.x))
            } else {
                (min_x.min(sr.x + sr.width), max_x)
            };
            let bbox = model::Rect {
                x: bx0,
                y: min_y,
                width: (bx1 - bx0).max(0.0),
                height: (max_y - min_y).max(0.0),
            };
            let better = match best {
                None => true,
                Some((best_n, best_gap, _)) => {
                    distinct.len() > best_n || (distinct.len() == best_n && c.gap < best_gap)
                }
            };
            if better {
                best = Some((distinct.len(), c.gap, bbox));
            }
        }
        if let Some((visible_rows, _, bbox)) = best {
            out.push(VirtualList {
                bbox,
                scrollbar: sb_ref,
                visible_rows,
            });
        }
    }
    out
}

/// True if widget `w` changes visual appearance on pointer hover or press.
#[inline]
pub(crate) fn is_pointer_reactive(w: &model::Widget) -> bool {
    let strip = w.images.iter().any(|i| {
        i.strip_mode == model::StripMode::SixStateKontakt
            || (i.strip_mode == model::StripMode::Value
                && i.role == Role::Strip
                && matches!(w.kind, Kind::Menu { .. }))
    });
    let state_font = w.state_styles[1..].iter().any(Option::is_some);
    let shifts = w.text_shift_on_press && matches!(w.kind, Kind::Button { .. } | Kind::Switch);
    let art = w
        .images
        .iter()
        .any(|i| matches!(i.role, Role::Hover | Role::HoverPressed | Role::Highlight));
    strip || state_font || shifts || art || w.highlight_boost > 0
}

fn compute_tray_has_indicators(tree: &Interface, swaps: &[usize]) -> bool {
    swaps.iter().any(|&m| {
        let Some(suffix) = tree
            .widgets
            .get(m)
            .and_then(|w| w.name.strip_prefix("swap_"))
        else {
            return false;
        };
        let (mic, bleed, prev) = (
            format!("mic_ind_{suffix}"),
            format!("bleed_ind_{suffix}"),
            format!("preview_{suffix}_"),
        );
        tree.widgets
            .iter()
            .any(|w| w.name == mic || w.name == bleed || w.name.starts_with(&prev))
    })
}

fn compute_gesture_surfaces(tree: &Interface, visible_order: &[WidgetRef]) -> Vec<WidgetRef> {
    let native = |w: &model::Widget| w.name.starts_with("native_ui ");
    if !visible_order
        .iter()
        .any(|n| tree.widgets.get(n.0).is_some_and(native))
    {
        return Vec::new();
    }
    #[derive(Default)]
    struct Front {
        native: Option<WidgetRef>,
        either: Option<WidgetRef>,
    }
    let mut front = HashMap::new();
    let mut surfaces = visible_order.to_vec();
    for (surface_ref, &n) in surfaces.iter_mut().zip(visible_order).rev() {
        let Some(w) = tree.widgets.get(n.0) else {
            continue;
        };
        if !takes_input(w) || has_alpha_hit(w) {
            continue;
        }
        let r = w.rect;
        let coords = [r.x, r.y, r.width, r.height];
        if coords.iter().any(|x| x.is_nan()) {
            continue;
        }
        let key = (
            w.parent,
            coords.map(|x| if x == 0. { 0 } else { x.to_bits() }),
        );
        let top = front.entry(key).or_insert_with(Front::default);
        if native(w) {
            *surface_ref = top.either.unwrap_or(n);
            top.native.get_or_insert(n);
            top.either.get_or_insert(n);
        } else {
            *surface_ref = top.native.unwrap_or(n);
            if matches!(
                w.kind,
                Kind::Knob { .. } | Kind::Slider { .. } | Kind::ValueEdit { .. }
            ) {
                top.either.get_or_insert(n);
            }
        }
    }
    surfaces
}
