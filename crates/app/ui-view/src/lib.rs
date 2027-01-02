//! The Original view: one page of a tree, drawn as its source drew it, with
//! per-widget memoization keyed by visual dependencies.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use kontra_design::{a11y_button, place_at, srgb, srgba};
use kontra_ui_model::{self as model, Interface, Kind, PageRef, Presentation, Role};
use kontra_ui_pictures::Font;
use kontra_ui_pictures::Pictures;
use morf::dsl::{CanvasKey, canvas_keyed};
use morf::prelude::*;

pub mod files;
mod index;
mod plan;
pub use index::{PageIndex, VirtualList, detect_virtual_lists_for_page};
pub use plan::GeometryMode;
mod shape;
mod stock;
pub mod theme;
mod wave;
pub mod xy;

use plan::caption;
#[cfg(test)]
use plan::cuts;

pub use stock::{AmpleFretboardSpec, ample_fret_norm, ample_fretboard, ample_fretboard_hit};
pub use theme::{NOTO_SANS, ui};

const MARK: f64 = 0.01;
const TEXT_FLOOR: f64 = 8.;
const TEXT: f64 = 11.;
const METER_LIGHT: f64 = 3.;
const METER_STRIPE: u32 = 0x5E_5E5E;

static BUILT: AtomicUsize = AtomicUsize::new(0);
static NOTO_FACE: LazyLock<Option<Font>> = LazyLock::new(|| Font::new(NOTO_SANS).ok());

pub(crate) fn noto_face() -> Option<morf::Font> {
    NOTO_FACE.as_ref().map(Font::morf)
}

pub(crate) fn noto_font() -> Option<&'static Font> {
    NOTO_FACE.as_ref()
}

/// One channel of a meter as it shows (normal + inverted ballistics).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub level: f64,
    pub peak: f64,
    pub over: bool,
    pub low: f64,
    pub trough: f64,
}

pub fn surface(face: usize, n: usize) -> String {
    format!("kontra-w-{face}-{n}")
}

/// Page-level pointer surface for alpha-threshold hit-tested widgets.
pub fn page_surface(face: usize) -> String {
    format!("kontra-page-{face}")
}

/// Whether `w` uses pixel-alpha hit testing on any of its images.
#[must_use]
pub fn has_alpha_hit(w: &model::Widget) -> bool {
    w.images
        .iter()
        .any(|i| matches!(i.hit_shape, model::HitShape::Alpha { .. }))
}

/// Front-to-back alpha-threshold hit test across all visible interactive
/// alpha-hit widgets on `page`, given pointer coordinates `local` in scaled
/// page space. Returns the topmost hit widget and its normalized `(u, v)`.
#[must_use]
pub fn hit_test_alpha(
    tree: &Interface,
    page: PageRef,
    scale: f64,
    pictures: &Pictures,
    local: Vec2,
    mode: plan::GeometryMode,
) -> Option<(model::WidgetRef, (f64, f64))> {
    if scale <= 0.0 || !scale.is_finite() {
        return None;
    }
    let above = f64::from(tree.pages.get(page.0)?.background.above);
    let order = tree.draw_order(page);
    hit_test_alpha_list(
        tree,
        order.iter().rev().copied().filter(|&idx| tree.visible(idx)),
        above,
        scale,
        pictures,
        local,
        mode,
    )
}

/// Like [`hit_test_alpha`], scanning only the pre-indexed visible alpha-hit
/// widgets in [`PageIndex::alpha_widgets_rev`] without rebuilding `draw_order`.
#[must_use]
pub fn hit_test_alpha_indexed(
    tree: &Interface,
    index: &PageIndex,
    scale: f64,
    pictures: &Pictures,
    local: Vec2,
    mode: plan::GeometryMode,
) -> Option<(model::WidgetRef, (f64, f64))> {
    if !index.any_alpha || scale <= 0.0 || !scale.is_finite() {
        return None;
    }
    let above = f64::from(tree.pages.get(index.page.0)?.background.above);
    hit_test_alpha_list(
        tree,
        index.alpha_widgets_rev.iter().copied(),
        above,
        scale,
        pictures,
        local,
        mode,
    )
}

fn hit_test_alpha_list(
    tree: &Interface,
    candidates: impl Iterator<Item = model::WidgetRef>,
    above: f64,
    scale: f64,
    pictures: &Pictures,
    local: Vec2,
    mode: plan::GeometryMode,
) -> Option<(model::WidgetRef, (f64, f64))> {
    for idx in candidates {
        let Some(w) = tree.widgets.get(idx.0) else {
            continue;
        };
        if !takes_input(w) {
            continue;
        }
        let Some(hit_img) = w
            .images
            .iter()
            .find(|i| matches!(i.hit_shape, model::HitShape::Alpha { .. }))
        else {
            continue;
        };
        let model::HitShape::Alpha { threshold } = hit_img.hit_shape else {
            continue;
        };
        let Some((_, meta)) = image_asset(tree, hit_img.asset) else {
            continue;
        };
        let raw = tree.page_rect(idx);
        let edges = match mode {
            plan::GeometryMode::Snapped => {
                plan::snapped(raw.x, raw.y + above, raw.width, raw.height, scale)
            }
            plan::GeometryMode::Exact => model::Rect {
                x: raw.x * scale,
                y: (raw.y + above) * scale,
                width: raw.width * scale,
                height: raw.height * scale,
            },
        };
        let pic_size = plan::picture_size(tree, w, raw, hit_img, meta, above, scale, mode);
        let rx = edges.x + f64::from(hit_img.inset[0]) * scale;
        let ry = edges.y + f64::from(hit_img.inset[1]) * scale;
        let (rw, rh) = (pic_size.width, pic_size.height);
        if rw <= 0.0
            || rh <= 0.0
            || f64::from(local.x) < rx
            || f64::from(local.y) < ry
            || f64::from(local.x) >= rx + rw
            || f64::from(local.y) >= ry + rh
        {
            continue;
        }
        let u = (f64::from(local.x) - rx) / rw;
        let v = (f64::from(local.y) - ry) / rh;
        let frame = plan::frame(w, hit_img, meta.frames as usize, false, false) as u32;
        if pictures
            .alpha_at(hit_img.asset, frame, u, v)
            .is_some_and(|a| a >= threshold)
        {
            return Some((idx, (u, v)));
        }
    }
    None
}

pub fn hovers(w: &model::Widget) -> bool {
    !w.intercepts_mouse && matches!(w.kind, Kind::Button { momentary: true })
}

pub fn takes_input(w: &model::Widget) -> bool {
    w.enabled
        && w.intercepts_mouse
        && matches!(
            w.kind,
            Kind::Knob { .. }
                | Kind::Slider { .. }
                | Kind::ValueEdit { .. }
                | Kind::Button { .. }
                | Kind::Switch
                | Kind::Menu { .. }
                | Kind::Table { .. }
                | Kind::Xy { .. }
                | Kind::TextEdit
                | Kind::FileSelector { .. }
                | Kind::Label if !matches!(w.kind, Kind::Label) || w.active_index.is_some()
        )
}

#[must_use]
pub fn widgets_built() -> usize {
    BUILT.load(Ordering::Relaxed)
}

fn img_id(arc: Option<&Arc<kontra_ui_pictures::Image>>) -> Option<u64> {
    arc.map(|a| a.id())
}

fn glyphs_id(arc: Option<&kontra_ui_pictures::Glyphs>) -> Option<u64> {
    arc.and_then(|g| g.first().map(|img| img.id()))
}

fn justify_for(align: model::Align) -> Justify {
    match align {
        model::Align::Left => Justify::Start,
        model::Align::Center => Justify::Center,
        model::Align::Right => Justify::End,
    }
}

fn clipped(layers: Vec<El>, w: f64, h: f64) -> El {
    stack(layers).w(w).h(h).radius(0.).clip()
}

/// Stack-allocated tiny sorted set of up to 4 [`model::WidgetRef`]s for per-frame
/// pointer hover/press resolution (zero heap allocation).
#[derive(Clone, Copy, Debug)]
struct SmallWidgets {
    buf: [model::WidgetRef; 4],
    len: usize,
}

impl SmallWidgets {
    const fn new() -> Self {
        Self {
            buf: [model::WidgetRef(0); 4],
            len: 0,
        }
    }

    fn push(&mut self, w: model::WidgetRef) {
        if let Some(slot) = self.buf.get_mut(self.len) {
            *slot = w;
            self.len += 1;
        }
    }

    fn sort_dedup(&mut self) {
        if self.len <= 1 {
            return;
        }
        let Some(slice) = self.buf.get_mut(..self.len) else {
            return;
        };
        slice.sort_unstable();
        let mut write = 1usize;
        for read in 1..self.len {
            let Some(&cur) = slice.get(read) else {
                continue;
            };
            if slice.get(write.saturating_sub(1)) != Some(&cur)
                && let Some(dst) = slice.get_mut(write)
            {
                *dst = cur;
                write += 1;
            }
        }
        self.len = write;
    }

    fn as_slice(&self) -> &[model::WidgetRef] {
        self.buf.get(..self.len).unwrap_or(&[])
    }
}

#[allow(clippy::too_many_arguments)]
fn pointer_states_indexed(
    ui: &Ui,
    face: usize,
    tree: &Interface,
    index: &PageIndex,
    scale: f64,
    pictures: &Pictures,
    flashed: Option<model::WidgetRef>,
    mode: plan::GeometryMode,
) -> (SmallWidgets, SmallWidgets, Option<model::WidgetRef>) {
    let hovered_id = ui.hovered_id();
    let primary_down = ui.last_buttons().primary;
    // O(1) idle fast path: nothing hovered, primary mouse button up, no alpha
    // masks on the page -> zero loops across widgets and zero heap allocations.
    if hovered_id.is_none() && !primary_down && !index.any_alpha {
        let mut pressed = SmallWidgets::new();
        if let Some(f) = flashed {
            pressed.push(f);
        }
        return (pressed, SmallWidgets::new(), None);
    }
    let (mut pressed, mut hovered) = (SmallWidgets::new(), SmallWidgets::new());
    if let Some(hid) = hovered_id
        && let Some(&wref) = index.surface_to_widget.get(&hid)
    {
        hovered.push(wref);
    }
    if primary_down
        && let Some(aid) = ui.active_id()
        && let Some(&wref) = index.surface_to_widget.get(&aid)
    {
        pressed.push(wref);
    }
    let mut hovered_alpha = None;
    if index.any_alpha {
        let pid = page_surface(face);
        let active = ui.active(&pid);
        if (ui.hovered(&pid) || active)
            && let Some(local) = ui.local_pos(&pid)
            && let Some((hit, _)) =
                hit_test_alpha_indexed(tree, index, scale, pictures, local, mode)
        {
            hovered_alpha = Some(hit);
            hovered.push(hit);
            if active && primary_down {
                pressed.push(hit);
            }
        }
    }
    if let Some(f) = flashed {
        pressed.push(f);
    }
    pressed.sort_dedup();
    hovered.sort_dedup();
    (pressed, hovered, hovered_alpha)
}

#[allow(clippy::too_many_arguments)]
fn pointer_states(
    ui: &Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    scale: f64,
    pictures: &Pictures,
    flashed: Option<model::WidgetRef>,
    mode: plan::GeometryMode,
) -> (
    Vec<model::WidgetRef>,
    Vec<model::WidgetRef>,
    Option<model::WidgetRef>,
) {
    let (mut pressed, mut hovered) = (Vec::new(), Vec::new());
    let mut any_alpha = false;
    for (n, w) in tree.widgets.iter().enumerate() {
        if has_alpha_hit(w) {
            any_alpha = true;
            continue;
        }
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
        let boosts = w.highlight_boost > 0;
        if !(strip || state_font || shifts || art || boosts) || !tree.visible(model::WidgetRef(n)) {
            continue;
        }
        let id = surface(face, n);
        if (strip || state_font || shifts || art || boosts)
            && ui.active(&id)
            && ui.last_buttons().primary
        {
            pressed.push(model::WidgetRef(n));
        }
        if ui.hovered(&id) {
            hovered.push(model::WidgetRef(n));
        }
    }
    let mut hovered_alpha = None;
    if any_alpha {
        let pid = page_surface(face);
        let active = ui.active(&pid);
        if (ui.hovered(&pid) || active)
            && let Some(local) = ui.local_pos(&pid)
            && let Some((hit, _)) = hit_test_alpha(tree, page, scale, pictures, local, mode)
        {
            hovered_alpha = Some(hit);
            hovered.push(hit);
            if active && ui.last_buttons().primary {
                pressed.push(hit);
            }
        }
    }
    if let Some(f) = flashed {
        pressed.push(f);
    }
    pressed.sort_unstable();
    pressed.dedup();
    hovered.sort_unstable();
    hovered.dedup();
    (pressed, hovered, hovered_alpha)
}

fn table_style_key(s: model::TableStyle) -> (bool, (u8, u32, u32), u32, bool) {
    let edge = match s.inner_edge {
        model::TableGap::Adaptive => (0, 0, 0),
        model::TableGap::CellEdges {
            gap_px,
            seamless_overlap_px,
        } => (1, gap_px.to_bits(), seamless_overlap_px.to_bits()),
    };
    (
        s.frame_rim,
        edge,
        s.min_zero_bar_px.to_bits(),
        s.draw_zero_line,
    )
}

#[allow(clippy::type_complexity, reason = "a cache key of the layout inputs")]
type TextPolicyKey = ((u8, u64), u8, [u32; 2], [u32; 2], [u32; 2], u32, (u8, u32));

fn text_policy_key(p: &model::TextPolicy) -> TextPolicyKey {
    let pitch = match p.line_pitch {
        model::LinePitch::Ratio(r) => (0, r.to_bits()),
        model::LinePitch::FontLineHeight => (1, 0),
    };
    let fit = match p.fit {
        model::TextFit::StepDown => (0, 0),
        model::TextFit::Squash { min_scale } => (1, min_scale.to_bits()),
        model::TextFit::Clip => (2, 0),
    };
    (
        pitch,
        p.vertical_align as u8,
        p.label_inset.map(f32::to_bits),
        p.control_inset.map(f32::to_bits),
        p.menu_inset.map(f32::to_bits),
        p.menu_arrow_height_factor.to_bits(),
        fit,
    )
}

fn resolve_button_art(
    look: Option<&stock::Look>,
    bare: bool,
    hide_bg: bool,
    pictures: &mut Pictures,
    device: f64,
) -> Option<Arc<kontra_ui_pictures::Image>> {
    match look? {
        look if look.is_minimal() => None,
        stock::Look::Button { on: true, .. } => pictures.frame(
            model::AssetRef(usize::MAX - 5),
            "@stock/button",
            model::ImageMeta {
                frames: 3,
                axis: model::Orientation::Vertical,
                ..Default::default()
            },
            0,
            device,
        ),
        stock::Look::Field { .. } if bare || !hide_bg => pictures.frame(
            model::AssetRef(usize::MAX - 7),
            "@stock/field",
            model::ImageMeta::default(),
            0,
            device,
        ),
        _ => None,
    }
}

fn resolve_stock_glyphs(
    look: Option<&stock::Look>,
    wd: &model::Widget,
    style: Option<&model::TextStyle>,
    has_stock_art: bool,
    has_button_art: bool,
    pictures: &mut Pictures,
) -> Option<kontra_ui_pictures::Glyphs> {
    if look.is_some_and(stock::Look::is_minimal) {
        return None;
    }
    let primary = match look {
        Some(stock::Look::Field { .. })
            if style.is_some_and(|s| s.font == model::Font::Stock(13)) =>
        {
            pictures.font(model::AssetRef(usize::MAX - 4), "@stock/font13")
        }
        Some(stock::Look::Button { on: true, .. })
            if has_button_art && style.is_some_and(|s| s.font == model::Font::Stock(12)) =>
        {
            pictures.font(model::AssetRef(usize::MAX - 6), "@stock/font12")
        }
        Some(stock::Look::Knob { .. }) if has_stock_art => {
            pictures.font(model::AssetRef(usize::MAX - 3), "@stock/font")
        }
        _ => None,
    };
    primary.or_else(|| {
        let field = matches!(
            look,
            Some(stock::Look::Button { .. } | stock::Look::Menu { .. } | stock::Look::Field { .. })
        );
        let atlas = match style.map(|s| &s.font) {
            Some(model::Font::Stock(id)) if field => pixel_atlas(*id),
            Some(model::Font::Stock(id)) => stock_atlas(*id),
            None if field => pixel_atlas(0),
            _ => None,
        };
        let (id, path) =
            atlas.filter(|_| field || matches!(wd.kind, Kind::Label | Kind::TextEdit))?;
        pictures.font(model::AssetRef(id), path)
    })
}

/// Renders `page` of `tree` in `Presentation::Original`.
pub fn page(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    pictures: &mut Pictures,
    at: (f64, &[[Shown; 2]]),
) -> (El, usize) {
    page_as(ui, face, tree, page, pictures, at, Presentation::Original)
}

/// Renders `page` of `tree` in `look`, returning `(element, widgets_built)`.
pub fn page_as(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    pictures: &mut Pictures,
    at: (f64, &[[Shown; 2]]),
    look: Presentation,
) -> (El, usize) {
    page_as_flashed(ui, face, tree, page, pictures, at, look, None)
}

/// Like [`page_as`], additionally rendering `flashed` in its pressed/hit highlight state.
#[allow(clippy::too_many_arguments)]
pub fn page_as_flashed(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    pictures: &mut Pictures,
    at: (f64, &[[Shown; 2]]),
    look: Presentation,
    flashed: Option<model::WidgetRef>,
) -> (El, usize) {
    page_at_device_scale_impl(
        ui,
        face,
        tree,
        page,
        pictures,
        at,
        ui.viewport().ui_scale(),
        look,
        flashed,
        plan::GeometryMode::Snapped,
    )
}

/// Single-kit resizable pages keep subpixel geometry so independent drum
/// pieces and baked animation patches share one affine scale mapping.
#[allow(clippy::too_many_arguments)]
pub fn page_as_flashed_exact(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    pictures: &mut Pictures,
    at: (f64, &[[Shown; 2]]),
    look: Presentation,
    flashed: Option<model::WidgetRef>,
) -> (El, usize) {
    page_at_device_scale_impl(
        ui,
        face,
        tree,
        page,
        pictures,
        at,
        ui.viewport().ui_scale(),
        look,
        flashed,
        plan::GeometryMode::Exact,
    )
}

