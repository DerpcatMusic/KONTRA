//! Kontakt's own drawing of a script control with no picture: a dark
//! button that turns light when on, a dark field reading `Title:  value`,
//! a dark menu box with its arrow, the round knob with its title and value
//! boxes beside it (shades measured on Kontakt 8's Pacific page), and a
//! fader, a text field and the bars of a table (v1 `0cb7a8a0:src/ui/perf_view.rs`).

use kontra_design::{place_at, srgb, srgba};
use kontra_ui_model::{self as model, Interface, Kind, StockSkin, TextStyle, Widget};
use kontra_ui_pictures::Image;
use morf::dsl::{CanvasKey, canvas_keyed};
use morf::geometry::vector::{Cap, Draw, Join, Paint, Path, StrokeStyle};
use morf::prelude::*;
use morf_kit_controls::{knob_face, slider_face};
use std::sync::Arc;

/// A stock knob's own size: the knob, its title and value boxes.
const KNOB: (f64, f64) = (87., 40.);
/// Kontakt's default ink on a light (on) button.
const DARK: u32 = 0x18_1818;
/// The installed font-13 atlas peaks at 191/255 coverage; restore that scale
/// before applying the script's colour and alpha.
const FIELD_ATLAS_COVERAGE: u16 = 191;

/// Which stock fallback style renders an unpictured control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Skin {
    Classic,
    Minimal,
}

/// What a stock control shows; the memo key of its drawing.
#[derive(Hash)]
pub(super) enum Look {
    Button {
        skin: Skin,
        on: bool,
        caption: String,
        shift: bool,
    },
    Field {
        skin: Skin,
        title: String,
        value: String,
    },
    Menu {
        skin: Skin,
        caption: String,
        /// Its picture draws the body and no arrow; the words stay stock.
        pictured: bool,
    },
    Knob {
        skin: Skin,
        title: String,
        value: String,
        turn: u16,
        frame: u8,
    },
    /// A slider its library draws as a knob ([`rotary`]): KONTRA's dial.
    Dial { turn: u16 },
}

impl Look {
    pub(super) const fn is_minimal(&self) -> bool {
        matches!(
            self,
            Self::Button {
                skin: Skin::Minimal,
                ..
            } | Self::Field {
                skin: Skin::Minimal,
                ..
            } | Self::Menu {
                skin: Skin::Minimal,
                ..
            } | Self::Knob {
                skin: Skin::Minimal,
                ..
            }
        )
    }

    pub(super) fn pictures(
        &self,
        store: &mut kontra_ui_pictures::Pictures,
        scale: f64,
    ) -> Option<[Arc<Image>; 3]> {
        let Self::Knob {
            skin: Skin::Classic,
            frame,
            ..
        } = self
        else {
            return None;
        };
        let frame = usize::from(*frame);
        let mut load = |offset: usize, name: &str, frames: u32, idx: usize| {
            let meta = model::ImageMeta {
                frames,
                axis: model::Orientation::Horizontal,
                ..Default::default()
            };
            store.frame(model::AssetRef(usize::MAX - offset), name, meta, idx, scale)
        };
        Some([
            load(0, "@stock/base", 1, 0)?,
            load(1, "@stock/cap", 128, frame)?,
            load(2, "@stock/light", 128, frame)?,
        ])
    }

    /// The stock look of `w` at `t` (0..1 of its range), when a stock skin draws one.
    pub(super) fn of(
        tree: &Interface,
        w: &Widget,
        t: f64,
        bare: bool,
        shift: bool,
    ) -> Option<Self> {
        let pictured = !bare && !unpictured(tree, w);
        if pictured && !matches!(w.kind, Kind::Menu { .. }) {
            return None;
        }
        let skin = if !bare && tree.stock_skin == StockSkin::Minimal {
            Skin::Minimal
        } else {
            Skin::Classic
        };
        Some(match &w.kind {
            Kind::Button { .. } | Kind::Switch => Self::Button {
                skin,
                on: t >= 1.,
                caption: if w.label_in_image() {
                    String::new()
                } else {
                    w.text.clone()
                },
                shift,
            },
            Kind::Menu { .. } => Self::Menu {
                skin,
                caption: super::caption(w),
                pictured,
            },
            Kind::ValueEdit { .. } => Self::Field {
                skin,
                title: if w.hide.title {
                    String::new()
                } else {
                    format!("{}:", w.text.trim())
                },
                value: super::readout(w),
            },
            Kind::Knob { display, .. } => Self::Knob {
                skin,
                title: super::knob_name(w),
                value: {
                    let shown = super::readout(w);
                    match &w.value_text {
                        Some(_) if !shown.is_empty() => {
                            format!("{} {}", shown.trim(), display.unit)
                                .trim_end()
                                .into()
                        }
                        _ => shown,
                    }
                },
                turn: (t * 1000.) as u16,
                frame: (t * 127.).round() as u8,
            },
            Kind::Slider { .. } if bare && rotary(tree, w) => Self::Dial {
                turn: (t * 1000.) as u16,
            },
            _ => return None,
        })
    }

    /// The area it draws on: a Classic Kontakt knob takes its fixed 87×40 size,
    /// whereas Minimal knobs preserve their authored widget rectangle.
    pub(super) fn size(&self, w: f64, h: f64, scale: f64) -> (f64, f64) {
        match self {
            Self::Knob {
                skin: Skin::Classic,
                ..
            } => (KNOB.0 * scale, KNOB.1 * scale),
            _ => (w, h),
        }
    }

