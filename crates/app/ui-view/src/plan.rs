//! Pure projection of a script page into the things the view draws. The
//! runtime supplies a settled interface; resolving it does no I/O and does
//! not depend on decoded pictures or the window.

use kontra_ui_model::{
    self as model, ImageUse, Interface, Kind, PageRef, Role, WidgetRef, kontakt_picture_frame,
};

use super::{image_asset, readout, stock};

/// Whether widget geometry is snapped to whole points or kept subpixel
/// (single-kit resizable pages share one affine mapping).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GeometryMode {
    Snapped,
    Exact,
}

/// One page, including the source page's background and its visible controls.
pub(super) struct Page<'a> {
    pub source: &'a model::Page,
    pub size: model::Size,
    pub widgets: Vec<Widget<'a>>,
}

/// A picture's asset, geometry and selected animation frame.
pub(super) struct Picture<'a> {
    pub use_: ImageUse,
    pub path: &'a str,
    pub meta: model::ImageMeta,
    pub frame: usize,
    pub size: model::Size,
}

/// One visible widget in scaled view coordinates, in back-to-front order.
pub(super) struct Widget<'a> {
    pub index: WidgetRef,
    pub source: &'a model::Widget,
    pub rect: model::Rect,
    pub picture: Option<Picture<'a>>,
    /// Overlay highlight image drawn on top of `picture` while hovered or pressed.
    pub highlight: Option<Picture<'a>>,
    /// Opacity of `highlight` (`0.0` idle, `0.65` hovered, `1.0` pressed).
    pub highlight_alpha: f32,
    /// RGB brighten boost applied to `picture` while hovered or pressed (`0` idle).
    pub boost: u8,
    /// A slider's handle, drawn over its picture at its value.
    pub handle: Option<Picture<'a>>,
    pub style_ref: Option<model::StyleRef>,
    pub style: Option<&'a model::TextStyle>,
    pub text_shift: bool,
    pub position: f64,
    pub look: Option<stock::Look>,
    pub stock: bool,
    pub words: String,
    /// Drawn in KONTRA's look, without the pictures its controls replace.
    pub bare: bool,
}

/// Project `page` from `tree` using its resolved geometry. `bare` selects
/// the KONTRA presentation; the same bounds, stacking and visibility apply.
pub(super) fn page<'a>(
    tree: &'a Interface,
    page: PageRef,
    bare: bool,
    scale: f64,
    pressed_hovered: (&[WidgetRef], &[WidgetRef]),
) -> Option<Page<'a>> {
    page_impl(
        tree,
        page,
        bare,
        scale,
        pressed_hovered,
        GeometryMode::Snapped,
    )
}

/// Like [`page`] but keeps subpixel geometry: every widget and its picture
/// share the same affine source-to-view mapping (single-kit resize scaling).
pub(super) fn page_exact<'a>(
    tree: &'a Interface,
    page: PageRef,
    bare: bool,
    scale: f64,
    pressed_hovered: (&[WidgetRef], &[WidgetRef]),
) -> Option<Page<'a>> {
    page_impl(
        tree,
        page,
        bare,
        scale,
        pressed_hovered,
        GeometryMode::Exact,
    )
}

fn page_impl<'a>(
    tree: &'a Interface,
    page: PageRef,
    bare: bool,
    scale: f64,
    (pressed, hovered): (&[WidgetRef], &[WidgetRef]),
    mode: GeometryMode,
) -> Option<Page<'a>> {
    let source = tree.pages.get(page.0)?;
    let above = f64::from(source.background.above);
    let widgets = tree
        .draw_order(page)
        .into_iter()
        .filter_map(|index| {
            let raw = tree.page_rect(index);
            plan_widget(
                tree,
                source,
                above,
                index,
                raw,
                false,
                bare,
                scale,
                (pressed, hovered),
                mode,
            )
        })
        .collect();
    Some(Page {
        source,
        size: model::Size {
            width: source.size.width * scale,
            height: source.shown_height() * scale,
        },
        widgets,
    })
}

/// Projects a single visible widget using pre-resolved `(raw, held, over)` so
/// incremental indexed rendering skips planning untouched widgets altogether.
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_widget_indexed<'a>(
    tree: &'a Interface,
    source: &'a model::Page,
    above: f64,
    index: WidgetRef,
    raw: model::Rect,
    bare: bool,
    scale: f64,
    (held, over): (bool, bool),
    mode: GeometryMode,
) -> Option<Widget<'a>> {
    plan_widget_flags(
        tree,
        source,
        above,
        index,
        raw,
        true,
        bare,
        scale,
        (held, over),
        mode,
    )
}