/// Like [`page_as_flashed_exact`], reusing a persistent [`PageIndex`].
///
/// The page is cut into groups of neighbouring widgets, each under its own
/// MORF memo. A change rebuilds the widget it touched, lays out and diffs that
/// widget's group, and splices every other group; an idle frame splices all.
#[allow(clippy::too_many_arguments)]
pub fn page_as_flashed_exact_indexed(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    index: &PageIndex,
    content_rev: u64,
    pictures: &mut Pictures,
    (scale, level): (f64, &[[Shown; 2]]),
    look: Presentation,
    flashed: Option<model::WidgetRef>,
) -> (El, usize) {
    let device_pixel_ratio = ui.viewport().ui_scale();
    let dpr = if device_pixel_ratio.is_finite() && device_pixel_ratio > 0.0 {
        device_pixel_ratio.clamp(0.5, 4.0)
    } else {
        1.0
    };
    let device = scale * dpr;
    pictures.begin_page(device);
    let mode = plan::GeometryMode::Exact;
    let (pressed, hovered, hovered_alpha) =
        pointer_states_indexed(ui, face, tree, index, scale, pictures, flashed, mode);
    let arrows = ui
        .hovered_id()
        .and_then(|id| index.value_edit_arrows.get(&id).copied());
    let Some(source) = tree.pages.get(index.page.0) else {
        return (block(0., 0.), 0);
    };
    let mut cache = (index.render_cache.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut page = IndexedPage {
        face,
        tree,
        index,
        source,
        bare: look == Presentation::Kontra,
        pressed: pressed.as_slice(),
        hovered: hovered.as_slice(),
        arrows,
        pictures,
        at: (scale, dpr, device, level),
        policy_key: text_policy_key(&tree.text_policy),
        mode,
        cache: &mut cache,
        built: 0,
    };
    page.sync(content_rev);
    let el = page.draw(ui, hovered_alpha);
    (el, page.built)
}

/// Like [`page_as_flashed`], explicitly decoding pictures/waveforms at `scale * device_pixel_ratio`.
#[allow(clippy::too_many_arguments)]
pub fn page_at_device_scale(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    pictures: &mut Pictures,
    at: (f64, &[[Shown; 2]]),
    device_pixel_ratio: f64,
    look: Presentation,
    flashed: Option<model::WidgetRef>,
) -> (El, usize) {
    page_at_device_scale_impl(
        ui,
        face,
        tree,
        page,
        pictures,
        at,
        device_pixel_ratio,
        look,
        flashed,
        plan::GeometryMode::Snapped,
    )
}

#[allow(clippy::too_many_arguments)]
fn page_at_device_scale_impl(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    pictures: &mut Pictures,
    (scale, level): (f64, &[[Shown; 2]]),
    device_pixel_ratio: f64,
    look: Presentation,
    flashed: Option<model::WidgetRef>,
    mode: plan::GeometryMode,
) -> (El, usize) {
    let bare = look == Presentation::Kontra;
    let any_alpha = tree
        .widgets
        .iter()
        .any(|w| w.page == page && has_alpha_hit(w));
    let (pressed, hovered, hovered_alpha) =
        pointer_states(ui, face, tree, page, scale, pictures, flashed, mode);
    let Some(plan) = (match mode {
        plan::GeometryMode::Snapped => plan::page(tree, page, bare, scale, (&pressed, &hovered)),
        plan::GeometryMode::Exact => {
            plan::page_exact(tree, page, bare, scale, (&pressed, &hovered))
        }
    }) else {
        return (block(0., 0.), 0);
    };
    let dpr = if device_pixel_ratio.is_finite() && device_pixel_ratio > 0.0 {
        device_pixel_ratio.clamp(0.5, 4.0)
    } else {
        1.0
    };
    let device = scale * dpr;
    pictures.begin_page(device);
    render_planned_page(
        ui,
        face,
        tree,
        page,
        plan,
        pictures,
        (scale, dpr, device, level),
        any_alpha,
        hovered_alpha,
        mode,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_page_background(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    p: &model::Page,
    (w, h): (f64, f64),
    pictures: &mut Pictures,
    (scale, dpr, device): (f64, f64, f64),
    any_alpha: bool,
    hovered_alpha: Option<model::WidgetRef>,
) -> Vec<El> {
    let bg_color = p.background.color.map_or(srgb(0., 0., 0.), color);
    let alpha_tip = hovered_alpha
        .and_then(|idx| tree.widgets.get(idx.0))
        .map(|w| w.tooltip.as_str())
        .unwrap_or("");
    let bg_block = morf_kit::plate(bg_color, [])
        .w(w)
        .h(h)
        .radius(0.)
        .when(any_alpha, |e| e.id(page_surface(face)))
        .when(hovered_alpha.is_some(), |e| e.cursor(Cursor::Pointer))
        .when(!alpha_tip.is_empty(), |e| e.tip(alpha_tip.to_owned()));
    let mut layers = vec![bg_block];
    if let Some((a, (path, meta))) = p
        .background
        .image
        .and_then(|a| Some((a, image_asset(tree, a)?)))
    {
        let b = &p.background;
        let tall = meta.size.map_or(0., |s| s.height);
        let top = header_rows((b.top_row(), b.above), (tall, meta.frames), p.size.height);
        let skin = (b.frame, top, b.offset_y);
        let mut tiles: Vec<(Arc<kontra_ui_pictures::Image>, f64, f64, f32)> = Vec::new();
        for (n, y) in wallpaper(skin, tall, meta.frames) {
            let bg_target = meta.size.and_then(|intrinsic| {
                let least = if tree.picture_sizing == model::PictureSizing::IntrinsicWhenUnstretched
                {
                    intrinsic
                } else {
                    model::Size::default()
                };
                let size = model::Size {
                    width: if meta.stretch[0] && p.size.width > 0.0 {
                        p.size.width.max(least.width)
                    } else {
                        intrinsic.width
                    },
                    height: if meta.stretch[1] && p.shown_height() > 0.0 {
                        p.shown_height().max(least.height)
                    } else {
                        intrinsic.height
                    },
                };
                svg_target_size(
                    path,
                    meta,
                    model::Size {
                        width: size.width * scale,
                        height: size.height * scale,
                    },
                    dpr,
                    device,
                )
            });
            let fetched = if bg_target.is_some() {
                pictures
                    .frame_at_size(a, path, meta, n, device, bg_target)
                    .map(|img| (img, device as f32))
            } else {
                pictures.frame_with_density(a, path, meta, n, device)
            };
            if let Some((img, density)) = fetched {
                let decoded_scale = f64::from(density);
                let intrinsic = meta.size.unwrap_or(model::Size {
                    width: f64::from(img.width) / decoded_scale,
                    height: f64::from(img.height) / decoded_scale,
                });
                let least = if tree.picture_sizing == model::PictureSizing::IntrinsicWhenUnstretched
                {
                    intrinsic
                } else {
                    model::Size::default()
                };
                let size = model::Size {
                    width: if meta.stretch[0] && p.size.width > 0.0 {
                        p.size.width.max(least.width)
                    } else {
                        intrinsic.width
                    },
                    height: if meta.stretch[1] && p.shown_height() > 0.0 {
                        p.shown_height().max(least.height)
                    } else {
                        intrinsic.height
                    },
                };
                if y < 0.0 && size.height > 0.0 {
                    let crop_top = (-y).min(size.height);
                    let crop_px = ((crop_top / size.height) * f64::from(img.height)).round() as u32;
                    let rem_h = size.height - crop_top;
                    if crop_px < img.height
                        && rem_h > 0.0
                        && let Some(cropped) =
                            pictures.cropped(&img, (0, crop_px), (img.width, img.height - crop_px))
                    {
                        tiles.push((cropped, size.width * scale, rem_h * scale, 0.0));
                    }
                } else {
                    tiles.push((
                        img,
                        size.width * scale,
                        size.height * scale,
                        snap_device(y * scale, dpr) as f32,
                    ));
                }
            }
        }
        if !tiles.is_empty() {
            let deps: Vec<(u64, u64, u64, u32)> = tiles
                .iter()
                .map(|(img, tw, th, ty)| (img.id(), tw.to_bits(), th.to_bits(), ty.to_bits()))
                .collect();
            let wp_fit = tree
                .image_fits
                .get(&a)
                .copied()
                .unwrap_or(model::ImageFit::Fill);
            let wp_id = hash_u64((0x4B4F_4E54_5241_0002u64, face, page.0));
            let wp_key = hash_u64((deps, wp_fit, w.to_bits(), h.to_bits()));
            let wp = ui.memo(wp_id, wp_key, |_| {
                let tile_els: Vec<El> = tiles
                    .iter()
                    .map(|(img, tw, th, ty)| {
                        place_at(image_with_fit(img, *tw, *th, wp_fit), 0.0, *ty)
                    })
                    .collect();
                stack(tile_els).w(w).h(h)
            });
            layers.push(wp);
        }
    }
    layers
}

type PageRegion = (
    model::WidgetRef,
    Option<model::WidgetRef>,
    usize,
    [f64; 4],
    bool,
);

type WidgetLit = (
    model::Orientation,
    (f64, f64, bool),
    Option<(f64, f64, bool)>,
);

/// A scroll view over `children`, moved where its script last put it.
#[allow(clippy::too_many_arguments)]
fn scroll_region(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    scale: f64,
    v: model::WidgetRef,
    (rw, rh): (f64, f64),
    (w, h): (f64, f64),
    children: Vec<El>,
) -> El {
    let content = stack(children).w(w).h(h);
    let scroll_id = format!("kontra-v-{face}-{}", v.0);
    if let Some([vx, vy]) = tree.widgets.get(v.0).and_then(|pw| pw.viewport) {
        let scale_bits = (scale as f32).to_bits();
        let tracked = ui.local::<Option<([i32; 2], u32)>>(format!("kontra-vp-{face}-{}", v.0));
        let (sync_x, sync_y) = match *tracked {
            Some(([px, py], ps)) => {
                let rescaled = ps != scale_bits;
                (
                    px != vx || (rescaled && vx != 0),
                    py != vy || (rescaled && vy != 0),
                )
            }
            None => (vx != 0, vy != 0),
        };
        if sync_x || sync_y || tracked.is_none_or(|(_, ps)| ps != scale_bits) {
            *tracked = Some(([vx, vy], scale_bits));
        }
        if sync_x {
            ui.set_scroll_x(scroll_id.clone(), (f64::from(vx) * scale).max(0.0) as f32);
        }
        if sync_y {
            ui.set_scroll_y(scroll_id.clone(), (f64::from(vy) * scale).max(0.0) as f32);
        }
    }
    col![content].scroll_both().w(rw).h(rh).id(scroll_id)
}

fn finalize_page_regions(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    scale: f64,
    (w, h): (f64, f64),
    mut groups: HashMap<Option<model::WidgetRef>, Vec<El>>,
    regions: Vec<PageRegion>,
) -> El {
    for (v, host, at, [x, y, rw, rh], is_scroll) in regions.into_iter().rev() {
        let children = groups.remove(&Some(v)).unwrap_or_default();
        if !is_scroll && children.is_empty() {
            continue;
        }
        let el = if is_scroll {
            let size = tree.content(v);
            let size = (size.width * scale, size.height * scale);
            scroll_region(ui, face, tree, scale, v, (rw, rh), size, children)
        } else {
            clipped(children, rw, rh)
        };
        if let Some(slot) = groups.get_mut(&host).and_then(|g| g.get_mut(at)) {
            *slot = place_at(el, x as f32, y as f32);
        }
    }
    clipped(groups.remove(&None).unwrap_or_default(), w, h)
}

fn widget_lit(wd: &model::Widget, level: &[[Shown; 2]]) -> Option<WidgetLit> {
    match wd.kind {
        Kind::LevelMeter {
            orientation,
            channel,
            bus,
        } => {
            let inverted = wd.meter_range.is_some_and(|[min, max]| max < min);
            if let Some(req) = wd.meter_request {
                let bus_idx = if req.bus_id > 0 {
                    usize::try_from(req.bus_id).unwrap_or(0)
                } else {
                    0
                };
                let pair = level.get(bus_idx).copied().unwrap_or_default();
                if req.display_as_mono {
                    let mono = Shown {
                        level: pair[0].level.max(pair[1].level),
                        peak: pair[0].peak.max(pair[1].peak),
                        over: pair[0].over || pair[1].over,
                        low: pair[0].low.min(pair[1].low),
                        trough: pair[0].trough.min(pair[1].trough),
                    };
                    Some((orientation, lit(mono, inverted), None))
                } else {
                    Some((
                        orientation,
                        lit(pair[0], inverted),
                        Some(lit(pair[1], inverted)),
                    ))
                }
            } else {
                channel.map(|c| {
                    let shown = level
                        .get(bus.map_or(0, |b| usize::from(b) + 1))
                        .and_then(|l| l.get(usize::from(c)))
                        .copied()
                        .unwrap_or_default();
                    (orientation, lit(shown, inverted), None)
                })
            }
        }
        _ => None,
    }
}

fn hash_style_ref(s: &model::TextStyle, h: &mut impl Hasher) {
    let font = match &s.font {
        model::Font::Default => (0u8, 0i64, None),
        model::Font::Stock(id) => (1, i64::from(*id), None),
        model::Font::Named(name) => (2, 0, Some(name.as_str())),
        model::Font::Bitmap(a) => (3, a.0 as i64, None),
        model::Font::File(a) => (4, a.0 as i64, None),
    };
    (
        font,
        s.color,
        s.align as u8,
        s.size.map(f32::to_bits),
        s.weight.map(f32::to_bits),
        s.inset.map(|i| i.map(f32::to_bits)),
    )
        .hash(h);
}

fn hash_colors(c: &model::Colors, h: &mut impl Hasher) {
    (
        c.background,
        c.on,
        c.off,
        c.bar,
        c.outline,
        c.arrow,
        c.peak,
        c.overload,
    )
        .hash(h);
    (
        c.zero_line,
        c.wave,
        c.wave_cursor,
        c.slice_markers,
        c.wave_end,
        c.wavetable,
        c.wavetable_end,
    )
        .hash(h);
}

/// Everything a drawing reads from a widget's kind. The signature and the
/// drawing's own memo share it, so neither can miss a field the other has.
fn kind_key(wd: &model::Widget) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    kind_memo_key(&wd.kind, wd.rect.width).hash(&mut h);
    std::mem::discriminant(&wd.kind).hash(&mut h);
    let range =
        |r: &model::Range| [r.min, r.max, r.default, r.step.unwrap_or(0.)].map(f64::to_bits);
    // No catch-all: a new kind has to say what it draws from.
    match &wd.kind {
        Kind::Knob { range: r, display } => {
            (range(r), display.ratio.to_bits()).hash(&mut h);
            (&display.unit, display.format).hash(&mut h);
        }
        Kind::ValueEdit {
            range: r,
            display,
            arrows,
        } => {
            (range(r), display.ratio.to_bits(), arrows).hash(&mut h);
            (&display.unit, display.format).hash(&mut h);
        }
        Kind::Slider {
            range: r,
            orientation,
        } => (range(r), *orientation as u8).hash(&mut h),
        Kind::Table {
            columns,
            range: r,
            bipolar,
            cells,
            steps_shown,
        } => {
            (range(r), columns, bipolar, steps_shown, cells.len()).hash(&mut h);
            for c in cells {
                c.to_bits().hash(&mut h);
            }
        }
        Kind::Menu { items } => {
            items.len().hash(&mut h);
            for it in items {
                (it.visible, it.value, it.text.as_str()).hash(&mut h);
            }
        }
        Kind::FileSelector {
            base_path,
            files,
            column_width,
            tops,
        } => {
            (base_path.as_deref(), *files as u8, *column_width, tops).hash(&mut h);
        }
        Kind::Xy { cursors, .. } => cursors.hash(&mut h),
        Kind::Wavetable { three_d, parallax } => (three_d, parallax).hash(&mut h),
        // Hashed by `kind_memo_key` (drawings) or `widget_lit` (meters).
        Kind::Shape(_) | Kind::Canvas(_) | Kind::LevelMeter { .. } => {}
        Kind::Panel
        | Kind::Button { .. }
        | Kind::Switch
        | Kind::Label
        | Kind::Waveform
        | Kind::TextEdit
        | Kind::Image
        | Kind::MouseArea { .. } => {}
    }
    h.finish()
}

fn colors_key(c: &model::Colors) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    hash_colors(c, &mut h);
    h.finish()
}

fn uvi_widget_key(wd: &model::Widget) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    wd.meter_request.hash(&mut h);
    if let Some(req) = &wd.wave_view_request {
        match &req.sample {
            model::WaveViewSample::Unspecified => 0u8.hash(&mut h),
            model::WaveViewSample::Cleared => 1u8.hash(&mut h),
            model::WaveViewSample::Manual(s) => (2u8, s).hash(&mut h),
            model::WaveViewSample::Unsupported { type_name } => {
                (3u8, type_name).hash(&mut h);
            }
        }
        match &req.binding {
            model::WaveViewBinding::Unspecified => 0u8.hash(&mut h),
            model::WaveViewBinding::Oscillator {
                element_id,
                element_node,
            } => (1u8, element_id, element_node).hash(&mut h),
            model::WaveViewBinding::Unsupported { type_name } => {
                (2u8, type_name).hash(&mut h);
            }
        }
        (
            req.colors.high_wave,
            req.colors.low_wave,
            req.colors.axis,
            req.colors.playback_cursor,
            req.colors.sample_name,
            req.colors.sample_name_background,
        )
            .hash(&mut h);
    }
    h.finish()
}

/// Where a widget stands, as far as drawing it goes.
#[derive(Hash)]
struct Place {
    /// A hosted widget is placed in its host, so scrolling the host or moving
    /// it leaves the widget as it was.
    hosted: bool,
    at: [u64; 2],
    size: [u64; 2],
    draws: bool,
}

/// Fast zero-allocation fingerprint of every mutable visual property of `wd`.
/// When `state_sig` matches the cached slot on `PageIndex`, dragging another
/// widget skips `plan_widget`, picture HashMap lookups, and `deps` assembly.
fn widget_state_sig(
    tree: &Interface,
    wd: &model::Widget,
    bare: bool,
    (held, over, arrows): (bool, bool, bool),
    place: Place,
    level: &[[Shown; 2]],
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    place.hash(&mut h);
    (wd.initial_value.to_bits(), wd.menu_hierarchy.is_some()).hash(&mut h);
    (arrows, takes_input(wd), hovers(wd)).hash(&mut h);
    (
        held,
        over,
        wd.enabled,
        wd.hidden,
        (
            wd.hide.background,
            wd.hide.value,
            wd.hide.title,
            wd.hide.unit,
        ),
        wd.opacity.to_bits(),
        wd.rotation.to_bits(),
        wd.active_index,
        wd.highlight_boost,
    )
        .hash(&mut h);
    (
        wd.text.as_str(),
        wd.value_text.as_deref(),
        wd.tooltip.as_str(),
        wd.text_y,
        wd.text_min_scale.map(f32::to_bits),
        wd.value_y,
        wd.menu_arrow,
        wd.text_shift_on_press,
        wd.viewport,
    )
        .hash(&mut h);
    (
        wd.image_fit,
        wd.table_style.map(table_style_key),
        wd.table_fill.is_some(),
        wd.table_inner_edge.map(|e| (e.visible, e.color)),
        wd.style,
        wd.state_styles,
        wd.meter_range,
        uvi_widget_key(wd),
    )
        .hash(&mut h);
    hash_colors(&wd.colors, &mut h);
    if let Some(sr) = wd.style
        && let Some(s) = tree.styles.get(sr.0)
    {
        hash_style_ref(s, &mut h);
    }
    for sr in wd.state_styles.iter().flatten() {
        if let Some(s) = tree.styles.get(sr.0) {
            hash_style_ref(s, &mut h);
        }
    }
    match &wd.value {
        None => 0u8.hash(&mut h),
        Some(model::Value::Integer(i)) => (1u8, *i).hash(&mut h),
        Some(model::Value::Real(f)) => (2u8, f.to_bits()).hash(&mut h),
        Some(model::Value::Integers(v)) => (3u8, v).hash(&mut h),
        Some(model::Value::Reals(v)) => {
            4u8.hash(&mut h);
            v.len().hash(&mut h);
            for f in v {
                f.to_bits().hash(&mut h);
            }
        }
        Some(model::Value::Text(s)) => (5u8, s.as_str()).hash(&mut h),
        Some(model::Value::DropPath { kind, path }) => {
            (6u8, *kind as u8, path.as_str()).hash(&mut h);
        }
    }
    wd.images.len().hash(&mut h);
    for img in &wd.images {
        (
            img.asset,
            img.role,
            img.part,
            img.frame,
            img.inset.map(f32::to_bits),
            img.strip_mode,
            match img.hit_shape {
                model::HitShape::Rect => (0u8, 0u8),
                model::HitShape::Alpha { threshold } => (1u8, threshold),
            },
        )
            .hash(&mut h);
    }
    kind_key(wd).hash(&mut h);
    if let Some(v) = &wd.waveform {
        (&v.peaks, &v.density, &v.frames, v.frame, v.xray, v.alpha).hash(&mut h);
        (v.cursor_us, v.length_us).hash(&mut h);
    }
    if let Some((o, (t, peak, over_m), r)) = widget_lit(wd, level) {
        (
            o as u8,
            t.to_bits(),
            peak.to_bits(),
            over_m,
            r.map(|(rt, rp, ro)| (rt.to_bits(), rp.to_bits(), ro)),
        )
            .hash(&mut h);
    }
    if let Some(menu) = plan::speller(tree, wd, bare) {
        caption(menu).hash(&mut h);
        let style = plan::resolve_style(menu, held, over);
        if let Some(s) = style.and_then(|s| tree.styles.get(s.0)) {
            hash_style_ref(s, &mut h);
        }
    }
    h.finish()
}

