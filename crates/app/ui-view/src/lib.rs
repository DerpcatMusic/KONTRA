//! The Original view: one page of a tree, drawn as its source drew it.
//!
//! The page colour, the wallpaper from the skin offset down, then every
//! shown widget in draw order at its page position, scaled. Each widget is
//! a memo keyed by what it draws, so a frame where nothing moved rebuilds
//! nothing and a script write rebuilds the widgets it touched only.

use std::sync::Arc;

use kontra_ui_model::{self as model, Interface, Kind, PageRef, Presentation, Role};
use morf::prelude::*;

use kontra_ui_pictures::Pictures;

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

/// One channel of a meter as it shows: the lit fraction, the peak line's,
/// and whether the overload light is on; and the same ballistics mirrored
/// (falls at once, rises slowly, holds its lowest) for an inverted range.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    pub level: f64,
    pub peak: f64,
    pub over: bool,
    pub low: f64,
    pub trough: f64,
}

/// The id of widget `n`'s surface on face `face` (a rack part): every
/// face's ids are its own, so two open parts never share one.
pub fn surface(face: usize, n: usize) -> String {
    format!("kontra-w-{face}-{n}")
}

/// A marker's side: the least the scene keeps a surface for, too small for
/// any press to land on.
const MARK: f64 = 0.01;

/// Whether a widget is a hover area: set while the pointer is over it,
/// taking no press (a native page's `on_hover_gesture`).
pub fn hovers(w: &model::Widget) -> bool {
    !w.intercepts_mouse && matches!(w.kind, Kind::Button { momentary: true })
}

/// Whether a widget of `kind` takes the pointer.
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

/// `note`'s name with middle C as C3, as samplers name it.
#[must_use]
pub fn note_name(note: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let name = NAMES.get(usize::from(note % 12)).copied().unwrap_or("?");
    format!("{name}{}", i32::from(note / 12) - 2)
}

/// The rectangle from `(x0, y0)` to `(x1, y1)` as a closed path.
pub fn rect_path(x0: f64, y0: f64, x1: f64, y1: f64) -> Path {
    Path::polyline(
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Point::new(x, y)),
        true,
    )
}

/// The smallest text, in device pixels, a library's words draw at once the
/// window is scaled below their size.
const TEXT_FLOOR: f64 = 8.;

/// Text size where the source sets none, in source pixels.
const TEXT: f64 = 11.;

/// Library widgets built (not kept) in this process, for probes and tests.
static BUILT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many library widgets [`page`] built rather than kept, process-wide.
#[must_use]
pub fn widgets_built() -> usize {
    BUILT.load(std::sync::atomic::Ordering::Relaxed)
}

/// `page` of `tree` at `scale` view points per source pixel, and how many
/// widgets this frame built rather than kept. `face` scopes its ids: each
/// face drawn in one frame (a rack part) needs its own. `level` (what
/// each meter source shows, left and right: the part's output, then each
/// instrument bus; crate::meter) lights its level meters.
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