#[allow(clippy::too_many_arguments)]
fn plan_widget<'a>(
    tree: &'a Interface,
    source: &'a model::Page,
    above: f64,
    index: WidgetRef,
    raw: model::Rect,
    known_visible: bool,
    bare: bool,
    scale: f64,
    (pressed, hovered): (&[WidgetRef], &[WidgetRef]),
    mode: GeometryMode,
) -> Option<Widget<'a>> {
    let over = hovered.binary_search(&index).is_ok();
    let held = pressed.binary_search(&index).is_ok();
    plan_widget_flags(
        tree,
        source,
        above,
        index,
        raw,
        known_visible,
        bare,
        scale,
        (held, over),
        mode,
    )
}

#[allow(clippy::too_many_arguments)]
fn plan_widget_flags<'a>(
    tree: &'a Interface,
    source: &'a model::Page,
    above: f64,
    index: WidgetRef,
    raw: model::Rect,
    known_visible: bool,
    bare: bool,
    scale: f64,
    (held, over): (bool, bool),
    mode: GeometryMode,
) -> Option<Widget<'a>> {
    let w = tree.widgets.get(index.0)?;
    if (!known_visible && !tree.visible(index)) || !draws(tree, source, above, index, raw, bare) {
        return None;
    }
    let menu = speller(tree, w, bare);
    let spelled = menu.map(caption);
    // A wordless button's picture is its label: it keeps it
    // (Interface::needed_assets).
    let bare = bare && !w.label_in_image();
    let picture = |use_: &ImageUse| {
        let (path, meta) = image_asset(tree, use_.asset)?;
        Some(Picture {
            use_: *use_,
            path,
            meta,
            frame: frame(w, use_, meta.frames as usize, held, over),
            size: picture_size(tree, w, raw, use_, meta, above, scale, mode),
        })
    };
    let handle = w
        .images
        .iter()
        .find(|u| !bare && u.role == Role::Handle)
        .and_then(picture);
    let highlight = w
        .images
        .iter()
        .find(|u| u.role == Role::Highlight)
        .and_then(picture);
    let highlight_alpha = if held {
        1.0
    } else if over {
        0.65
    } else {
        0.0
    };
    let boost = if held {
        w.highlight_boost
    } else if over {
        (u16::from(w.highlight_boost) * 2 / 3) as u8
    } else {
        0
    };
    // Under the pointer, the script's hover picture for its state.
    let hover = if w.number() != 0. {
        Role::HoverPressed
    } else {
        Role::Hover
    };
    let shown = over
        .then(|| w.images.iter().find(|u| u.role == hover))
        .flatten()
        .or_else(|| {
            w.images
                .iter()
                .find(|u| !matches!(u.role, Role::Handle | Role::Highlight))
        });
    let picture = (shown.filter(|u| !bare || !u.role.replaced_by_vector()))
        .filter(|_| spelled.is_none())
        .and_then(picture);
    // Spelled in the menu's own font, as the instrument writes it there.
    let style_ref = resolve_style(menu.unwrap_or(w), held, over);
    let style = style_ref.and_then(|s| tree.styles.get(s.0));
    let text_shift =
        held && w.text_shift_on_press && matches!(w.kind, Kind::Button { .. } | Kind::Switch);
    let position = w.position();
    let look = stock::Look::of(tree, w, position, bare, text_shift);
    let stock = look.is_none() && stock::shows(tree, w, bare);
    let words = match spelled {
        Some(words) => words,
        None if look.is_some() => String::new(),
        None => caption(w),
    };
    Some(Widget {
        index,
        source: w,
        rect: if mode == GeometryMode::Snapped {
            snapped(raw.x, raw.y + above, raw.width, raw.height, scale)
        } else {
            model::Rect {
                x: raw.x * scale,
                y: (raw.y + above) * scale,
                width: raw.width * scale,
                height: raw.height * scale,
            }
        },
        picture,
        highlight,
        highlight_alpha,
        boost,
        handle,
        style_ref,
        style,
        text_shift,
        position,
        look,
        stock,
        words,
        bare,
    })
}

/// KONTRA's control shows the value this picture showed, while the control is
/// shown.
fn shown_elsewhere(tree: &Interface, w: &model::Widget, bare: bool) -> bool {
    bare && w.shows.is_some_and(|c| tree.visible(c))
}