    /// Its parts on a `w`×`h` widget at `scale`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(
        &self,
        pictures: &mut kontra_ui_pictures::Pictures,
        wd: &Widget,
        style: Option<&TextStyle>,
        dims @ (w, h, scale, device): (f64, f64, f64, f64),
        bare: bool,
        (artwork, button): (Option<&[Arc<Image>; 3]>, Option<&Arc<Image>>),
        glyphs: Option<&kontra_ui_pictures::Glyphs>,
        stock_font: Option<&kontra_ui_pictures::Font>,
        policy: &model::TextPolicy,
    ) -> Vec<El> {
        let bg = bare || !wd.hide.background || matches!(self, Self::Button { .. });
        let ink = |default: u32| style.map_or(rgb(default), |s| super::color(s.color));
        let align = style.map_or(model::Align::Left, |s| s.align);
        let default_rgba = style.map_or(model::Rgba::rgb(0xfe_fefe), |s| s.color);
        match self {
            Self::Button {
                skin: Skin::Minimal,
                on,
                caption,
                ..
            } => minimal_button(wd, *on, caption, style, (w, h, scale), bg),
            Self::Button {
                skin: Skin::Classic,
                on,
                caption,
                shift,
            } => {
                let mut parts = Vec::new();
                if bg {
                    if *on && let Some(button) = button {
                        parts.push(morf_kit::plate(rgb(0xff_ffff), []).w(w).h(h));
                        let meta = model::ImageMeta {
                            size: Some(model::Size {
                                width: 85.,
                                height: 16.,
                            }),
                            stretch: [true, false],
                            margins: model::Margins {
                                left: 5,
                                right: 5,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        parts.push(super::sliced(
                            pictures,
                            button,
                            &meta,
                            (w, h),
                            scale,
                            model::ImageFit::Fill,
                        ));
                    } else if *on {
                        parts.push(boxed(w, h, scale, rgb(0xef_efef), 0x2d_2d2d));
                    } else {
                        parts.push(dark_box(w, h, scale));
                    }
                }
                let stock = style.is_none_or(|s| s.font == model::Font::Stock(0));
                let text_ink = if *on && stock {
                    rgb(DARK)
                } else {
                    ink(0xfe_fefe)
                };
                let color = match (*on, stock) {
                    (true, true) => model::Rgba::rgb(DARK),
                    (true, false) => style.map_or(model::Rgba::rgb(DARK), |s| s.color),
                    (false, _) => default_rgba,
                };
                let metrics = if style.is_some_and(|s| s.font == model::Font::Stock(12)) {
                    StockMetrics::Button12
                } else {
                    StockMetrics::Field
                };
                let label = render_caption(
                    caption,
                    wd,
                    style,
                    text_ink,
                    align,
                    dims,
                    glyphs,
                    stock_font,
                    color,
                    metrics,
                    None,
                    [7., 7., 1. - text_drop(wd.text_y)],
                    (w - 4. * scale).max(0.),
                    style.and_then(|s| s.size),
                    policy,
                );
                let offset = if *shift { scale } else { 0. };
                parts.push(if offset > 0. {
                    stack([place_at(label, offset as f32, offset as f32)])
                        .w(w)
                        .h(h)
                        .clip()
                } else {
                    label
                });
                parts
            }
            Self::Field {
                skin: Skin::Minimal,
                title,
                value,
            } => minimal_field(wd, title, value, style, (w, h, scale), bg),
            Self::Field {
                skin: Skin::Classic,
                title,
                value,
            } => {
                let mut parts = Vec::new();
                if bg {
                    let height = (h - 2. * scale).max(0.);
                    let el = button
                        .and_then(|image| field_skin(image, w, height, scale))
                        .map_or_else(
                            || boxed(w, height, scale, rgb(0x3f_3f3f), 0x2c_2c2c),
                            |field| super::image(&field, w, height),
                        );
                    parts.push(place_at(el, 0.0, scale as f32));
                }
                let text_ink = ink(0xfe_fefe);
                let arrows = matches!(wd.kind, Kind::ValueEdit { arrows: true, .. });
                let room = if arrows && glyphs.is_none() {
                    (w - 10. * scale).max(0.)
                } else {
                    w
                };
                parts.push(field_words(
                    title,
                    text_ink,
                    model::Align::Left,
                    dims,
                    glyphs,
                    default_rgba,
                    StockMetrics::Field,
                    wd.text_y,
                    [7., 11., -half_drop(wd.text_y)],
                ));
                if !wd.hide.value {
                    let vy = wd.value_y.or(wd.text_y);
                    parts.push(field_words(
                        value,
                        text_ink,
                        model::Align::Right,
                        (room, h, scale, device),
                        glyphs,
                        default_rgba,
                        StockMetrics::Field,
                        vy,
                        [7., 11., -half_drop(vy)],
                    ));
                }
                parts
            }
            Self::Menu {
                skin: Skin::Minimal,
                caption,
                pictured,
            } => minimal_menu(wd, caption, *pictured, style, (w, h, scale), bg, policy),
            Self::Menu {
                skin: Skin::Classic,
                caption,
                pictured,
            } => {
                let mut parts = Vec::new();
                if bg && !pictured {
                    parts.push(dark_box(w, h, scale));
                    if let Some(outline) = wd.colors.outline {
                        parts.push(morf_kit::rim(
                            block(w, h).radius(0.),
                            scale.max(1.) as f32,
                            super::color(outline),
                        ));
                    }
                }
                let text_ink = ink(0xfe_fefe);
                let arrow_visible = wd.menu_arrow && wd.colors.arrow.is_none_or(|c| c.a > 0);
                let draws_stock_arrow = arrow_visible && !pictured;
                let kontakt_pictured_arrow = arrow_visible
                    && *pictured
                    && policy.vertical_align == model::VerticalAlign::Top;
                let reserve_arrow = draws_stock_arrow || kontakt_pictured_arrow;
                let right_inset = if reserve_arrow {
                    let h_pt = if scale > 0. { h / scale } else { h };
                    let proportional = h_pt * f64::from(policy.menu_arrow_height_factor);
                    let arrow_w = if policy.vertical_align == model::VerticalAlign::Top {
                        proportional.max(16.)
                    } else {
                        proportional
                    };
                    arrow_w + f64::from(policy.menu_inset[1])
                } else {
                    f64::from(policy.menu_inset[1])
                };
                let fallback_w = if reserve_arrow {
                    (w - right_inset * scale).max(0.)
                } else {
                    w
                };
                parts.push(render_caption(
                    caption,
                    wd,
                    style,
                    text_ink,
                    align,
                    dims,
                    glyphs,
                    stock_font,
                    default_rgba,
                    StockMetrics::Field,
                    wd.text_y,
                    [7., right_inset, 1. - text_drop(wd.text_y)],
                    fallback_w,
                    style.and_then(|s| s.size),
                    policy,
                ));
                if draws_stock_arrow {
                    let arrow_ink = wd.colors.arrow.map_or(text_ink, super::color);
                    parts.extend(arrow(arrow_ink, w, h, scale));
                }
                parts
            }
            Self::Knob {
                skin: Skin::Minimal,
                title,
                value,
                turn,
                ..
            } => minimal_knob(wd, title, value, *turn, (w, h, scale)),
            Self::Knob {
                skin: Skin::Classic,
                title,
                value,
                turn,
                ..
            } => {
                // At HiDPI (`device > 1.0`), render crisp native vector knobs
                // instead of upscaling the blurry 1x Classic Kontakt PNG triad.
                if device <= 1.0
                    && let Some(art) = artwork.filter(|_| !wd.hide.title && !wd.hide.value)
                {
                    bitmap_knob(wd, title, value, scale, art, glyphs)
                } else {
                    knob(wd, title, value, *turn, scale, bare, stock_font)
                }
            }
            Self::Dial { turn } => {
                let side = w.min(h);
                let (x, y) = ((w - side) / 2., (h - side) / 2.);
                let (r, stroke) = (side / 2., (side / 20.).max(1.));
                let a = (f64::from(*turn) / 1000.).mul_add(270., -135.).to_radians();
                let px = (r - stroke * 2.5).mul_add(a.sin(), r) - stroke;
                let py = (r - stroke * 2.5).mul_add(-a.cos(), r) - stroke;
                vec![
                    place_at(
                        morf_kit::rim(
                            block(side, side).pill(),
                            stroke as f32,
                            wd.colors.outline.map_or(rgb(0xc8_c8c3), super::color),
                        ),
                        x as f32,
                        y as f32,
                    ),
                    place_at(
                        morf_kit::plate(rgb(0xfe_fefe), [])
                            .w(stroke * 2.)
                            .h(stroke * 2.)
                            .pill(),
                        (x + px) as f32,
                        (y + py) as f32,
                    ),
                ]
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_caption(
    caption: &str,
    wd: &Widget,
    style: Option<&TextStyle>,
    ink: Color,
    align: model::Align,
    dims @ (_, h, scale, device): (f64, f64, f64, f64),
    glyphs: Option<&kontra_ui_pictures::Glyphs>,
    stock_font: Option<&kontra_ui_pictures::Font>,
    color: model::Rgba,
    metrics: StockMetrics,
    y_override: Option<i32>,
    insets: [f64; 3],
    fallback_w: f64,
    fallback_size: Option<f32>,
    policy: &model::TextPolicy,
) -> El {
    let use_hidpi_stock_vector = device > 1.0
        && stock_font.is_some()
        && style.is_some_and(
            |s| matches!(s.font, model::Font::Stock(id) if super::pixel_atlas(id).is_none()),
        );
    if !use_hidpi_stock_vector && glyphs.is_some() {
        field_words(
            caption, ink, align, dims, glyphs, color, metrics, y_override, insets,
        )
    } else if let Some(el) = label_words(caption, style, wd, dims, stock_font, insets[1]) {
        el
    } else {
        let squash_min = wd
            .text_min_scale
            .filter(|s| s.is_finite() && *s > 0.0 && *s < 1.0)
            .or(match policy.fit {
                model::TextFit::Squash { min_scale } => Some(min_scale),
                _ => None,
            });
        words_at_with_font(
            caption,
            ink,
            align,
            (fallback_w, h, scale),
            wd.text_y,
            fallback_size,
            stock_font,
            squash_min,
        )
    }
}

fn dark_box(w: f64, h: f64, scale: f64) -> El {
    place_at(
        boxed(
            (w - 2. * scale).max(0.),
            (h - 2. * scale).max(0.),
            scale,
            rgb(0x5f_5f5f),
            0x2d_2d2d,
        ),
        0.0,
        scale as f32,
    )
}

fn tint_rgba(color: model::Rgba, cov: u16) -> [u8; 4] {
    [
        color.r,
        color.g,
        color.b,
        ((cov * u16::from(color.a)) / 255) as u8,
    ]
}

const MAX_RENDERED_LABELS: usize = 256;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct FontKey {
    glyph_sheet_id: u64,
    text: String,
    color: [u8; 4],
    text_y: i32,
    lw: u32,
    lh: u32,
    dw: u32,
    dh: u32,
    left_bits: u64,
    right_bits: u64,
    space: u32,
}

type LabelCacheKey = (FontKey, model::Align);

fn cached_label_image(
    key: LabelCacheKey,
    build: impl FnOnce() -> Option<Image>,
) -> Option<Arc<Image>> {
    use std::collections::VecDeque;
    use std::sync::{Mutex, OnceLock, PoisonError};

    type LabelCache = VecDeque<(LabelCacheKey, Arc<Image>)>;
    static CACHE: OnceLock<Mutex<LabelCache>> = OnceLock::new();
    let mutex = CACHE.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_RENDERED_LABELS)));
    {
        let mut guard = mutex.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(pos) = guard.iter().position(|(k, _)| *k == key) {
            let entry = guard.remove(pos)?;
            let img = Arc::clone(&entry.1);
            guard.push_back(entry);
            return Some(img);
        }
    }
    let built = Arc::new(build()?);
    let mut guard = mutex.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(pos) = guard.iter().position(|(k, _)| *k == key) {
        return guard.get(pos).map(|(_, img)| Arc::clone(img));
    }
    if guard.len() >= MAX_RENDERED_LABELS {
        guard.pop_front();
    }
    guard.push_back((key, Arc::clone(&built)));
    Some(built)
}

/// Rasterizes a sprite-font label into a cached [`Arc<Image>`] keyed by `(FontKey, style.align)`.
pub(super) fn rasterize_label_image(
    text: &str,
    style: &TextStyle,
    text_y: Option<i32>,
    (w, h, s, device): (f64, f64, f64, f64),
    (left, right): (f64, f64),
    (glyphs, space): (&kontra_ui_pictures::Glyphs, u32),
) -> Option<(Arc<Image>, u32, u32)> {
    const MAX_LABEL_DIM: u32 = 4096;
    if !w.is_finite()
        || !h.is_finite()
        || !s.is_finite()
        || !device.is_finite()
        || w <= 0.
        || h <= 0.
        || s <= 0.
        || device <= 0.
    {
        return None;
    }
    let sheet_id = glyphs.first()?.id();
    let (lw_f, lh_f) = ((w / s).ceil(), (h / s).ceil());
    if lw_f > f64::from(MAX_LABEL_DIM) || lh_f > f64::from(MAX_LABEL_DIM) {
        return None;
    }
    let (lw, lh) = (lw_f as u32, lh_f as u32);
    let (dw_f, dh_f) = (
        (f64::from(lw) * device).round(),
        (f64::from(lh) * device).round(),
    );
    if dw_f > f64::from(MAX_LABEL_DIM) || dh_f > f64::from(MAX_LABEL_DIM) {
        return None;
    }
    let (dw, dh) = (dw_f as u32, dh_f as u32);
    if lw == 0 || lh == 0 || dw == 0 || dh == 0 {
        return None;
    }
    let top = text_y.unwrap_or(2).max(0);
    let font_key = FontKey {
        glyph_sheet_id: sheet_id,
        text: text.to_owned(),
        color: [style.color.r, style.color.g, style.color.b, style.color.a],
        text_y: top,
        lw,
        lh,
        dw,
        dh,
        left_bits: left.to_bits(),
        right_bits: right.to_bits(),
        space,
    };
    let image = cached_label_image((font_key, style.align), || {
        let cells: Vec<&Arc<Image>> = text
            .chars()
            .map(|c| {
                let at = kontra_ui_pictures::glyph(c);
                (c == '?' || at != usize::from(b'?'))
                    .then(|| glyphs.get(at))
                    .flatten()
            })
            .collect::<Option<_>>()?;
        let advance = |c: char, g: &Image| if c == ' ' { space } else { g.width };
        let width: u32 = text.chars().zip(&cells).map(|(c, g)| advance(c, g)).sum();
        let room = (f64::from(lw) - left - right - f64::from(width)).max(0.);
        let mut x = (left
            + match style.align {
                model::Align::Left => 0.,
                model::Align::Center => (room / 2. + 1.).min(room),
                model::Align::Right => room,
            }) as u32;
        let top_u = top as u32;
        let mut line = vec![0u8; lw as usize * lh as usize];
        for (c, g) in text.chars().zip(&cells) {
            for (gy, row) in g.rgba.chunks_exact(g.width as usize * 4).enumerate() {
                for (gx, p) in row.as_chunks::<4>().0.iter().enumerate() {
                    let (px, py) = (x as usize + gx, top_u as usize + gy);
                    if px < lw as usize
                        && let Some(cov) = line.get_mut(py * lw as usize + px)
                    {
                        *cov = p[3];
                    }
                }
            }
            x += advance(c, g);
        }
        if device > 1.0 {
            let src_px: Vec<u8> = line
                .iter()
                .flat_map(|&cov| tint_rgba(style.color, u16::from(cov)))
                .collect();
            let src = Image::rgba(lw, lh, src_px)?;
            return kontra_ui_pictures::resample(&src, dw, dh);
        }
        let (across, down) = (area(lw, dw, device), area(lh, dh, device));
        let line = &line;
        let pixels: Vec<u8> = down
            .iter()
            .flat_map(|rows| across.iter().map(move |cols| (rows, cols)))
            .flat_map(|(rows, cols)| {
                let cov: f64 = rows
                    .iter()
                    .flat_map(|&(y, wy)| {
                        cols.iter().map(move |&(x, wx)| {
                            wy * wx * f64::from(line.get(y * lw as usize + x).copied().unwrap_or(0))
                        })
                    })
                    .sum();
                tint_rgba(style.color, cov.round().clamp(0., 255.) as u16)
            })
            .collect();
        Image::rgba(dw, dh, pixels)
    })?;
    Some((image, lw, lh))
}

/// A label in a stock picture font, laid out in whole font pixels and area-scaled.
pub(super) fn label(
    text: &str,
    style: &TextStyle,
    text_y: Option<i32>,
    (w, h, s, device): (f64, f64, f64, f64),
    (left, right): (f64, f64),
    (glyphs, space): (&kontra_ui_pictures::Glyphs, u32),
) -> Option<El> {
    let (image, lw, lh) = rasterize_label_image(
        text,
        style,
        text_y,
        (w, h, s, device),
        (left, right),
        (glyphs, space),
    )?;
    Some(
        stack([super::image(&image, f64::from(lw) * s, f64::from(lh) * s)])
            .w(w)
            .h(h)
            .clip(),
    )
}

/// For each of `d` screen pixels along one axis, the font pixels of `n` it covers.
pub(super) fn area(n: u32, d: u32, device: f64) -> Vec<Vec<(usize, f64)>> {
    (0..d)
        .map(|i| {
            let (lo, hi) = (f64::from(i) / device, f64::from(i + 1) / device);
            (lo.floor() as u32..(hi.ceil() as u32).min(n))
                .map(|j| {
                    (
                        j as usize,
                        (hi.min(f64::from(j + 1)) - lo.max(f64::from(j))) * device,
                    )
                })
                .collect()
        })
        .collect()
}

const CELL: f64 = 20.;

pub(super) fn text_drop(text_y: Option<i32>) -> f64 {
    f64::from(text_y.unwrap_or(0).max(0))
}

pub(super) fn half_drop(text_y: Option<i32>) -> f64 {
    (text_drop(text_y) / 2.).ceil()
}

#[derive(Clone, Copy)]
enum StockMetrics {
    Field,
    Button12,
}

#[allow(clippy::too_many_arguments)]
fn field_words(
    text: &str,
    ink: Color,
    align: model::Align,
    (w, h, s, device): (f64, f64, f64, f64),
    glyphs: Option<&kontra_ui_pictures::Glyphs>,
    color: model::Rgba,
    metrics: StockMetrics,
    y_override: Option<i32>,
    [left, right, lift]: [f64; 3],
) -> El {
    let Some(glyphs) = glyphs.filter(|_| {
        !text
            .chars()
            .any(|c| c != '?' && kontra_ui_pictures::glyph(c) == usize::from(b'?'))
    }) else {
        return words_at(text, ink, align, (w, h, s), y_override, None);
    };
    let advance = |c: char, glyph: &Image| {
        if c == ' ' && matches!(metrics, StockMetrics::Button12) {
            4. * s
        } else {
            f64::from(glyph.width) * s
        }
    };
    let width: f64 = text
        .chars()
        .filter_map(|c| {
            glyphs
                .get(kontra_ui_pictures::glyph(c))
                .map(|g| advance(c, g))
        })
        .sum();
    let snap_px = |v: f64| (v * device / s).floor() * s / device;
    let mut x = snap_px(match align {
        model::Align::Left => left * s,
        model::Align::Center => (left * s + w - right * s - width) / 2.,
        model::Align::Right => w - right * s - width,
    });
    let mut layers = Vec::new();
    for c in text.chars() {
        let Some(glyph) = glyphs.get(kontra_ui_pictures::glyph(c)) else {
            continue;
        };
        let (gw, gh) = (f64::from(glyph.width) * s, f64::from(glyph.height) * s);
        let pixels: Vec<u8> = glyph
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = match metrics {
                    StockMetrics::Field => (u16::from(p[3]) * 255 / FIELD_ATLAS_COVERAGE).min(255),
                    StockMetrics::Button12 => u16::from(p[3]),
                };
                tint_rgba(color, a)
            })
            .collect();
        if let Some(image) = Image::rgba(glyph.width, glyph.height, pixels)
            .and_then(|image| kontra_ui_pictures::at(image, device as f32))
        {
            let shift = if matches!(metrics, StockMetrics::Field) {
                s
            } else {
                0.
            };
            let y = snap_px((CELL * s - gh) / 2. - lift * s - shift);
            layers.push(place_at(
                super::image(&Arc::new(image), gw, gh),
                x as f32,
                y as f32,
            ));
        }
        x += advance(c, glyph);
    }
    stack(layers).w(w).h(h).clip()
}