/// [`page`] in `look`: [`Presentation::Kontra`] draws each control where
/// it sits in KONTRA's stock look, on the page's wallpaper and background
/// art.
pub fn page_as(
    ui: &mut Ui,
    face: usize,
    tree: &Interface,
    page: PageRef,
    pictures: &mut Pictures,
    (scale, level): (f64, &[[Shown; 2]]),
    look: Presentation,
) -> (El, usize) {
    let bare = look == Presentation::Kontra;
    // Pointer state is an input to the otherwise pure draw projection: a
    // source button's or switch's held and hover frames (Kontakt's six-frame
    // strips), and a picture the script shows under the pointer (UVI's
    // `overImage`, `overPressedImage`).
    let (mut pressed, mut hovered) = (Vec::new(), Vec::new());
    for (n, w) in tree.widgets.iter().enumerate() {
        let strip = w
            .images
            .iter()
            .any(|i| i.strip_mode == model::StripMode::SixStateKontakt);
        let state_font = w.state_styles[1..].iter().any(Option::is_some);
        let shifts = w.text_shift_on_press && matches!(w.kind, Kind::Button { .. } | Kind::Switch);
        let art = (w.images.iter()).any(|i| matches!(i.role, Role::Hover | Role::HoverPressed));
        if !(strip || state_font || shifts || art) || !tree.visible(model::WidgetRef(n)) {
            continue;
        }
        let response = ui.get(surface(face, n));
        if (strip || state_font || shifts)
            && response.held
            && response.button == Some(Button::Primary)
        {
            pressed.push(model::WidgetRef(n));
        }
        if response.hovered {
            hovered.push(model::WidgetRef(n));
        }
    }
    let Some(plan) = plan::page(tree, page, bare, scale, (&pressed, &hovered)) else {
        return (block(0., 0.), 0);
    };
    let p = plan.source;
    let mut built = 0;
    let (w, h) = (plan.size.width, plan.size.height);
    // Pictures decode at the pixels they cover on the device.
    let device = scale * ui.scale().unwrap_or(1.);
    let mut layers = vec![
        block(w, h)
            .radius(0.)
            .fill(
                p.background
                    .color
                    .map_or(Fill::from(Color::srgb(0., 0., 0.)), |c| {
                        Fill::from(color(c))
                    }),
            )
            .at(0., 0.),
    ];
    if let Some((a, (path, meta))) = p
        .background
        .image
        .and_then(|a| Some((a, image_asset(tree, a)?)))
    {
        let b = &p.background;
        let skin = (b.frame, b.top_row(), b.offset_y.max(0));
        for (n, y) in wallpaper(skin, meta.size.map_or(0., |s| s.height), meta.frames) {
            let Some(img) = pictures.frame(a, path, meta, n, device) else {
                continue;
            };
            // Its own size, whatever pixels it decoded at.
            let size = meta.size.unwrap_or(model::Size {
                width: f64::from(img.width),
                height: f64::from(img.height),
            });
            layers.push(
                image(&img, size.width * scale, size.height * scale).at(0., (y * scale).round()),
            );
        }
    }
    // A scrolling region's content, by region; the page is `None`.
    let mut groups = std::collections::HashMap::from([(None, layers)]);
    let mut regions = Vec::new();
    let mut memo_seen = std::collections::HashMap::<u64, u32>::new();
    for item in plan.widgets {
        let bare = item.bare;
        let n = item.index;
        let r = item.rect;
        let wd = item.source;
        let lit = match wd.kind {
            Kind::LevelMeter {
                orientation,
                channel: Some(c),
                bus,
            } => {
                let from = level.get(bus.map_or(0, |b| usize::from(b) + 1));
                let shown = from.and_then(|l| l.get(usize::from(c)));
                let inverted = wd.meter_range.is_some_and(|[min, max]| max < min);
                Some((
                    orientation,
                    lit(shown.copied().unwrap_or_default(), inverted),
                ))
            }
            _ => None,
        };
        // A meter with a picture strip shows the frame for its level (a UVI
        // AudioMeter's animated VU) instead of a bar.
        let stepped = |p: &plan::Picture| match lit {
            Some((_, (t, ..))) if p.meta.frames > 1 => {
                (t * f64::from(p.meta.frames - 1)).round() as usize
            }
            _ => p.frame,
        };
        let picture = item.picture.as_ref().and_then(|p| {
            Some((
                pictures.frame(p.use_.asset, p.path, p.meta, stepped(p), device)?,
                p.meta,
            ))
        });
        let vector = (item.picture.as_ref()).and_then(|p| pictures.vector(p.use_.asset, p.path));
        let lit = lit.filter(|_| !item.picture.as_ref().is_some_and(|p| p.meta.frames > 1));
        let art = picture
            .as_ref()
            .and_then(|_| item.picture.as_ref().map(|p| p.size));
        let style = item.style;
        let t = item.position;
        let handle = item.handle.as_ref().and_then(|p| {
            Some((
                pictures.frame(p.use_.asset, p.path, p.meta, 0, device)?,
                p.meta,
                p.size,
            ))
        });
        // A pad's cursor pictures, by cursor: inactive and active frames
        // (none while they decode, or if they fail), and the size the
        // pointer hits (xy::art_size) whether they show or not.
        let cursors: Vec<Option<xy::Cursor>> = match wd.kind {
            Kind::Xy { cursors, .. } if !bare => (0..cursors)
                .map(|i| {
                    let u = (wd.images.iter())
                        .find(|u| u.role == model::Role::Handle && u.part == i)?;
                    let (path, meta) = image_asset(tree, u.asset)?;
                    let size = meta.size?;
                    let lit = usize::from(meta.frames > 1);
                    let off = pictures.frame(u.asset, path, meta, 0, device);
                    let on = pictures.frame(u.asset, path, meta, lit, device);
                    Some((off.zip(on), (size.width, size.height)))
                })
                .collect(),
            _ => Vec::new(),
        };
        let field = matches!(wd.kind, Kind::Xy { .. })
            && item.picture.is_none()
            && (bare || !wd.hide.background);
        let look = item.look;
        let stock_art = look
            .as_ref()
            .and_then(|look| look.pictures(pictures, device));
        let button_art = look.as_ref().and_then(|look| match look {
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
            stock::Look::Field { .. } if bare || !wd.hide.background => pictures.frame(
                model::AssetRef(usize::MAX - 7),
                "@stock/field",
                model::ImageMeta::default(),
                0,
                device,
            ),
            _ => None,
        });
        let stock_glyphs = look.as_ref().and_then(|look| match look {
            stock::Look::Field { .. }
                if style.is_some_and(|s| s.font == model::Font::Stock(13)) =>
            {
                pictures.font(model::AssetRef(usize::MAX - 4), "@stock/font13")
            }
            // A lit button keeps font 12's own atlas; in the stock font it
            // draws the 9 px pixel font as an unlit one does, in dark ink
            // (the reference 8.13, tools/ksp-ui fields page, lit switches).
            stock::Look::Button { on: true, .. }
                if button_art.is_some()
                    && style.is_some_and(|s| s.font == model::Font::Stock(12)) =>
            {
                pictures.font(model::AssetRef(usize::MAX - 6), "@stock/font12")
            }
            stock::Look::Knob { .. } if stock_art.is_some() => {
                pictures.font(model::AssetRef(usize::MAX - 3), "@stock/font")
            }
            _ => None,
        });
        let stock_glyphs = stock_glyphs.or_else(|| {
            // A field with no font set draws in font 0 too (the reference
            // 8.13, tools/ksp-ui fields page); a label without one keeps
            // its own default face.
            let field = matches!(
                look,
                Some(
                    stock::Look::Button { .. }
                        | stock::Look::Menu { .. }
                        | stock::Look::Field { .. }
                )
            );
            let atlas = match style.map(|s| &s.font) {
                // A field in fonts 1 or 13 draws its words as a label does
                // (`stock::label_words`).
                Some(model::Font::Stock(id)) if field => pixel_atlas(*id),
                Some(model::Font::Stock(id)) => stock_atlas(*id),
                None if field => pixel_atlas(0),
                _ => None,
            };
            match atlas {
                Some((id, path)) if field || matches!(wd.kind, Kind::Label | Kind::TextEdit) => {
                    pictures.font(model::AssetRef(id), path)
                }
                _ => None,
            }
        });
        let stock = item.stock;
        let words = item.words;
        let glyphs = match style.map(|s| &s.font) {
            Some(&model::Font::Bitmap(a)) if !words.is_empty() => {
                (tree.assets.get(a.0)).and_then(|asset| pictures.font(a, &asset.path))
            }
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
        // A file selector's open columns, read from disk, and where they sit.
        let browser = match &wd.kind {
            Kind::FileSelector {
                base_path,
                files: listed,
                column_width,
                tops,
            } => {
                let cols = files::columns(base_path.as_deref().unwrap_or(""), &wd.text, *listed);
                let size = (r.width / scale, r.height / scale);
                let lay = files::Layout::of(&cols, *column_width, size);
                Some((cols, *listed, tops.clone(), lay))
            }
            _ => None,
        };
        let browse_key = browser.as_ref().map(|(cols, _, tops, _)| {
            let open = cols
                .iter()
                .map(|c| (Arc::as_ptr(&c.entries).cast::<()>() as usize, c.picked));
            (open.collect::<Vec<_>>(), tops.clone())
        });
        // What the waveform raster draws: its look and its data's contents.
        let wave_key = wd.waveform.as_ref().map(|v| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (&v.peaks, &v.density, &v.frames).hash(&mut h);
            (h.finish(), v.frame, v.xray, v.alpha, wave::Look::of(wd))
        });
        let pic_inset = item
            .picture
            .as_ref()
            .map_or([0.0f32, 0.0], |p| p.use_.inset);
        let table_style = wd.table_style.unwrap_or(tree.table_style);
        let table_style_key = (
            table_style.frame_rim,
            match table_style.inner_edge {
                model::TableGap::Adaptive => (0u8, 0u32, 0u32),
                model::TableGap::CellEdges {
                    gap_px,
                    seamless_overlap_px,
                } => (1u8, gap_px.to_bits(), seamless_overlap_px.to_bits()),
            },
            table_style.min_zero_bar_px.to_bits(),
            table_style.draw_zero_line,
        );
        let text_policy_key = (
            match tree.text_policy.line_pitch {
                model::LinePitch::Ratio(r) => (0u8, r.to_bits()),
                model::LinePitch::FontLineHeight => (1u8, 0u64),
            },
            tree.text_policy.vertical_align as u8,
            tree.text_policy.label_inset.map(f32::to_bits),
            tree.text_policy.control_inset.map(f32::to_bits),
            tree.text_policy.menu_inset.map(f32::to_bits),
            tree.text_policy.menu_arrow_height_factor.to_bits(),
            match tree.text_policy.fit {
                model::TextFit::StepDown => (0u8, 0u32),
                model::TextFit::Squash { min_scale } => (1u8, min_scale.to_bits()),
                model::TextFit::Clip => (2u8, 0u32),
            },
        );
        let deps = (
            lit.map(|(o, (t, peak, over))| (o as u8, t.to_bits(), peak.to_bits(), over)),
            [r.x, r.y, r.width, r.height, scale, device].map(f64::to_bits),
            art.map(|a| [a.width, a.height].map(f64::to_bits)),
            (
                picture.as_ref().map(|(i, _)| Arc::as_ptr(i) as usize),
                handle.as_ref().map(|(i, ..)| Arc::as_ptr(i) as usize),
                vector.as_ref().map(|v| Arc::as_ptr(v) as usize),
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
                    wd.table_inner_edge.map(|edge| edge.visible),
                    table_style_key,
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
                    (wd.waveform.as_ref()).map(|v| (v.cursor_us, v.length_us)),
                    wave_key,
                ),
            ),
            glyphs
                .as_ref()
                .map(|g| Arc::as_ptr(g).cast::<()>() as usize),
            outline.as_ref().map(Font::id),
            stock_art
                .as_ref()
                .map(|art| art.each_ref().map(|image| Arc::as_ptr(image) as usize)),
            (
                button_art.as_ref().map(|image| Arc::as_ptr(image) as usize),
                stock_glyphs
                    .as_ref()
                    .map(|g| Arc::as_ptr(g).cast::<()>() as usize),
            ),
            (
                wd.text_y,
                wd.value_y,
                wd.menu_arrow,
                item.text_shift,
                wd.active_index,
                browse_key,
                (cursors.iter())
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
                text_policy_key,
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
            BUILT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (w, h) = (r.width, r.height);
            let mut parts = Vec::new();
            if let (Some((img, meta)), Some(a)) = (&picture, art) {
                let [ix, iy] = pic_inset.map(|v| f64::from(v) * scale);
                let image = match &vector {
                    Some(v) => block(a.width, a.height)
                        .radius(0.)
                        .fill(Fill::Vector(v.clone(), Fit::Fill)),
                    None => sliced(img, meta, (a.width, a.height), scale),
                }
                .at(ix, iy);
                // Drawn whole at its own size, clipped only by the control.
                parts.push(if ix > 0. || iy > 0. {
                    stack([image]).w(w).h(h).radius(0.).clip()
                } else {
                    image
                });
            } else if let Some(face) = stock::label_face(tree, wd, (w, h, scale)) {
                parts.push(face);
            } else if stock {
                parts.push(stock::face(wd, t, (w, h), bare).at(0., 0.));
            }
            if matches!(wd.kind, Kind::Table { .. }) {
                parts.push(
                    stock::table(wd, (w, h), bare, picture.is_some(), table_style).at(0., 0.),
                );
            }
            // A slider's handle rides its track over its picture: bottom to
            // top, left to right.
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
                    // The atlas is laid out in whole font pixels.
                    && [insets.0, insets.1].into_iter().all(|i| i >= 0. && i.fract() == 0.)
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
                let at = (w / scale, h / scale, scale);
                parts.push(files::draw(cols, *listed, tops, *lay, at).at(0., 0.));
            }
            if matches!(wd.kind, Kind::Xy { .. }) {
                let art = |i: u32| cursors.get(i as usize).cloned().flatten();
                parts.push(xy::draw(wd, (w / scale, h / scale, scale), field, &art).at(0., 0.));
            }
            if let Some(v) = wd.waveform.as_ref() {
                // Rasterised once per size and look; the cursor rides over it.
                let wl = wave::Look::of(wd);
                let px = |v: f64| (v / scale * device).round() as usize;
                let (pw, ph) = (px(w), px(h));
                let key = (wave_key, pw, ph, device.to_bits());
                let id = format!("{memo_id}-wave");
                let pic = ui.memo(id, key, |_| match wave::raster(v, wl, (pw, ph, device)) {
                    Some(img) => block(w, h).radius(0.).fill(Fill::Image(img, Fit::Fill)),
                    None => stack(Vec::<El>::new()),
                });
                parts.push(pic.at(0., 0.));
                // A wavetable shows no play cursor (probe/wave.ksp).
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
        // A control takes the pointer under its own id (crate::input), and
        // hovering it shows its help text (`set_control_help`).
        let id = surface(face, n.0);
        // Its arrows show while the pointer is over it.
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
            // Marks where it is and takes no press: input reads the pointer,
            // or a file dragged over it, against it (crate::input). Not
            // 0 by 0: the scene keeps no surface for an empty frame, and
            // then nothing would ever be over it.
            block(MARK, MARK).id(id)
        } else if takes_input(wd) {
            let el = el
                .id(id)
                .focusable()
                .cursor(Cursor::Hand)
                .named(wd.name.clone());
            if wd.tooltip.is_empty() {
                el
            } else {
                el.tip(wd.tooltip.clone())
            }
        } else {
            el
        };
        let host = tree.scroller(n);
        let o = host.map_or(model::Rect::default(), |v| tree.page_rect(v));
        // A region's own place carries the band above the page, as `r` does.
        let lift = f64::from(host.map_or(0, |_| p.background.above));
        // Less the region's own snapped corner (plan::snapped), so its
        // children stay on the whole pixels they were snapped to.
        let (x, y) = (
            r.x - (o.x * scale).round(),
            r.y - ((o.y + lift) * scale).round(),
        );
        let group = groups.entry(host).or_insert_with(Vec::new);
        group.push(el.at(x, y));
        if wd.viewport.is_some() {
            regions.push((n, host, group.len(), [x, y, r.width, r.height]));
            group.push(block(0., 0.));
        }
    }
    // Innermost first, each into its slot: clipped, scrolled by wheel and bar.
    for (v, host, at, [x, y, w, h]) in regions.into_iter().rev() {
        let size = tree.content(v);
        let content = stack(groups.remove(&Some(v)).unwrap_or_default());
        let content = content.w(size.width * scale).h(size.height * scale);
        let id = format!("kontra-v-{face}-{}", v.0);
        // Capture the wheel only when this viewport actually overflows, so a
        // non-scrolling viewport never traps the rack's wheel. Placing
        // `captures_wheel` directly on the scroll surface lets it scroll first
        // and still trap exhausted wheel events from the rack underneath.
        let overflows = size.width * scale > w + 0.5 || size.height * scale > h + 0.5;
        let el = col![content]
            .scroll()
            .when(overflows, |e| e.captures_wheel())
            .w(w)
            .h(h)
            .id(id);
        if let Some(slot) = groups.get_mut(&host).and_then(|g| g.get_mut(at)) {
            *slot = el.at(x, y);
        }
    }
    let layers = groups.remove(&None).unwrap_or_default();
    (stack(layers).w(w).h(h).radius(0.).clip(), built)
}

