//! The Original view: one page of a tree, drawn as its source drew it, with
//! per-widget memoization keyed by visual dependencies.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use kontra_ui_model::{self as model, Interface, Kind, PageRef, Presentation, Role};
use kontra_ui_pictures::Pictures;
use morf::prelude::*;

pub mod files;
mod plan;
mod shape;
mod stock;
pub mod theme;
mod wave;
pub mod xy;

use plan::caption;
#[cfg(test)]
use plan::cuts;

pub use theme::{NOTO_SANS, ui};

const MARK: f64 = 0.01;
const TEXT_FLOOR: f64 = 8.;
const TEXT: f64 = 11.;
const METER_LIGHT: f64 = 3.;
const METER_STRIPE: u32 = 0x5E_5E5E;

static BUILT: AtomicUsize = AtomicUsize::new(0);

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
    local: Point,
) -> Option<(model::WidgetRef, (f64, f64))> {
    if scale <= 0.0 || !scale.is_finite() {
        return None;
    }
    let above = f64::from(tree.pages.get(page.0)?.background.above);
    for &idx in tree.draw_order(page).iter().rev() {
        if !tree.visible(idx) {
            continue;
        }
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
        let r = tree.page_rect(idx);
        let (rx, ry, rw, rh) = (
            r.x * scale,
            (r.y + above) * scale,
            r.width * scale,
            r.height * scale,
        );
        if rw <= 0.0
            || rh <= 0.0
            || local.x < rx
            || local.y < ry
            || local.x >= rx + rw
            || local.y >= ry + rh
        {
            continue;
        }
        let u = (local.x - rx) / rw;
        let v = (local.y - ry) / rh;
        let frame = hit_img.frame.unwrap_or(0);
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
        )
}

/// `note`'s name with middle C as C3.
#[must_use]
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = NAMES.get(usize::from(note % 12)).copied().unwrap_or("?");
    format!("{name}{}", i32::from(note / 12) - 2)
}

/// Closed rectangle path from `(x0, y0)` to `(x1, y1)`.
pub fn rect_path(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
    Path::polyline(
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point::new(x, y)),
        true,
    )
}

#[must_use]
pub fn widgets_built() -> usize {
    BUILT.load(Ordering::Relaxed)
}