/// Resize fixed borders and the centre into one texture, avoiding filtering seams.
fn field_skin(image: &Image, width: f64, height: f64, scale: f64) -> Option<Arc<Image>> {
    let factor = f64::from(image.width) / 85.;
    let (w, h) = (
        (width / scale * factor).round() as u32,
        (height / scale * factor).round() as u32,
    );
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        return None;
    }
    let axis = |p: u32, src: u32, dst: u32, edge: u32| {
        let edge = edge.min(src / 2).min(dst / 2);
        if p < edge {
            p
        } else if p >= dst - edge {
            src - (dst - p)
        } else {
            edge + (u64::from(p - edge) * u64::from(src - edge * 2) / u64::from(dst - edge * 2))
                as u32
        }
    };
    let (xedge, yedge) = ((4. * factor).round() as u32, (3. * factor).round() as u32);
    let mut pixels = Vec::with_capacity(w as usize * h as usize * 4);
    for y in 0..h {
        let sy = axis(y, image.height, h, yedge);
        for x in 0..w {
            let sx = axis(x, image.width, w, xedge);
            let at = (sy as usize * image.width as usize + sx as usize) * 4;
            pixels.extend_from_slice(image.rgba.get(at..at + 4)?);
        }
    }
    Image::rgba(w, h, pixels).map(Arc::new)
}

fn bitmap_knob(
    wd: &Widget,
    title: &str,
    value: &str,
    s: f64,
    [base, cap, light]: &[Arc<Image>; 3],
    glyphs: Option<&kontra_ui_pictures::Glyphs>,
) -> Vec<El> {
    let mut layers = vec![
        super::image(base, 87. * s, 39. * s),
        place_at(
            super::image(cap, 25. * s, 29. * s),
            (7. * s) as f32,
            (7. * s) as f32,
        ),
    ];
    // `hide.unit` carries `$HIDE_PART_MOD_LIGHT` (bit 8) from `kontra-face`.
    if !wd.hide.unit {
        layers.push(super::image(light, 39. * s, 39. * s));
    }
    layers.push(place_at(
        stock_words(title, s, glyphs),
        (42. * s) as f32,
        (wd.text_y.map_or(2., f64::from) * s) as f32,
    ));
    layers.push(place_at(
        stock_words(value, s, glyphs),
        (42. * s) as f32,
        (wd.value_y.map_or(22., f64::from) * s) as f32,
    ));
    layers
}