/// The menu whose words stay in `w`'s place once its picture goes.
pub(super) fn speller<'a>(
    tree: &'a Interface,
    w: &model::Widget,
    bare: bool,
) -> Option<&'a model::Widget> {
    w.spells
        .filter(|_| shown_elsewhere(tree, w, bare))
        .and_then(|m| tree.widgets.get(m.0))
}

/// Whether the visible widget `index` draws at all: it reaches the page (or
/// scrolls) and no control of KONTRA's own replaces it.
pub(super) fn draws(
    tree: &Interface,
    source: &model::Page,
    above: f64,
    index: WidgetRef,
    raw: model::Rect,
    bare: bool,
) -> bool {
    let on_page = raw.width > 0.
        && raw.height > 0.
        && raw.x < source.size.width
        && raw.y < source.size.height
        && raw.x + raw.width > 0.
        && raw.y + raw.height > -above;
    tree.widgets.get(index.0).is_some_and(|w| {
        !(shown_elsewhere(tree, w, bare) && speller(tree, w, bare).is_none())
            && (on_page || tree.scroller(index).is_some())
    })
}

/// Selects the active text style for `w` across Kontakt's 6 control states
/// (`[off, on, off_pressed, on_pressed, off_hover, on_hover]`), falling back
/// to the on/off base state, slot 0, and finally `w.style`.
pub(super) fn resolve_style(w: &model::Widget, held: bool, over: bool) -> Option<model::StyleRef> {
    let toggle = matches!(w.kind, Kind::Button { .. } | Kind::Switch);
    let on = usize::from(toggle && w.number() != 0.);
    let state = if held {
        2 + on
    } else if over {
        4 + on
    } else {
        on
    };
    w.state_styles
        .get(state)
        .copied()
        .flatten()
        .or_else(|| w.state_styles.get(on).copied().flatten())
        .or(w.state_styles[0])
        .or(w.style)
}

/// The frame `w` shows of a picture with `frames`: the script's
/// `PICTURE_STATE`, else the strip mode's rule.
pub(super) fn frame(
    w: &model::Widget,
    u: &ImageUse,
    frames: usize,
    held: bool,
    over: bool,
) -> usize {
    if let Some(f) = u.frame {
        return f as usize;
    }
    match u.strip_mode {
        model::StripMode::Fixed(f) => f as usize,
        model::StripMode::SixStateKontakt => {
            kontakt_picture_frame(w.number() != 0., held, over, frames)
        }
        model::StripMode::TwoStateToggle => {
            usize::from(w.number() != 0.).min(frames.saturating_sub(1))
        }
        model::StripMode::Value => match (&w.kind, u.role) {
            (Kind::Knob { .. } | Kind::Slider { .. } | Kind::ValueEdit { .. }, Role::Strip) => {
                (w.position() * frames.saturating_sub(1) as f64).round() as usize
            }
            (Kind::Button { .. } | Kind::Switch, Role::Strip) => {
                usize::from(w.number() != 0.).min(frames.saturating_sub(1))
            }
            (Kind::Menu { .. }, Role::Strip) => {
                kontakt_picture_frame(w.number() != 0., held, over, frames)
            }
            _ => 0,
        },
    }
}

/// Drawn size of `use_` on `w` in scaled view points, honoring `tree.picture_sizing`.
#[allow(clippy::too_many_arguments)]
pub(super) fn picture_size(
    tree: &Interface,
    w: &model::Widget,
    raw: model::Rect,
    use_: &ImageUse,
    meta: model::ImageMeta,
    above: f64,
    scale: f64,
    mode: GeometryMode,
) -> model::Size {
    // A handle keeps its own size to ride its track; an unstretched highlight
    // keeps its own overlay size. Otherwise honor `tree.picture_sizing` and `ImageFit`.
    let fit = tree.image_fit(w, use_.asset);
    let size = match (use_.role, meta.size) {
        (Role::Handle, Some(own)) => own,
        (Role::Highlight, Some(own)) if !meta.stretch[0] && !meta.stretch[1] => own,
        _ => drawn_for(tree.picture_sizing, raw, meta, fit),
    };
    let edges = if mode == GeometryMode::Snapped {
        snapped(raw.x, raw.y + above, raw.width, raw.height, scale)
    } else {
        model::Rect {
            x: raw.x * scale,
            y: (raw.y + above) * scale,
            width: raw.width * scale,
            height: raw.height * scale,
        }
    };
    let fills = |own: f64, of: f64| (own - of).abs() < 1e-9;
    let stretched = !matches!(use_.role, Role::Handle);
    model::Size {
        width: if stretched && fills(size.width, raw.width) {
            edges.width
        } else {
            size.width * scale
        },
        height: if stretched && fills(size.height, raw.height) {
            edges.height
        } else {
            size.height * scale
        },
    }
}