/// Stable, non-positional widget memo identity keyed by `source_id`, widget
/// kind/name, or unscaled page position (with an occurrence suffix for
/// duplicates) so Conflux `native_ui` splices shifting widget indices do not
/// bust unrelated widget memos.
fn stable_memo_id(
    face: usize,
    wd: &model::Widget,
    rect: model::Rect,
    seen: &mut std::collections::HashMap<u64, u32>,
) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(&wd.kind).hash(&mut h);
    if let Some(id) = wd.source_id {
        0u8.hash(&mut h);
        id.hash(&mut h);
        wd.name.hash(&mut h);
    } else if !wd.name.is_empty() {
        1u8.hash(&mut h);
        wd.name.hash(&mut h);
    } else {
        2u8.hash(&mut h);
        (rect.x.round() as i64, rect.y.round() as i64).hash(&mut h);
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

/// What a meter lights (crate::meter), in steps of a hundredth so a frame
/// redraws only when the bar or its peak line moves.
// ponytail: a group, insert or main FX meter (gain reduction) reads the
// part's output; a group sum or a compressor's reduction when a library
// needs one (Morphology's group meters).
/// Kontakt runs a meter's ballistics on what it shows, after its range
/// (probe/wave.ksp: an inverted meter's line holds above its bar), so an
/// inverted one shows the mirrored level and its trough.
fn lit(s: Shown, inverted: bool) -> (f64, f64, bool) {
    let step = |x: f64| (x * 100.).round() / 100.;
    if inverted {
        (step(s.low), step(s.trough), s.over)
    } else {
        (step(s.level), step(s.peak), s.over)
    }
}

/// The overload light at a meter's far end, in points.
const METER_LIGHT: f64 = 3.;
/// The lighter of the stripes a meter's unlit run alternates with OFF.
const METER_STRIPE: u32 = 0x5E_5E5E;

/// Where `t` (0 to 1 of the meter's default 0 to 1000000) shows on a meter
/// of `range` (`RANGE_MIN`, `RANGE_MAX`; max below min inverts it).
pub(crate) fn ranged(t: f64, range: Option<[i32; 2]>) -> f64 {
    match range {
        Some([min, max]) if min != max => {
            (t * 1e6 - f64::from(min)) / (f64::from(max) - f64::from(min))
        }
        _ => t,
    }
}

/// A level meter lit to `t` on `range`, as Kontakt 8 draws one (oracle,
/// probe/wave.ksp at 100 %): from the bottom when vertical, from the left
/// otherwise, in its ON colour; its unlit run in 1 px stripes of its OFF
/// colour and #5E5E5E; the last 3 px an overload light, OFF until the level
/// runs past the range's end or clips (then its OVERLOAD colour, red when
/// unset); a 1 px line in its PEAK colour, if set, at the held peak.
fn meter(
    c: &model::Colors,
    o: model::Orientation,
    (t, peak, over): (f64, f64, bool),
    range: Option<[i32; 2]>,
    (w, h, s): (f64, f64, f64),
) -> El {
    let vertical = matches!(o, model::Orientation::Vertical);
    let off = c.off.map_or(Color::srgb(0.1, 0.1, 0.1), color);
    // ponytail: BG_COLOR as the lighter stripe is unprobed (#5E5E5E unset).
    let stripe = color(c.background.unwrap_or(model::Rgba::rgb(METER_STRIPE)));
    let on = c.on.or(c.bar).map_or(Color::srgb(0.45, 0.8, 0.45), color);
    let shown = ranged(t, range);
    let light = if over || shown > 1. {
        color(c.overload.unwrap_or(model::Rgba::rgb(0xFF_0000)))
    } else {
        off
    };
    // Along the meter, in points from its top (vertical) or left edge.
    let long = if vertical { h } else { w } / s;
    let bar = (long - METER_LIGHT).max(0.);
    let lit = (bar * shown.clamp(0., 1.)).round();
    let mut runs: Vec<(f64, f64, Color)> = Vec::new();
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

/// The wallpaper frames a page shows and where each one's top sits on it.
/// The page starts below the header (`origin`) and the skin offset, which
/// run through the file across its frames of height `tall`
/// (`set_skin_offset`), so the page may straddle two frames.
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

/// `w`'s value as its display policy formats it: the script's label, else
/// the value over the display ratio with its unit.
pub fn readout(w: &model::Widget) -> String {
    if w.hide.value {
        return String::new();
    }
    if let Some(t) = &w.value_text {
        return t.clone();
    }
    match &w.kind {
        // Ratio 0 ($VALUE_EDIT_MODE_NOTE_NAMES) names the note.
        Kind::ValueEdit { display, .. } if display.ratio == 0. => {
            note_name(w.number().clamp(0., 127.) as u8)
        }
        Kind::Knob { display, .. } | Kind::ValueEdit { display, .. } => {
            display.format_value(w.number(), true)
        }
        _ => String::new(),
    }
}

/// A stock knob's name: its text, else its variable's.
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

/// The installed Kontakt glyph atlas a stock font id draws from:
/// the 9 px pixel font's family (same advances and cell in the Kontakt 8
/// oracle). The 13 px family, font 12 among it, runs 6 % tighter than the
/// font 12 and 13 atlases, so it draws in the outline face at its weight.
fn pixel_atlas(id: i32) -> Option<(usize, &'static str)> {
    matches!(id, 0 | 2 | 3 | 4 | 6 | 8 | 9 | 10 | 11 | 15 | 26)
        .then_some((usize::MAX - 3, "@stock/font"))
}

/// The atlas a stock font id's label draws from: the pixel font's family,
/// or fonts 1 and 13 cut from the installed face they are drawn in (the
/// reference 8.13, text probe). Without that face they keep the outline
/// face.
fn stock_atlas(id: i32) -> Option<(usize, &'static str)> {
    match id {
        1 => Some((usize::MAX - 11, "@stock/face11")),
        13 => Some((usize::MAX - 12, "@stock/face10")),
        _ => pixel_atlas(id),
    }
}

/// How wide a space runs in a stock atlas label: 3 px in the pixel font's
/// family (probed in Kontakt 8), the face's own advance otherwise.
fn atlas_space(font: &model::Font, glyphs: &kontra_ui_pictures::Glyphs) -> u32 {
    match font {
        model::Font::Stock(id) if pixel_atlas(*id).is_some() => 3,
        _ => glyphs.get(usize::from(b' ')).map_or(3, |g| g.width),
    }
}

/// Where a stock atlas label's cell top sits: the pixel font's at its
/// TEXTPOS_Y, 2 px without one; fonts 1 and 13 2 px under TEXTPOS_Y, which
/// counts as 0 when unset (the reference 8.13: font 13 at TEXTPOS_Y 0 and
/// unset put the baseline 10 px down; the text probe and a library's
/// key switch labels).
fn atlas_top(font: &model::Font, text_y: Option<i32>) -> Option<i32> {
    match font {
        model::Font::Stock(id) if pixel_atlas(*id).is_some() => text_y,
        _ => Some(text_y.unwrap_or(0) + 2),
    }
}

/// An image asset's path and layout.
fn image_asset(tree: &Interface, a: model::AssetRef) -> Option<(&str, model::ImageMeta)> {
    let asset = tree.assets.get(a.0)?;
    match asset.kind {
        model::AssetKind::Image(m) => Some((asset.path.as_str(), m)),
        _ => None,
    }
}

/// The character of widget `w`'s one-line words under `x` (view units from
/// its left edge, the widget `width` wide at `scale`): its words placed as
/// [`words_el`] draws them (the plan's size, inset and alignment) and hit
/// against the scene font's own caret positions.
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
    let at = x - left;
    // The character under the pointer starts at the last boundary left of it.
    let byte = (carets.iter())
        .filter(|c| c.1 <= at && c.0 < words.len())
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
    // When line pitch is FontLineHeight (JUCE/UVI), the authored size is line
    // height: draw at the em that fills it.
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
    // Variable-font weight axis from TextStyle::weight when using the default face.
    let wght = style.filter(|_| font.is_none()).and_then(|s| s.weight);
    let weigh = |el: El| match wght {
        Some(v) => el.text_axis("wght", v),
        None => el,
    };
    let geometry = plan::text(words, native_style.as_ref(), w, (height, scale, em), policy);
    let size = geometry.size;
    // Device pixels per view unit.
    let px = if scale > 0. { device / scale } else { 1. };
    // Below TEXT_FLOOR device pixels (a window scaled down), words grow
    // back to it where they still fit their own room, else keep their size
    // (compared at 50 % on Conflux and Areia against an unconditional floor,
    // which ran neighbours together, and whole-pixel sizes, which read no
    // better: PluginArtifacts/KONTRA/ui-parity/batch-20261114/floor).
    let grown = |size: f64| (size * px).max(TEXT_FLOOR) / px;
    let ink = geometry.color.map_or(Color::srgb(1., 1., 1.), color);
    let align = geometry.align;
    let line = geometry.line;
    let top = geometry.top;
    let inset = geometry.inset;
    if geometry.multiline {
        let lines = words
            .split('\n')
            .enumerate()
            .map(|(n, words)| {
                let el = weigh(
                    text(words.trim_end_matches('\r').to_owned())
                        .text_size(size)
                        .fill(Fill::from(ink)),
                );
                let el = match font {
                    Some(font) => el.font(font.clone()),
                    None => el,
                };
                row([el])
                    .align(Align::Center)
                    .justify(match align {
                        model::Align::Left => Justify::Start,
                        model::Align::Center => Justify::Center,
                        model::Align::Right => Justify::End,
                    })
                    .w((width - inset.0 - inset.1).max(0.))
                    .h(line)
                    .at(inset.0, top + n as f64 * line)
            })
            .collect::<Vec<_>>();
        return stack(lines).w(width).h(height).radius(0.).clip();
    }
    let room = (width - inset.0 - inset.1).max(0.);
    if let model::TextFit::Squash { min_scale } = policy.fit {
        let squash = font
            .and_then(|f| Some((f, room / kontra_ui_pictures::line_width(f, words, size)?)))
            .filter(|&(_, sx)| (f64::from(min_scale)..1.).contains(&sx));
        if let Some((f, sx)) = squash {
            let draws = kontra_ui_pictures::squashed(f, words, size, sx, top + line / 2., ink);
            let el = canvas(move |_| draws.clone())
                .w(room)
                .h(height)
                .at(inset.0, 0.);
            return stack([el]).w(width).h(height).radius(0.).clip();
        }
    }
    let sized = |size: f64| {
        let el = weigh(text(words.to_owned()).text_size(size).fill(Fill::from(ink)));
        match font {
            Some(font) => el.font(font.clone()),
            None => el,
        }
    };
    if matches!(policy.fit, model::TextFit::Clip) {
        let el = row([sized(size).lines(1).min_w(0.)])
            .align(Align::Center)
            .justify(match align {
                model::Align::Left => Justify::Start,
                model::Align::Center => Justify::Center,
                model::Align::Right => Justify::End,
            })
            .w(room)
            .h(line)
            .at(inset.0, top);
        return stack([el]).w(width).h(height).radius(0.).clip();
    }
    // Step down to fit rather than cut words (v1 `TextFont::fit`).
    let said = |k: f64| sized(size * k);
    let small = size * px < TEXT_FLOOR;
    let line = if small {
        line.max(grown(size) * 1.25)
    } else {
        line
    };
    // A candidate that wraps is taller than the line, so it loses.
    let mut steps: Vec<El> = Vec::new();
    if small {
        steps.extend([1., 0.9, 0.8].map(|k| sized(grown(size * k))));
    }
    steps.extend([
        said(1.),
        said(0.9),
        said(0.8),
        said(0.75).lines(1).min_w(0.),
    ]);
    let el = row([fits(steps).h(line)])
        .align(Align::Center)
        .justify(match align {
            model::Align::Left => Justify::Start,
            model::Align::Center => Justify::Center,
            model::Align::Right => Justify::End,
        })
        .w(room)
        .h(line)
        .at(inset.0, top);
    stack([el]).w(width).h(height).radius(0.).clip()
}

/// A picture's frame on a control `w` by `h` points, as Kontakt draws a
/// resizable one (KSP manual, `$CONTROL_PAR_PICTURE`): its Fixed Top,
/// Bottom, Left and Right areas stay intact and only the rest stretches,
/// so a rounded button or a glow keeps its ends. `scale` is points per
/// picture pixel. A picture without fixed areas along an axis stretches
/// whole along it.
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

/// Words in a library's picture font, as v1 drew them (`src/ui/perf_view.rs`
/// `bitmap_words`): each glyph its own advance, pixels and alpha, scaled
/// with the face, never refitted through an outline font. Explicit newlines
/// start another row, including empty rows.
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
    let layers = placements
        .into_iter()
        .filter_map(|p| Some(image(glyphs.get(p.index)?, p.width, line).at(p.x, p.y)))
        .collect::<Vec<_>>();
    stack(layers).w(width).h(height).radius(0.).clip()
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