fn stock_words(text: &str, scale: f64, glyphs: Option<&kontra_ui_pictures::Glyphs>) -> El {
    let Some(glyphs) = glyphs else {
        return words(
            text,
            rgb(0xfe_fefe),
            model::Align::Left,
            45. * scale,
            14. * scale,
            scale,
        );
    };
    let (mut x, mut layers) = (0., Vec::new());
    for c in text.chars() {
        if let Some(glyph) = glyphs.get(kontra_ui_pictures::glyph(c)) {
            let width = f64::from(glyph.width) * scale;
            layers.push(place_at(
                super::image(glyph, width, f64::from(glyph.height) * scale),
                x as f32,
                0.0,
            ));
            x += width;
        }
    }
    stack(layers).w(45. * scale).h(13. * scale).clip()
}

/// Whether slider `w` turns (its picture's frames are square).
pub(super) fn rotary(tree: &Interface, w: &Widget) -> bool {
    w.images
        .iter()
        .find(|u| u.role == model::Role::Strip)
        .is_some_and(|u| match tree.assets.get(u.asset.0).map(|a| &a.kind) {
            Some(model::AssetKind::Image(m)) => m
                .size
                .is_some_and(|f| f.height > 0. && (0.75..=4. / 3.).contains(&(f.width / f.height))),
            _ => false,
        })
}

fn knob(
    wd: &Widget,
    title: &str,
    value: &str,
    turn: u16,
    s: f64,
    bare: bool,
    stock_font: Option<&kontra_ui_pictures::Font>,
) -> Vec<El> {
    let ring = if bare { rgb(0x2e_2e2e) } else { rgb(0x3a_3a3a) };
    let t = (f64::from(turn) / 1000.).clamp(0., 1.);
    let a = t.mul_add(270., -135.).to_radians();
    let show_arc = !wd.hide.unit;
    let dial_w = 38. * s;
    let dial_h = 40. * s;
    let dial_key = CanvasKey::new(0x4b4e_4f42_4152_4301_u64)
        .of(&[turn, u16::from(bare), u16::from(show_arc)])
        .of(&s.to_bits())
        .finish();
    let track_rgba = rgb(0x1f_1f1f).to_linear_rgba().to_array();
    let arc_rgba = rgb(0xd9_d9d2).to_linear_rgba().to_array();
    let pointer_rgba = rgb(0x22_2222).to_linear_rgba().to_array();
    let dial_overlay = canvas_keyed(dial_key, move |_| {
        let (cx, cy) = (19. * s, 20. * s);
        let arc_r = 14.75 * s;
        let arc_path = |start_deg: f64, end_deg: f64| -> Path {
            let mut p = Path::new();
            let steps = 28usize;
            for i in 0..=steps {
                let frac = i as f64 / steps as f64;
                let ang = (start_deg + (end_deg - start_deg) * frac).to_radians();
                let pt = morf::geometry::Point::new(
                    (cx + arc_r * ang.sin()) as f32,
                    (cy - arc_r * ang.cos()) as f32,
                );
                if i == 0 {
                    p.move_to(pt);
                } else {
                    p.line_to(pt);
                }
            }
            p
        };
        let stroke = StrokeStyle {
            width: (2.2 * s) as f32,
            cap: Cap::Round,
            join: Join::Round,
            ..StrokeStyle::default()
        };
        let mut draws = vec![Draw::stroke(
            arc_path(-135., 135.),
            Paint::Solid(track_rgba),
            stroke.clone(),
        )];
        if show_arc && t > 0.002 {
            draws.push(Draw::stroke(
                arc_path(-135., -135. + 270. * t),
                Paint::Solid(arc_rgba),
                stroke,
            ));
        }
        let mut ptr = Path::new();
        ptr.move_to(morf::geometry::Point::new(
            (cx + 3.5 * s * a.sin()) as f32,
            (cy - 3.5 * s * a.cos()) as f32,
        ));
        ptr.line_to(morf::geometry::Point::new(
            (cx + 9.2 * s * a.sin()) as f32,
            (cy - 9.2 * s * a.cos()) as f32,
        ));
        draws.push(Draw::stroke(
            ptr,
            Paint::Solid(pointer_rgba),
            StrokeStyle {
                width: (1.8 * s) as f32,
                cap: Cap::Round,
                join: Join::Round,
                ..StrokeStyle::default()
            },
        ));
        draws
    })
    .w(dial_w)
    .h(dial_h);
    let side = (KNOB.0 - 36.) * s;
    let label_box = |text: &str, ink: u32, bh: f64, bg: u32, by: f64| {
        let pad_x = (3. * s) as f32;
        let text_row = row([text_el_with_font(text, 9.0 * s, rgb(ink), stock_font)])
            .align(Align::Center)
            .justify(Justify::Start)
            .w(side)
            .h(bh * s)
            .pad((pad_x, 0.));
        place_at(
            morf_kit::plate(rgb(bg), [text_row])
                .w(side)
                .h(bh * s)
                .radius((3. * s) as f32),
            (36. * s) as f32,
            (by * s) as f32,
        )
    };
    let mut parts = Vec::with_capacity(5);
    // Place title and value pills behind the dial bezel so the circular rim
    // tucks cleanly over their left edge, matching Classic Kontakt geometry.
    if !wd.hide.title {
        parts.push(label_box(
            title,
            0xfe_fefe,
            16.,
            0x8f_8e88,
            wd.text_y.map_or(1., f64::from),
        ));
    }
    if !wd.hide.value {
        parts.push(label_box(
            value,
            0xed_f0f0,
            17.,
            0x5f_5f5a,
            wd.value_y.map_or(21., f64::from),
        ));
    }
    parts.extend([
        place_at(
            morf_kit::rim(
                morf_kit::plate(ring, []).w(38. * s).h(38. * s).pill(),
                s as f32,
                rgb(0x14_1414),
            ),
            0.0,
            s as f32,
        ),
        place_at(
            morf_kit::rim(
                morf_kit::plate(rgb(0xe8_e8e5), [])
                    .w(22. * s)
                    .h(22. * s)
                    .pill(),
                (0.75 * s) as f32,
                rgb(0x55_5552),
            ),
            (8. * s) as f32,
            (9. * s) as f32,
        ),
        dial_overlay,
    ]);
    parts
}

/// A menu's arrow: a small triangle pointing down at the right.
fn arrow(ink: Color, w: f64, h: f64, s: f64) -> Vec<El> {
    let (x, y) = (w - 11. * s, h / 2. - 1.5 * s);
    (0..3)
        .map(|row| {
            let r = f64::from(row);
            place_at(
                morf_kit::plate(ink, [])
                    .w((6. - 2. * r) * s)
                    .h(s)
                    .radius(0.),
                (x + r * s) as f32,
                (y + r * s) as f32,
            )
        })
        .collect()
}

/// A value edit's step arrows, ▲ over ▼, centred 9.5 px in from its right edge.
pub(super) fn steps(w: f64, h: f64, s: f64) -> El {
    let ink = rgb(0xd4_d4d0);
    let mid = (h / s / 2.).floor();
    let up: Vec<_> = [1., 3., 5., 5.]
        .into_iter()
        .zip(-5..)
        .map(|(width, dy)| (width, mid + f64::from(dy)))
        .collect();
    let down = up.iter().map(|&(width, y)| (width, 2. * mid + 1. - y));
    stack(
        up.iter()
            .copied()
            .chain(down)
            .map(|(width, y)| {
                place_at(
                    morf_kit::plate(ink, []).w(width * s).h(s).radius(0.),
                    (w - (9.5 + width / 2.) * s) as f32,
                    (y * s) as f32,
                )
            })
            .collect::<Vec<_>>(),
    )
}

fn boxed(w: f64, h: f64, s: f64, fill: Color, edge: u32) -> El {
    morf_kit::rim(
        morf_kit::plate(fill, []).w(w).h(h).radius((2. * s) as f32),
        s as f32,
        rgb(edge),
    )
}

fn label_words(
    caption: &str,
    style: Option<&TextStyle>,
    wd: &Widget,
    (w, h, scale, device): (f64, f64, f64, f64),
    stock_font: Option<&kontra_ui_pictures::Font>,
    menu_right_inset: f64,
) -> Option<El> {
    let style = style
        .filter(|s| matches!(s.font, model::Font::Stock(id) if super::pixel_atlas(id).is_none()))?;
    let mut label = Widget::new(wd.name.clone(), wd.page, wd.rect, Kind::Label);
    label.text_y = wd.text_y;
    let menu = matches!(wd.kind, Kind::Menu { .. }) && style.inset.is_none();
    let style = TextStyle {
        inset: menu
            .then_some([7., menu_right_inset as f32])
            .or(style.inset),
        ..style.clone()
    };
    Some(super::words_el(
        caption,
        Some(&style),
        &label,
        (w, h),
        (scale, device),
        stock_font,
        &model::TextPolicy::KONTAKT,
    ))
}

fn words_at(
    text: &str,
    ink: Color,
    align: model::Align,
    (w, h, s): (f64, f64, f64),
    y_override: Option<i32>,
    size: Option<f32>,
) -> El {
    words_at_with_font(text, ink, align, (w, h, s), y_override, size, None, None)
}