/// A picture's 1x drawn size: honors explicit [`model::ImageFit`], keeps
/// intrinsic size when `m.stretch == [false, false]` (including under
/// `PreserveAuthoredRect` for unstretched / `DoNotResize` widgets), and
/// otherwise sizes along each axis according to `sizing` and `m.stretch`.
fn drawn_for(
    sizing: model::PictureSizing,
    r: model::Rect,
    m: model::ImageMeta,
    fit: model::ImageFit,
) -> model::Size {
    let own = m.size.unwrap_or(model::Size {
        width: r.width,
        height: r.height,
    });
    match fit {
        model::ImageFit::Intrinsic => return own,
        model::ImageFit::Contain | model::ImageFit::Cover => {
            return model::Size {
                width: r.width,
                height: r.height,
            };
        }
        model::ImageFit::Fill => {}
    }
    if sizing == model::PictureSizing::PreserveAuthoredRect {
        if !m.stretch[0] && !m.stretch[1] {
            return own;
        }
        return model::Size {
            width: r.width,
            height: r.height,
        };
    }
    model::Size {
        width: if m.stretch[0] { r.width } else { own.width },
        height: if m.stretch[1] { r.height } else { own.height },
    }
}

/// The words a widget shows: a label's or button's text, a menu's item,
/// a value edit's title and value.
pub(super) fn caption(w: &model::Widget) -> String {
    if w.label_in_image() {
        return String::new();
    }
    if let Kind::ValueEdit { .. } = w.kind {
        let title = if w.hide.title { "" } else { w.text.trim() };
        return format!("{title} {}", readout(w)).trim().to_owned();
    }
    if let Kind::Menu { items } = &w.kind {
        let at = match w.value {
            Some(model::Value::Integer(v)) => v,
            _ => w.initial_value as i32,
        };
        let text = items
            .iter()
            .find(|i| i.value == at)
            .map(|i| i.text.as_str());
        // A sub-menu's item names its leaf, as UVI's closed menu does
        // (Augmented Orchestra's IRs are "Spaces/Church/04 Chapelle").
        let text = match (text, &w.menu_hierarchy) {
            (Some(t), Some(_)) => t.rsplit('/').next(),
            (t, None) => t,
            (None, Some(_)) => None,
        };
        return text.map_or(String::new(), str::to_owned);
    }
    if w.hide.title {
        return String::new();
    }
    match &w.kind {
        Kind::Label | Kind::Button { .. } | Kind::Switch | Kind::TextEdit => w.text.clone(),
        _ => String::new(),
    }
}

/// Geometry and ink of a label, in view points. Explicit line breaks keep
/// their empty rows and use [`model::TextPolicy::line_pitch`]. Vertical
/// anchoring and horizontal insets follow [`model::TextPolicy`] (with optional
/// per-style inset overrides).
pub(super) struct Text {
    pub size: f64,
    pub line: f64,
    pub top: f64,
    /// Room left and right of the words.
    pub inset: (f64, f64),
    pub align: model::Align,
    pub color: Option<model::Rgba>,
    pub multiline: bool,
}

pub(super) fn text(
    words: &str,
    style: Option<&model::TextStyle>,
    widget: &model::Widget,
    (height, scale, em): (f64, f64, f64),
    policy: &model::TextPolicy,
) -> Text {
    let multiline = words.contains('\n');
    let middle = policy.vertical_align == model::VerticalAlign::Middle;
    let size = style.and_then(|s| s.size).map_or(super::TEXT, f64::from) * scale;
    let pitch = match policy.line_pitch {
        model::LinePitch::FontLineHeight => 1. / em,
        model::LinePitch::Ratio(r) => r,
    };
    let line = match (multiline, middle) {
        (true, _) => size * pitch,
        (false, true) => (size * 1.5).max(height),
        (false, false) => size * 1.25,
    };
    let (align, top) = placed(words, style, widget, (height, line, scale), !middle);
    Text {
        size,
        line,
        top: if middle { top } else { top.max(0.) },
        inset: text_insets(style, widget, (height, scale), policy),
        align,
        color: style.map(|s| s.color),
        multiline,
    }
}

