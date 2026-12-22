//! Persistent structural index of one library [`PageRef`], built once when
//! structural widget fields change and shared across input reading, pointer
//! hit/hover resolution, swap-tray metadata, and page planning so heavy
//! 10k-widget interfaces (such as UVI Augmented Orchestra) avoid repeated
//! full-tree scans and `draw_order` allocations every frame.

use std::collections::HashMap;

use kontra_ui_model::{self as model, Interface, Kind, PageRef, Role, WidgetRef};
use morf::dsl::Id;

use crate::{has_alpha_hit, hovers, surface, takes_input};

/// Cached structural projection of a single page of an [`Interface`].
#[derive(Clone, Debug)]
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
    built: bool,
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
            hover_watchers: Vec::new(),
            gesture_surfaces: Vec::new(),
            surface_to_widget: HashMap::new(),
            value_edit_arrows: HashMap::new(),
            any_alpha: false,
            alpha_widgets_rev: Vec::new(),
            has_meter: false,
            tray_menus: Vec::new(),
            tray_has_indicators: false,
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

        self.visible_order = tree.draw_order_visible(page);
        self.page_rects.clear();
        self.page_rects.reserve(self.visible_order.len());
        self.surface_to_widget.clear();
        self.value_edit_arrows.clear();
        self.alpha_widgets_rev.clear();
        self.has_meter = false;

        for &n in &self.visible_order {
            self.page_rects.push(tree.page_rect(n));
            let Some(w) = tree.widgets.get(n.0) else {
                continue;
            };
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
        self.built = true;
    }
}

/// True if widget `w` changes visual appearance on pointer hover or press.
#[inline]
pub(crate) fn is_pointer_reactive(w: &model::Widget) -> bool {
    let strip = w
        .images
        .iter()
        .any(|i| i.strip_mode == model::StripMode::SixStateKontakt);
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