#[allow(clippy::too_many_arguments)]
fn words_at_with_font(
    text: &str,
    ink: Color,
    align: model::Align,
    (w, h, s): (f64, f64, f64),
    y_override: Option<i32>,
    size: Option<f32>,
    font: Option<&kontra_ui_pictures::Font>,
    squash_min: Option<f32>,
) -> El {
    let base_size = size.map_or(super::TEXT - 1., f64::from) * s;
    let pad_x = 4. * s;
    let room = (w - 2. * pad_x).max(0.);
    let (eff_size, wdth) = if let Some(min_scale) = squash_min
        && room > 0.0
        && let Some(face) = font.or(super::noto_font())
        && let Some(line_w) = kontra_ui_pictures::line_width(face, text, base_size)
        && line_w > room
    {
        let sx = (room / line_w).max(f64::from(min_scale));
        if kontra_ui_pictures::has_width_axis(face) {
            (base_size, Some((sx * 100.0).clamp(50.0, 100.0) as f32))
        } else {
            ((base_size * sx).max(super::TEXT_FLOOR), None)
        }
    } else {
        (base_size, None)
    };
    let row = row([text_el_with_font_axes(text, eff_size, ink, font, wdth)])
        .align(Align::Center)
        .justify(match align {
            model::Align::Left => Justify::Start,
            model::Align::Center => Justify::Center,
            model::Align::Right => Justify::End,
        })
        .w(w)
        .pad((pad_x as f32, 0.));
    match y_override {
        Some(y) => stack([place_at(
            row.h(eff_size * 1.25),
            0.0,
            (f64::from(y) * s) as f32,
        )])
        .w(w)
        .h(h)
        .clip(),
        None => row.h(h),
    }
}

fn words(text: &str, ink: Color, align: model::Align, w: f64, h: f64, s: f64) -> El {
    words_at(text, ink, align, (w, h, s), None, None)
}

fn text_el_with_font(
    t: &str,
    size: f64,
    ink: Color,
    font: Option<&kontra_ui_pictures::Font>,
) -> El {
    text_el_with_font_axes(t, size, ink, font, None)
}

fn text_el_with_font_axes(
    t: &str,
    size: f64,
    ink: Color,
    font: Option<&kontra_ui_pictures::Font>,
    wdth: Option<f32>,
) -> El {
    let el = kontra_design::with_kit(|kit| {
        morf_kit::ink_text(
            kit,
            t.to_owned(),
            morf_kit::Type::Caption,
            morf_kit::Face::Body,
            ink,
        )
    })
    .text_size(size)
    .lines(1)
    .min_w(0.);
    let el = match wdth {
        Some(d) => el.axes(&[("wght", 400.0), ("wdth", d)]),
        None => el.axes(&[("wght", 400.0)]),
    };
    match font
        .map(kontra_ui_pictures::Font::morf)
        .or_else(super::noto_face)
    {
        Some(f) => el.font(f),
        None => el,
    }
}

fn rgb(c: u32) -> Color {
    super::color(model::Rgba::rgb(c))
}

const FIELD: f32 = 0.16;
const EDGE: f32 = 0.32;
const VALUE: f32 = 0.85;
const THUMB_RIM: f32 = 1.5;
const EDGE_RIM: f32 = 1.0;

fn grey_color(l: f32) -> Color {
    srgb(l, l, l)
}

pub(super) fn shows(tree: &Interface, w: &Widget, bare: bool) -> bool {
    (bare || !w.hide.background)
        && (bare || unpictured(tree, w))
        && matches!(w.kind, Kind::Slider { .. })
        || matches!(w.kind, Kind::Shape(_) | Kind::Canvas(_))
}

pub(super) fn label_face(
    tree: &Interface,
    w: &Widget,
    (width, height, s): (f64, f64, f64),
) -> Option<El> {
    if !matches!(w.kind, Kind::Label | Kind::Panel) || w.hide.background || !unpictured(tree, w) {
        return None;
    }
    match tree.stock_skin {
        StockSkin::Classic => (matches!(w.kind, Kind::Label) && w.source_id.is_some()).then(|| {
            place_at(
                morf_kit::plate(srgba(0., 0., 0., 129. / 255.), [])
                    .w((width - 2. * s).max(0.))
                    .h((height - 2. * s).max(0.))
                    .radius(0.),
                s as f32,
                s as f32,
            )
        }),
        StockSkin::Minimal => {
            let wants_plate = (matches!(w.kind, Kind::Label) && w.source_id.is_some())
                || w.colors.background.is_some()
                || w.colors.outline.is_some();
            wants_plate.then(|| {
                let fill = w.colors.background.map_or(rgb(MINIMAL_PANEL), super::color);
                let edge = w.colors.outline.map_or(rgb(MINIMAL_SEAM), super::color);
                morf_kit::rim(
                    morf_kit::plate(fill, [])
                        .w(width.max(0.))
                        .h(height.max(0.))
                        .radius(0.0),
                    s.max(1.) as f32,
                    edge,
                )
            })
        }
        StockSkin::None => None,
    }
}

fn unpictured(tree: &Interface, w: &Widget) -> bool {
    matches!(tree.stock_skin, StockSkin::Classic | StockSkin::Minimal)
        && !w.images.first().is_some_and(|u| {
            tree.assets.get(u.asset.0).is_some_and(|a| match a.kind {
                model::AssetKind::Image(m) => m.size.is_some(),
                _ => true,
            })
        })
}

/// KONTRA sharp 0px-radius 8-plane achromatic graphite palette for `StockSkin::Minimal`,
/// aligned with `kontra-design`'s OKLCH lightness ladder (`seam` L=0.340, `frame` L=0.543,
/// `secondary` L=0.72 >= 4.5:1 WCAG AA on `Well` and `Panel`).
const MINIMAL_WELL: u32 = 0x16_1616;
const MINIMAL_PANEL: u32 = 0x26_2626;
const MINIMAL_CONTROL: u32 = 0x35_3535;
const MINIMAL_SEAM: u32 = 0x39_3939;
const MINIMAL_FRAME: u32 = 0x70_7070;
const MINIMAL_INK: u32 = 0xE4_E4E4;
const MINIMAL_MUTED: u32 = 0xA4_A4A4;

fn minimal_button(
    wd: &Widget,
    on: bool,
    caption: &str,
    style: Option<&TextStyle>,
    (w, h, s): (f64, f64, f64),
    bg: bool,
) -> Vec<El> {
    let mut parts = Vec::new();
    // Calm KONTRA graphite states: Plane::Control when active, Panel/Well when resting.
    // Never flood buttons with bright solid hue slabs; keep active state authoritative
    // via tonal elevation, crisp frame, and high-contrast primary ink.
    let fill_rgba = if on {
        model::Rgba::rgb(MINIMAL_CONTROL)
    } else {
        match wd.colors.off.or(wd.colors.background) {
            Some(c) if c.r <= 0x1A && c.g <= 0x1A && c.b <= 0x1A => model::Rgba::rgb(MINIMAL_WELL),
            _ => model::Rgba::rgb(MINIMAL_PANEL),
        }
    };
    let edge_rgba = if on {
        model::Rgba::rgb(MINIMAL_FRAME)
    } else {
        model::Rgba::rgb(MINIMAL_SEAM)
    };
    if bg {
        parts.push(morf_kit::rim(
            morf_kit::plate(super::color(fill_rgba), [])
                .w(w.max(0.))
                .h(h.max(0.))
                .radius(0.0),
            1.0,
            super::color(edge_rgba),
        ));
    }
    if !caption.is_empty() {
        let ink = if on {
            rgb(MINIMAL_INK)
        } else {
            style
                .map(|st| super::color(st.color))
                .unwrap_or_else(|| rgb(MINIMAL_MUTED))
        };
        let align = style.map_or(model::Align::Center, |st| st.align);
        let size = style.and_then(|st| st.size);
        parts.push(words_at_with_font(
            caption,
            ink,
            align,
            (w, h, s),
            wd.text_y,
            size,
            None,
            wd.text_min_scale.or(Some(0.7)),
        ));
    }
    parts
}

fn minimal_field(
    wd: &Widget,
    title: &str,
    value: &str,
    style: Option<&TextStyle>,
    (w, h, s): (f64, f64, f64),
    bg: bool,
) -> Vec<El> {
    let mut parts = Vec::new();
    if bg {
        let fill = wd.colors.background.map_or(rgb(MINIMAL_WELL), super::color);
        let edge = wd.colors.outline.map_or(rgb(MINIMAL_SEAM), super::color);
        parts.push(morf_kit::rim(
            morf_kit::plate(fill, [])
                .w(w.max(0.))
                .h(h.max(0.))
                .radius(0.0),
            1.0,
            edge,
        ));
    }
    let size = style.and_then(|st| st.size);
    let title_ink = rgb(MINIMAL_MUTED);
    let val_ink = style.map_or(rgb(MINIMAL_INK), |st| super::color(st.color));
    if !title.is_empty() {
        parts.push(words_at(
            title,
            title_ink,
            model::Align::Left,
            (w, h, s),
            wd.text_y,
            size,
        ));
    }
    if !wd.hide.value && !value.is_empty() {
        parts.push(words_at_with_font(
            value,
            val_ink,
            model::Align::Right,
            (w, h, s),
            wd.value_y.or(wd.text_y),
            size,
            None,
            wd.text_min_scale.or(Some(0.7)),
        ));
    }
    parts
}