pub(super) fn text_insets(
    style: Option<&model::TextStyle>,
    widget: &model::Widget,
    (height, scale): (f64, f64),
    policy: &model::TextPolicy,
) -> (f64, f64) {
    if let Some([left, right]) = style.and_then(|s| s.inset) {
        (f64::from(left) * scale, f64::from(right) * scale)
    } else {
        let kontakt_pictured_edge_aligned = policy.vertical_align == model::VerticalAlign::Top
            && !widget.images.is_empty()
            && style.is_some_and(|s| s.align != model::Align::Center);
        match widget.kind {
            model::Kind::Menu { .. } => {
                let has_visible_arrow =
                    widget.menu_arrow && widget.colors.arrow.is_none_or(|c| c.a > 0);
                let arrow_reserve = if has_visible_arrow && policy.menu_arrow_height_factor > 0.0 {
                    let proportional = height * f64::from(policy.menu_arrow_height_factor);
                    if policy.vertical_align == model::VerticalAlign::Top {
                        proportional.max(16.0 * scale)
                    } else {
                        proportional
                    }
                } else {
                    0.0
                };
                if kontakt_pictured_edge_aligned {
                    (
                        f64::from(policy.label_inset[0]) * scale,
                        (f64::from(policy.menu_inset[1]) * scale + arrow_reserve)
                            .max(f64::from(policy.label_inset[1]) * scale),
                    )
                } else {
                    (
                        f64::from(policy.menu_inset[0]) * scale,
                        f64::from(policy.menu_inset[1]) * scale + arrow_reserve,
                    )
                }
            }
            model::Kind::Label => (
                f64::from(policy.label_inset[0]) * scale,
                f64::from(policy.label_inset[1]) * scale,
            ),
            model::Kind::Button { .. } | model::Kind::Switch if kontakt_pictured_edge_aligned => (
                f64::from(policy.label_inset[0]) * scale,
                f64::from(policy.label_inset[1]) * scale,
            ),
            _ => (
                f64::from(policy.control_inset[0]) * scale,
                f64::from(policy.control_inset[1]) * scale,
            ),
        }
    }
}

/// How a widget's words align across it, and where their first line's top
/// sits: a label's at its top when `label_from_top` (Kontakt), explicit
/// lines always at the top, anything else in its middle. Where a label may
/// sit at its top, its line never starts above it.
fn placed(
    words: &str,
    style: Option<&model::TextStyle>,
    widget: &model::Widget,
    (height, line, scale): (f64, f64, f64),
    label_from_top: bool,
) -> (model::Align, f64) {
    let label = matches!(widget.kind, model::Kind::Label);
    let fallback = if label {
        model::Align::Left
    } else {
        model::Align::Center
    };
    let align = style.map_or(fallback, |s| s.align);
    // Tall single-line imageless background-hidden centered labels sitting over
    // wallpaper pills (e.g. Afflatus "Articulation: Sustain + Legato") center
    // vertically instead of pinning awkwardly to `top = 0.0`.
    let centered_pill_label = label
        && label_from_top
        && widget.images.is_empty()
        && widget.hide.background
        && !words.contains('\n')
        && align == model::Align::Center
        && height > line * 1.5;
    let from_top = words.contains('\n')
        || (label && label_from_top && widget.images.is_empty() && !centered_pill_label);
    let middle = (height - line) / 2.;
    let top = match widget.text_y {
        Some(y) => f64::from(y) * scale,
        None if from_top => 0.,
        // A pictured label shorter than its line keeps the line's top: a
        // picture font's rows are often taller than the label (Noire).
        None if label && label_from_top => middle.max(0.),
        None => middle,
    };
    (align, top)
}

/// One bitmap glyph and its page-local destination, in view points.
pub(super) struct Glyph {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
}

/// Places a picture font's glyphs by their own advances, including empty
/// explicit lines. `width_of` reads only the already-decoded font metrics.
pub(super) fn glyphs(
    words: &str,
    style: Option<&model::TextStyle>,
    widget: &model::Widget,
    (width, height): (f64, f64),
    (scale, line): (f64, f64),
    width_of: impl Fn(usize) -> Option<u32>,
) -> Vec<Glyph> {
    // Picture fonts are Kontakt's: a label starts at its top.
    let (align, top) = placed(words, style, widget, (height, line, scale), true);
    let advance = |c| width_of(kontra_ui_pictures::glyph(c)).map_or(0., |w| f64::from(w) * scale);
    let mut result = Vec::new();
    for (n, row) in words.split('\n').enumerate() {
        let wide: f64 = row.chars().map(advance).sum();
        let mut x = match align {
            model::Align::Left => 2. * scale,
            model::Align::Center => (width - wide) / 2.,
            model::Align::Right => width - 2. * scale - wide,
        };
        for c in row.chars() {
            let index = kontra_ui_pictures::glyph(c);
            let Some(w) = width_of(index) else { continue };
            let glyph_width = f64::from(w) * scale;
            result.push(Glyph {
                index,
                x,
                y: top + n as f64 * line,
                width: glyph_width,
            });
            x += glyph_width;
        }
    }
    result
}