fn ptr_id<T: ?Sized>(arc: Option<&Arc<T>>) -> Option<usize> {
    arc.map(|a| Arc::as_ptr(a).cast::<()>() as usize)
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

fn pointer_states(
    ui: &Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    scale: f64,
    pictures: &Pictures,
    flashed: Option<model::WidgetRef>,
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
        let r = ui.get(surface(face, n));
        if (strip || state_font || shifts || art || boosts)
            && r.held
            && r.button == Some(Button::Primary)
        {
            pressed.push(model::WidgetRef(n));
        }
        if r.hovered {
            hovered.push(model::WidgetRef(n));
        }
    }
    let mut hovered_alpha = None;
    if any_alpha {
        let pid = page_surface(face);
        let pr = ui.get(pid.clone());
        if (pr.hovered || pr.held)
            && let Some(local) = ui.local(&pid)
            && let Some((hit, _)) = hit_test_alpha(tree, page, scale, pictures, local)
        {
            hovered_alpha = Some(hit);
            hovered.push(hit);
            if pr.held && pr.button == Some(Button::Primary) {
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
fn text_policy_key(
    p: &model::TextPolicy,
) -> ((u8, u64), u8, [u32; 2], [u32; 2], [u32; 2], u32, (u8, u32)) {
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
) -> Option<Arc<morf::prelude::Image>> {
    match look? {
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
    (scale, level): (f64, &[[Shown; 2]]),
    look: Presentation,
    flashed: Option<model::WidgetRef>,
) -> (El, usize) {
    let bare = look == Presentation::Kontra;
    let any_alpha = tree
        .widgets
        .iter()
        .any(|w| w.page == page && has_alpha_hit(w));
    let (pressed, hovered, hovered_alpha) =
        pointer_states(ui, face, tree, page, scale, pictures, flashed);
    let Some(plan) = plan::page(tree, page, bare, scale, (&pressed, &hovered)) else {
        return (block(0., 0.), 0);
    };
    let p = plan.source;
    let mut built = 0;
    let (w, h) = (plan.size.width, plan.size.height);
    let device = scale * ui.scale().unwrap_or(1.);
    let bg_fill = p
        .background
        .color
        .map_or(Fill::from(Color::srgb(0., 0., 0.)), |c| {
            Fill::from(color(c))
        });
    let alpha_tip = hovered_alpha
        .and_then(|idx| tree.widgets.get(idx.0))
        .map(|w| w.tooltip.as_str())
        .unwrap_or("");
    let bg_block = block(w, h)
        .radius(0.)
        .fill(bg_fill)
        .when(any_alpha, |e| e.id(page_surface(face)))
        .when(hovered_alpha.is_some(), |e| e.cursor(Cursor::Hand))
        .when(!alpha_tip.is_empty(), |e| e.tip(alpha_tip.to_owned()))
        .at(0., 0.);
    let mut layers = vec![bg_block];
    if let Some((a, (path, meta))) = p
        .background
        .image
        .and_then(|a| Some((a, image_asset(tree, a)?)))
    {
        let b = &p.background;
        let skin = (b.frame, b.top_row(), b.offset_y.max(0));
        for (n, y) in wallpaper(skin, meta.size.map_or(0., |s| s.height), meta.frames) {
            if let Some(img) = pictures.frame(a, path, meta, n, device) {
                let size = meta.size.unwrap_or(model::Size {
                    width: f64::from(img.width),
                    height: f64::from(img.height),
                });
                layers.push(
                    image(&img, size.width * scale, size.height * scale)
                        .at(0., (y * scale).round()),
                );
            }
        }
    }

    let mut groups = HashMap::from([(None, layers)]);
    let mut regions = Vec::new();
    let mut memo_seen = HashMap::<u64, u32>::new();
    let policy_key = text_policy_key(&tree.text_policy);

    for item in plan.widgets {
        let (bare, n, r, wd, style, t, stock) = (
            item.bare,
            item.index,
            item.rect,
            item.source,
            item.style,
            item.position,
            item.stock,
        );
        let lit = match wd.kind {
            Kind::LevelMeter {
                orientation,
                channel: Some(c),
                bus,
            } => {
                let shown = level
                    .get(bus.map_or(0, |b| usize::from(b) + 1))
                    .and_then(|l| l.get(usize::from(c)))
                    .copied()
                    .unwrap_or_default();
                let inverted = wd.meter_range.is_some_and(|[min, max]| max < min);
                Some((orientation, lit(shown, inverted)))
            }
            _ => None,
        };
        let stepped = |p: &plan::Picture| match lit {
            Some((_, (t, ..))) if p.meta.frames > 1 => {
                (t * f64::from(p.meta.frames - 1)).round() as usize
            }
            _ => p.frame,
        };
        let picture = item.picture.as_ref().and_then(|p| {
            let img = pictures.frame(p.use_.asset, p.path, p.meta, stepped(p), device)?;
            let img = if item.boost > 0 {
                pictures.boosted(&img, item.boost)
            } else {
                img
            };
            Some((img, p.meta))
        });
        // Decode highlight overlays eagerly when they serve as alpha hit masks;
        // otherwise decode only when hovered/pressed.
        let highlight = item.highlight.as_ref().and_then(|p| {
            let need_alpha = matches!(p.use_.hit_shape, model::HitShape::Alpha { .. });
            if item.highlight_alpha <= 0.0 && !need_alpha {
                return None;
            }
            let img = pictures.frame(p.use_.asset, p.path, p.meta, p.frame, device)?;
            (item.highlight_alpha > 0.0).then_some((
                img,
                p.meta,
                p.size,
                p.use_.inset,
                item.highlight_alpha,
            ))
        });
        let vector = item
            .picture
            .as_ref()
            .and_then(|p| pictures.vector(p.use_.asset, p.path));
        let lit = lit.filter(|_| !item.picture.as_ref().is_some_and(|p| p.meta.frames > 1));
        let art = picture
            .as_ref()
            .and_then(|_| item.picture.as_ref().map(|p| p.size));
        let handle = item.handle.as_ref().and_then(|p| {
            Some((
                pictures.frame(p.use_.asset, p.path, p.meta, 0, device)?,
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
                    let off = pictures.frame(u.asset, path, meta, 0, device);
                    let on =
                        pictures.frame(u.asset, path, meta, usize::from(meta.frames > 1), device);
                    Some((off.zip(on), (size.width, size.height)))
                })
                .collect(),
            _ => Vec::new(),
        };
        let field = matches!(wd.kind, Kind::Xy { .. })
            && item.picture.is_none()
            && (bare || !wd.hide.background);
        let look = item.look;
        let stock_art = look.as_ref().and_then(|l| l.pictures(pictures, device));
        let button_art =
            resolve_button_art(look.as_ref(), bare, wd.hide.background, pictures, device);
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
        let outline = match style.map(|s| &s.font) {
            Some(&model::Font::File(a)) if !words.is_empty() => tree
                .assets
                .get(a.0)
                .and_then(|asset| pictures.outline_font(a, &asset.path)),
            Some(&model::Font::Stock(23))
                if matches!(wd.kind, Kind::Label)
                    && style.is_some_and(|s| s.align == model::Align::Center)
                    && words.contains("  ")
                    && !words.contains('\n') =>
            {
                pictures.outline_font(model::AssetRef(usize::MAX - 10), "@stock/raldo")
            }
            _ => None,
        };
        let words = if outline.is_some() && style.is_some_and(|s| s.font == model::Font::Stock(23))
        {
            words.replace("  ", "   ")
        } else {
            words
        };
        let browser = match &wd.kind {
            Kind::FileSelector {
                base_path,
                files: listed,
                column_width,
                tops,
            } => {
                let cols = files::columns(base_path.as_deref().unwrap_or(""), &wd.text, *listed);
                let lay =
                    files::Layout::of(&cols, *column_width, (r.width / scale, r.height / scale));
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
        let pic_inset = item
            .picture
            .as_ref()
            .map_or([0.0f32, 0.0], |p| p.use_.inset);
        let table_style = wd.table_style.unwrap_or(tree.table_style);

        let deps = (
            lit.map(|(o, (t, peak, over))| (o as u8, t.to_bits(), peak.to_bits(), over)),
            [r.x, r.y, r.width, r.height, scale, device].map(f64::to_bits),
            art.map(|a| [a.width, a.height].map(f64::to_bits)),
            (
                ptr_id(picture.as_ref().map(|(i, _)| i)),
                ptr_id(highlight.as_ref().map(|(i, ..)| i)),
                highlight.as_ref().map(|(_, _, s, inset, alpha)| {
                    (
                        [s.width, s.height].map(f64::to_bits),
                        inset.map(f32::to_bits),
                        alpha.to_bits(),
                    )
                }),
                ptr_id(handle.as_ref().map(|(i, ..)| i)),
                ptr_id(vector.as_ref()),
                pic_inset.map(f32::to_bits),
            ),
            (
                &words,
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
                (
                    wd.colors.background,
                    wd.colors.off,
                    wd.colors.on,
                    wd.colors.peak,
                ),
                (
                    wd.colors.bar,
                    wd.colors.overload,
                    wd.colors.wave,
                    wd.colors.zero_line,
                    wd.meter_range,
                ),
                (
                    wd.table_inner_edge.map(|e| e.visible),
                    table_style_key(table_style),
                    match wd.kind {
                        Kind::Table {
                            columns,
                            range,
                            bipolar,
                            steps_shown,
                            ..
                        } => Some((
                            columns,
                            range.min.to_bits(),
                            range.max.to_bits(),
                            bipolar,
                            steps_shown,
                        )),
                        _ => None,
                    },
                ),
                wd.hide.background,
                bare,
                (
                    wd.waveform.as_ref().map(|v| (v.cursor_us, v.length_us)),
                    wave_key,
                ),
            ),
            ptr_id(glyphs.as_ref()),
            outline.as_ref().map(Font::id),
            stock_art
                .as_ref()
                .map(|art| art.each_ref().map(|i| Arc::as_ptr(i) as usize)),
            (ptr_id(button_art.as_ref()), ptr_id(stock_glyphs.as_ref())),
            (
                wd.text_y,
                wd.value_y,
                wd.menu_arrow,
                item.text_shift,
                wd.active_index,
                browse_key,
                cursors
                    .iter()
                    .map(|c| {
                        c.as_ref().map(|(art, _)| {
                            art.as_ref()
                                .map(|(a, b)| (Arc::as_ptr(a) as usize, Arc::as_ptr(b) as usize))
                        })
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
            (wd.opacity.to_bits(), wd.rotation.to_bits()),
        );
        let memo_id = stable_memo_id(face, wd, tree.page_rect(n), &mut memo_seen);
        let el = ui.memo(memo_id.clone(), deps, |ui| {
            built += 1;
            BUILT.fetch_add(1, Ordering::Relaxed);
            let (w, h) = (r.width, r.height);
            let mut parts = Vec::new();
            if let (Some((img, meta)), Some(a)) = (&picture, art) {
                let [ix, iy] = pic_inset.map(|v| f64::from(v) * scale);
                let pic = match &vector {
                    Some(v) => block(a.width, a.height)
                        .radius(0.)
                        .fill(Fill::Vector(v.clone(), Fit::Fill)),
                    None => sliced(img, meta, (a.width, a.height), scale),
                }
                .at(ix, iy);
                parts.push(if ix > 0. || iy > 0. {
                    clipped(vec![pic], w, h)
                } else {
                    pic
                });
            } else if let Some(face) = stock::label_face(tree, wd, (w, h, scale)) {
                parts.push(face);
            } else if stock {
                parts.push(stock::face(wd, t, (w, h), bare).at(0., 0.));
            }
            if let Some((img, meta, size, inset, alpha)) = &highlight {
                let [ix, iy] = inset.map(|v| f64::from(v) * scale);
                parts.push(
                    sliced(img, meta, (size.width, size.height), scale)
                        .opacity(*alpha)
                        .at(ix, iy),
                );
            }
            if matches!(wd.kind, Kind::Table { .. }) {
                parts.push(
                    stock::table(wd, (w, h), bare, picture.is_some(), table_style).at(0., 0.),
                );
            }
            if let (Some((img, meta, a)), Kind::Slider { orientation, .. }) = (&handle, &wd.kind) {
                let (x, y) = match orientation {
                    model::Orientation::Vertical => (0., (1. - t) * (h - a.height)),
                    model::Orientation::Horizontal => (t * (w - a.width), 0.),
                };
                parts.push(sliced(img, meta, (a.width, a.height), scale).at(x, y));
            }
            let text_layer = if let Some(glyphs) = &glyphs {
                Some(bitmap_words(&words, style, wd, (w, h), scale, glyphs))
            } else if !words.is_empty() {
                let insets = plan::text_insets(style, wd, (h, 1.), &tree.text_policy);
                let atlas_label = if let (Some(glyphs), Some(style)) = (&stock_glyphs, style)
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
                    stack([el.at(scale, scale)]).w(w).h(h).clip().at(0., 0.)
                } else {
                    el.at(0., 0.)
                });
            }
            if let Some((cols, listed, tops, lay)) = &browser {
                parts.push(
                    files::draw(cols, *listed, tops, *lay, (w / scale, h / scale, scale))
                        .at(0., 0.),
                );
            }
            if matches!(wd.kind, Kind::Xy { .. }) {
                let art = |i: u32| cursors.get(i as usize).cloned().flatten();
                parts.push(xy::draw(wd, (w / scale, h / scale, scale), field, &art).at(0., 0.));
            }
            if let Some(v) = wd.waveform.as_ref() {
                let wl = wave::Look::of(wd);
                let px = |v: f64| (v / scale * device).round() as usize;
                let (pw, ph) = (px(w), px(h));
                let pic = ui.memo(
                    format!("{memo_id}-wave"),
                    (wave_key, pw, ph, device.to_bits()),
                    |_| {
                        wave::raster(v, wl, (pw, ph, device))
                            .map_or_else(|| stack(Vec::<El>::new()), |img| image(&img, w, h))
                    },
                );
                parts.push(pic.at(0., 0.));
                if matches!(wd.kind, Kind::Waveform) {
                    parts.extend(wave::cursor(v, &wd.colors, (w, h, scale)));
                }
            }
            if let Some((o, t)) = lit {
                parts.push(meter(&wd.colors, o, t, wd.meter_range, (w, h, scale)).at(0., 0.));
            }
            let (w, h) = look.as_ref().map_or((w, h), |look| {
                parts.extend(look.draw(
                    wd,
                    style,
                    (w, h, scale, device),
                    bare,
                    (stock_art.as_ref(), button_art.as_ref()),
                    stock_glyphs.as_ref(),
                ));
                look.size(w, h, scale)
            });
            stack(parts)
                .w(w)
                .h(h)
                .opacity(wd.opacity)
                .rotation(wd.rotation.to_radians())
        });

        let id = surface(face, n.0);
        let el = if matches!(wd.kind, Kind::ValueEdit { arrows: true, .. })
            && ui.get(id.clone()).hovered
        {
            stack(vec![el.at(0., 0.), stock::steps(r.width, r.height, scale)])
                .w(r.width)
                .h(r.height)
        } else {
            el
        };
        let el = if hovers(wd) || matches!(wd.kind, Kind::MouseArea { .. }) {
            block(MARK, MARK).id(id)
        } else if has_alpha_hit(wd) {
            el
        } else if takes_input(wd) {
            el.id(id)
                .focusable()
                .cursor(Cursor::Hand)
                .named(wd.name.clone())
                .when(!wd.tooltip.is_empty(), |e| e.tip(wd.tooltip.clone()))
        } else {
            el
        };
        let host = tree.scroller(n);
        let o = host.map_or(model::Rect::default(), |v| tree.page_rect(v));
        let lift = f64::from(host.map_or(0, |_| p.background.above));
        let (x, y) = (
            r.x - (o.x * scale).round(),
            r.y - ((o.y + lift) * scale).round(),
        );
        let group = groups.entry(host).or_default();
        group.push(el.at(x, y));
        if wd.viewport.is_some() {
            regions.push((n, host, group.len(), [x, y, r.width, r.height]));
            group.push(block(0., 0.));
        }
    }

    for (v, host, at, [x, y, w, h]) in regions.into_iter().rev() {
        let size = tree.content(v);
        let content = stack(groups.remove(&Some(v)).unwrap_or_default())
            .w(size.width * scale)
            .h(size.height * scale);
        let overflows = size.width * scale > w + 0.5 || size.height * scale > h + 0.5;
        let el = col![content]
            .scroll()
            .when(overflows, |e| e.captures_wheel())
            .w(w)
            .h(h)
            .id(format!("kontra-v-{face}-{}", v.0));
        if let Some(slot) = groups.get_mut(&host).and_then(|g| g.get_mut(at)) {
            *slot = el.at(x, y);
        }
    }
    (
        clipped(groups.remove(&None).unwrap_or_default(), w, h),
        built,
    )
}

fn stable_memo_id(
    face: usize,
    wd: &model::Widget,
    rect: model::Rect,
    seen: &mut HashMap<u64, u32>,
) -> String {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&wd.kind).hash(&mut h);
    if let Some(id) = wd.source_id {
        (0u8, id, &wd.name).hash(&mut h);
    } else if !wd.name.is_empty() {
        (1u8, &wd.name).hash(&mut h);
    } else {
        (2u8, rect.x.round() as i64, rect.y.round() as i64).hash(&mut h);
    }
    let key = h.finish();
    let occ = seen.entry(key).or_insert(0);
    let n = *occ;
    *occ += 1;
    if let Some(id) = wd.source_id
        && n == 0
    {
        format!("kontra-ui-{face}-s{id}")
    } else {
        format!("kontra-ui-{face}-{key:x}-{n}")
    }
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
) -> El {
    let vertical = matches!(o, model::Orientation::Vertical);
    let off = c.off.map_or(Color::srgb(0.1, 0.1, 0.1), color);
    let stripe = color(c.background.unwrap_or(model::Rgba::rgb(METER_STRIPE)));
    let on = c.on.or(c.bar).map_or(Color::srgb(0.45, 0.8, 0.45), color);
    let shown = ranged(t, range);
    let light = if over || shown > 1. {
        color(c.overload.unwrap_or(model::Rgba::rgb(0xFF_0000)))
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
            let el = block(0., 0.).radius(0.).fill(Fill::from(ink));
            if vertical {
                el.w(w).h(px(b) - px(a)).at(0., px(a))
            } else {
                el.w(px(b) - px(a)).h(h).at(px(a), 0.)
            }
        })
        .collect();
    stack(parts).w(w).h(h)
}

fn wallpaper(
    (frame, origin, offset): (u32, u32, i32),
    tall: f64,
    frames: u32,
) -> Vec<(usize, f64)> {
    let row = f64::from(frame) * tall + f64::from(origin) + f64::from(offset);
    let first = if tall > 0. {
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
            note_name(w.number().clamp(0., 127.) as u8)
        }
        Kind::Knob { display, .. } | Kind::ValueEdit { display, .. } => {
            display.format_value(w.number(), true)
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
    let carets = ui.carets(words, geometry.size);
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

fn words_el(
    words: &str,
    style: Option<&model::TextStyle>,
    w: &model::Widget,
    (width, height): (f64, f64),
    (scale, device): (f64, f64),
    font: Option<&Font>,
    policy: &model::TextPolicy,
) -> El {
    let em = if policy.line_pitch == model::LinePitch::FontLineHeight {
        font.map_or(1., kontra_ui_pictures::em_per_height)
    } else {
        1.
    };
    let native_style = style.cloned().map(|mut style| {
        if font.is_some() && style.font == model::Font::Stock(23) {
            style.size = Some(12.);
        }
        style.size = style.size.map(|s| s * em as f32);
        style
    });
    let wght = style.filter(|_| font.is_none()).and_then(|s| s.weight);
    let geometry = plan::text(words, native_style.as_ref(), w, (height, scale, em), policy);
    let (size, line, top, inset) = (geometry.size, geometry.line, geometry.top, geometry.inset);
    let px = if scale > 0. { device / scale } else { 1. };
    let grown = |size: f64| (size * px).max(TEXT_FLOOR) / px;
    let ink = geometry.color.map_or(Color::srgb(1., 1., 1.), color);
    let justify = justify_for(geometry.align);
    let room = (width - inset.0 - inset.1).max(0.);
    let styled_text = |s: &str, sz: f64| {
        let el = text(s.to_owned()).text_size(sz).fill(Fill::from(ink));
        let el = match wght {
            Some(v) => el.text_axis("wght", v),
            None => el,
        };
        match font {
            Some(font) => el.font(font.clone()),
            None => el,
        }
    };
    if geometry.multiline {
        let lines: Vec<El> = words
            .split('\n')
            .enumerate()
            .map(|(n, line_words)| {
                row([styled_text(line_words.trim_end_matches('\r'), size)])
                    .align(Align::Center)
                    .justify(justify)
                    .w(room)
                    .h(line)
                    .at(inset.0, top + n as f64 * line)
            })
            .collect();
        return clipped(lines, width, height);
    }
    if let model::TextFit::Squash { min_scale } = policy.fit
        && let Some((f, sx)) = font
            .and_then(|f| Some((f, room / kontra_ui_pictures::line_width(f, words, size)?)))
            .filter(|&(_, sx)| (f64::from(min_scale)..1.).contains(&sx))
    {
        let draws = kontra_ui_pictures::squashed(f, words, size, sx, top + line / 2., ink);
        let el = canvas(move |_| draws.clone())
            .w(room)
            .h(height)
            .at(inset.0, 0.);
        return clipped(vec![el], width, height);
    }
    let (inner, line_h) = if matches!(policy.fit, model::TextFit::Clip) {
        (styled_text(words, size).lines(1).min_w(0.), line)
    } else {
        let small = size * px < TEXT_FLOOR;
        let line_h = if small {
            line.max(grown(size) * 1.25)
        } else {
            line
        };
        let mut steps = Vec::new();
        if small {
            steps.extend([1., 0.9, 0.8].map(|k| styled_text(words, grown(size * k))));
        }
        steps.extend([
            styled_text(words, size),
            styled_text(words, size * 0.9),
            styled_text(words, size * 0.8),
            styled_text(words, size * 0.75).lines(1).min_w(0.),
        ]);
        (fits(steps).h(line_h), line_h)
    };
    let el = row([inner])
        .align(Align::Center)
        .justify(justify)
        .w(room)
        .h(line_h)
        .at(inset.0, top);
    clipped(vec![el], width, height)
}

fn sliced(
    img: &Arc<morf::prelude::Image>,
    meta: &model::ImageMeta,
    (w, h): (f64, f64),
    scale: f64,
) -> El {
    match plan::slices(meta, (img.width, img.height), (w, h), scale) {
        plan::Slices::Whole => image(img, w, h),
        plan::Slices::Pieces(slices) => {
            let pieces: Vec<El> = slices
                .into_iter()
                .filter_map(|slice| {
                    let [sx, sy, sw, sh] = slice.source;
                    let [x, y, width, height] = slice.destination;
                    Some(
                        image(
                            &kontra_ui_pictures::crop(img, (sx, sy), (sw, sh))?,
                            width,
                            height,
                        )
                        .at(x, y),
                    )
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
        .filter_map(|p| Some(image(glyphs.get(p.index)?, p.width, line).at(p.x, p.y)))
        .collect();
    clipped(layers, width, height)
}

fn image(img: &Arc<morf::prelude::Image>, w: f64, h: f64) -> El {
    block(w, h)
        .radius(0.)
        .fill(Fill::Image(img.clone(), Fit::Fill))
}

pub fn color(c: model::Rgba) -> Color {
    Color::srgba(
        f32::from(c.r) / 255.,
        f32::from(c.g) / 255.,
        f32::from(c.b) / 255.,
        f32::from(c.a) / 255.,
    )
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod lifecycle_memo_tests {
    use super::*;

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
        ui.frame(el, size, morf::input::Input::default(), 1. / 60.)
            .unwrap();
        let (el, idle_built) = page(&mut ui, 0, &tree, PageRef(0), &mut pics, (1., &[]));
        assert_eq!(idle_built, 0);
        ui.frame(el, size, morf::input::Input::default(), 1. / 60.)
            .unwrap();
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
        ui.frame(el, size, morf::input::Input::default(), 1. / 60.)
            .unwrap();
    }
}