fn minimal_menu(
    wd: &Widget,
    caption: &str,
    pictured: bool,
    style: Option<&TextStyle>,
    (w, h, s): (f64, f64, f64),
    bg: bool,
    policy: &model::TextPolicy,
) -> Vec<El> {
    let mut parts = Vec::new();
    if bg && !pictured {
        let fill = wd.colors.background.map_or(rgb(MINIMAL_WELL), super::color);
        let edge = wd.colors.outline.map_or(rgb(MINIMAL_SEAM), super::color);
        parts.push(morf_kit::rim(
            morf_kit::plate(fill, [])
                .w(w.max(0.))
                .h(h.max(0.))
                .radius(0.0),
            1.0,
            edge,
        ));
    }
    let ink = style.map_or(rgb(MINIMAL_INK), |st| super::color(st.color));
    let align = style.map_or(model::Align::Left, |st| st.align);
    let size = style.and_then(|st| st.size);
    let has_visible_arrow = wd.menu_arrow && !pictured && wd.colors.arrow.is_none_or(|c| c.a > 0);
    if !caption.is_empty() {
        let text_w = if has_visible_arrow {
            (w - 14. * s).max(0.)
        } else {
            w
        };
        let squash_min = wd
            .text_min_scale
            .filter(|v| v.is_finite() && *v > 0.0 && *v < 1.0)
            .or(match policy.fit {
                model::TextFit::Squash { min_scale } => Some(min_scale),
                _ => Some(0.7),
            });
        parts.push(words_at_with_font(
            caption,
            ink,
            align,
            (text_w, h, s),
            wd.text_y,
            size,
            None,
            squash_min,
        ));
    }
    if has_visible_arrow {
        let arrow_ink = wd.colors.arrow.map_or(ink, super::color);
        parts.extend(arrow(arrow_ink, w, h, s));
    }
    parts
}

fn minimal_knob(
    wd: &Widget,
    title: &str,
    value: &str,
    turn: u16,
    (w, h, s): (f64, f64, f64),
) -> Vec<El> {
    let show_title = !wd.hide.title && !title.is_empty() && h >= 42. * s;
    let show_value = !wd.hide.value && !value.is_empty() && h >= 64. * s;
    let title_h = if show_title { 14. * s } else { 0. };
    let value_h = if show_value { 13. * s } else { 0. };
    let dial_area_h = (h - title_h - value_h).max(16. * s);
    let side = w.min(dial_area_h).max(16. * s);
    let dial_x = (w - side) * 0.5;
    let dial_y = if show_title && !show_value {
        (dial_area_h - side).max(0.) * 0.5
    } else {
        title_h + (dial_area_h - side).max(0.) * 0.5
    };

    let t = (f64::from(turn) / 1000.).clamp(0., 1.) as f32;
    // Use KONTRA's canonical machined graphite knob style (cylinder cap, recessed moat,
    // indicator groove, crisp outer ring) without solid bright hue fills.
    let dial = kontra_design::with_kit(|kit| {
        knob_face(kit, t)
            .style(kontra_design::KNOB_STYLE)
            .size(side as f32)
            .el()
    });
    let mut parts = vec![place_at(dial, dial_x as f32, dial_y as f32)];

    if show_title {
        let ty = if show_value { 0.0 } else { dial_y + side };
        parts.push(place_at(
            words_at_with_font(
                title,
                rgb(MINIMAL_MUTED),
                model::Align::Center,
                (w, title_h, s),
                None,
                Some(10.5),
                None,
                Some(0.7),
            ),
            0.0,
            ty as f32,
        ));
    }
    if show_value {
        parts.push(place_at(
            words_at_with_font(
                value,
                rgb(MINIMAL_INK),
                model::Align::Center,
                (w, value_h, s),
                None,
                Some(10.0),
                None,
                Some(0.7),
            ),
            0.0,
            (h - value_h).max(0.) as f32,
        ));
    }
    parts
}

pub(super) fn face(
    w: &Widget,
    t: f64,
    (width, height): (f64, f64),
    bare: bool,
    shift: (f64, f64),
) -> El {
    let (background, page_width, bar) = (w.colors.background, w.rect.width, w.colors.bar);
    match &w.kind {
        Kind::Slider { orientation, .. } => {
            let vertical = if bare {
                matches!(orientation, model::Orientation::Vertical)
            } else {
                height > width
            };
            if !bare && background.is_none() && bar.is_none() && w.colors.on.is_none() {
                let across = if vertical { width } else { height };
                return kontra_design::with_kit(|kit| {
                    let mut face = slider_face(kit, t as f32).thickness(across as f32);
                    if vertical {
                        face = face.vertical();
                    }
                    face.el()
                })
                .w(width)
                .h(height);
            }
            let (len, across) = if vertical {
                (height, width)
            } else {
                (width, height)
            };
            let thumb = (across * 0.6).clamp(4., 12.).min(len / 3.);
            let (at, mid) = (thumb / 2. + t * (len - thumb), (across / 2.).round());
            let box_at = |along: f64, off: f64, l: f64, th: f64, color: Color, stroked: bool| {
                let (x, y, bw, bh) = if vertical {
                    (off, len - along - l, th, l)
                } else {
                    (along, off, l, th)
                };
                let b = if stroked {
                    morf_kit::rim(block(bw.max(0.), bh.max(0.)).radius(0.), THUMB_RIM, color)
                } else {
                    morf_kit::plate(color, [])
                        .w(bw.max(0.))
                        .h(bh.max(0.))
                        .radius(0.)
                };
                place_at(b, x.max(0.) as f32, y.max(0.) as f32)
            };
            let track = background.map_or(grey_color(EDGE), super::color);
            let active = bar.or(w.colors.on).map_or(grey_color(VALUE), super::color);
            let th = (across - 2.).min(thumb * 1.4).max(2.);
            stack([
                box_at(thumb / 2., mid - 1., len - thumb, 2., track, false),
                box_at(thumb / 2., mid - 1., at - thumb / 2., 2., active, false),
                box_at(at - thumb / 2., mid - th / 2., thumb, th, active, bare),
            ])
            .w(width)
            .h(height)
        }
        Kind::Shape(shape) => super::shape::draw(
            *shape,
            page_width,
            (width, height),
            background,
            w.rotation,
            shift,
        )
        .unwrap_or_else(|| stack(Vec::<El>::new()).w(width).h(height)),
        Kind::Canvas(paints) => canvas_el(paints, page_width, (width, height)),
        _ => morf_kit::rim(
            morf_kit::plate(grey_color(FIELD), [])
                .w(width)
                .h(height)
                .radius(0.),
            EDGE_RIM,
            grey_color(EDGE),
        ),
    }
}

/// Converts [`Kind::Canvas`] painter paths into a MORF 2 retained-keyed vector
/// canvas (or an empty transparent `stack([])` when `paints` produces no draw ops).
pub(crate) fn canvas_el(
    paints: &[model::Paint],
    page_width: f64,
    (width, height): (f64, f64),
) -> El {
    let draws = canvas_draws(paints, page_width, width);
    if draws.is_empty() {
        stack(Vec::<El>::new()).w(width).h(height)
    } else {
        let mut key = CanvasKey::new(0x4341_4e56_4153_u64)
            .of(&[page_width, width, height].map(f64::to_bits))
            .of(&paints.len());
        for p in paints {
            key = key
                .of(&p.fill)
                .of(&p.stroke.map(|(c, sw)| (c, sw.to_bits())))
                .of(&p.path.len());
            for seg in &p.path {
                key = match *seg {
                    model::Seg::Move([x, y]) => key.of(&(0u8, x.to_bits(), y.to_bits())),
                    model::Seg::Line([x, y]) => key.of(&(1u8, x.to_bits(), y.to_bits())),
                    model::Seg::Cubic(arr) => key.of(&(2u8, arr.map(f64::to_bits))),
                    model::Seg::Close => key.of(&3u8),
                };
            }
        }
        canvas_keyed(key.finish(), move |_| draws.clone())
            .w(width)
            .h(height)
    }
}

/// Converts `paints` (in page points) into MORF 2 [`Draw`] operations scaled to
/// `width` view points.
pub(crate) fn canvas_draws(paints: &[model::Paint], page_width: f64, width: f64) -> Vec<Draw> {
    if paints.is_empty() {
        return Vec::new();
    }
    let k = width / page_width.max(f64::EPSILON);
    let mut out = Vec::with_capacity(paints.len());
    for p in paints {
        let path = canvas_path(&p.path, k);
        if path.is_empty() {
            continue;
        }
        if let Some(c) = p.fill {
            let paint = Paint::Solid(super::color(c).to_linear_rgba().to_array());
            out.push(Draw::fill(path.clone(), paint));
        }
        if let Some((c, stroke_w)) = p.stroke
            && stroke_w.is_finite()
            && stroke_w > 0.0
        {
            let paint = Paint::Solid(super::color(c).to_linear_rgba().to_array());
            let style = StrokeStyle {
                width: (stroke_w * k) as f32,
                cap: Cap::Butt,
                join: Join::Miter,
                ..StrokeStyle::default()
            };
            out.push(Draw::stroke(path, paint, style));
        }
    }
    out
}

fn canvas_path(segs: &[model::Seg], k: f64) -> Path {
    let at = |x: f64, y: f64| morf::geometry::Point::new((x * k) as f32, (y * k) as f32);
    let mut p = Path::new();
    for seg in segs {
        match *seg {
            model::Seg::Move([x, y]) => {
                p.move_to(at(x, y));
            }
            model::Seg::Line([x, y]) => {
                p.line_to(at(x, y));
            }
            model::Seg::Cubic([ax, ay, bx, by, x, y]) => {
                p.cubic_to(at(ax, ay), at(bx, by), at(x, y));
            }
            model::Seg::Close => {
                p.close();
            }
        }
    }
    p
}