/// A rectangular source piece and its destination, in view points.
pub(super) struct Slice {
    pub source: [u32; 4],
    pub destination: [f64; 4],
}

/// The whole picture or its nonempty nine-slice pieces.
pub(super) enum Slices {
    Whole,
    Pieces(Vec<Slice>),
}

pub(super) fn slices(
    meta: &model::ImageMeta,
    decoded: (u32, u32),
    (width, height): (f64, f64),
    scale: f64,
) -> Slices {
    let own = meta
        .size
        .map_or((f64::from(decoded.0), f64::from(decoded.1)), |s| {
            (s.width, s.height)
        });
    let m = meta.margins;
    let across = cuts(
        meta.stretch[0],
        (m.left, m.right),
        (own.0, decoded.0),
        width,
        scale,
    );
    let down = cuts(
        meta.stretch[1],
        (m.top, m.bottom),
        (own.1, decoded.1),
        height,
        scale,
    );
    if across.len() == 1 && down.len() == 1 {
        return Slices::Whole;
    }
    let mut pieces = Vec::new();
    let mut y = 0.;
    for &(sy, sh, dh) in &down {
        let mut x = 0.;
        for &(sx, sw, dw) in &across {
            pieces.push(Slice {
                source: [sx, sy, sw, sh],
                destination: [x, y, dw, dh],
            });
            x += dw;
        }
        y += dh;
    }
    Slices::Pieces(pieces)
}

/// One source axis, mapped to decoded pixels and destination points.
/// Fixed ends keep their size, shrinking together when the destination is
/// shorter than the two ends.
pub(super) fn cuts(
    on: bool,
    (lo, hi): (u32, u32),
    (own, decoded): (f64, u32),
    to: f64,
    scale: f64,
) -> Vec<(u32, u32, f64)> {
    let ends = f64::from(lo + hi);
    if !on || lo + hi == 0 || ends >= own {
        return vec![(0, decoded, to)];
    }
    let k = f64::from(decoded) / own.max(1.);
    let (a, b) = (
        (f64::from(lo) * k).round() as u32,
        (f64::from(hi) * k).round() as u32,
    );
    let mid = decoded.saturating_sub(a + b);
    let fit = (to / (ends * scale)).min(1.);
    let (dl, dh) = (f64::from(lo) * scale * fit, f64::from(hi) * scale * fit);
    vec![
        (0, a, dl),
        (a, mid, (to - dl - dh).max(0.)),
        (a + mid, b, dh),
    ]
    .into_iter()
    .filter(|&(_, n, d)| n > 0 && d > 0.)
    .collect()
}

/// Whether a stock label fits inside the same inset used by the text fallback.
pub(super) fn label_fits(
    text: &str,
    glyphs: &kontra_ui_pictures::Glyphs,
    width: f64,
    scale: f64,
    (left, right): (f64, f64),
    space: u32,
) -> bool {
    let space = f64::from(space);
    let advance: f64 = text
        .chars()
        .map(|c| {
            if c == ' ' {
                space
            } else {
                glyphs
                    .get(kontra_ui_pictures::glyph(c))
                    .map_or(0., |g| f64::from(g.width))
            }
        })
        .sum();
    advance * scale <= (width - left - right).max(0.)
}