/// Wraps a memoized widget body with opacity, ValueEdit hover arrows, and
/// interactive surface attributes.
#[allow(clippy::too_many_arguments)]
fn wrap_widget_surface(
    ui: &mut Ui,
    face: usize,
    n: model::WidgetRef,
    wd: &model::Widget,
    r: model::Rect,
    scale: f64,
    (shift_x, shift_y, box_w, box_h): (f64, f64, f64, f64),
    el: El,
) -> El {
    let el = if (wd.opacity - 1.0).abs() > 1e-4 {
        el.opacity(wd.opacity.clamp(0.0, 1.0))
    } else {
        el
    };
    let id = surface(face, n.0);
    let el = if matches!(wd.kind, Kind::ValueEdit { arrows: true, .. }) && ui.hovered(&id) {
        stack(vec![el, stock::steps(r.width, r.height, scale)])
            .w(r.width)
            .h(r.height)
    } else {
        el
    };
    if hovers(wd) || matches!(wd.kind, Kind::MouseArea { .. }) {
        let anchor = place_at(block(MARK, MARK).id(id), shift_x as f32, shift_y as f32);
        stack![el.pass_through(), anchor]
            .w(box_w)
            .h(box_h)
            .pass_through()
    } else if has_alpha_hit(wd) {
        el
    } else if takes_input(wd) {
        el.id(id)
            .control(a11y_button(wd.name.clone()))
            .when(!wd.tooltip.is_empty(), |e| e.tip(wd.tooltip.clone()))
    } else {
        el
    }
}

/// One frame of an indexed page.
struct IndexedPage<'a> {
    face: usize,
    tree: &'a Interface,
    index: &'a PageIndex,
    source: &'a model::Page,
    bare: bool,
    pressed: &'a [model::WidgetRef],
    hovered: &'a [model::WidgetRef],
    arrows: Option<model::WidgetRef>,
    pictures: &'a mut Pictures,
    at: (f64, f64, f64, &'a [[Shown; 2]]),
    policy_key: TextPolicyKey,
    mode: plan::GeometryMode,
    cache: &'a mut index::WidgetRenderCache,
    built: usize,
}