/// Draws a `Kind::Table` widget using pure MORF 2 layout blocks (no raw canvas).
pub(super) fn table(
    w: &Widget,
    (width, height): (f64, f64),
    bare: bool,
    has_picture: bool,
    style: model::TableStyle,
) -> El {
    let Kind::Table {
        columns,
        range,
        bipolar,
        steps_shown,
        ..
    } = w.kind
    else {
        return block(width, height);
    };
    let span = (range.max - range.min).max(f64::EPSILON);
    let norm = |n: f64| ((n - range.min) / span).clamp(0., 1.);
    let mut bars: Vec<f64> = match &w.value {
        Some(model::Value::Integers(v)) => v.iter().map(|&n| norm(f64::from(n))).collect(),
        Some(model::Value::Reals(v)) => v.iter().map(|&n| norm(n)).collect(),
        _ => Vec::new(),
    };
    let limit = if columns > 0 {
        columns as usize
    } else {
        bars.len()
    };
    let shown = steps_shown
        .filter(|&s| s > 0)
        .map_or(limit, |s| (s as usize).min(limit));
    bars.truncate(shown);
    let cols = shown.max(1) as f64;
    let (background, bar, zero_line) = (w.colors.background, w.colors.bar, w.colors.zero_line);
    let draw_bg = !has_picture && (bare || !w.hide.background);
    let edges = w.table_inner_edge.is_none_or(|edge| edge.visible);
    let zero = norm(0.);
    let mut layers = Vec::new();
    let put = |x: f64, y: f64, bw: f64, bh: f64, fill: Color| {
        place_at(
            morf_kit::plate(fill, [])
                .w(bw.max(0.))
                .h(bh.max(0.))
                .radius(0.),
            x.max(0.) as f32,
            y.max(0.) as f32,
        )
    };
    let inset = if style.frame_rim {
        if draw_bg {
            layers.push(put(1., 1., width - 2., height - 2., rgb(0x2c_2c2c)));
            layers.push(put(2., 2., width - 4., height - 4., rgb(0x39_3939)));
            let bg_fill = background.map_or(rgb(0x3f_3f3f), super::color);
            layers.push(put(3., 3., width - 6., height - 6., bg_fill));
        }
        3.
    } else {
        0.
    };
    let (ix, iy, iw, ih) = (
        inset,
        inset,
        (width - 2. * inset).max(0.),
        (height - 2. * inset).max(0.),
    );
    if iw > 0. && ih > 0. {
        let bw = iw / cols;
        let (cell_bg_w, bar_w, per_cell_bg) = match style.inner_edge {
            model::TableGap::Adaptive => {
                let cw = (bw - if bw >= 3. { 1. } else { 0. }).max(1.).min(bw);
                (cw, cw, false)
            }
            model::TableGap::CellEdges {
                gap_px,
                seamless_overlap_px,
            } => {
                let (gap, over) = if edges {
                    (f64::from(gap_px), 0.)
                } else {
                    (0., f64::from(seamless_overlap_px))
                };
                let cell = (bw - gap).max(0.);
                (cell, cell + over, edges)
            }
        };
        if draw_bg
            && !style.frame_rim
            && let Some(c) = background
        {
            let fill = super::color(c);
            if per_cell_bg {
                for n in 0..shown {
                    layers.push(put(ix + n as f64 * bw, iy, cell_bg_w, ih, fill));
                }
            } else {
                layers.push(put(ix, iy, iw, ih, fill));
            }
        }
        let bar = bar.or(style.frame_rim.then(|| model::Rgba::rgb(0xd9_dee0)));
        let ink = bar.map_or(grey_color(VALUE), super::color);
        let column = |n: usize| {
            if style.frame_rim {
                let (a, b) = ((n as f64 * bw).floor(), ((n + 1) as f64 * bw).floor());
                (ix + a, (b - a - 1.).max(1.))
            } else {
                (ix + n as f64 * bw, bar_w)
            }
        };
        if style.frame_rim
            && let Some(c) = bar
        {
            let dim = super::color(model::Rgba { a: c.a / 4, ..c });
            for n in 0..shown {
                let (x, cw) = column(n);
                layers.push(put(x, iy, cw, ih, dim));
            }
        }
        let is_bipolar = bipolar && zero > 0. && zero < 1.;
        let base = iy + ih * (1. - zero);
        let min_zero = if is_bipolar {
            f64::from(style.min_zero_bar_px)
        } else {
            0.
        };
        for (n, &v) in bars.iter().enumerate() {
            let (x, cw) = column(n);
            let (top, bh) = if is_bipolar {
                let y = iy + ih * (1. - v);
                let bh = (base - y).abs().max(min_zero);
                let top = if y < base {
                    y
                } else {
                    base.min((iy + ih - min_zero).max(iy))
                };
                (top.min(base), bh)
            } else {
                let bh = v * ih;
                (iy + ih - bh, bh)
            };
            if bh > 0. {
                layers.push(put(x, top, cw, bh, ink));
            }
        }
        if edges && let Some(edge_color) = w.table_inner_edge.and_then(|e| e.color) {
            let edge_fill = super::color(edge_color);
            for n in 1..shown {
                let x = ix + n as f64 * bw - 1.;
                layers.push(put(x, iy, 1., ih, edge_fill));
            }
        }
        if style.draw_zero_line && is_bipolar {
            let line = zero_line.or(style.frame_rim.then(|| model::Rgba::rgb(0xee_eeee)));
            let line_fill = line.map_or(grey_color(EDGE), super::color);
            let ly = base.round().clamp(iy, (iy + ih - 1.).max(iy));
            layers.push(put(ix, ly, iw, 1., line_fill));
        }
    }
    stack(layers).w(width).h(height)
}

/// Parameters for the native KONTRA achromatic graphite fretboard canvas.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AmpleFretboardSpec {
    /// Number of strings (`4..=9`, index `0` = highest treble string).
    pub strings: usize,
    /// Active capo fret (`0..=12`).
    pub capo: i8,
    /// Effective open-string MIDI pitches (high-to-low, length == `strings`).
    pub open_pitches: Vec<u8>,
    /// Currently sounding MIDI notes (displayed as restrained graphite/ink markers).
    pub active_notes: Vec<u8>,
    /// Hovered `(string_idx, fret)` cell (`fret` in `1..=22`) when pointer is over the neck.
    pub hover_cell: Option<(usize, usize)>,
}

const AMPLE_FRETS: usize = 22;

/// Logarithmic fret X position in `0.0..=1.0` across 22 frets (`1 - 2^(-fret/12)`).
#[inline]
pub fn ample_fret_norm(fret: usize) -> f32 {
    if fret == 0 {
        return 0.0;
    }
    let scale = 1.0 - 2.0_f32.powf(-(AMPLE_FRETS as f32) / 12.0);
    let pos = 1.0 - 2.0_f32.powf(-(fret as f32) / 12.0);
    (pos / scale).clamp(0.0, 1.0)
}

/// Maps a local pointer `(px, py)` inside the fretted neck canvas (`width × height`)
/// to `(string_idx, fret)` where `string_idx` is `0..strings` and `fret` is `1..=22`.
#[must_use]
pub fn ample_fretboard_hit(
    width: f32,
    height: f32,
    strings: usize,
    px: f32,
    py: f32,
) -> Option<(usize, usize)> {
    let count = strings.clamp(4, 9);
    if width <= 4.0 || height <= 8.0 || px < 0.0 || px > width || py < 0.0 || py > height {
        return None;
    }
    let nut_pad = 3.0_f32;
    let right_pad = 6.0_f32;
    let span_w = (width - nut_pad - right_pad).max(1.0);
    let nx = (px - nut_pad) / span_w;
    if !(0.0..=1.0).contains(&nx) {
        return None;
    }
    let mut fret = AMPLE_FRETS;
    for f in 1..=AMPLE_FRETS {
        if nx <= ample_fret_norm(f) {
            fret = f;
            break;
        }
    }
    let string_idx = if count <= 1 {
        0
    } else {
        let step = height / (count as f32);
        ((py / step).floor()).clamp(0.0, (count - 1) as f32) as usize
    };
    Some((string_idx, fret))
}

fn ample_note_to_string_fret(note: u8, open_pitches: &[u8], capo: i8) -> Option<(usize, usize)> {
    let capo_off = i16::from(capo.max(0));
    let mut best: Option<(usize, usize)> = None;
    for (s, &open_midi) in open_pitches.iter().enumerate() {
        let uncapo = i16::from(open_midi) - capo_off;
        let diff = i16::from(note) - uncapo;
        if diff >= capo_off && diff <= AMPLE_FRETS as i16 {
            let fret = diff as usize;
            let better = match best {
                None => true,
                Some((_, prev_fret)) => fret < prev_fret,
            };
            if better {
                best = Some((s, fret));
            }
        }
    }
    best
}