/// A control's place in device pixels, its edges on whole pixels, so a
/// picture resampled to the device lands on the grid instead of being
/// filtered a second time at a half-pixel offset.
pub(super) fn snapped(x: f64, y: f64, width: f64, height: f64, scale: f64) -> model::Rect {
    let (x0, y0) = ((x * scale).round(), (y * scale).round());
    model::Rect {
        x: x0,
        y: y0,
        width: ((x + width) * scale).round() - x0,
        height: ((y + height) * scale).round() - y0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kontakt_label_starts_at_its_top_and_a_lua_one_sits_in_its_middle() {
        let label = model::Widget::new(
            "$label",
            PageRef(0),
            model::Rect::new(0, 0, 50, 22),
            model::Kind::Label,
        );
        let at = |policy: &model::TextPolicy| text("Sordino", None, &label, (22., 1., 1.), policy);
        assert_eq!(at(&model::TextPolicy::KONTAKT).top, 0.);
        let lua = at(&model::TextPolicy::FALCON_LUA);
        assert_eq!(lua.top + lua.line / 2., 11.);
        let mut button = label.clone();
        button.kind = model::Kind::Button { momentary: false };
        assert!(
            text(
                "Go",
                None,
                &button,
                (22., 1., 1.),
                &model::TextPolicy::KONTAKT
            )
            .top > 0.
        );
    }

    /// Noire's labels are 20 high with a transparent picture behind them, in
    /// a picture font whose rows are 35 high: centred, the row started 7.5
    /// above the label and lost the top of every letter.
    #[test]
    fn a_pictured_label_shorter_than_its_picture_font_keeps_the_top_of_its_letters() {
        let mut label = model::Widget::new(
            "$label",
            PageRef(0),
            model::Rect::new(0, 0, 90, 20),
            model::Kind::Label,
        );
        label.images.push(model::ImageUse::new(
            model::AssetRef(0),
            model::Role::Background,
        ));
        let top = |label: &model::Widget, line| {
            glyphs("Color", None, label, (90., 20.), (1., line), |_| Some(7))
                .first()
                .map(|g| g.y)
        };
        assert_eq!(top(&label, 35.), Some(0.));
        assert_eq!(top(&label, 10.), Some(5.), "a line that fits stays centred");
        label.text_y = Some(-3);
        assert_eq!(top(&label, 35.), Some(-3.), "an authored offset is kept");
    }

    /// A Falcon label's line is taller than a short label on purpose: centred,
    /// it starts above the label and its words sit in the middle.
    #[test]
    fn a_short_falcon_label_keeps_its_words_in_its_middle() {
        let label = model::Widget::new(
            "label",
            PageRef(0),
            model::Rect::new(0, 0, 90, 14),
            model::Kind::Label,
        );
        let style = model::TextStyle {
            size: Some(12.),
            ..Default::default()
        };
        let policy = model::TextPolicy::FALCON_LUA;
        let text = text("Color", Some(&style), &label, (14., 1., 1.), &policy);
        assert_eq!((text.line, text.top), (18., -2.));
    }

    #[test]
    fn a_held_button_selects_its_pressed_picture_in_the_plan() {
        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 100.,
                height: 100.,
            },
            ..Default::default()
        });
        tree.assets.push(model::Asset {
            path: "button.png".into(),
            kind: model::AssetKind::Image(model::ImageMeta {
                frames: 6,
                ..Default::default()
            }),
        });
        let mut w = model::Widget::new(
            "$button",
            PageRef(0),
            model::Rect::new(1, 2, 40, 30),
            model::Kind::Button { momentary: false },
        );
        let mut img = model::ImageUse::new(model::AssetRef(0), model::Role::Strip);
        img.strip_mode = model::StripMode::SixStateKontakt;
        w.images.push(img);
        tree.widgets.push(w);
        let frame = |pressed: &[WidgetRef]| {
            page(&tree, PageRef(0), false, 1., (pressed, &[]))
                .and_then(|p| p.widgets.into_iter().next()?.picture.map(|p| p.frame))
        };
        assert_eq!(frame(&[]), Some(0));
        assert_eq!(frame(&[WidgetRef(0)]), Some(2));
    }

    /// A UVI label's lines are its authored size apart (JUCE's font
    /// height); a Kontakt one's keep Kontakt's measured 13/11.
    #[test]
    fn a_uvi_label_pitches_its_lines_at_its_size() {
        let w = model::Widget::new(
            "l",
            PageRef(0),
            model::Rect::new(0, 0, 80, 60),
            model::Kind::Label,
        );
        let style = model::TextStyle {
            font: model::Font::Default,
            size: Some(22.),
            color: model::Rgba::default(),
            align: model::Align::Left,
            ..model::TextStyle::default()
        };
        // 22 at 0.8 em per unit of height: authored 27.5, as `words_el` gives it.
        let line = |policy: &model::TextPolicy| {
            text("a\nb", Some(&style), &w, (60., 1., 0.8), policy).line
        };
        assert_eq!(line(&model::TextPolicy::FALCON_LUA), 27.5);
        assert_eq!(line(&model::TextPolicy::KONTAKT), 26.);
    }

    /// A UVI menu's words sit in JUCE's combo label: 1 + 5 in, clear of the
    /// h − 3 arrow box; one line is never fitted down by its height.
    #[test]
    fn a_uvi_menu_keeps_its_words_off_the_arrow() {
        let w = model::Widget::new(
            "m",
            PageRef(0),
            model::Rect::new(0, 0, 120, 20),
            model::Kind::Menu { items: Vec::new() },
        );
        let t = text(
            "Mode",
            None,
            &w,
            (20., 1., 1.),
            &model::TextPolicy::FALCON_LUA,
        );
        assert_eq!(t.inset, (6., 21.));
        assert!(t.line >= t.size * 1.25);
        let k = text("Mode", None, &w, (20., 1., 1.), &model::TextPolicy::KONTAKT);
        assert_eq!(k.inset, (2., 22.));

        let mut no_arrow = w.clone();
        no_arrow.menu_arrow = false;
        let t_no_arrow = text(
            "Mode",
            None,
            &no_arrow,
            (20., 1., 1.),
            &model::TextPolicy::FALCON_LUA,
        );
        assert_eq!(
            t_no_arrow.inset,
            (6., 1.),
            "hidden menu arrow must not reserve arrow width on the right"
        );
        let k_no_arrow = text(
            "Mode",
            None,
            &no_arrow,
            (20., 1., 1.),
            &model::TextPolicy::KONTAKT,
        );
        assert_eq!(
            k_no_arrow.inset,
            (2., 2.),
            "Kontakt menu without arrow must not reserve arrow width"
        );
    }

    #[test]
    fn tall_centered_backgroundless_kontakt_label_centers_vertically_without_affecting_multiline() {
        let mut pill = model::Widget::new(
            "$articulation",
            PageRef(0),
            model::Rect::new(0, 0, 260, 34),
            model::Kind::Label,
        );
        pill.hide.background = true;
        let centered = model::TextStyle {
            align: model::Align::Center,
            ..model::TextStyle::default()
        };
        let single = text(
            "Articulation: Sustain + Legato",
            Some(&centered),
            &pill,
            (34., 1., 1.),
            &model::TextPolicy::KONTAKT,
        );
        assert!(
            (single.top + single.line / 2. - 17.).abs() < 1e-6,
            "tall centered imageless label should center vertically (got top={}, line={})",
            single.top,
            single.line
        );
        let multi = text(
            "Line 1\nLine 2",
            Some(&centered),
            &pill,
            (34., 1., 1.),
            &model::TextPolicy::KONTAKT,
        );
        assert_eq!(
            multi.top, 0.,
            "multi-line labels must stay anchored at the top"
        );
    }

    #[test]
    fn menu_caption_ignores_hide_title_for_flat_and_hierarchical_items() {
        let mut w = model::Widget::new(
            "HarmonizerScaleMenu",
            PageRef(0),
            model::Rect::new(0, 0, 74, 12),
            model::Kind::Menu {
                items: vec![
                    model::MenuItem {
                        text: "Chromatic".into(),
                        value: 1,
                        visible: true,
                    },
                    model::MenuItem {
                        text: "Spaces/Church/04 Chapelle".into(),
                        value: 2,
                        visible: true,
                    },
                ],
            },
        );
        w.hide.title = true;
        w.value = Some(model::Value::Integer(1));
        assert_eq!(caption(&w), "Chromatic");

        w.value = Some(model::Value::Integer(2));
        if let model::Kind::Menu { items } = &w.kind {
            w.menu_hierarchy = model::menu_hierarchy(items).ok();
        }
        assert_eq!(caption(&w), "04 Chapelle");
    }

    /// A page that shows rows above its y 0 draws a label placed there
    /// (Pacific's headings at y -5) in that band, and grows by it.
    #[test]
    fn a_label_over_y_0_draws_in_the_band_the_page_shows_above_it() {
        let mut tree = Interface::default();
        tree.pages.push(model::Page {
            size: model::Size {
                width: 100.,
                height: 50.,
            },
            background: model::Background {
                above: 4,
                ..Default::default()
            },
            ..Default::default()
        });
        tree.widgets.push(model::Widget::new(
            "$heading",
            PageRef(0),
            model::Rect::new(0, -5, 60, 18),
            model::Kind::Label,
        ));
        let p = page(&tree, PageRef(0), false, 2., (&[], &[])).unwrap();
        assert_eq!(p.size.height, 108.);
        assert_eq!(p.widgets.first().map(|w| w.rect.y), Some(-2.));
    }
}