impl IndexedPage<'_> {
    /// Brings every signature and group key up to `content_rev`, looking only
    /// at the widgets that may have changed when the last frame is known.
    fn sync(&mut self, content_rev: u64) {
        let (scale, dpr, ..) = self.at;
        let (tree, p, n) = (self.tree, self.source, self.index.visible_order.len());
        let page_key = hash_u64((
            (
                (scale.to_bits(), dpr.to_bits()),
                (self.bare, self.mode as u8),
                (self.pictures.arrivals(), self.index.asset_key),
                self.policy_key,
            ),
            (
                tree.stock_skin,
                tree.picture_sizing,
                table_style_key(tree.table_style),
                p.background.above,
                p.size.width.to_bits(),
                p.size.height.to_bits(),
            ),
        ));
        let mut full = self.cache.rev != Some(content_rev)
            || self.cache.sigs.len() != n
            || self.cache.group_keys.len() != self.index.groups.len();
        if self.cache.page_key != page_key || self.cache.slots.len() != n {
            self.cache.page_key = page_key;
            self.cache.slots.clear();
            self.cache.slots.resize(n, None);
            full = true;
        }
        std::mem::swap(&mut self.cache.pointed, &mut self.cache.prev_pointed);
        self.cache.pointed.clear();
        self.cache.pointed.extend(
            (self.pressed.iter().chain(self.hovered).chain(&self.arrows))
                .filter_map(|&w| self.index.slot_of(w)),
        );
        let mut touched = std::mem::take(&mut self.cache.touched);
        self.cache.rev = Some(content_rev);
        if full {
            let mut sigs = std::mem::take(&mut self.cache.sigs);
            sigs.clear();
            sigs.extend((0..n).map(|slot| self.signature(slot)));
            self.cache.sigs = sigs;
            let mut group_keys = std::mem::take(&mut self.cache.group_keys);
            group_keys.clear();
            group_keys.extend((self.index.groups.iter()).map(|g| self.group_key(g)));
            self.cache.group_keys = group_keys;
            touched.clear();
            self.cache.touched = touched;
            return;
        }
        let mut look_at = std::mem::take(&mut self.cache.look_at);
        let mut stale = std::mem::take(&mut self.cache.stale);
        look_at.clear();
        stale.clear();
        // Another widget may spell a touched menu's words.
        let spelling = (touched.iter().filter_map(|w| self.index.spelled_by.get(w))).flatten();
        look_at.extend(
            (touched.iter().filter_map(|&w| self.index.slot_of(w)))
                .chain(spelling.copied())
                .chain(self.cache.prev_pointed.iter().copied())
                .chain(self.cache.pointed.iter().copied())
                .chain(self.index.meter_slots.iter().copied()),
        );
        look_at.sort_unstable();
        look_at.dedup();
        for &slot in &look_at {
            let slot = slot as usize;
            let sig = self.signature(slot);
            if let Some(old) = self.cache.sigs.get_mut(slot)
                && *old != sig
            {
                *old = sig;
                stale.extend(self.index.group_of.get(slot).map(|&g| g as usize));
            }
        }
        stale.sort_unstable();
        stale.dedup();
        for &g in &stale {
            let Some(key) = self.index.groups.get(g).map(|g| self.group_key(g)) else {
                continue;
            };
            if let Some(old) = self.cache.group_keys.get_mut(g) {
                *old = key;
            }
        }
        touched.clear();
        self.cache.touched = touched;
        self.cache.look_at = look_at;
        self.cache.stale = stale;
    }

    /// `(pressed, hovered)` for widget `n`.
    fn lit(&self, n: model::WidgetRef) -> (bool, bool) {
        (
            self.pressed.binary_search(&n).is_ok(),
            self.hovered.binary_search(&n).is_ok(),
        )
    }

    fn signature(&self, slot: usize) -> u64 {
        let index = self.index;
        let (Some(&n), Some(&raw), Some(&rel)) = (
            index.visible_order.get(slot),
            index.page_rects.get(slot),
            index.host_rel_rects.get(slot),
        ) else {
            return 0;
        };
        let Some(wd) = self.tree.widgets.get(n.0) else {
            return 0;
        };
        let (held, over) = self.lit(n);
        let lit = (held, over, self.arrows == Some(n));
        let hosted = index.hosts.get(slot).is_some_and(Option::is_some);
        let at = if hosted { rel } else { raw };
        let place = Place {
            hosted,
            at: [at.x, at.y].map(f64::to_bits),
            size: [raw.width, raw.height].map(f64::to_bits),
            draws: self.draws(n, raw),
        };
        widget_state_sig(self.tree, wd, self.bare, lit, place, self.at.3)
    }

    fn draws(&self, n: model::WidgetRef, raw: model::Rect) -> bool {
        let above = f64::from(self.source.background.above);
        plan::draws(self.tree, self.source, above, n, raw, self.bare)
    }

    /// Everything a group draws: which widgets, as which surfaces, in which
    /// state. The stable ids stand for the names read out to assistive tools.
    fn group_key(&self, group: &index::Group) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.cache.page_key.hash(&mut h);
        for &slot in &group.covers {
            let slot = slot as usize;
            (
                self.index.visible_order.get(slot),
                self.index.memo_ids.get(slot),
                self.cache.sigs.get(slot),
            )
                .hash(&mut h);
        }
        h.finish()
    }

    fn draw(&mut self, ui: &mut Ui, hovered_alpha: Option<model::WidgetRef>) -> El {
        let (scale, dpr, device, _) = self.at;
        let (tree, p, b) = (self.tree, self.source, &self.source.background);
        let (w, h) = (p.size.width * scale, p.shown_height() * scale);
        let tip = (hovered_alpha.and_then(|n| tree.widgets.get(n.0))).map(|w| w.tooltip.as_str());
        let id = hash_u64(("kontra-page-background", self.face, self.index.page.0));
        let key = hash_u64((
            (self.cache.page_key, self.index.any_alpha, tip),
            (b.color, b.image, b.offset_y, b.origin_y, b.above, b.frame),
        ));
        let background = ui.memo(id, key, |ui| {
            let layers = build_page_background(
                ui,
                self.face,
                tree,
                self.index.page,
                p,
                (w, h),
                self.pictures,
                (scale, dpr, device),
                self.index.any_alpha,
                hovered_alpha,
            );
            stack(layers).w(w).h(h)
        });
        let mut layers = vec![background];
        self.layers(ui, None, (w, h), &mut layers);
        clipped(layers, w, h)
    }

    /// The layers of the page (`None`) or of an unfolded region.
    fn layers(
        &mut self,
        ui: &mut Ui,
        host: Option<model::WidgetRef>,
        (w, h): (f64, f64),
        out: &mut Vec<El>,
    ) {
        let index = self.index;
        for &layer in index.layers.get(&host).into_iter().flatten() {
            match layer {
                index::Layer::Group(g) => {
                    let (Some(group), Some(&key)) = (
                        index.groups.get(g as usize),
                        self.cache.group_keys.get(g as usize),
                    ) else {
                        continue;
                    };
                    let id = hash_u64(("kontra-page-group", group.id));
                    // The group is as large as its host, which may grow alone.
                    let key = hash_u64((key, w.to_bits(), h.to_bits()));
                    out.push(ui.memo(id, key, |ui| {
                        let mut els = Vec::with_capacity(group.slots.len());
                        for &slot in &group.slots {
                            self.widget(ui, slot as usize, &mut els);
                        }
                        stack(els).w(w).h(h)
                    }));
                }
                index::Layer::Region(slot) => {
                    let slot = slot as usize;
                    out.extend(self.region(ui, slot, |page, ui, host, size, els| {
                        page.layers(ui, host, size, els);
                    }));
                }
            }
        }
    }

    /// The cached placement of `slot`, if it is of its present state.
    fn placed(&self, slot: usize) -> Option<index::CachedWidgetSlot> {
        let sig = self.cache.sigs.get(slot)?;
        (self.cache.slots.get(slot).copied().flatten()).filter(|c| c.state_sig == *sig)
    }

    /// A panel or scroll view around what `fill` puts in it.
    fn region(
        &mut self,
        ui: &mut Ui,
        slot: usize,
        fill: impl FnOnce(&mut Self, &mut Ui, Option<model::WidgetRef>, (f64, f64), &mut Vec<El>),
    ) -> Option<El> {
        let index = self.index;
        let n = index.visible_order.get(slot).copied()?;
        let raw = index.page_rects.get(slot).copied()?;
        if !self.draws(n, raw) {
            return None;
        }
        let (scale, dpr, ..) = self.at;
        let (x, y) = match (index.hosts.get(slot)?, index.host_rel_rects.get(slot)?) {
            (Some(_), rel) => (rel.x, rel.y),
            (None, _) => (raw.x, raw.y + f64::from(self.source.background.above)),
        };
        let (x, y) = (snap_device(x * scale, dpr), snap_device(y * scale, dpr));
        let (rw, rh) = (raw.width * scale, raw.height * scale);
        let content = index.contents.get(&n);
        let scrolls = content.is_some();
        let size = content.map_or((rw, rh), |c| (c.width * scale, c.height * scale));
        let mut children = Vec::new();
        fill(self, ui, Some(n), size, &mut children);
        let el = if scrolls {
            scroll_region(ui, self.face, self.tree, scale, n, (rw, rh), size, children)
        } else if children.is_empty() {
            return None;
        } else {
            clipped(children, rw, rh)
        };
        Some(place_at(el, x as f32, y as f32))
    }

    /// Draws the widget at `slot`, and the panel it opens when that is folded
    /// into the same group.
    fn widget(&mut self, ui: &mut Ui, slot: usize, out: &mut Vec<El>) {
        let (face, tree, index) = (self.face, self.tree, self.index);
        let (Some(&n), Some(&raw), Some(&memo_id), Some(&host), Some(&rel), Some(&sig)) = (
            index.visible_order.get(slot),
            index.page_rects.get(slot),
            index.memo_ids.get(slot),
            index.hosts.get(slot),
            index.host_rel_rects.get(slot),
            self.cache.sigs.get(slot),
        ) else {
            return;
        };
        let Some(wd) = tree.widgets.get(n.0) else {
            return;
        };
        let above = f64::from(self.source.background.above);
        let (source, bare, mode, lit) = (self.source, self.bare, self.mode, self.lit(n));
        let scale = self.at.0;
        let plan =
            move || plan::plan_widget_indexed(tree, source, above, n, raw, bare, scale, lit, mode);
        let (at, policy_key, rel) = (self.at, self.policy_key, host.map(|_| rel));
        let (el, placed) = if let Some(placed) = self.placed(slot) {
            if placed.hidden {
                return;
            }
            // Its state is the one last drawn: planned again only if MORF
            // dropped the memo.
            let pictures = &mut *self.pictures;
            let mut built = 0;
            let el = ui.memo(memo_id, placed.deps_key, |ui| {
                let Some(item) = plan() else {
                    return block(0., 0.);
                };
                let (inner, _, b) = render_widget_body_inner(
                    ui, tree, item, memo_id, rel, pictures, at, policy_key, mode,
                );
                built = b;
                inner
            });
            self.built += built;
            (el, placed)
        } else {
            let drawn = plan().map(|item| {
                render_widget_memo(
                    ui,
                    tree,
                    item,
                    memo_id,
                    rel,
                    self.pictures,
                    at,
                    policy_key,
                    mode,
                    sig,
                )
            });
            let (el, placed) = match drawn {
                Some((el, placed, built)) => {
                    self.built += built;
                    (Some(el), placed)
                }
                None => (None, index::CachedWidgetSlot::hidden(sig)),
            };
            if let Some(entry) = self.cache.slots.get_mut(slot) {
                *entry = Some(placed);
            }
            let Some(el) = el else {
                return;
            };
            (el, placed)
        };
        let el = wrap_widget_surface(
            ui,
            face,
            n,
            wd,
            placed.rect,
            scale,
            (placed.shift_x, placed.shift_y, placed.box_w, placed.box_h),
            el,
        );
        out.push(place_at(el, placed.place_x as f32, placed.place_y as f32));
        // An unfolded region has layers of its own, beside this group.
        if index.region_kinds.get(slot) == Some(&1) && !index.layers.contains_key(&Some(n)) {
            out.extend(self.region(ui, slot, |page, ui, host, _, els| {
                for &child in index.children.get(&host).into_iter().flatten() {
                    page.widget(ui, child as usize, els);
                }
            }));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_planned_page(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    plan: plan::Page<'_>,
    pictures: &mut Pictures,
    (scale, dpr, device, level): (f64, f64, f64, &[[Shown; 2]]),
    any_alpha: bool,
    hovered_alpha: Option<model::WidgetRef>,
    mode: plan::GeometryMode,
) -> (El, usize) {
    let p = plan.source;
    let mut built = 0;
    let (w, h) = (plan.size.width, plan.size.height);
    let layers = build_page_background(
        ui,
        face,
        tree,
        page,
        p,
        (w, h),
        pictures,
        (scale, dpr, device),
        any_alpha,
        hovered_alpha,
    );
    let mut groups = HashMap::from([(None, layers)]);
    let mut regions = Vec::new();
    let mut clip_panels = std::collections::HashSet::<model::WidgetRef>::new();
    let mut memo_seen = HashMap::<u64, u32>::new();
    let policy_key = text_policy_key(&tree.text_policy);

    for item in plan.widgets {
        let n = item.index;
        let wd = item.source;
        let memo_id = stable_memo_id(face, wd, &mut memo_seen);
        let host = {
            let mut at = wd.parent;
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
        let host_rel = host.map(|host_ref| tree.rect_in_ancestor(n, host_ref));
        let (el, slot, b) = render_widget_memo(
            ui,
            tree,
            item,
            memo_id,
            host_rel,
            pictures,
            (scale, dpr, device, level),
            policy_key,
            mode,
            0,
        );
        built += b;
        let el = wrap_widget_surface(
            ui,
            face,
            n,
            wd,
            slot.rect,
            scale,
            (slot.shift_x, slot.shift_y, slot.box_w, slot.box_h),
            el,
        );
        let group = groups.entry(host).or_default();
        group.push(place_at(el, slot.place_x as f32, slot.place_y as f32));
        let is_scroll = wd.viewport.is_some();
        // KSP / `.nckp` faces use `ZOrder::Global` where `ui_panel` never clips
        // children and children participate directly in global `draw_order` / `Z_LAYER`.
        let is_clip_panel = tree.z_order != model::ZOrder::Global
            && matches!(wd.kind, Kind::Panel)
            && slot.rect.width > 0.
            && slot.rect.height > 0.;
        if is_scroll || is_clip_panel {
            clip_panels.insert(n);
            regions.push((
                n,
                host,
                group.len(),
                [slot.x, slot.y, slot.rect.width, slot.rect.height],
                is_scroll,
            ));
            group.push(block(0., 0.));
        }
    }

    (
        finalize_page_regions(ui, face, tree, scale, (w, h), groups, regions),
        built,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_widget_memo(
    ui: &mut Ui,
    tree: &Interface,
    item: plan::Widget<'_>,
    memo_id: u64,
    host_rel: Option<model::Rect>,
    pictures: &mut Pictures,
    (scale, dpr, device, level): (f64, f64, f64, &[[Shown; 2]]),
    policy_key: TextPolicyKey,
    mode: plan::GeometryMode,
    state_sig: u64,
) -> (El, index::CachedWidgetSlot, usize) {
    render_widget_impl(
        ui,
        tree,
        item,
        memo_id,
        host_rel,
        pictures,
        (scale, dpr, device, level),
        policy_key,
        mode,
        state_sig,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_widget_body_inner(
    ui: &mut Ui,
    tree: &Interface,
    item: plan::Widget<'_>,
    memo_id: u64,
    host_rel: Option<model::Rect>,
    pictures: &mut Pictures,
    (scale, dpr, device, level): (f64, f64, f64, &[[Shown; 2]]),
    policy_key: TextPolicyKey,
    mode: plan::GeometryMode,
) -> (El, index::CachedWidgetSlot, usize) {
    render_widget_impl(
        ui,
        tree,
        item,
        memo_id,
        host_rel,
        pictures,
        (scale, dpr, device, level),
        policy_key,
        mode,
        0,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_widget_impl(
    ui: &mut Ui,
    tree: &Interface,
    item: plan::Widget<'_>,
    memo_id: u64,
    host_rel: Option<model::Rect>,
    pictures: &mut Pictures,
    (scale, dpr, device, level): (f64, f64, f64, &[[Shown; 2]]),
    policy_key: TextPolicyKey,
    mode: plan::GeometryMode,
    state_sig: u64,
    use_memo: bool,
) -> (El, index::CachedWidgetSlot, usize) {
    let mut built = 0usize;
    let (bare, r, wd, style, t, stock) = (
        item.bare,
        item.rect,
        item.source,
        item.style,
        item.position,
        item.stock,
    );
    let lit = widget_lit(wd, level);
    let stepped = |p: &plan::Picture| match lit {
        Some((_, (t, ..), r)) if p.meta.frames > 1 => {
            let peak_t = r.map_or(t, |(rt, ..)| t.max(rt));
            (peak_t * f64::from(p.meta.frames - 1)).round() as usize
        }
        _ => p.frame,
    };
    let pic_inset = item
        .picture
        .as_ref()
        .map_or([0.0f32, 0.0], |p| p.use_.inset);
    let pic_fit = item
        .picture
        .as_ref()
        .map_or(model::ImageFit::Fill, |p| tree.image_fit(wd, p.use_.asset));
    let hl_fit = item
        .highlight
        .as_ref()
        .map_or(model::ImageFit::Fill, |p| tree.image_fit(wd, p.use_.asset));
    // Pure single-frame `.svg` artwork (not 9-sliced, not alpha-hit, not
    // color-boosted) renders directly through MORF 2's GPU vector pipeline
    // so knobs, needles, rings, and logos stay crisp at any zoom/DPI/angle.
    let mut vector_picture: Option<(
        Arc<kontra_ui_pictures::VectorSvg>,
        f64,
        f64,
        f64,
        f64,
        model::Size,
    )> = None;
    let mut vector_pending = false;
    if let Some(p) = item.picture.as_ref()
        && is_svg_path(p.path)
        && p.meta.frames <= 1
        && p.meta.margins == model::Margins::default()
        && !has_alpha_hit(wd)
        && item.boost == 0
    {
        match pictures.vector_svg(p.use_.asset, p.path) {
            kontra_ui_pictures::VectorSvgState::Ready(vsvg) => {
                let (sx, sy, ox, oy) = vector_fit_transform(
                    (f64::from(vsvg.width), f64::from(vsvg.height)),
                    p.size,
                    pic_fit,
                );
                let uniform_safe = !vsvg.needs_uniform_scale
                    || (sx - sy).abs() <= 1e-3 * sx.abs().max(sy.abs()).max(1.0);
                if uniform_safe && sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0 {
                    vector_picture = Some((vsvg, ox, oy, sx, sy, p.size));
                }
            }
            kontra_ui_pictures::VectorSvgState::Pending => {
                vector_pending = true;
            }
            kontra_ui_pictures::VectorSvgState::Fallback => {}
        }
    }
    let picture = if vector_picture.is_some() || vector_pending {
        None
    } else {
        item.picture.as_ref().and_then(|p| {
            let target = sprite_target_size(p.path, p.meta, p.size, dpr, device);
            let img = pictures.frame_at_size_for(
                Some(memo_id),
                p.use_.asset,
                p.path,
                p.meta,
                stepped(p),
                device,
                target,
            )?;
            let img = if item.boost > 0 {
                pictures.boosted(&img, item.boost)
            } else {
                img
            };
            Some((img, p.meta, target))
        })
    };
    // Decode highlight overlays eagerly when they serve as alpha hit masks;
    // otherwise decode only when hovered/pressed.
    let highlight = item.highlight.as_ref().and_then(|p| {
        let need_alpha = matches!(p.use_.hit_shape, model::HitShape::Alpha { .. });
        if item.highlight_alpha <= 0.0 && !need_alpha {
            return None;
        }
        let target = svg_target_size(p.path, p.meta, p.size, dpr, device);
        let img = pictures.frame_at_size(p.use_.asset, p.path, p.meta, p.frame, device, target)?;
        (item.highlight_alpha > 0.0).then_some((
            img,
            p.meta,
            p.size,
            p.use_.inset,
            item.highlight_alpha,
        ))
    });
    let lit = lit.filter(|_| !item.picture.as_ref().is_some_and(|p| p.meta.frames > 1));
    let art = (picture.is_some() || vector_picture.is_some())
        .then(|| item.picture.as_ref().map(|p| p.size))
        .flatten();
    let handle = item.handle.as_ref().and_then(|p| {
        let target = svg_target_size(p.path, p.meta, p.size, dpr, device);
        Some((
            pictures.frame_at_size(p.use_.asset, p.path, p.meta, 0, device, target)?,
            p.meta,
            p.size,
        ))
    });
    let cursors: Vec<Option<xy::Cursor>> = match wd.kind {
        Kind::Xy { cursors, .. } if !bare => (0..cursors)
            .map(|i| {
                let u = wd
                    .images
                    .iter()
                    .find(|u| u.role == Role::Handle && u.part == i)?;
                let (path, meta) = image_asset(tree, u.asset)?;
                let size = meta.size?;
                let target = svg_target_size(
                    path,
                    meta,
                    model::Size {
                        width: size.width * scale,
                        height: size.height * scale,
                    },
                    dpr,
                    device,
                );
                let off = pictures.frame_at_size(u.asset, path, meta, 0, device, target);
                let on = pictures.frame_at_size(
                    u.asset,
                    path,
                    meta,
                    usize::from(meta.frames > 1),
                    device,
                    target,
                );
                Some((off.zip(on), (size.width, size.height)))
            })
            .collect(),
        _ => Vec::new(),
    };
    let field = matches!(wd.kind, Kind::Xy { .. })
        && item.picture.is_none()
        && (bare || !wd.hide.background);
    let look = item.look;
    // At HiDPI (`device > 1.0`), Classic Kontakt stock knobs render as crisp
    // native vectors instead of upscaling the blurry 1x `@stock/{base,cap,light}` PNGs.
    let stock_art = look
        .as_ref()
        .filter(|_| device <= 1.0)
        .and_then(|l| l.pictures(pictures, device));
    let button_art = resolve_button_art(look.as_ref(), bare, wd.hide.background, pictures, device);
    let stock_glyphs = resolve_stock_glyphs(
        look.as_ref(),
        wd,
        style,
        stock_art.is_some(),
        button_art.is_some(),
        pictures,
    );
    let words = item.words;
    let glyphs = match style.map(|s| &s.font) {
        Some(&model::Font::Bitmap(a)) if !words.is_empty() => tree
            .assets
            .get(a.0)
            .and_then(|asset| pictures.font(a, &asset.path)),
        _ => None,
    };
    let is_raldo_candidate = matches!(wd.kind, Kind::Label)
        && style
            .is_some_and(|s| s.font == model::Font::Stock(23) && s.align == model::Align::Center)
        && words.contains("  ")
        && !words.contains('\n');
    let outline = match style.map(|s| &s.font) {
        Some(&model::Font::File(a)) if !words.is_empty() => tree
            .assets
            .get(a.0)
            .and_then(|asset| pictures.outline_font(a, &asset.path)),
        Some(&model::Font::Stock(23)) if is_raldo_candidate => {
            pictures.outline_font(model::AssetRef(usize::MAX - 10), "@stock/raldo")
        }
        Some(&model::Font::Stock(id))
            if !words.is_empty()
                && pixel_atlas(id).is_none()
                && (device > 1.0 || stock_atlas(id).is_none()) =>
        {
            pictures.outline_font(model::AssetRef(usize::MAX - 13), "@stock/stock-face")
        }
        _ => None,
    };
    let stock_font = if tree.stock_skin == model::StockSkin::Classic
        && look.is_some()
        && (device > 1.0
            || style.is_some_and(
                |s| matches!(s.font, model::Font::Stock(id) if pixel_atlas(id).is_none()),
            )) {
        pictures.outline_font(model::AssetRef(usize::MAX - 13), "@stock/stock-face")
    } else {
        None
    };
    let words = if outline.is_some() && is_raldo_candidate {
        words.replace("  ", "   ")
    } else {
        words
    };
    let title_value = (!words.is_empty()).then(|| plan::field(tree, wd)).flatten();
    let browser = match &wd.kind {
        Kind::FileSelector {
            base_path,
            files: listed,
            column_width,
            tops,
        } => {
            let cols = files::columns(base_path.as_deref().unwrap_or(""), &wd.text, *listed);
            let lay = files::Layout::of(&cols, *column_width, (r.width / scale, r.height / scale));
            Some((cols, *listed, tops.clone(), lay))
        }
        _ => None,
    };
    let browse_key = browser.as_ref().map(|(cols, _, tops, _)| {
        (
            cols.iter()
                .map(|c| (Arc::as_ptr(&c.entries).cast::<()>() as usize, c.picked))
                .collect::<Vec<_>>(),
            tops.clone(),
        )
    });
    let wave_key = wd.waveform.as_ref().map(|v| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&v.peaks, &v.density, &v.frames).hash(&mut h);
        (h.finish(), v.frame, v.xray, v.alpha, wave::Look::of(wd))
    });
    let table_style = wd.table_style.unwrap_or(tree.table_style);

    let uvi_key = uvi_widget_key(wd);
    let (x, y) = if let Some(rel) = host_rel {
        match mode {
            plan::GeometryMode::Snapped => ((rel.x * scale).round(), (rel.y * scale).round()),
            plan::GeometryMode::Exact => (
                snap_device(rel.x * scale, dpr),
                snap_device(rel.y * scale, dpr),
            ),
        }
    } else if mode == plan::GeometryMode::Exact {
        (snap_device(r.x, dpr), snap_device(r.y, dpr))
    } else {
        (r.x, r.y)
    };
    let rotated_picture = if let (Some((img, _, _)), Some(a)) = (&picture, art)
        && wd.rotation.abs() > 1e-4
    {
        pictures.rotated(img, wd.rotation).map(|rot| {
            let [ix, iy] = pic_inset.map(|v| f64::from(v) * scale);
            let draw_w = a.width * (f64::from(rot.width) / f64::from(img.width.max(1)));
            let draw_h = a.height * (f64::from(rot.height) / f64::from(img.height.max(1)));
            let rx = ix + (a.width - draw_w) * 0.5;
            let ry = iy + (a.height - draw_h) * 0.5;
            (rot, rx, ry, draw_w, draw_h)
        })
    } else {
        None
    };
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (0.0_f64, 0.0_f64, r.width, r.height);
    if let Some((_, rx, ry, draw_w, draw_h)) = &rotated_picture {
        min_x = min_x.min(*rx);
        min_y = min_y.min(*ry);
        max_x = max_x.max(*rx + *draw_w);
        max_y = max_y.max(*ry + *draw_h);
    } else if let Some((_, _, _, _, _, a)) = &vector_picture
        && wd.rotation.abs() > 1e-4
    {
        let [ix, iy] = pic_inset.map(|v| f64::from(v) * scale);
        let (bx0, by0, bx1, by1) = shape::rotated_rect_bounds((a.width, a.height), wd.rotation);
        min_x = min_x.min(ix + bx0);
        min_y = min_y.min(iy + by0);
        max_x = max_x.max(ix + bx1);
        max_y = max_y.max(iy + by1);
    } else if picture.is_none()
        && vector_picture.is_none()
        && stock
        && matches!(wd.kind, Kind::Shape(model::Shape::Rect { .. }))
        && wd.rotation.abs() > 1e-4
    {
        let (bx0, by0, bx1, by1) = shape::rotated_rect_bounds((r.width, r.height), wd.rotation);
        min_x = min_x.min(bx0);
        min_y = min_y.min(by0);
        max_x = max_x.max(bx1);
        max_y = max_y.max(by1);
    }
    let pad_l = (-min_x).max(0.0);
    let pad_t = (-min_y).max(0.0);
    let place_x = if mode == plan::GeometryMode::Exact {
        snap_device(x - pad_l, dpr)
    } else {
        x - pad_l
    };
    let place_y = if mode == plan::GeometryMode::Exact {
        snap_device(y - pad_t, dpr)
    } else {
        y - pad_t
    };
    let shift_x = pad_l;
    let shift_y = pad_t;
    let box_w = (r.width + shift_x).max(max_x + shift_x);
    let box_h = (r.height + shift_y).max(max_y + shift_y);
    let kind_key = kind_key(wd);
    let deps = (
        (
            lit.map(|(o, (t, peak, over), r)| {
                (
                    o as u8,
                    t.to_bits(),
                    peak.to_bits(),
                    over,
                    r.map(|(rt, rp, ro)| (rt.to_bits(), rp.to_bits(), ro)),
                )
            }),
            uvi_key,
            kind_key,
        ),
        [r.width, r.height, scale, device].map(f64::to_bits),
        art.map(|a| [a.width, a.height].map(f64::to_bits)),
        (
            img_id(picture.as_ref().map(|(i, _, _)| i)),
            picture.as_ref().and_then(|(_, _, t)| *t),
            vector_picture.as_ref().map(|(v, ox, oy, sx, sy, a)| {
                (
                    v.content_hash,
                    [*ox, *oy, *sx, *sy, a.width, a.height].map(f64::to_bits),
                )
            }),
            img_id(rotated_picture.as_ref().map(|(i, ..)| i)),
            img_id(highlight.as_ref().map(|(i, ..)| i)),
            highlight.as_ref().map(|(_, _, s, inset, alpha)| {
                (
                    [s.width, s.height].map(f64::to_bits),
                    inset.map(f32::to_bits),
                    alpha.to_bits(),
                )
            }),
            img_id(handle.as_ref().map(|(i, ..)| i)),
            pic_inset.map(f32::to_bits),
        ),
        (
            (&words, &title_value),
            &look,
            (stock || handle.is_some()).then_some(t.to_bits()),
            match &wd.value {
                Some(model::Value::Reals(v)) => {
                    Some(v.iter().map(|v| v.to_bits()).collect::<Vec<_>>())
                }
                Some(model::Value::Integers(v)) => {
                    Some(v.iter().map(|&v| f64::from(v).to_bits()).collect())
                }
                _ => None,
            },
            (colors_key(&wd.colors), wd.meter_range),
            (
                wd.table_inner_edge.map(|e| (e.visible, e.color)),
                table_style_key(table_style),
            ),
            wd.hide.background,
            bare,
            (
                wd.waveform.as_ref().map(|v| (v.cursor_us, v.length_us)),
                wave_key,
            ),
        ),
        glyphs_id(glyphs.as_ref()),
        (
            outline.as_ref().map(Font::id),
            stock_font.as_ref().map(Font::id),
        ),
        stock_art.as_ref().map(|art| art.each_ref().map(|i| i.id())),
        (
            img_id(button_art.as_ref()),
            glyphs_id(stock_glyphs.as_ref()),
        ),
        (
            wd.text_y,
            wd.text_min_scale.map(f32::to_bits),
            wd.value_y,
            wd.menu_arrow,
            item.text_shift,
            wd.active_index,
            browse_key,
            cursors
                .iter()
                .map(|c| {
                    c.as_ref()
                        .map(|(art, _)| art.as_ref().map(|(a, b)| (a.id(), b.id())))
                })
                .collect::<Vec<_>>(),
        ),
        (
            item.style_ref,
            policy_key,
            tree.stock_skin,
            style.map(|s| {
                let font = match &s.font {
                    model::Font::Default => (0u8, 0i64, None),
                    model::Font::Stock(id) => (1, i64::from(*id), None),
                    model::Font::Named(name) => (2, 0, Some(name.as_str())),
                    model::Font::Bitmap(a) => (3, a.0 as i64, None),
                    model::Font::File(a) => (4, a.0 as i64, None),
                };
                (
                    font,
                    s.color,
                    s.align as u8,
                    s.size.map(f32::to_bits),
                    s.weight.map(f32::to_bits),
                    s.inset.map(|i| i.map(f32::to_bits)),
                )
            }),
        ),
        (
            wd.rotation.to_bits(),
            pic_fit,
            hl_fit,
            [shift_x, shift_y, box_w, box_h].map(f64::to_bits),
        ),
    );
    let deps_key = hash_u64(deps);
    let mut build_body = |ui: &mut Ui| {
        built += 1;
        BUILT.fetch_add(1, Ordering::Relaxed);
        let (w, h) = (r.width, r.height);
        let mut parts = Vec::new();
        if let Some((vsvg, ox, oy, sx, sy, a)) = &vector_picture {
            let [ix, iy] = pic_inset.map(|v| f64::from(v) * scale);
            let rot_deg = wd.rotation;
            let has_rot = rot_deg.abs() > 1e-4;
            let (cw, ch) = if has_rot {
                (box_w, box_h)
            } else {
                (a.width, a.height)
            };
            let tx = if has_rot { ix + *ox + shift_x } else { *ox };
            let ty = if has_rot { iy + *oy + shift_y } else { *oy };
            let cx = ix + a.width * 0.5 + shift_x;
            let cy = iy + a.height * 0.5 + shift_y;
            let key = CanvasKey::new(0x5653_5647_0001_u64)
                .u64(vsvg.content_hash)
                .of(&[*sx, *sy, tx, ty, cw, ch, rot_deg, cx, cy].map(f64::to_bits))
                .finish();
            let vsvg_ref = Arc::clone(vsvg);
            let (sxf, syf, txf, tyf) = (*sx as f32, *sy as f32, tx as f32, ty as f32);
            let (cxf, cyf, rad) = (cx as f32, cy as f32, (rot_deg as f32).to_radians());
            let vec_el = canvas_keyed(key, move |_| {
                vsvg_ref
                    .draws
                    .iter()
                    .map(|d| {
                        let d = d.transform(sxf, syf, txf, tyf);
                        if has_rot {
                            d.rotate_around(cxf, cyf, rad)
                        } else {
                            d
                        }
                    })
                    .collect()
            })
            .w(cw)
            .h(ch);
            if has_rot {
                parts.push(vec_el);
            } else {
                let pic = place_at(vec_el, ix as f32, iy as f32);
                parts.push(if ix > 0. || iy > 0. || pic_fit == model::ImageFit::Cover {
                    clipped(vec![pic], w, h)
                } else {
                    pic
                });
            }
        } else if let Some((rot, rx, ry, draw_w, draw_h)) = &rotated_picture {
            parts.push(
                stack([place_at(
                    image(rot, *draw_w, *draw_h),
                    snap_device(*rx + shift_x, dpr) as f32,
                    snap_device(*ry + shift_y, dpr) as f32,
                )])
                .w(box_w)
                .h(box_h),
            );
        } else if let (Some((img, meta, target)), Some(a)) = (&picture, art) {
            let [ix, iy] = pic_inset.map(|v| snap_device(f64::from(v) * scale, dpr));
            // When a small non-9-sliced sprite was resampled directly to exact
            // physical pixels `(tw, th)`, draw it at `(tw / dpr, th / dpr)` so
            // GPU sampling stays 1:1 texel-to-pixel with zero second bilinear pass.
            let draw_size = match target {
                Some((tw, th))
                    if meta.margins == model::Margins::default()
                        && img.width == *tw
                        && img.height == *th =>
                {
                    (f64::from(*tw) / dpr, f64::from(*th) / dpr)
                }
                _ => (a.width, a.height),
            };
            let pic = place_at(
                sliced(pictures, img, meta, draw_size, scale, pic_fit),
                ix as f32,
                iy as f32,
            );
            parts.push(if ix > 0. || iy > 0. || pic_fit == model::ImageFit::Cover {
                clipped(vec![pic], w, h)
            } else {
                pic
            });
        } else if let Some(face) = stock::label_face(tree, wd, (w, h, scale)) {
            parts.push(face);
        } else if stock {
            parts.push(stock::face(wd, t, (w, h), bare, (shift_x, shift_y)));
        }
        if let Some((img, meta, size, inset, alpha)) = &highlight {
            let [ix, iy] = inset.map(|v| snap_device(f64::from(v) * scale, dpr));
            let hl = sliced(
                pictures,
                img,
                meta,
                (size.width, size.height),
                scale,
                hl_fit,
            );
            let hl = if (*alpha - 1.0).abs() > 1e-4 {
                hl.opacity(alpha.clamp(0.0, 1.0))
            } else {
                hl
            };
            parts.push(place_at(hl, ix as f32, iy as f32));
        }
        if matches!(wd.kind, Kind::Table { .. }) {
            parts.push(stock::table(
                wd,
                (w, h),
                bare,
                picture.is_some() || vector_picture.is_some(),
                table_style,
            ));
        }
        if let (Some((img, meta, a)), Kind::Slider { orientation, .. }) = (&handle, &wd.kind) {
            let (x, y) = match orientation {
                model::Orientation::Vertical => ((w - a.width) * 0.5, (1. - t) * (h - a.height)),
                model::Orientation::Horizontal => (t * (w - a.width), (h - a.height) * 0.5),
            };
            parts.push(place_at(
                sliced(
                    pictures,
                    img,
                    meta,
                    (a.width, a.height),
                    scale,
                    model::ImageFit::Fill,
                ),
                snap_device(x, dpr) as f32,
                snap_device(y, dpr) as f32,
            ));
        }
        let text_layer = if let Some((title, value)) = &title_value {
            Some(field_el(
                (title, value),
                style,
                wd,
                (w, h),
                (scale, device),
                (glyphs.as_ref(), outline.as_ref()),
                &tree.text_policy,
            ))
        } else if let Some(glyphs) = &glyphs {
            Some(bitmap_words(&words, style, wd, (w, h), scale, glyphs))
        } else if !words.is_empty() {
            let insets = plan::text_insets(style, wd, (h, 1.), &tree.text_policy);
            let use_hidpi_stock_vector = device > 1.0
                && outline.is_some()
                && style.is_some_and(
                    |s| matches!(s.font, model::Font::Stock(id) if pixel_atlas(id).is_none()),
                );
            let atlas_label = if !use_hidpi_stock_vector
                && let (Some(glyphs), Some(style)) = (&stock_glyphs, style)
                && matches!(wd.kind, Kind::Label | Kind::TextEdit)
                && style.inset.is_none()
                && [insets.0, insets.1]
                    .into_iter()
                    .all(|i| i >= 0. && i.fract() == 0.)
                && !words.contains('\n')
                && words
                    .chars()
                    .all(|c| c == '?' || kontra_ui_pictures::glyph(c) != usize::from(b'?'))
                && matches!(style.font, model::Font::Stock(id) if stock_atlas(id).is_some())
                && plan::label_fits(
                    &words,
                    glyphs,
                    w,
                    scale,
                    (insets.0 * scale, insets.1 * scale),
                    atlas_space(&style.font, glyphs),
                ) {
                stock::label(
                    &words,
                    style,
                    atlas_top(&style.font, wd.text_y),
                    (w, h, scale, device),
                    insets,
                    (glyphs, atlas_space(&style.font, glyphs)),
                )
            } else {
                None
            };
            atlas_label.or_else(|| {
                Some(words_el(
                    &words,
                    style,
                    wd,
                    (w, h),
                    (scale, device),
                    outline.as_ref(),
                    &tree.text_policy,
                ))
            })
        } else {
            None
        };
        if let Some(el) = text_layer {
            parts.push(if item.text_shift {
                stack([place_at(el, scale as f32, scale as f32)])
                    .w(w)
                    .h(h)
                    .clip()
            } else {
                el
            });
        }
        if let Some((cols, listed, tops, lay)) = &browser {
            parts.push(files::draw(
                cols,
                *listed,
                tops,
                *lay,
                &wd.colors,
                (w / scale, h / scale, scale),
            ));
        }
        if matches!(wd.kind, Kind::Xy { .. }) {
            let art = |i: u32| cursors.get(i as usize).cloned().flatten();
            parts.push(xy::draw(wd, (w / scale, h / scale, scale), field, &art));
        }
        let has_wave_peaks = wd
            .waveform
            .as_ref()
            .is_some_and(|v| !v.peaks.is_empty() || !v.frames.is_empty());
        if let Some(v) = wd.waveform.as_ref() {
            let wl = wave::Look::of(wd);
            let px = |v: f64| (v / scale * device).round() as usize;
            let (pw, ph) = (px(w), px(h));
            let raster_key = hash_u64((wave_key, pw, ph, device.to_bits()));
            let cached_img = {
                let slot = ui.local::<WaveCache>(format!("kontra-wave-{memo_id:x}"));
                if slot.key != raster_key {
                    slot.key = raster_key;
                    slot.img = wave::raster(v, wl, (pw, ph, device));
                }
                slot.img.clone()
            };
            let pic = cached_img.map_or_else(|| stack(Vec::<El>::new()), |img| image(&img, w, h));
            parts.push(pic);
            if matches!(wd.kind, Kind::Waveform) {
                let uvi_cursor = wd
                    .wave_view_request
                    .as_ref()
                    .and_then(|req| req.colors.playback_cursor);
                parts.extend(wave::cursor(v, &wd.colors, uvi_cursor, (w, h, scale)));
            }
        }
        if let Some(req) = wd.wave_view_request.as_ref() {
            parts.extend(wave::uvi_overlay(
                req,
                wd.colors.background,
                has_wave_peaks,
                (w, h, scale),
            ));
        }
        if let Some((o, left_lit, right_lit)) = lit {
            let minimal_meter = tree.stock_skin == model::StockSkin::Minimal;
            if let Some(right_lit) = right_lit {
                let gap = scale.max(1.0);
                match o {
                    model::Orientation::Vertical => {
                        let half = ((w - gap) * 0.5).max(1.0);
                        parts.push(meter(
                            &wd.colors,
                            o,
                            left_lit,
                            wd.meter_range,
                            (half, h, scale),
                            minimal_meter,
                        ));
                        parts.push(place_at(
                            meter(
                                &wd.colors,
                                o,
                                right_lit,
                                wd.meter_range,
                                (half, h, scale),
                                minimal_meter,
                            ),
                            (half + gap) as f32,
                            0.0,
                        ));
                    }
                    model::Orientation::Horizontal => {
                        let half = ((h - gap) * 0.5).max(1.0);
                        parts.push(meter(
                            &wd.colors,
                            o,
                            left_lit,
                            wd.meter_range,
                            (w, half, scale),
                            minimal_meter,
                        ));
                        parts.push(place_at(
                            meter(
                                &wd.colors,
                                o,
                                right_lit,
                                wd.meter_range,
                                (w, half, scale),
                                minimal_meter,
                            ),
                            0.0,
                            (half + gap) as f32,
                        ));
                    }
                }
            } else {
                parts.push(meter(
                    &wd.colors,
                    o,
                    left_lit,
                    wd.meter_range,
                    (w, h, scale),
                    minimal_meter,
                ));
            }
        }
        let (out_w, out_h) = look.as_ref().map_or((box_w, box_h), |look| {
            let look_font = stock_font.as_ref().or(outline.as_ref());
            parts.extend(look.draw(
                pictures,
                wd,
                style,
                (w, h, scale, device),
                bare,
                (stock_art.as_ref(), button_art.as_ref()),
                stock_glyphs.as_ref(),
                look_font,
                &tree.text_policy,
            ));
            look.size(w, h, scale)
        });
        stack(parts).w(out_w).h(out_h)
    };
    let el = if use_memo {
        ui.memo(memo_id, deps_key, build_body)
    } else {
        build_body(ui)
    };
    let slot = index::CachedWidgetSlot {
        state_sig,
        deps_key,
        hidden: false,
        rect: r,
        x,
        y,
        place_x,
        place_y,
        shift_x,
        shift_y,
        box_w,
        box_h,
    };
    (el, slot, built)
}

fn hash_u64(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn stable_memo_id(face: usize, wd: &model::Widget, seen: &mut HashMap<u64, u32>) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&wd.kind).hash(&mut h);
    if let Some(id) = wd.source_id {
        (0u8, id, &wd.name).hash(&mut h);
    } else if !wd.name.is_empty() {
        (1u8, &wd.name).hash(&mut h);
    } else {
        (
            2u8,
            wd.parent.map(|p| p.0),
            &wd.text,
            wd.images.first().map(|i| i.asset.0),
        )
            .hash(&mut h);
    }
    let key = h.finish();
    let occ = seen.entry(key).or_insert(0);
    let n = *occ;
    *occ += 1;
    hash_u64((0x4B4F_4E54_5241_0001u64, face, key, n))
}

fn lit(s: Shown, inverted: bool) -> (f64, f64, bool) {
    let step = |x: f64| (x * 100.).round() / 100.;
    if inverted {
        (step(s.low), step(s.trough), s.over)
    } else {
        (step(s.level), step(s.peak), s.over)
    }
}

pub(crate) fn ranged(t: f64, range: Option<[i32; 2]>) -> f64 {
    match range {
        Some([min, max]) if min != max => {
            (t * 1e6 - f64::from(min)) / (f64::from(max) - f64::from(min))
        }
        _ => t,
    }
}

fn meter(
    c: &model::Colors,
    o: model::Orientation,
    (t, peak, over): (f64, f64, bool),
    range: Option<[i32; 2]>,
    (w, h, s): (f64, f64, f64),
    minimal: bool,
) -> El {
    let vertical = matches!(o, model::Orientation::Vertical);
    let off = c.off.map_or_else(
        || {
            if minimal {
                color(model::Rgba::rgb(0x16_1616))
            } else {
                srgb(0.1, 0.1, 0.1)
            }
        },
        color,
    );
    let stripe = color(c.background.unwrap_or(model::Rgba::rgb(if minimal {
        0x26_2626
    } else {
        METER_STRIPE
    })));
    let on = c.on.or(c.bar).map_or_else(
        || {
            if minimal {
                color(model::Rgba::rgb(0xAD_ADAD))
            } else {
                srgb(0.45, 0.8, 0.45)
            }
        },
        color,
    );
    let shown = ranged(t, range);
    let light = if over || shown > 1. {
        color(c.overload.unwrap_or(model::Rgba::rgb(if minimal {
            0xD4_9B54
        } else {
            0xFF_0000
        })))
    } else {
        off
    };
    let long = if vertical { h } else { w } / s;
    let bar = (long - METER_LIGHT).max(0.);
    let lit = (bar * shown.clamp(0., 1.)).round();
    let mut runs = Vec::new();
    let (lit_from, unlit) = if vertical {
        runs.push((0., METER_LIGHT.min(long), light));
        (long - lit, (METER_LIGHT.min(long), long - lit))
    } else {
        runs.push((bar, long, light));
        (0., (lit, bar))
    };
    runs.push((lit_from, lit_from + lit, on));
    let mut at = unlit.0;
    while at < unlit.1 {
        let ink = if at as i64 % 2 == 1 { stripe } else { off };
        runs.push((at, (at + 1.).min(unlit.1), ink));
        at += 1.;
    }
    if let Some(ink) = c.peak.filter(|_| peak > 0.) {
        let p = (bar * ranged(peak, range).clamp(0., 1.)).round();
        let line = if vertical { long - p } else { p - 1. }.clamp(0., (long - 1.).max(0.));
        runs.push((line, line + 1., color(ink)));
    }
    let px = |v: f64| (v * s).round();
    let parts: Vec<El> = runs
        .into_iter()
        .filter(|&(a, b, _)| b > a)
        .map(|(a, b, ink)| {
            let el = morf_kit::plate(ink, []).radius(0.);
            if vertical {
                place_at(el.w(w).h(px(b) - px(a)), 0.0, px(a) as f32)
            } else {
                place_at(el.w(px(b) - px(a)).h(h), px(a) as f32, 0.0)
            }
        })
        .collect();
    stack(parts).w(w).h(h)
}

/// The header of the Kontakt versions before the 68-row one, whose pictures
/// are as tall as their page and it.
const OLD_HEADER: u32 = 44;

/// The rows of a picture the header covers: `top`, or the old header's for a
/// picture drawn for that, which would end 24 rows short of its page. Both
/// less the rows the page shows `above` its y 0.
fn header_rows((top, above): (u32, u32), (tall, frames): (f64, u32), page: f64) -> u32 {
    if frames <= 1 && page > 0. && tall == page + f64::from(OLD_HEADER) {
        top.min(OLD_HEADER.saturating_sub(above))
    } else {
        top
    }
}

fn wallpaper(
    (frame, origin, offset): (u32, u32, i32),
    tall: f64,
    frames: u32,
) -> Vec<(usize, f64)> {
    let row = f64::from(frame) * tall + f64::from(origin) + f64::from(offset);
    let first = if tall > 0. && row > 0. {
        (row / tall).floor() as usize
    } else {
        0
    };
    (first..first + 2)
        .filter(|&n| n == first || n < frames as usize)
        .map(|n| (n, n as f64 * tall - row))
        .collect()
}

pub fn readout(w: &model::Widget) -> String {
    if w.hide.value {
        return String::new();
    }
    if let Some(t) = &w.value_text {
        return t.clone();
    }
    match &w.kind {
        Kind::ValueEdit { display, .. } if display.ratio == 0. => {
            kontra_design::note_name(w.number().clamp(0., 127.) as u8)
        }
        Kind::Knob { range, display, .. } | Kind::ValueEdit { range, display, .. } => {
            let integer = matches!(w.value, Some(model::Value::Integer(_)))
                || range.step.is_some_and(|s| s >= 1.0 && s.fract() == 0.0);
            display.format_value(w.number(), integer)
        }
        _ => String::new(),
    }
}

pub(crate) fn knob_name(w: &model::Widget) -> String {
    if w.hide.title {
        return String::new();
    }
    if w.text.is_empty() {
        w.name.trim_start_matches(['$', '~']).to_owned()
    } else {
        w.text.clone()
    }
}

fn pixel_atlas(id: i32) -> Option<(usize, &'static str)> {
    matches!(id, 0 | 2 | 3 | 4 | 6 | 8 | 9 | 10 | 11 | 15 | 26)
        .then_some((usize::MAX - 3, "@stock/font"))
}

fn stock_atlas(id: i32) -> Option<(usize, &'static str)> {
    match id {
        1 => Some((usize::MAX - 11, "@stock/face11")),
        13 => Some((usize::MAX - 12, "@stock/face10")),
        _ => pixel_atlas(id),
    }
}

fn atlas_space(font: &model::Font, glyphs: &kontra_ui_pictures::Glyphs) -> u32 {
    match font {
        model::Font::Stock(id) if pixel_atlas(*id).is_some() => 3,
        _ => glyphs.get(usize::from(b' ')).map_or(3, |g| g.width),
    }
}

fn atlas_top(font: &model::Font, text_y: Option<i32>) -> Option<i32> {
    match font {
        model::Font::Stock(id) if pixel_atlas(*id).is_some() => text_y,
        _ => Some(text_y.unwrap_or(0) + 2),
    }
}

fn image_asset(tree: &Interface, a: model::AssetRef) -> Option<(&str, model::ImageMeta)> {
    let asset = tree.assets.get(a.0)?;
    match asset.kind {
        model::AssetKind::Image(m) => Some((asset.path.as_str(), m)),
        _ => None,
    }
}

/// Character index under `x` for widget `w`'s one-line words.
pub fn char_at(
    ui: &Ui,
    tree: &Interface,
    w: &model::Widget,
    (width, height, scale): (f64, f64, f64),
    x: f64,
) -> usize {
    let style = w.style.and_then(|s| tree.styles.get(s.0));
    let words = w.text.as_str();
    let geometry = plan::text(words, style, w, (height, scale, 1.), &tree.text_policy);
    let carets = carets(ui.default_font(), words, geometry.size);
    let wide = carets.last().map_or(0., |c| c.1);
    let room = (width - geometry.inset.0 - geometry.inset.1).max(0.);
    let left = geometry.inset.0
        + match geometry.align {
            model::Align::Left => 0.,
            model::Align::Center => (room - wide) / 2.,
            model::Align::Right => room - wide,
        };
    let byte = carets
        .iter()
        .filter(|c| c.1 <= x - left && c.0 < words.len())
        .map(|c| c.0)
        .max()
        .unwrap_or(0);
    words.get(..byte).map_or(0, |s| s.chars().count())
}

#[inline]
fn snap_device(v: f64, dpr: f64) -> f64 {
    (v * dpr).round() / dpr
}

/// True Kontakt ppem sizes for `stock-face.ttf` (`Pragmatica MediumTT`) so
/// native HiDPI vector text matches Kontakt's `hdmx` widths without colliding
/// or unevenly stepping down compared to wider fallback fonts.
fn stock_face_ppem(id: i32) -> Option<f32> {
    match id {
        1 | 5 | 7 | 19 | 20 => Some(11.0),
        16 | 17 | 21 => Some(10.5),
        12 | 13 | 14 | 18 | 22 | 23 | 24 | 25 => Some(10.0),
        _ => None,
    }
}

/// The style words are drawn in, its size as `font` draws it, and the font's em
/// for the policy.
fn drawn_style(
    words: &str,
    style: Option<&model::TextStyle>,
    w: &model::Widget,
    font: Option<&Font>,
    policy: &model::TextPolicy,
) -> (Option<model::TextStyle>, f64) {
    let em = if policy.line_pitch == model::LinePitch::FontLineHeight {
        font.map_or(1., kontra_ui_pictures::em_per_height)
    } else {
        1.
    };
    let is_raldo_label = font.is_some()
        && style
            .is_some_and(|s| s.font == model::Font::Stock(23) && s.align == model::Align::Center)
        && matches!(w.kind, Kind::Label)
        && words.contains("   ")
        && !words.contains('\n');
    let native_style = style.cloned().map(|mut style| {
        if is_raldo_label {
            style.size = Some(12.);
        } else if font.is_some()
            && let model::Font::Stock(id) = style.font
            && let Some(ppem) = stock_face_ppem(id)
        {
            style.size = Some(ppem);
        }
        style.size = style.size.map(|s| s * em as f32);
        style
    });
    (native_style, em)
}

fn words_el(
    words: &str,
    style: Option<&model::TextStyle>,
    w: &model::Widget,
    (width, height): (f64, f64),
    (scale, device): (f64, f64),
    font: Option<&Font>,
    policy: &model::TextPolicy,
) -> El {
    let (native_style, em) = drawn_style(words, style, w, font, policy);
    let wght = style.filter(|_| font.is_none()).and_then(|s| s.weight);
    let geometry = plan::text(words, native_style.as_ref(), w, (height, scale, em), policy);
    let (size, line, top, inset) = (geometry.size, geometry.line, geometry.top, geometry.inset);
    let px = if scale > 0. { device / scale } else { 1. };
    let grown = |size: f64| (size * px).max(TEXT_FLOOR) / px;
    let ink = geometry.color.map_or(srgb(1., 1., 1.), color);
    let justify = justify_for(geometry.align);
    let room = (width - inset.0 - inset.1).max(0.);
    let face = font.or(NOTO_FACE.as_ref());
    let styled_text_axes = |s: &str, sz: f64, wdth: Option<f32>| {
        let el = kontra_design::with_kit(|kit| {
            morf_kit::ink_text(
                kit,
                s.to_owned(),
                morf_kit::Type::Caption,
                morf_kit::Face::Body,
                ink,
            )
        })
        .text_size(sz);
        let weight = wght.unwrap_or(400.0);
        let el = match wdth {
            Some(d) => el.axes(&[("wght", weight), ("wdth", d)]),
            None => el.axes(&[("wght", weight)]),
        };
        match face {
            Some(font) => el.font(font.morf()),
            None => el,
        }
    };
    let styled_text = |s: &str, sz: f64| styled_text_axes(s, sz, None);
    if geometry.multiline {
        let lines: Vec<El> = words
            .split('\n')
            .enumerate()
            .map(|(n, line_words)| {
                place_at(
                    row([styled_text(line_words.trim_end_matches('\r'), size)])
                        .align(Align::Center)
                        .justify(justify)
                        .w(room)
                        .h(line),
                    inset.0 as f32,
                    (top + n as f64 * line) as f32,
                )
            })
            .collect();
        return clipped(lines, width, height);
    }
    let squash_min = w
        .text_min_scale
        .filter(|s| s.is_finite() && *s > 0.0 && *s < 1.0)
        .or(match policy.fit {
            model::TextFit::Squash { min_scale } => Some(min_scale),
            _ => None,
        });
    if let Some(min_scale) = squash_min
        && let Some((f, sx)) = face
            .and_then(|f| Some((f, room / kontra_ui_pictures::line_width(f, words, size)?)))
            .filter(|&(_, sx)| sx < 1.0)
    {
        let clamped_sx = sx.max(f64::from(min_scale));
        let condensed = kontra_ui_pictures::has_width_axis(f);
        let (inner, baseline_dy) = if condensed {
            let wdth = (clamped_sx * 100.0).clamp(50.0, 100.0) as f32;
            (
                styled_text_axes(words, size, Some(wdth)).lines(1).min_w(0.),
                0.0,
            )
        } else {
            let eff = (size * clamped_sx).max(TEXT_FLOOR);
            (
                styled_text(words, eff).lines(1).min_w(0.),
                (size - eff) * 0.2,
            )
        };
        let el = place_at(
            row([inner])
                .align(Align::Center)
                .justify(justify)
                .w(room)
                .h(line),
            inset.0 as f32,
            (top + baseline_dy) as f32,
        );
        return clipped(vec![el], width, height);
    }
    // For non-variable Kontakt stock-face labels (e.g. narrow centered knob labels
    // like Analog Strings "volume" or tight labels beside adjacent knobs) that exceed
    // their room, continuously scale to exact fit instead of coarse stepping.
    if squash_min.is_none()
        && matches!(w.kind, Kind::Label)
        && let Some(f) = face.filter(|f| !kontra_ui_pictures::has_width_axis(f))
        && room > 0.0
        && let Some(line_w) = kontra_ui_pictures::line_width(f, words, size)
        && line_w > room
    {
        let eff = (size * (room / line_w).clamp(0.72, 1.0)).max(TEXT_FLOOR);
        let baseline_dy = (size - eff) * 0.2;
        let el = place_at(
            row([styled_text(words, eff).lines(1).min_w(0.)])
                .align(Align::Center)
                .justify(justify)
                .w(room)
                .h(line),
            inset.0 as f32,
            (top + baseline_dy) as f32,
        );
        return clipped(vec![el], width, height);
    }
    let (inner, line_h) = if matches!(policy.fit, model::TextFit::Clip) {
        (styled_text(words, size).lines(1).min_w(0.), line)
    } else {
        let small = size * px < TEXT_FLOOR;
        // OpenType fonts like Noto Sans report line height ~1.36*size; ensure
        // `fits()` has enough vertical headroom so it only steps down for
        // horizontal overflow, never rejecting `1.0x` on font ascent+descent.
        let line_h = if small {
            line.max(grown(size) * 1.4)
        } else {
            line.max(size * 1.4)
        };
        let mut steps = Vec::new();
        if small {
            steps.extend([1., 0.9, 0.8].map(|k| styled_text(words, grown(size * k))));
        }
        steps.extend([
            styled_text(words, size),
            styled_text(words, size * 0.9),
            styled_text(words, size * 0.8),
        ]);
        if face.is_some_and(kontra_ui_pictures::has_width_axis) {
            steps.extend([
                styled_text_axes(words, size * 0.85, Some(78.0)),
                styled_text_axes(words, size * 0.75, Some(70.0)),
            ]);
        }
        steps.push(styled_text(words, size * 0.75).lines(1).min_w(0.));
        // Do NOT force `.h(line_h)` on `fits(steps)`: `fits` lays out its chosen
        // child at `y = 0` inside itself, so expanding `fits` to `line_h` defeats
        // `row.align(Align::Center)` and pins tall/tight UVI NumBox text to the top.
        (fits(steps), line_h)
    };
    let top_y = if top > 0. {
        top - (line_h - line) / 2.
    } else {
        top
    };
    let el = place_at(
        row([inner])
            .align(Align::Center)
            .justify(justify)
            .w(room)
            .h(line_h),
        inset.0 as f32,
        top_y as f32,
    );
    clipped(vec![el], width, height)
}

/// A pictured value edit's words: the title from the left, the value at the
/// right. The value takes the room it needs first, as it is what the box is for.
fn field_el(
    (title, value): (&str, &str),
    style: Option<&model::TextStyle>,
    w: &model::Widget,
    (width, height): (f64, f64),
    (scale, device): (f64, f64),
    (glyphs, font): (Option<&kontra_ui_pictures::Glyphs>, Option<&Font>),
    policy: &model::TextPolicy,
) -> El {
    // Unstyled words are white, as `words_el` draws them.
    let base = style.cloned().unwrap_or_else(|| model::TextStyle {
        color: model::Rgba::rgb(0xff_ffff),
        ..model::TextStyle::default()
    });
    let part = |words: &str, align, text_y, width: f64| {
        let style = model::TextStyle {
            align,
            ..base.clone()
        };
        let w = model::Widget {
            text_y,
            ..w.clone()
        };
        let (size, style) = ((width, height), Some(&style));
        match glyphs {
            Some(glyphs) => bitmap_words(words, style, &w, size, scale, glyphs),
            None => words_el(words, style, &w, size, (scale, device), font, policy),
        }
    };
    let taken = match glyphs {
        Some(glyphs) => value
            .chars()
            .filter_map(|c| glyphs.get(kontra_ui_pictures::glyph(c)))
            .map(|g| f64::from(g.width) * scale)
            .sum(),
        None => {
            let (style, em) = drawn_style(value, style, w, font, policy);
            let size = plan::text(value, style.as_ref(), w, (height, scale, em), policy).size;
            font.or(NOTO_FACE.as_ref())
                .and_then(|f| kontra_ui_pictures::line_width(f, value, size))
                .unwrap_or(width / 2.)
        }
    };
    // The arrows a hover shows stand right of the value, not over it.
    let arrows = matches!(w.kind, Kind::ValueEdit { arrows: true, .. });
    let value_room = (width - if arrows { 13. * scale } else { 0. }).max(0.);
    let title_room = (value_room - taken - 2. * scale).max(0.);
    stack([
        part(title, model::Align::Left, w.text_y, title_room),
        part(
            value,
            model::Align::Right,
            w.value_y.or(w.text_y),
            value_room,
        ),
    ])
    .w(width)
    .h(height)
}

fn sliced(
    pictures: &mut Pictures,
    img: &Arc<kontra_ui_pictures::Image>,
    meta: &model::ImageMeta,
    (w, h): (f64, f64),
    scale: f64,
    fit: model::ImageFit,
) -> El {
    match plan::slices(meta, (img.width, img.height), (w, h), scale) {
        plan::Slices::Whole => image_with_fit(img, w, h, fit),
        plan::Slices::Pieces(slices) => {
            let pieces: Vec<El> = slices
                .into_iter()
                .filter_map(|slice| {
                    let [sx, sy, sw, sh] = slice.source;
                    let [x, y, width, height] = slice.destination;
                    Some(place_at(
                        image(&pictures.cropped(img, (sx, sy), (sw, sh))?, width, height),
                        x as f32,
                        y as f32,
                    ))
                })
                .collect();
            stack(pieces).w(w).h(h)
        }
    }
}

fn bitmap_words(
    words: &str,
    style: Option<&model::TextStyle>,
    w: &model::Widget,
    (width, height): (f64, f64),
    scale: f64,
    glyphs: &kontra_ui_pictures::Glyphs,
) -> El {
    let line = glyphs.first().map_or(0., |g| f64::from(g.height) * scale);
    let placements = plan::glyphs(words, style, w, (width, height), (scale, line), |n| {
        glyphs.get(n).map(|g| g.width)
    });
    let layers: Vec<El> = placements
        .into_iter()
        .filter_map(|p| {
            Some(place_at(
                image(glyphs.get(p.index)?, p.width, line),
                p.x as f32,
                p.y as f32,
            ))
        })
        .collect();
    clipped(layers, width, height)
}

fn image_with_fit(
    img: &Arc<kontra_ui_pictures::Image>,
    w: f64,
    h: f64,
    fit: model::ImageFit,
) -> El {
    let morf_fit = match fit {
        // `plan::drawn_for()` already sizes `Intrinsic` boxes to `(own.width * scale, own.height * scale)`,
        // so `Fit::Fill` scales HiDPI/@2x and zoomed bitmaps cleanly to the computed intrinsic box.
        model::ImageFit::Fill | model::ImageFit::Intrinsic => Fit::Fill,
        model::ImageFit::Contain => Fit::Contain,
        model::ImageFit::Cover => Fit::Cover,
    };
    morf::prelude::image(img.morf())
        .fit(morf_fit)
        .filter(ImageFilter::Linear)
        .w(w)
        .h(h)
}

fn image(img: &Arc<kontra_ui_pictures::Image>, w: f64, h: f64) -> El {
    image_with_fit(img, w, h, model::ImageFit::Fill)
}

/// Computes a content hash for [`Kind::Shape`] and [`Kind::Canvas`] fields so
/// live knob drags and canvas repaints invalidate the widget memo immediately.
pub(crate) fn kind_memo_key(kind: &Kind, page_width: f64) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match kind {
        Kind::Shape(model::Shape::Rect { radius }) => {
            (1u8, radius.to_bits(), page_width.to_bits()).hash(&mut h);
        }
        Kind::Shape(model::Shape::Ring {
            thickness,
            start,
            sweep,
        }) => {
            (
                2u8,
                thickness.to_bits(),
                start.to_bits(),
                sweep.to_bits(),
                page_width.to_bits(),
            )
                .hash(&mut h);
        }
        Kind::Canvas(paints) => {
            (3u8, page_width.to_bits(), paints.len()).hash(&mut h);
            for p in paints {
                p.fill.hash(&mut h);
                p.stroke.map(|(c, w)| (c, w.to_bits())).hash(&mut h);
                p.path.len().hash(&mut h);
                for seg in &p.path {
                    match *seg {
                        model::Seg::Move([x, y]) => (0u8, x.to_bits(), y.to_bits()).hash(&mut h),
                        model::Seg::Line([x, y]) => (1u8, x.to_bits(), y.to_bits()).hash(&mut h),
                        model::Seg::Cubic(arr) => (2u8, arr.map(f64::to_bits)).hash(&mut h),
                        model::Seg::Close => 3u8.hash(&mut h),
                    }
                }
            }
        }
        _ => 0u8.hash(&mut h),
    }
    h.finish()
}

#[inline]
fn is_svg_path(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
}

/// Computes `(sx, sy, ox, oy)` mapping an SVG's intrinsic `(vw, vh)` box into
/// `dst` under `fit` (`Fill`, `Contain`, `Cover`).
fn vector_fit_transform(
    (vw, vh): (f64, f64),
    dst: model::Size,
    fit: model::ImageFit,
) -> (f64, f64, f64, f64) {
    if vw <= 0.0 || vh <= 0.0 || dst.width <= 0.0 || dst.height <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let rx = dst.width / vw;
    let ry = dst.height / vh;
    match fit {
        model::ImageFit::Fill | model::ImageFit::Intrinsic => (rx, ry, 0.0, 0.0),
        model::ImageFit::Contain => {
            let s = rx.min(ry);
            (
                s,
                s,
                (dst.width - vw * s) * 0.5,
                (dst.height - vh * s) * 0.5,
            )
        }
        model::ImageFit::Cover => {
            let s = rx.max(ry);
            (
                s,
                s,
                (dst.width - vw * s) * 0.5,
                (dst.height - vh * s) * 0.5,
            )
        }
    }
}

/// Returns the exact physical-pixel rasterization size `(w, h)` for single-frame
/// unmargined `.svg` assets so complex SVGs that fall back to `resvg` never
/// clamp to the `2.0×` bitmap density ceiling.
fn svg_target_size(
    path: &str,
    meta: model::ImageMeta,
    view_size: model::Size,
    dpr: f64,
    _device: f64,
) -> Option<(u32, u32)> {
    if !is_svg_path(path) || meta.margins != model::Margins::default() || meta.frames > 1 {
        return None;
    }
    let tw = (view_size.width * dpr).round();
    let th = (view_size.height * dpr).round();
    if !tw.is_finite() || !th.is_finite() || tw < 1.0 || th < 1.0 {
        return None;
    }
    Some((tw as u32, th as u32))
}

/// Returns an exact physical-pixel target `(tw, th)` for either unmargined `.svg`
/// assets or small non-9-sliced raster sprites at fractional device scales so
/// resampling runs once (OmniScale / Lanczos-2) at 1:1 texel-to-pixel density
/// without a second GPU bilinear pass.
fn sprite_target_size(
    path: &str,
    meta: model::ImageMeta,
    view_size: model::Size,
    dpr: f64,
    device: f64,
) -> Option<(u32, u32)> {
    if let Some(svg) = svg_target_size(path, meta, view_size, dpr, device) {
        return Some(svg);
    }
    if meta.margins != model::Margins::default() || (device - device.round()).abs() <= 1e-3 {
        return None;
    }
    let intrinsic = meta.size?;
    if intrinsic.width.max(intrinsic.height) > f64::from(kontra_ui_pictures::SMALL_SPRITE_MAX_DIM) {
        return None;
    }
    let tw = (view_size.width * dpr).round();
    let th = (view_size.height * dpr).round();
    if !tw.is_finite() || !th.is_finite() || tw < 1.0 || th < 1.0 {
        return None;
    }
    Some((tw as u32, th as u32))
}

#[inline]
fn srgb_to_lin(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn lin_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Converts an sRGB-authored overlay alpha (`0..=1`) into a linear-light alpha
/// so MORF 2's linear compositor matches Kontakt / sRGB src-over blending.
#[inline]
fn srgb_alpha_to_linear(r: f32, g: f32, b: f32, a_srgb: f32) -> f32 {
    let a = a_srgb.clamp(0.0, 1.0);
    if a <= 0.0 {
        return 0.0;
    }
    if a >= 1.0 {
        return 1.0;
    }
    let lum = (0.2126 * srgb_to_lin(r) + 0.7152 * srgb_to_lin(g) + 0.0722 * srgb_to_lin(b))
        .clamp(0.0, 1.0);
    let fg_srgb = lin_to_srgb(lum);
    if fg_srgb >= 0.45 {
        // Light foreground over dark library backgrounds (e.g. Conflux `[3, 6, 21]` .. studio dark).
        const BG_SRGB: f32 = 0.045;
        let bg_lin = srgb_to_lin(BG_SRGB);
        let fg_lin = srgb_to_lin(fg_srgb.max(BG_SRGB + 0.05));
        let target_srgb = a * fg_srgb + (1.0 - a) * BG_SRGB;
        let target_lin = srgb_to_lin(target_srgb);
        ((target_lin - bg_lin) / (fg_lin - bg_lin).max(1e-4)).clamp(0.0, 1.0)
    } else {
        // Dark foreground (scrim / shadow) over brighter content.
        const BG_SRGB: f32 = 0.55;
        let bg_lin = srgb_to_lin(BG_SRGB);
        let fg_lin = srgb_to_lin(fg_srgb.min(BG_SRGB - 0.05));
        let target_srgb = a * fg_srgb + (1.0 - a) * BG_SRGB;
        let target_lin = srgb_to_lin(target_srgb);
        ((bg_lin - target_lin) / (bg_lin - fg_lin).max(1e-4)).clamp(0.0, 1.0)
    }
}

pub fn color(c: model::Rgba) -> Color {
    let (r, g, b) = (
        f32::from(c.r) / 255.,
        f32::from(c.g) / 255.,
        f32::from(c.b) / 255.,
    );
    let a = match c.a {
        0 => 0.0,
        255 => 1.0,
        alpha => srgb_alpha_to_linear(r, g, b, f32::from(alpha) / 255.),
    };
    srgba(r, g, b, a)
}

#[derive(Default)]
struct WaveCache {
    key: u64,
    img: Option<Arc<kontra_ui_pictures::Image>>,
}

fn carets(font: Option<&morf::Font>, text: &str, size: f64) -> Vec<(usize, f64)> {
    let mut out = Vec::with_capacity(text.chars().count() + 1);
    out.push((0, 0.0));
    for (i, _) in text.char_indices().skip(1) {
        let prefix = text.get(..i).unwrap_or("");
        let w = font.map_or_else(
            || prefix.chars().count() as f64 * size * 0.56,
            |f| f64::from(f.measure(prefix, size as f32, &[]).w),
        );
        out.push((i, w));
    }
    if !text.is_empty() {
        let w = font.map_or_else(
            || text.chars().count() as f64 * size * 0.56,
            |f| f64::from(f.measure(text, size as f32, &[]).w),
        );
        out.push((text.len(), w));
    }
    out
}

#[cfg(test)]
mod isolation_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod lifecycle_memo_tests {
    use super::*;

    #[test]
    fn vector_art_keeps_physical_resolution_beyond_bitmap_limit() {
        let meta = model::ImageMeta {
            size: Some(model::Size {
                width: 80.,
                height: 40.,
            }),
            ..Default::default()
        };
        let view = model::Size {
            width: 120.,
            height: 60.,
        };
        assert_eq!(
            svg_target_size("dial.svg", meta, view, 2., 3.),
            Some((240, 120))
        );
        assert_eq!(svg_target_size("dial.png", meta, view, 2., 3.), None);

        // Small non-9-sliced raster sprite at fractional device scale gets exact target.
        let small = model::ImageMeta {
            size: Some(model::Size {
                width: 26.,
                height: 13.,
            }),
            frames: 6,
            ..Default::default()
        };
        let small_view = model::Size {
            width: 26. * 1.12375,
            height: 13. * 1.12375,
        };
        assert_eq!(
            sprite_target_size("switch.png", small, small_view, 1.0, 1.12375),
            Some((29, 15))
        );
        // Integer device scales skip exact-target indirection.
        assert_eq!(
            sprite_target_size(
                "switch.png",
                small,
                model::Size {
                    width: 26.,
                    height: 13.
                },
                1.0,
                1.0
            ),
            None
        );
        assert_eq!(
            sprite_target_size(
                "switch.png",
                small,
                model::Size {
                    width: 26.,
                    height: 13.
                },
                2.0,
                2.0
            ),
            None
        );
        // Large or 9-sliced rasters stay on the standard density path.
        let large = model::ImageMeta {
            size: Some(model::Size {
                width: 800.,
                height: 500.,
            }),
            ..Default::default()
        };
        assert_eq!(
            sprite_target_size("bg.png", large, view, 1.0, 1.12375),
            None
        );
        let sliced_small = model::ImageMeta {
            margins: model::Margins {
                left: 4,
                right: 4,
                top: 4,
                bottom: 4,
            },
            ..small
        };
        assert_eq!(
            sprite_target_size("btn9.png", sliced_small, small_view, 1.0, 1.12375),
            None
        );
    }

    #[test]
    fn simple_and_rotated_svg_render_as_native_vectors_and_filtered_svg_falls_back() {
        let simple = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect x="8" y="0" width="4" height="20" fill="#00ff88"/></svg>"##.to_vec();
        let filtered = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><defs><filter id="b"><feGaussianBlur stdDeviation="1"/></filter></defs><rect width="20" height="20" fill="#ff3300" filter="url(#b)"/></svg>"##.to_vec();
        let mut pics = Pictures::new(Box::new(move |p| match p {
            "needle.svg" => Some(simple.clone()),
            "glow.svg" => Some(filtered.clone()),
            _ => None,
        }));

        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 100.,
                height: 60.,
            },
            ..Default::default()
        });
        tree.assets.push(model::Asset {
            path: "needle.svg".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                size: Some(model::Size {
                    width: 20.,
                    height: 20.,
                }),
                ..Default::default()
            }),
        });
        tree.assets.push(model::Asset {
            path: "glow.svg".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                size: Some(model::Size {
                    width: 20.,
                    height: 20.,
                }),
                ..Default::default()
            }),
        });
        let mut needle = model::Widget::new(
            "needle",
            PageRef(0),
            model::Rect::new(10, 10, 20, 20),
            Kind::Label,
        );
        needle.rotation = 45.0;
        needle
            .images
            .push(model::ImageUse::new(model::AssetRef(0), Role::Background));
        tree.widgets.push(needle);

        let mut glow = model::Widget::new(
            "glow",
            PageRef(0),
            model::Rect::new(50, 10, 20, 20),
            Kind::Label,
        );
        glow.images
            .push(model::ImageUse::new(model::AssetRef(1), Role::Background));
        tree.widgets.push(glow);

        let mut ui = crate::ui();
        let mut last_frame = None;
        for _ in 0..200 {
            pics.poll();
            let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (2.0, &[]));
            let frame = ui
                .frame(
                    el,
                    Some(morf::prelude::Size::new(200., 120.)),
                    Input::default(),
                    1. / 60.,
                )
                .unwrap();
            last_frame = Some(frame);
            if pics.pending() == 0
                && matches!(
                    pics.vector_svg(model::AssetRef(0), "needle.svg"),
                    kontra_ui_pictures::VectorSvgState::Ready(_)
                )
                && pics
                    .frame_at_size(
                        model::AssetRef(1),
                        "glow.svg",
                        model::ImageMeta::default(),
                        0,
                        2.0,
                        Some((40, 40)),
                    )
                    .is_some()
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(matches!(
            pics.vector_svg(model::AssetRef(0), "needle.svg"),
            kontra_ui_pictures::VectorSvgState::Ready(_)
        ));
        assert!(matches!(
            pics.vector_svg(model::AssetRef(1), "glow.svg"),
            kontra_ui_pictures::VectorSvgState::Fallback
        ));
        let frame = last_frame.expect("rendered frame");
        let mut pixmap = morf::Pixmap::new(200, 120);
        morf::SoftwareRenderer::new(200, 120).render_scene(frame.scene, &mut pixmap);
        let px = pixmap.data();
        // Rotated green needle at (10..30, 10..30) scaled 2x -> center (40, 40) in pixels.
        let center_idx = (40 * 200 + 40) * 4;
        assert!(
            px[center_idx + 1] > 180,
            "native vector SVG needle must paint green at center, got {:?}",
            &px[center_idx..center_idx + 4]
        );
        // Filtered orange fallback at (50..70, 10..30) scaled 2x -> center (120, 40) in pixels.
        let glow_idx = (40 * 200 + 120) * 4;
        assert!(
            px[glow_idx] > 180,
            "filtered SVG fallback must rasterize orange via resvg, got {:?}",
            &px[glow_idx..glow_idx + 4]
        );
    }

    #[test]
    fn indexed_page_two_level_memo_short_circuits_idle_and_rebuilds_single_dirty_widget() {
        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 200.,
                height: 200.,
            },
            ..Default::default()
        });
        for i in 0..8 {
            let mut w = model::Widget::new(
                format!("lbl{i}"),
                PageRef(0),
                model::Rect::new(0, i * 20, 80, 18),
                Kind::Label,
            );
            w.text = format!("val-{i}");
            tree.widgets.push(w);
        }
        // Hidden panel with 100 hidden children — must never be visited by PageIndex.
        let mut hid_panel = model::Widget::new(
            "hid_panel",
            PageRef(0),
            model::Rect::new(0, 0, 200, 200),
            Kind::Panel,
        );
        hid_panel.hidden = true;
        tree.widgets.push(hid_panel);
        for i in 0..100 {
            let mut c = model::Widget::new(
                format!("hid_{i}"),
                PageRef(0),
                model::Rect::new(0, 0, 10, 10),
                Kind::Label,
            );
            c.parent = Some(model::WidgetRef(8));
            tree.widgets.push(c);
        }

        let index = PageIndex::build(0, &tree, PageRef(0));
        assert_eq!(index.visible_order.len(), 8);

        let mut ui = crate::ui();
        let mut pics = Pictures::new(Box::new(|_| None));
        let mut step = |tree: &Interface, rev: u64| {
            let (el, built) = page_as_flashed_exact_indexed(
                &mut ui,
                0,
                tree,
                &index,
                rev,
                &mut pics,
                (1.0, &[]),
                Presentation::Original,
                None,
            );
            ui.frame(
                el,
                Some(morf::prelude::Size::new(200., 200.)),
                Input::default(),
                1. / 60.,
            )
            .unwrap();
            built
        };

        // Frame 1: builds all 8 visible widgets.
        assert_eq!(step(&tree, 1), 8);
        // Frames 2..=10 idle: outer page memo hits -> 0 builds AND inner memos stay alive.
        for _ in 0..9 {
            assert_eq!(step(&tree, 1), 0);
        }
        // Frame 11: single widget text edit -> outer memo misses, inner memo hits on 7/8 widgets -> only 1 built!
        tree.widgets[3].text = "updated".into();
        assert_eq!(step(&tree, 2), 1);
        // Frame 12: idle again -> 0 builds.
        assert_eq!(step(&tree, 2), 0);
    }

    #[test]
    fn density_change_invalidates_once_per_editor() {
        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 100.,
                height: 100.,
            },
            ..Default::default()
        });
        for i in 0..4 {
            tree.widgets.push(model::Widget::new(
                format!("label{i}"),
                PageRef(0),
                model::Rect::new(0, i * 20, 80, 20),
                Kind::Label,
            ));
        }
        let mut ui = crate::ui();
        let mut pics = Pictures::new(Box::new(|_| None));
        for (dpi, text, expected) in [
            (1., "", 4),
            (2., "", 4),
            (2., "", 0),
            (2., "changed", 1),
            (2., "changed", 0),
        ] {
            tree.widgets[1].text = text.to_owned();
            let mut viewport = *ui.viewport();
            viewport.os_dpi = dpi;
            ui.set_viewport_state(viewport);
            let (el, built) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
            assert_eq!(built, expected, "dpi {dpi}");
            ui.frame(
                el,
                Some(morf::prelude::Size::new(100., 100.)),
                Input::default(),
                1. / 60.,
            )
            .unwrap();
        }
    }

    /// AC4: Splicing widgets in the middle of a page (Conflux `native_ui`)
    /// must not bust MORF memos for shifted tail widgets.
    #[test]
    fn lifecycle_stable_memo_keys_survive_widget_splice_without_busting_tail() {
        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 400.,
                height: 300.,
            },
            ..Default::default()
        });
        for i in 0..10 {
            let mut w = model::Widget::new(
                format!("$k{i}"),
                PageRef(0),
                model::Rect::new(i * 30, 10, 24, 24),
                Kind::Knob {
                    range: model::Range {
                        min: 0.,
                        max: 100.,
                        default: 0.,
                        step: Some(1.),
                    },
                    display: model::Display::default(),
                },
            );
            w.source_id = Some(1000 + i);
            tree.widgets.push(w);
        }
        let mut ui = crate::ui();
        let mut pics = Pictures::new(Box::new(|_| None));
        let size = Some(morf::prelude::Size::new(400., 300.));
        let (el, first_built) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(first_built, 10);
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
        let (el, idle_built) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(idle_built, 0);
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
        // Insert 2 popover widgets at index 3 (shifting 3..10 -> 5..12).
        for j in 0..2 {
            let mut pop = model::Widget::new(
                format!("popover_{j}"),
                PageRef(0),
                model::Rect::new(50 + (j * 20) as i32, 100, 18, 18),
                Kind::Label,
            );
            pop.text = format!("P{j}");
            tree.widgets.insert(3 + j, pop);
        }
        let (el, splice_built) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(
            splice_built, 2,
            "splicing 2 widgets must not bust memos of shifted tail widgets"
        );
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
    }

    #[test]
    fn shape_ring_draws_partial_and_bipolar_arcs_and_invalidates_memo_on_sweep_change() {
        // Partial 90° arc in the bottom-left quadrant must NOT cover a full 64x64 donut.
        let arc = shape::outline(
            model::Shape::Ring {
                thickness: 8.0,
                start: 135.0,
                sweep: 90.0,
            },
            64.0,
            (64.0, 64.0),
            0.0,
            (0.0, 0.0),
        )
        .expect("partial ring path");
        let b = arc.bounds();
        assert!(
            b.w < 40.0,
            "90° arc starting at 135° must stay in left half, not full 64px donut: {b:?}"
        );
        assert!(b.x + b.w <= 33.0, "expected left-half bounds, got {b:?}");

        // Zero sweep emits no geometry.
        assert!(
            shape::outline(
                model::Shape::Ring {
                    thickness: 8.0,
                    start: 135.0,
                    sweep: 0.0,
                },
                64.0,
                (64.0, 64.0),
                0.0,
                (0.0, 0.0),
            )
            .is_none()
        );

        // Bipolar negative vs positive sweep from 12 o'clock (-90°) lie on opposite halves.
        let neg = shape::outline(
            model::Shape::Ring {
                thickness: 8.0,
                start: -90.0,
                sweep: -90.0,
            },
            64.0,
            (64.0, 64.0),
            0.0,
            (0.0, 0.0),
        )
        .expect("negative bipolar arc")
        .bounds();
        let pos = shape::outline(
            model::Shape::Ring {
                thickness: 8.0,
                start: -90.0,
                sweep: 90.0,
            },
            64.0,
            (64.0, 64.0),
            0.0,
            (0.0, 0.0),
        )
        .expect("positive bipolar arc")
        .bounds();
        assert!(
            neg.x + neg.w <= 33.0,
            "negative sweep should be left half: {neg:?}"
        );
        assert!(
            pos.x >= 31.0,
            "positive sweep should be right half: {pos:?}"
        );

        // Memo deps hash must distinguish different sweeps and repaint immediately while staying 0 on idle.
        let k1 = kind_memo_key(
            &Kind::Shape(model::Shape::Ring {
                thickness: 8.0,
                start: 135.0,
                sweep: 45.0,
            }),
            64.0,
        );
        let k2 = kind_memo_key(
            &Kind::Shape(model::Shape::Ring {
                thickness: 8.0,
                start: 135.0,
                sweep: 180.0,
            }),
            64.0,
        );
        assert_ne!(
            k1, k2,
            "different Ring sweeps must produce distinct memo keys"
        );

        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 120.,
                height: 120.,
            },
            ..Default::default()
        });
        let mut ring = model::Widget::new(
            "knob_arc",
            PageRef(0),
            model::Rect::new(20, 20, 64, 64),
            Kind::Shape(model::Shape::Ring {
                thickness: 8.0,
                start: 135.0,
                sweep: 45.0,
            }),
        );
        ring.colors.background = Some(model::Rgba::rgb(0xFF_FFFF));
        tree.widgets.push(ring);

        let mut ui = crate::ui();
        let mut pics = Pictures::new(Box::new(|_| None));
        let size = Some(morf::prelude::Size::new(120., 120.));
        let (el, b0) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(b0, 1);
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
        let (el, idle) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(idle, 0, "idle frame must hit memo cache");
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();

        if let Some(w) = tree.widgets.first_mut() {
            w.kind = Kind::Shape(model::Shape::Ring {
                thickness: 8.0,
                start: 135.0,
                sweep: 180.0,
            });
        }
        let (el, moved) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(
            moved, 1,
            "changing Ring sweep must invalidate memo immediately"
        );
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
    }

    #[test]
    fn shape_rect_rotation_rotates_bar_outline() {
        let path = shape::outline(
            model::Shape::Rect { radius: 0.0 },
            4.0,
            (4.0, 40.0),
            90.0,
            (0.0, 0.0),
        )
        .expect("rotated rect");
        let b = path.bounds();
        assert!(
            (b.w - 40.0).abs() < 0.1,
            "expected 40px wide after 90° rot, got {b:?}"
        );
        assert!(
            (b.h - 4.0).abs() < 0.1,
            "expected 4px tall after 90° rot, got {b:?}"
        );
    }

    #[test]
    fn canvas_empty_is_transparent_and_paint_mutations_invalidate_memo() {
        let empty = stock::canvas_el(&[], 100.0, (100.0, 40.0));
        assert!(
            matches!(empty.kind, ElKind::Stack)
                && empty.children.is_empty()
                && empty.style.fill.is_none(),
            "empty Canvas must emit a transparent empty stack, never a filled grey box"
        );

        let paint_a = model::Paint {
            path: vec![
                model::Seg::Move([0.0, 20.0]),
                model::Seg::Line([50.0, 0.0]),
                model::Seg::Line([50.0, 20.0]),
                model::Seg::Close,
            ],
            fill: Some(model::Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            }),
            stroke: Some((model::Rgba::rgb(0x80_8080), 1.5)),
        };
        use morf::geometry::vector::{Cap, Draw, Join};
        let draws = stock::canvas_draws(std::slice::from_ref(&paint_a), 50.0, 100.0);
        assert_eq!(draws.len(), 2, "expected both fill and stroke draws");
        assert!(matches!(draws.first(), Some(Draw::Fill { .. })));
        match draws.get(1) {
            Some(Draw::Stroke { style, .. }) => {
                assert!((style.width - 3.0).abs() < 1e-4);
                assert_eq!(style.cap, Cap::Butt);
                assert_eq!(style.join, Join::Miter);
            }
            other => panic!("expected Draw::Stroke, got {other:?}"),
        }

        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 120.,
                height: 80.,
            },
            ..Default::default()
        });
        tree.widgets.push(model::Widget::new(
            "tri_slider",
            PageRef(0),
            model::Rect::new(10, 10, 50, 20),
            Kind::Canvas(vec![paint_a.clone()]),
        ));

        let mut ui = crate::ui();
        let mut pics = Pictures::new(Box::new(|_| None));
        let size = Some(morf::prelude::Size::new(120., 80.));
        let (el, b0) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(b0, 1);
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
        let (el, idle) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(idle, 0);
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();

        let mut paint_b = paint_a;
        if let Some(seg) = paint_b.path.get_mut(1) {
            *seg = model::Seg::Line([25.0, 10.0]);
        }
        if let Some(w) = tree.widgets.first_mut() {
            w.kind = Kind::Canvas(vec![paint_b]);
        }
        let (el, mutated) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(
            mutated, 1,
            "mutating Canvas paints must invalidate memo immediately"
        );
        ui.frame(el, size, Input::default(), 1. / 60.).unwrap();
    }

    #[test]
    fn color_preserves_opaque_and_calibrates_srgb_translucent_overlays() {
        let opaque = color(model::Rgba::rgb(0xFF_8040)).to_linear_rgba();
        assert!((opaque.a - 1.0).abs() < 1e-6);
        let clear = color(model::Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: 0,
        })
        .to_linear_rgba();
        assert!(clear.a.abs() < 1e-6);

        // white:opacity(0.12) blended in linear light over Conflux BG [4, 8, 26]
        // must land near pre-MORF2 sRGB oracle [33, 37, 52], never washed-out [96, 97, 99].
        let overlay = color(model::Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: 31,
        })
        .to_linear_rgba();
        let bg = [4.0 / 255.0, 8.0 / 255.0, 26.0 / 255.0];
        let out: [u8; 3] = bg.map(|c| {
            let lin = overlay.a * 1.0 + (1.0 - overlay.a) * srgb_to_lin(c);
            (lin_to_srgb(lin) * 255.0).round() as u8
        });
        assert!(
            out[0] >= 28 && out[0] <= 46 && out[2] >= 38 && out[2] <= 58,
            "expected dark sRGB-matched overlay near [33, 37, 52], got {out:?}"
        );
    }

    fn encode_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(rgba).unwrap();
        }
        out
    }

    fn wait_pictures(pics: &mut Pictures) {
        for _ in 0..2000 {
            pics.poll();
            if pics.pending() == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("pictures worker timed out with {} pending", pics.pending());
    }

    #[test]
    fn preserve_authored_rect_sizes_controls_and_aligns_alpha_hit_test() {
        // 2-frame vertical strip: frame 0 transparent, frame 1 opaque red (20×10 per frame).
        let mut rgba = vec![0u8; 20 * 10 * 4];
        rgba.extend([255u8, 0, 0, 255].repeat(20 * 10));
        let strip = encode_png(20, 20, &rgba);
        let mut pics = Pictures::new(Box::new(move |_| Some(strip.clone())));

        let mut tree = Interface {
            picture_sizing: model::PictureSizing::PreserveAuthoredRect,
            ..Interface::default()
        };
        tree.pages.push(model::Page {
            size: model::Size {
                width: 300.0,
                height: 200.0,
            },
            ..Default::default()
        });
        // Asset 0: stretched control strip (authored rect wins under PreserveAuthoredRect).
        tree.assets.push(model::Asset {
            path: "btn.png".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                frames: 2,
                axis: model::Orientation::Vertical,
                alpha: true,
                size: Some(model::Size {
                    width: 200.0,
                    height: 100.0,
                }),
                stretch: [true, true],
                margins: model::Margins::default(),
            }),
        });
        // Asset 1: unstretched / DoNotResize artwork (keeps intrinsic 200×100).
        tree.assets.push(model::Asset {
            path: "panel.png".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                frames: 2,
                axis: model::Orientation::Vertical,
                alpha: true,
                size: Some(model::Size {
                    width: 200.0,
                    height: 100.0,
                }),
                stretch: [false, false],
                margins: model::Margins::default(),
            }),
        });
        // Non-panel stretched button: draws & hit-tests at authored (80×40) with inset (4, 2).
        let mut btn = model::Widget::new(
            "drum",
            PageRef(0),
            model::Rect::new(10, 20, 80, 40),
            Kind::Button { momentary: false },
        );
        btn.value = Some(model::Value::Integer(1));
        let mut img_use = model::ImageUse::new(model::AssetRef(0), Role::Strip);
        img_use.inset = [4.0, 2.0];
        img_use.strip_mode = model::StripMode::TwoStateToggle;
        img_use.hit_shape = model::HitShape::Alpha { threshold: 10 };
        btn.images.push(img_use);
        tree.widgets.push(btn);

        // Unstretched panel background keeps intrinsic 200×100.
        let mut panel = model::Widget::new(
            "panel",
            PageRef(0),
            model::Rect::new(0, 80, 120, 60),
            Kind::Panel,
        );
        panel
            .images
            .push(model::ImageUse::new(model::AssetRef(1), Role::Background));
        tree.widgets.push(panel);

        // Unstretched non-panel widget (DoNotResize) also preserves intrinsic 200×100.
        let mut unstretched_btn = model::Widget::new(
            "badge",
            PageRef(0),
            model::Rect::new(10, 120, 80, 40),
            Kind::Button { momentary: false },
        );
        unstretched_btn
            .images
            .push(model::ImageUse::new(model::AssetRef(1), Role::Background));
        tree.widgets.push(unstretched_btn);

        let planned = plan::page(&tree, PageRef(0), false, 1.0, (&[], &[])).expect("plan");
        assert_eq!(
            planned.widgets[0].picture.as_ref().map(|p| p.size),
            Some(model::Size {
                width: 80.0,
                height: 40.0
            }),
            "PreserveAuthoredRect draws stretched non-panel widget at authored rect"
        );
        assert_eq!(
            planned.widgets[1].picture.as_ref().map(|p| p.size),
            Some(model::Size {
                width: 200.0,
                height: 100.0
            }),
            "unstretched Panel background preserves intrinsic size"
        );
        assert_eq!(
            planned.widgets[2].picture.as_ref().map(|p| p.size),
            Some(model::Size {
                width: 200.0,
                height: 100.0
            }),
            "unstretched non-panel widget preserves intrinsic size under PreserveAuthoredRect"
        );

        // Decode both strip frames.
        let model::AssetKind::Image(meta) = tree.assets[0].kind else {
            panic!("expected Image asset")
        };
        let _ = pics.frame(model::AssetRef(0), "btn.png", meta, 0, 1.0);
        let _ = pics.frame(model::AssetRef(0), "btn.png", meta, 1, 1.0);
        wait_pictures(&mut pics);

        // With value=1 (frame 1 opaque): inside inset rect (14..94, 22..62) hits; outside misses.
        assert!(
            hit_test_alpha(
                &tree,
                PageRef(0),
                1.0,
                &pics,
                Vec2::new(50.0, 40.0),
                GeometryMode::Snapped
            )
            .is_some(),
            "active frame 1 must hit inside authored+inset rect"
        );
        assert!(
            hit_test_alpha(
                &tree,
                PageRef(0),
                1.0,
                &pics,
                Vec2::new(12.0, 40.0),
                GeometryMode::Snapped
            )
            .is_none(),
            "inset must shift hit-test left edge from 10 to 14"
        );
        assert!(
            hit_test_alpha(
                &tree,
                PageRef(0),
                1.0,
                &pics,
                Vec2::new(120.0, 40.0),
                GeometryMode::Snapped
            )
            .is_none(),
            "must NOT hit out to meta.size width 200"
        );
        // With value=0 (frame 0 transparent): StripMode selects frame 0 -> misses!
        tree.widgets[0].value = Some(model::Value::Integer(0));
        assert!(
            hit_test_alpha(
                &tree,
                PageRef(0),
                1.0,
                &pics,
                Vec2::new(50.0, 40.0),
                GeometryMode::Snapped
            )
            .is_none(),
            "dynamic StripMode frame 0 is transparent and must miss"
        );
    }

    #[test]
    fn moving_widgets_and_anonymous_widgets_skip_interior_memo_rebuild_and_support_negative_coords()
    {
        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 400.0,
                height: 300.0,
            },
            ..Default::default()
        });
        let mut named = model::Widget::new(
            "$k0",
            PageRef(0),
            model::Rect::new(10, 10, 24, 24),
            Kind::Knob {
                range: model::Range {
                    min: 0.0,
                    max: 100.0,
                    default: 0.0,
                    step: Some(1.0),
                },
                display: model::Display::default(),
            },
        );
        named.source_id = Some(42);
        let anon = model::Widget::new(
            "",
            PageRef(0),
            model::Rect::new(50, 20, 40, 20),
            Kind::Label,
        );
        tree.widgets.push(named);
        tree.widgets.push(anon);

        let mut ui = crate::ui();
        let mut pics = Pictures::new(Box::new(|_| None));
        let size = Some(morf::prelude::Size::new(400.0, 300.0));

        let (el, b0) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1.0, &[]));
        assert_eq!(b0, 2);
        ui.frame(el, size, Input::default(), 1.0 / 60.0).unwrap();
        let r0 = ui.rect(surface(0, 0)).expect("named rect");
        assert!((r0.x - 10.0).abs() < 1e-3 && (r0.y - 10.0).abs() < 1e-3);

        // Move both widgets (named to negative coords partially on-page, anon to a new spot).
        tree.widgets[0].rect.x = -8.0;
        tree.widgets[0].rect.y = -4.0;
        tree.widgets[1].rect.x = 120.0;
        tree.widgets[1].rect.y = 85.0;

        let (el, b_move) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1.0, &[]));
        assert_eq!(
            b_move, 0,
            "moving named & anonymous widgets must run 0 interior memo rebuilds"
        );
        ui.frame(el, size, Input::default(), 1.0 / 60.0).unwrap();
        let r1 = ui.rect(surface(0, 0)).expect("moved rect");
        assert!(
            (r1.x - (-8.0)).abs() < 1e-3 && (r1.y - (-4.0)).abs() < 1e-3,
            "negative widget coords must land via El::nudge without clamping to 0: {r1:?}"
        );
    }

    #[test]
    fn wallpaper_none_size_at_2x_does_not_double_scale_and_negative_skin_offset_shifts_down() {
        // 20×10 wallpaper: left half red, right half blue.
        let mut rgba = Vec::with_capacity(20 * 10 * 4);
        for _y in 0..10 {
            for x in 0..20 {
                rgba.extend_from_slice(if x < 10 {
                    &[255, 0, 0, 255]
                } else {
                    &[0, 0, 255, 255]
                });
            }
        }
        let wp_png = encode_png(20, 10, &rgba);
        let mut pics = Pictures::new(Box::new(move |p| (p == "bg.jpg").then(|| wp_png.clone())));

        let mut tree = Interface::default();
        tree.assets.push(model::Asset {
            path: "bg.jpg".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                size: None, // simulates unparsed JPEG header
                ..Default::default()
            }),
        });
        tree.pages.push(model::Page {
            size: model::Size {
                width: 20.0,
                height: 20.0,
            },
            background: model::Background {
                color: Some(model::Rgba::rgb(0x00_FF00)),
                image: Some(model::AssetRef(0)),
                offset_y: -5, // negative skin_offset: shift wallpaper DOWN 5px
                origin_y: 0,
                above: 0,
                frame: 0,
            },
            ..Default::default()
        });

        let mut ui = crate::ui();
        // Prime decode at scale=2.0.
        let _ = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (2.0, &[]));
        wait_pictures(&mut pics);

        // Verify wallpaper() itself handles negative skin_offset without saturating.
        assert_eq!(wallpaper((0, 0, -5), 10.0, 1), vec![(0, 5.0)]);
        assert_eq!(wallpaper((0, 68, -20), 569.0, 1), vec![(0, -48.0)]);

        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (2.0, &[]));
        let frame = ui
            .frame(
                el,
                Some(morf::prelude::Size::new(40.0, 40.0)),
                Input::default(),
                1.0 / 60.0,
            )
            .unwrap();
        let mut pixmap = morf::Pixmap::new(40, 40);
        morf::SoftwareRenderer::new(40, 40).render_scene(frame.scene, &mut pixmap);
        let fb = pixmap.data();
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 40 + x) * 4;
            [fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]
        };
        // Top 10px (5 * scale=2.0) must show green background because offset_y = -5 shifted wallpaper down!
        assert_eq!(
            px(5, 2),
            [0, 255, 0, 255],
            "negative offset_y must expose top band"
        );
        // At y=15 (inside wallpaper): x=10 is left half (red), x=30 is right half (blue).
        // If double-scaled to 80px wide, x=30 would still be red!
        assert_eq!(px(10, 15), [255, 0, 0, 255], "left half at 2x must be red");
        assert_eq!(
            px(30, 15),
            [0, 0, 255, 255],
            "right half at 2x must be blue (no scale² double-scaling)"
        );
    }

    #[test]
    fn slider_handle_centers_on_cross_axis_and_viewport_does_not_double_offset() {
        let handle_png = encode_png(10, 10, &[255, 255, 0, 255].repeat(100));
        let mut pics = Pictures::new(Box::new(move |_| Some(handle_png.clone())));

        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 200.0,
                height: 200.0,
            },
            background: model::Background {
                color: Some(model::Rgba::rgb(0x00_0000)),
                ..Default::default()
            },
            ..Default::default()
        });
        tree.assets.push(model::Asset {
            path: "thumb.png".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                size: Some(model::Size {
                    width: 10.0,
                    height: 10.0,
                }),
                ..Default::default()
            }),
        });
        // Vertical slider 40×60 with 10×10 handle at top (value = 1.0): must center at x = 15..25.
        let mut slider = model::Widget::new(
            "fader",
            PageRef(0),
            model::Rect::new(0, 0, 40, 60),
            Kind::Slider {
                range: model::Range {
                    min: 0.0,
                    max: 1.0,
                    default: 1.0,
                    step: None,
                },
                orientation: model::Orientation::Vertical,
            },
        );
        slider.value = Some(model::Value::Real(1.0));
        slider.hide.background = true;
        slider
            .images
            .push(model::ImageUse::new(model::AssetRef(0), Role::Handle));
        tree.widgets.push(slider);

        // Viewport panel with scripted scroll vy = 40 containing a child at y = 20.
        let mut vp = model::Widget::new(
            "vp",
            PageRef(0),
            model::Rect::new(60, 0, 100, 80),
            Kind::Panel,
        );
        vp.viewport = Some([0, 40]);
        tree.widgets.push(vp);
        let mut child = model::Widget::new(
            "item",
            PageRef(0),
            model::Rect::new(0, 20, 80, 20),
            Kind::Button { momentary: false },
        );
        child.parent = Some(model::WidgetRef(1));
        tree.widgets.push(child);
        // Make viewport scrollable (content height 160 > viewport height 80, max_scroll = 80 >= 40).
        let mut bottom = model::Widget::new(
            "bottom",
            PageRef(0),
            model::Rect::new(0, 140, 80, 20),
            Kind::Label,
        );
        bottom.parent = Some(model::WidgetRef(1));
        tree.widgets.push(bottom);

        let mut ui = crate::ui();
        let _ = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1.0, &[]));
        wait_pictures(&mut pics);
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1.0, &[]));
        let frame = ui
            .frame(
                el,
                Some(morf::prelude::Size::new(200.0, 200.0)),
                Input::default(),
                1.0 / 60.0,
            )
            .unwrap();
        let mut pixmap = morf::Pixmap::new(200, 200);
        morf::SoftwareRenderer::new(200, 200).render_scene(frame.scene, &mut pixmap);
        let fb = pixmap.data();
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 200 + x) * 4;
            [fb[i], fb[i + 1], fb[i + 2], fb[i + 3]]
        };
        assert_eq!(
            px(5, 5),
            [0, 0, 0, 255],
            "left margin of slider must stay empty"
        );
        assert_eq!(
            px(20, 5),
            [255, 255, 0, 255],
            "10px handle on 40px vertical slider must center at x=15..25"
        );
        // Viewport scroll_y synced to 40, and child at y=20 is placed at content y=20
        // (so visual y = 20 - 40 = -20, NOT double-offset to 20 - 40 - 40 = -60!).
        assert!((ui.scroll_y("kontra-v-0-1") - 40.0).abs() < 1e-3);
        let child_rect = ui.rect(surface(0, 2)).expect("child rect");
        assert!(
            (child_rect.y - (-20.0)).abs() < 1e-3,
            "child inside viewport(vy=40) must NOT be double-offset (expected -20, got {})",
            child_rect.y
        );
    }

    #[test]
    fn image_fit_linear_filter_dnd_pass_through_and_2d_viewport_scroll() {
        let red_png = encode_png(16, 8, &[255, 0, 0, 255].repeat(16 * 8));
        let mut pics = Pictures::new(Box::new(move |_| Some(red_png.clone())));

        let mut tree = Interface {
            picture_sizing: model::PictureSizing::PreserveAuthoredRect,
            ..Interface::default()
        };
        tree.pages.push(model::Page {
            size: model::Size {
                width: 240.0,
                height: 200.0,
            },
            ..Default::default()
        });
        tree.assets.push(model::Asset {
            path: "art.png".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                size: Some(model::Size {
                    width: 16.0,
                    height: 8.0,
                }),
                stretch: [true, true],
                ..Default::default()
            }),
        });
        tree.set_image_fit(model::AssetRef(0), model::ImageFit::Contain);

        // Widget 0: Panel with ImageFit::Contain via side-table.
        let mut panel = model::Widget::new(
            "img_contain",
            PageRef(0),
            model::Rect::new(0, 0, 64, 64),
            Kind::Panel,
        );
        panel
            .images
            .push(model::ImageUse::new(model::AssetRef(0), Role::Background));
        tree.widgets.push(panel);

        // Widget 1: Underlying interactive button at (10, 80, 60, 30).
        let under = model::Widget::new(
            "under_btn",
            PageRef(0),
            model::Rect::new(10, 80, 60, 30),
            Kind::Button { momentary: false },
        );
        tree.widgets.push(under);

        // Widget 2: DnDArea / MouseArea covering the button WITH artwork — must preserve
        // visuals via `.pass_through()` AND keep non-blocking 0.01×0.01 origin anchor.
        let mut dnd = model::Widget::new(
            "dnd_zone",
            PageRef(0),
            model::Rect::new(10, 80, 60, 30),
            Kind::MouseArea {
                takes: [1, 0, 0],
                drag: true,
            },
        );
        dnd.image_fit = model::ImageFit::Cover;
        dnd.images
            .push(model::ImageUse::new(model::AssetRef(0), Role::Background));
        tree.widgets.push(dnd);

        // Widget 3: 2D Viewport with scripted vx=30, vy=40 and child at (50, 60).
        let mut vp = model::Widget::new(
            "vp2d",
            PageRef(0),
            model::Rect::new(100, 0, 80, 80),
            Kind::Panel,
        );
        vp.viewport = Some([30, 40]);
        tree.widgets.push(vp);
        let mut vp_child = model::Widget::new(
            "vp_item",
            PageRef(0),
            model::Rect::new(50, 60, 150, 140),
            Kind::Button { momentary: false },
        );
        vp_child.parent = Some(model::WidgetRef(3));
        tree.widgets.push(vp_child);

        let mut ui = crate::ui();
        let _ = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1.0, &[]));
        wait_pictures(&mut pics);
        let (el, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1.0, &[]));

        // Inspect emitted image fit & linear filter across the element tree (including memos).
        fn collect_image_props(el: &El, out: &mut Vec<(Option<Fit>, Option<ImageFilter>)>) {
            if matches!(el.kind, morf::prelude::ElKind::Image(_)) {
                let extra = el.style.extra.as_deref();
                out.push((
                    extra.and_then(|e| e.image_fit),
                    extra.and_then(|e| e.image_filter),
                ));
            }
            for c in &el.children {
                collect_image_props(c, out);
            }
        }
        // Also verify direct image_with_fit emits explicit Fit + ImageFilter::Linear.
        let model::AssetKind::Image(meta) = tree.assets[0].kind else {
            panic!("image asset")
        };
        let img = pics
            .frame(model::AssetRef(0), "art.png", meta, 0, 1.0)
            .expect("decoded");
        let mut props = Vec::new();
        for (fit, expected) in [
            (model::ImageFit::Fill, Fit::Fill),
            (model::ImageFit::Contain, Fit::Contain),
            (model::ImageFit::Cover, Fit::Cover),
            // Intrinsic uses Fit::Fill because `plan::drawn_for()` already scales the box
            // to `(own.width * scale, own.height * scale)` (preserving HiDPI/@2x and zoom).
            (model::ImageFit::Intrinsic, Fit::Fill),
        ] {
            let node = image_with_fit(&img, 32.0, 32.0, fit);
            props.clear();
            collect_image_props(&node, &mut props);
            assert_eq!(
                props,
                vec![(Some(expected), Some(ImageFilter::Linear))],
                "image_with_fit({fit:?}) must set Fit::{expected:?} and ImageFilter::Linear"
            );
        }

        // Frame the page and verify:
        // (1) DnDArea anchor stays at (10, 80) with non-blocking MARK size (0.01×0.01),
        //     and clicks at (40, 95) pass through to underlying button `under_btn`!
        let _ = ui
            .frame(
                el,
                Some(morf::prelude::Size::new(240.0, 200.0)),
                Input::default(),
                1.0 / 60.0,
            )
            .unwrap();
        let dnd_rect = ui.rect(surface(0, 2)).expect("dnd origin anchor rect");
        assert!((dnd_rect.x - 10.0).abs() < 1e-2 && (dnd_rect.y - 80.0).abs() < 1e-2);
        assert!(
            dnd_rect.w < 1.0 && dnd_rect.h < 1.0,
            "DnDArea anchor must stay non-blocking (0.01x0.01), got {}x{}",
            dnd_rect.w,
            dnd_rect.h
        );
        // Hover/click at center of under_btn (40, 95): must hit under_btn, NOT blocked by DnDArea.
        let (el2, _) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1.0, &[]));
        let _ = ui
            .frame(
                el2,
                Some(morf::prelude::Size::new(240.0, 200.0)),
                Input {
                    pointer: morf::prelude::PointerInput {
                        pos: Some(Vec2::new(40.0, 95.0)),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                1.0 / 60.0,
            )
            .unwrap();
        assert!(
            ui.hovered(surface(0, 1)),
            "pointer over DnDArea must pass through to underlying button"
        );

        // (2) 2D viewport synced BOTH scroll_x=30 and scroll_y=40 without double-offsetting!
        assert!((ui.scroll_x("kontra-v-0-3") - 30.0).abs() < 1e-3);
        assert!((ui.scroll_y("kontra-v-0-3") - 40.0).abs() < 1e-3);
        let vp_child_rect = ui.rect(surface(0, 4)).expect("vp child rect");
        // Viewport is at x=100, y=0; child is at rel (50, 60); scroll is (30, 40) -> (120, 20).
        assert!(
            (vp_child_rect.x - 120.0).abs() < 1e-2 && (vp_child_rect.y - 20.0).abs() < 1e-2,
            "2D viewport child must land at (120, 20) without double-offsetting vx/vy, got ({}, {})",
            vp_child_rect.x,
            vp_child_rect.y
        );
    }

    #[test]
    fn indexed_render_rebuilds_only_single_dragged_widget_and_hits_slot_cache() {
        let mut tree = Interface {
            stock_skin: model::StockSkin::Classic,
            ..Default::default()
        };
        tree.pages.push(model::Page {
            size: model::Size {
                width: 600.0,
                height: 300.0,
            },
            ..Default::default()
        });
        let range = model::Range {
            min: 0.0,
            max: 100.0,
            default: 50.0,
            step: Some(1.0),
        };
        for i in 0..40 {
            let mut w = model::Widget::new(
                format!("knob_{i}"),
                PageRef(0),
                model::Rect::new((i % 10) * 55, (i / 10) * 65, 48, 48),
                Kind::Knob {
                    range,
                    display: model::Display::default(),
                },
            );
            w.value = Some(model::Value::Real(50.0));
            tree.widgets.push(w);
        }
        let index = PageIndex::build(0, &tree, PageRef(0));
        let mut ui = crate::ui();
        let mut pics = Pictures::new(Box::new(|_| None));

        // Frame 1 (cold): builds all 40 widgets.
        ui.begin_frame(
            Input::default(),
            morf::prelude::Size::new(600.0, 300.0),
            1.0 / 60.0,
        );
        let (el1, built1) = page_as_flashed_exact_indexed(
            &mut ui,
            0,
            &tree,
            &index,
            1,
            &mut pics,
            (1.0, &[]),
            Presentation::Original,
            None,
        );
        let _ = ui.end_frame(el1);
        assert_eq!(built1, 40);

        // Frame 2 (idle, same content_rev): 0 widgets rebuilt via page memo.
        ui.begin_frame(
            Input::default(),
            morf::prelude::Size::new(600.0, 300.0),
            1.0 / 60.0,
        );
        let (el2, built2) = page_as_flashed_exact_indexed(
            &mut ui,
            0,
            &tree,
            &index,
            1,
            &mut pics,
            (1.0, &[]),
            Presentation::Original,
            None,
        );
        let _ = ui.end_frame(el2);
        assert_eq!(built2, 0);

        // Frame 3 (drag 1 knob: `knob_7`, bump content_rev): only 1 widget rebuilt!
        tree.widgets[7].value = Some(model::Value::Real(75.0));
        ui.begin_frame(
            Input::default(),
            morf::prelude::Size::new(600.0, 300.0),
            1.0 / 60.0,
        );
        let (el3, built3) = page_as_flashed_exact_indexed(
            &mut ui,
            0,
            &tree,
            &index,
            2,
            &mut pics,
            (1.0, &[]),
            Presentation::Original,
            None,
        );
        let _ = ui.end_frame(el3);
        assert_eq!(
            built3, 1,
            "dragging one widget must rebuild only that widget while 39 others hit PageIndex cache"
        );
    }
}