/// Renders KONTRA's calm, achromatic-graphite 4–9 string guitar/bass fretboard
/// via `canvas_keyed` (no neon/cartoon colors; hairline graphite frets, steel
/// strings with realistic gauge taper, dim fret inlays, clean steel capo bar,
/// and restrained active-note rings).
#[must_use]
pub fn ample_fretboard(t: &morf_kit::Tokens, spec: AmpleFretboardSpec) -> El {
    let key = CanvasKey::new(0x414D_504C_4546_4201_u64).of(&spec).finish();
    let well = kontra_design::ui::Plane::Well.color(t);
    let control = kontra_design::ui::Plane::Control.color(t);
    let stage = kontra_design::ui::Plane::Stage.color(t);
    let ink = t.tone(morf_kit::Tone::Ink);
    let dim = t.tone(morf_kit::Tone::Dim);
    let hairline = t.tone(morf_kit::Tone::Hairline);
    let accent = t.tone(morf_kit::Tone::Accent);
    let solid = |c: Color| Paint::Solid(c.to_linear_rgba().to_array());
    let stroke = |width: f32| StrokeStyle {
        width,
        cap: Cap::Butt,
        join: Join::Miter,
        ..StrokeStyle::default()
    };
    let rect_path = |x: f32, y: f32, rw: f32, rh: f32| {
        let mut p = Path::new();
        p.rect(morf::geometry::Rect::new(x, y, rw, rh));
        p
    };
    let circle_path = |cx: f32, cy: f32, r: f32| {
        let mut p = Path::new();
        p.circle(morf::geometry::Point::new(cx, cy), r);
        p
    };
    let line_path = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let mut p = Path::new();
        p.move_to(morf::geometry::Point::new(x0, y0))
            .line_to(morf::geometry::Point::new(x1, y1));
        p
    };
    canvas_keyed(key, move |sz| {
        let (w, h) = (sz.w, sz.h);
        let mut cmds = Vec::with_capacity(96);
        let count = spec.strings.clamp(4, 9);
        let nut_pad = 3.0_f32;
        let right_pad = 6.0_f32;
        let span_w = (w - nut_pad - right_pad).max(1.0);
        let fx = |f: usize| nut_pad + ample_fret_norm(f) * span_w;
        let row_h = h / (count as f32);
        let sy = |s: usize| (s as f32 + 0.5) * row_h;

        // Fingerboard well ground.
        cmds.push(Draw::fill(rect_path(0.0, 0.0, w, h), solid(well)));

        // Subtle darkened zone behind an active capo.
        let clamped_capo = spec.capo.clamp(0, 12) as usize;
        if clamped_capo > 0 {
            let cx = fx(clamped_capo);
            cmds.push(Draw::fill(
                rect_path(nut_pad, 0.0, (cx - nut_pad).max(0.0), h),
                solid(stage.with_alpha(0.50)),
            ));
        }

        // Subtle hover cell highlight before frets & strings.
        if let Some((hs, hf)) = spec.hover_cell
            && hs < count
            && (1..=AMPLE_FRETS).contains(&hf)
        {
            let x0 = fx(hf - 1);
            let x1 = fx(hf);
            let step = row_h;
            let cy = sy(hs);
            cmds.push(Draw::fill(
                rect_path(
                    x0,
                    (cy - step * 0.45).max(0.0),
                    (x1 - x0).max(1.0),
                    step * 0.9,
                ),
                solid(ink.with_alpha(0.07)),
            ));
        }

        // Dim pearl-graphite fret inlay dots (3, 5, 7, 9, 12 double, 15, 17, 19, 21).
        let inlay_r = (h * 0.022).clamp(2.4, 3.6);
        let inlay_paint = solid(dim.with_alpha(0.32));
        for fret in [3usize, 5, 7, 9, 12, 15, 17, 19, 21] {
            let mx = (fx(fret - 1) + fx(fret)) * 0.5;
            if fret == 12 {
                cmds.push(Draw::fill(
                    circle_path(mx, h * 0.30, inlay_r),
                    inlay_paint.clone(),
                ));
                cmds.push(Draw::fill(
                    circle_path(mx, h * 0.70, inlay_r),
                    inlay_paint.clone(),
                ));
            } else {
                cmds.push(Draw::fill(
                    circle_path(mx, h * 0.5, inlay_r),
                    inlay_paint.clone(),
                ));
            }
        }

        // Hairline graphite fret wires (`1..=22`).
        for fret in 1..=AMPLE_FRETS {
            let x = fx(fret).round() + 0.5;
            let wire_col = if fret == 12 {
                dim.with_alpha(0.55)
            } else {
                hairline.with_alpha(0.85)
            };
            cmds.push(Draw::stroke(
                line_path(x, 0.0, x, h),
                solid(wire_col),
                stroke(1.0),
            ));
        }

        // Crisp machined graphite nut bar at x = 0..nut_pad.
        cmds.push(Draw::fill(
            rect_path(0.0, 0.0, nut_pad, h),
            solid(dim.with_alpha(0.75)),
        ));

        // Strings (subtle brushed-steel thickness progression from treble to bass).
        for s in 0..count {
            let y = sy(s);
            let frac = if count > 1 {
                s as f32 / (count - 1) as f32
            } else {
                0.5
            };
            let gauge = 0.95 + frac * 1.15;
            cmds.push(Draw::stroke(
                line_path(nut_pad, y + 1.0, w, y + 1.0),
                solid(stage.with_alpha(0.65)),
                stroke(gauge),
            ));
            let alpha = 0.52 + frac * 0.24;
            cmds.push(Draw::stroke(
                line_path(nut_pad, y, w, y),
                solid(ink.with_alpha(alpha)),
                stroke(gauge),
            ));
        }

        // Clean brushed-graphite vertical capo clamp bar (no orange slab!).
        if clamped_capo > 0 {
            let cx = fx(clamped_capo) - 2.5;
            let bar = rect_path(cx, 1.0, 4.0, (h - 2.0).max(1.0));
            cmds.push(Draw::fill(bar.clone(), solid(control)));
            cmds.push(Draw::stroke(bar, solid(ink.with_alpha(0.75)), stroke(1.0)));
        }

        // Active sounding note markers (restrained machined ink/accent rings).
        let marker_r = (row_h * 0.34).clamp(4.0, 6.5);
        for &note in &spec.active_notes {
            if let Some((s, fret)) = ample_note_to_string_fret(note, &spec.open_pitches, spec.capo)
                && s < count
            {
                let cy = sy(s);
                let cx = if fret == 0 {
                    nut_pad + marker_r + 2.0
                } else {
                    (fx(fret - 1) + fx(fret)) * 0.5
                };
                let outer = circle_path(cx, cy, marker_r);
                cmds.push(Draw::fill(outer.clone(), solid(control)));
                cmds.push(Draw::stroke(outer, solid(accent), stroke(1.5)));
                cmds.push(Draw::fill(circle_path(cx, cy, marker_r * 0.42), solid(ink)));
            }
        }

        cmds
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rendered_label_cache_keys_by_alignment_and_reuses_matching_entry() {
        let glyph_px = vec![
            255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255,
        ];
        let glyph = Arc::new(Image::rgba(2, 2, glyph_px).expect("glyph"));
        let glyphs: kontra_ui_pictures::Glyphs = (0..256).map(|_| Arc::clone(&glyph)).collect();

        let make_style = |align| TextStyle {
            font: model::Font::Stock(0),
            size: Some(10.0),
            weight: None,
            inset: None,
            color: model::Rgba::rgb(0xfe_fefe),
            align,
        };

        let (left_a, _, _) = rasterize_label_image(
            "HI",
            &make_style(model::Align::Left),
            Some(1),
            (60.0, 14.0, 1.0, 1.0),
            (2.0, 2.0),
            (&glyphs, 3),
        )
        .expect("left label");
        let (left_b, _, _) = rasterize_label_image(
            "HI",
            &make_style(model::Align::Left),
            Some(1),
            (60.0, 14.0, 1.0, 1.0),
            (2.0, 2.0),
            (&glyphs, 3),
        )
        .expect("left label cached");
        let (center, _, _) = rasterize_label_image(
            "HI",
            &make_style(model::Align::Center),
            Some(1),
            (60.0, 14.0, 1.0, 1.0),
            (2.0, 2.0),
            (&glyphs, 3),
        )
        .expect("center label");
        let (right, _, _) = rasterize_label_image(
            "HI",
            &make_style(model::Align::Right),
            Some(1),
            (60.0, 14.0, 1.0, 1.0),
            (2.0, 2.0),
            (&glyphs, 3),
        )
        .expect("right label");

        assert!(
            Arc::ptr_eq(&left_a, &left_b),
            "identical (FontKey, Align) must reuse cached raster"
        );
        assert_ne!(
            left_a.id(),
            center.id(),
            "Align::Left and Align::Center must not collide in rendered label cache"
        );
        assert_ne!(
            center.id(),
            right.id(),
            "Align::Center and Align::Right must not collide in rendered label cache"
        );

        let first_lit_x = |img: &Image| -> usize {
            img.rgba
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, p)| p[3] > 0)
                .map(|(idx, _)| idx % img.width as usize)
                .min()
                .expect("lit pixel")
        };
        assert!(first_lit_x(&left_a) < first_lit_x(&center));
        assert!(first_lit_x(&center) < first_lit_x(&right));

        // Non-finite or oversized dimensions must return None cleanly without overflowing or allocating.
        for bad_geom in [
            (f64::NAN, 14.0, 1.0, 1.0),
            (60.0, f64::INFINITY, 1.0, 1.0),
            (20_000.0, 14.0, 1.0, 1.0),
            (60.0, 14.0, -1.0, 1.0),
        ] {
            assert!(
                rasterize_label_image(
                    "HI",
                    &make_style(model::Align::Left),
                    Some(1),
                    bad_geom,
                    (2.0, 2.0),
                    (&glyphs, 3),
                )
                .is_none(),
                "invalid label geometry {bad_geom:?} must be rejected safely"
            );
        }
    }
}
