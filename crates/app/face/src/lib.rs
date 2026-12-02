//! A KSP script's performance view as a `kontra_ui_model` tree, built once
//! per load from declarations and the control store after `on init`.

use std::collections::{HashMap, HashSet};

use kontra_engine::{ControlLook, Page};
use kontra_ksp::{Cells, Control, ControlKind, FIRST_UI_ID, SYMBOL_BASE, Script};

use crate::perf_view::{View, ViewControl};

pub mod perf_view;

mod keybed;
mod looks;
pub mod lua;
mod nui;
mod picture;
pub mod toontrack;
mod waves;
mod widget;
use kontra_ui_model as ui;
pub use looks::{LOOK, Looks};
pub use picture::{Library, meta as picture_meta};
pub use waves::Waves;
use widget::{Decl, widget};

const DEFAULT_WIDTH: u32 = 633;
const HEADER: u32 = 68;
const HIDE_PART_BG: i32 = 1;
const HIDE_PART_TITLE: i32 = 2;
const HIDE_PART_VALUE: i32 = 4;
const HIDE_WHOLE_CONTROL: i32 = 16;

/// Kontakt's 27 factory fonts: `(rgb, size, weight)`.
const FACTORY_FONTS: [(u32, f32, Option<f32>); 27] = [
    (0xfefefe, 10.0, None),       // 0
    (0xfefefe, 12.6, Some(700.)), // 1
    (0x373733, 10.0, None),       // 2
    (0xcccccc, 10.0, None),       // 3
    (0xe3c269, 10.0, None),       // 4
    (0xe4d182, 12.6, Some(700.)), // 5
    (0x7d3012, 10.0, None),       // 6
    (0x853519, 12.6, Some(700.)), // 7
    (0x48443c, 10.0, None),       // 8
    (0x000000, 10.0, None),       // 9
    (0xd9d9d9, 10.0, None),       // 10
    (0x898c8d, 10.0, None),       // 11
    (0x1b1b1a, 10.9, Some(600.)), // 12
    (0xd2dce1, 10.9, Some(600.)), // 13
    (0xb9b9b9, 10.9, Some(600.)), // 14
    (0x5f5f5f, 10.0, None),       // 15
    (0x000000, 12.1, Some(700.)), // 16
    (0xfefefe, 12.1, Some(700.)), // 17
    (0xfefefe, 10.9, Some(600.)), // 18
    (0x000000, 12.6, Some(700.)), // 19
    (0x7f7f7f, 12.6, Some(700.)), // 20
    (0x7f7f7f, 12.1, Some(700.)), // 21
    (0x000000, 11.5, Some(600.)), // 22
    (0x7f7f7f, 11.5, Some(600.)), // 23
    (0xffffff, 11.5, Some(600.)), // 24
    (0x0c2431, 10.9, Some(600.)), // 25
    (0xfefefe, 10.0, None),       // 26
];

/// What the tree needs from a compiled script once its program is in the plan.
#[derive(Clone, Debug)]
pub struct Face {
    controls: Vec<(Control, Box<str>, Cells)>,
    shows: Vec<(u32, u32)>,
    picks: Vec<(u32, u32)>,
    symbols: Vec<Box<str>>,
    view: Option<View>,
    native: Option<nui::Native>,
    pub player: bool,
}

impl Face {
    /// Builds a [`Face`] from `script` and its library `data` files.
    #[must_use]
    pub fn of(script: &Script, data: &[(String, Vec<u8>)]) -> Self {
        let controls = script
            .controls
            .iter()
            .filter_map(|c| {
                let v = script.variables.get(c.variable as usize)?;
                Some((c.clone(), v.name.clone(), v.cells))
            })
            .collect();
        let symbols = script
            .symbols
            .iter()
            .map(|s| {
                if s.starts_with('$') {
                    s.to_ascii_uppercase().into_boxed_str()
                } else {
                    s.clone()
                }
            })
            .collect();
        Self {
            controls,
            shows: script.shows.clone(),
            picks: script.picks.clone(),
            symbols,
            view: perf_view::find(data).map(|(_, view)| view),
            native: nui::Native::of(data),
            player: false,
        }
    }

    #[must_use]
    pub fn has_view(&self) -> bool {
        self.view.is_some()
    }

    #[must_use]
    pub fn control_id(&self, name: &str) -> Option<i32> {
        let (control, ..) = self
            .controls
            .iter()
            .find(|(_, n, _)| n.eq_ignore_ascii_case(name))?;
        Some(FIRST_UI_ID + i32::try_from(control.variable).ok()?)
    }

    #[must_use]
    pub fn text_cell(&self, name: &str) -> Option<u32> {
        self.controls.iter().find_map(|(_, n, cells)| match cells {
            Cells::Text { base, .. } if n.eq_ignore_ascii_case(name) => Some(*base),
            _ => None,
        })
    }

    fn par_name(&self, par: i32) -> Option<&str> {
        let n = usize::try_from(par.checked_sub(SYMBOL_BASE)?).ok()?;
        self.symbols
            .get(n)
            .map(|s| &**s)
            .or_else(|| LOOK.get(n - self.symbols.len()).copied())
    }
}

type ColorSlot = fn(&mut ui::Colors) -> &mut Option<ui::Rgba>;
const COLORS: [(&str, ColorSlot); 13] = [
    ("$CONTROL_PAR_BG_COLOR", |c| &mut c.background),
    ("$CONTROL_PAR_ON_COLOR", |c| &mut c.on),
    ("$CONTROL_PAR_OFF_COLOR", |c| &mut c.off),
    ("$CONTROL_PAR_BAR_COLOR", |c| &mut c.bar),
    ("$CONTROL_PAR_PEAK_COLOR", |c| &mut c.peak),
    ("$CONTROL_PAR_OVERLOAD_COLOR", |c| &mut c.overload),
    ("$CONTROL_PAR_ZERO_LINE_COLOR", |c| &mut c.zero_line),
    ("$CONTROL_PAR_WAVE_COLOR", |c| &mut c.wave),
    ("$CONTROL_PAR_WAVE_CURSOR_COLOR", |c| &mut c.wave_cursor),
    ("$CONTROL_PAR_SLICEMARKERS_COLOR", |c| &mut c.slice_markers),
    ("$CONTROL_PAR_WAVE_END_COLOR", |c| &mut c.wave_end),
    ("$CONTROL_PAR_WAVETABLE_COLOR", |c| &mut c.wavetable),
    ("$CONTROL_PAR_WAVETABLE_END_COLOR", |c| &mut c.wavetable_end),
];

const CARRIED: &[&str] = &[
    "$CONTROL_PAR_CUSTOM_ID",
    "$CONTROL_PAR_NUM_ITEMS",
    "$CONTROL_PAR_SELECTED_ITEM_IDX",
    "$CONTROL_PAR_KEY_SHIFT",
    "$CONTROL_PAR_KEY_ALT",
    "$CONTROL_PAR_KEY_CONTROL",
    "$CONTROL_PAR_TEXTLINE",
    "$CONTROL_PAR_DND_BEHAVIOUR",
    "$CONTROL_PAR_MIDI_EXPORT_AREA_IDX",
    "$CONTROL_PAR_IDENTIFIER",
    "$CONTROL_PAR_TYPE",
    "$CONTROL_PAR_NONE",
];

const MAPPED: &[&str] = &[
    "$CONTROL_PAR_VALUE",
    "$CONTROL_PAR_TEXT",
    "$CONTROL_PAR_LABEL",
    "$CONTROL_PAR_HELP",
    "$CONTROL_PAR_UNIT",
    "$CONTROL_PAR_DEFAULT_VALUE",
    "$CONTROL_PAR_MIN_VALUE",
    "$CONTROL_PAR_MAX_VALUE",
    "$CONTROL_PAR_POS_X",
    "$CONTROL_PAR_POS_Y",
    "$CONTROL_PAR_WIDTH",
    "$CONTROL_PAR_HEIGHT",
    "$CONTROL_PAR_HIDE",
    "$CONTROL_PAR_Z_LAYER",
    "$CONTROL_PAR_PICTURE",
    "$CONTROL_PAR_PICTURE_STATE",
    "$CONTROL_PAR_PARENT_PANEL",
    "$CONTROL_PAR_TEXTPOS_Y",
    "$CONTROL_PAR_VALUEPOS_Y",
    "$CONTROL_PAR_FONT_TYPE",
    "$CONTROL_PAR_TEXT_ALIGNMENT",
    "$CONTROL_PAR_MOUSE_BEHAVIOUR",
    "$CONTROL_PAR_AUTOMATION_NAME",
    "$CONTROL_PAR_SHORT_NAME",
    "$CONTROL_PAR_ALLOW_AUTOMATION",
    "$CONTROL_PAR_AUTOMATION_ID",
    "$CONTROL_PAR_SHOW_ARROWS",
    "$CONTROL_PAR_VERTICAL",
    "$CONTROL_PAR_DISABLE_TEXT_SHIFTING",
    "$CONTROL_PAR_ACTIVE_INDEX",
    "$CONTROL_PAR_BASEPATH",
    "$CONTROL_PAR_FILEPATH",
    "$CONTROL_PAR_FILE_TYPE",
    "$CONTROL_PAR_COLUMN_WIDTH",
    "$CONTROL_PAR_MOUSE_BEHAVIOUR_X",
    "$CONTROL_PAR_MOUSE_BEHAVIOUR_Y",
    "$CONTROL_PAR_MOUSE_MODE",
    "$CONTROL_PAR_WT_VIS_MODE",
    "$CONTROL_PAR_WT_ZONE",
    "$CONTROL_PAR_PARALLAX_X",
    "$CONTROL_PAR_PARALLAX_Y",
    "$CONTROL_PAR_CURSOR_PICTURE",
    "$CONTROL_PAR_RANGE_MIN",
    "$CONTROL_PAR_WF_VIS_MODE",
    "$CONTROL_PAR_BG_ALPHA",
    "$CONTROL_PAR_WAVE_ALPHA",
    "$CONTROL_PAR_WAVE_END_ALPHA",
    "$CONTROL_PAR_WAVETABLE_ALPHA",
    "$CONTROL_PAR_WAVETABLE_END_ALPHA",
    "$CONTROL_PAR_RANGE_MAX",
    "$CONTROL_PAR_GRID_X",
    "$CONTROL_PAR_GRID_Y",
    "$CONTROL_PAR_GRID_WIDTH",
    "$CONTROL_PAR_GRID_HEIGHT",
    "$CONTROL_PAR_DND_ACCEPT_AUDIO",
    "$CONTROL_PAR_DND_ACCEPT_MIDI",
    "$CONTROL_PAR_DND_ACCEPT_ARRAY",
    "$CONTROL_PAR_RECEIVE_DRAG_EVENTS",
    "table_steps_shown",
    "level_meter",
    "level_meter_group",
    "level_meter_generic",
    "wf_flags",
    "wf_cursor",
    "wf_highlight",
    "wf_drag_note",
];

const STATE_FONTS: [&str; 6] = [
    "$CONTROL_PAR_FONT_TYPE",
    "$CONTROL_PAR_FONT_TYPE_ON",
    "$CONTROL_PAR_FONT_TYPE_OFF_PRESSED",
    "$CONTROL_PAR_FONT_TYPE_ON_PRESSED",
    "$CONTROL_PAR_FONT_TYPE_OFF_HOVER",
    "$CONTROL_PAR_FONT_TYPE_ON_HOVER",
];

/// Whether KSP parameter `par` is carried or intentionally ignored (case-insensitive).
pub fn mapped(par: &str) -> bool {
    let has = |list: &[&str]| list.iter().any(|p| p.eq_ignore_ascii_case(par));
    has(MAPPED)
        || has(CARRIED)
        || has(&STATE_FONTS)
        || COLORS.iter().any(|(c, _)| c.eq_ignore_ascii_case(par))
        || par
            .get(.."$CONTROL_PAR_NKS_".len())
            .is_some_and(|p| p.eq_ignore_ascii_case("$CONTROL_PAR_NKS_"))
}

struct Props<'a> {
    ints: HashMap<&'a str, i32>,
    texts: HashMap<&'a str, &'a str>,
    entries: Vec<(&'a str, i32, &'a str)>,
    face: &'a Face,
}

impl Props<'_> {
    fn int(&self, name: &str) -> Option<i32> {
        self.ints.get(name).copied()
    }
    fn text(&self, name: &str) -> Option<&str> {
        self.texts.get(name).copied()
    }
    fn symbol(&self, name: &str) -> Option<&str> {
        self.face.par_name(self.int(name)?)
    }
    fn entry(&self, name: &str, index: i32) -> Option<&str> {
        self.entries
            .iter()
            .find(|&&(n, i, _)| n == name && i == index)
            .map(|&(_, _, t)| t)
    }
}

struct Builder<'p> {
    ui: ui::Interface,
    assets: HashMap<String, ui::AssetRef>,
    styles: HashMap<(i32, i32), ui::StyleRef>,
    picture: &'p dyn Fn(&str) -> Option<ui::ImageMeta>,
    nui: Vec<nui::Slot>,
}

impl Builder<'_> {
    fn register_asset(
        &mut self,
        path: String,
        kind: impl FnOnce(&str, &dyn Fn(&str) -> Option<ui::ImageMeta>) -> ui::AssetKind,
    ) -> ui::AssetRef {
        if let Some(&a) = self.assets.get(&path) {
            return a;
        }
        let a = ui::AssetRef(self.ui.assets.len());
        let kind = kind(&path, self.picture);
        self.ui.assets.push(ui::Asset {
            path: path.clone(),
            kind,
        });
        self.assets.insert(path, a);
        a
    }

    fn asset(&mut self, name: &str) -> Option<ui::AssetRef> {
        (!name.is_empty()).then(|| self.file_asset(picture_path(name)))
    }

    fn file_asset(&mut self, path: String) -> ui::AssetRef {
        self.register_asset(path, |p, pic| {
            ui::AssetKind::Image(pic(p).unwrap_or_default())
        })
    }

    fn font_asset(&mut self, name: &str) -> ui::AssetRef {
        self.register_asset(picture_path(name), |_, _| ui::AssetKind::BitmapFont)
    }

    fn style(&mut self, font: i32, align: i32, bitmap: Option<&str>) -> ui::StyleRef {
        if let Some(&s) = self.styles.get(&(font, align)) {
            return s;
        }
        let bitmap = bitmap.map(|name| self.font_asset(name));
        let styles = &mut self.ui.styles;
        *self.styles.entry((font, align)).or_insert_with(|| {
            let factory = usize::try_from(font)
                .ok()
                .and_then(|f| FACTORY_FONTS.get(f));
            styles.push(ui::TextStyle {
                font: bitmap.map_or(ui::Font::Stock(font), ui::Font::Bitmap),
                size: factory.map(|&(_, size, _)| size),
                weight: bitmap
                    .is_none()
                    .then(|| factory.and_then(|&(_, _, w)| w))
                    .flatten(),
                inset: None,
                color: factory.map_or(ui::Rgba::default(), |&(c, _, _)| ui::Rgba::rgb(c)),
                align: match align {
                    0 => ui::Align::Left,
                    2 => ui::Align::Right,
                    _ => ui::Align::Center,
                },
            });
            ui::StyleRef(styles.len() - 1)
        })
    }

    fn unsupported(&mut self, widget: Option<usize>, feature: impl Into<String>, value: String) {
        self.ui.unsupported.push(ui::Unsupported {
            widget: widget.map(ui::WidgetRef),
            feature: feature.into(),
            value,
        });
    }
}

/// Library-relative path of a KSP picture name.
#[must_use]
pub fn picture_path(name: &str) -> String {
    format!("Resources/pictures/{name}.png")
}

/// KSP colours are `0xRRGGBB`, or `0xAARRGGBB` when the top byte is set.
fn color(v: i32) -> ui::Rgba {
    let v = v as u32;
    let a = (v >> 24) as u8;
    ui::Rgba {
        a: if a == 0 { 255 } else { a },
        ..ui::Rgba::rgb(v & 0xFF_FFFF)
    }
}

fn unit(n: i32) -> &'static str {
    const UNITS: [&str; 7] = ["", "dB", "Hz", "%", "ms", "oct", "st"];
    usize::try_from(n)
        .ok()
        .and_then(|i| UNITS.get(i).copied())
        .unwrap_or("")
}

#[derive(Clone, Copy, Debug)]
struct Key {
    id: i32,
    control: Option<usize>,
    view: Option<usize>,
}

fn keys(face: &Face) -> Vec<Key> {
    let script: HashMap<String, usize> = face
        .controls
        .iter()
        .enumerate()
        .map(|(n, (_, name, _))| (name.to_ascii_lowercase(), n))
        .collect();
    let id = |n: usize| {
        let (control, ..) = face.controls.get(n)?;
        Some(FIRST_UI_ID + i32::try_from(control.variable).ok()?)
    };
    let viewed = face.view.iter().flat_map(|v| &v.controls);
    let mut keys: Vec<Key> = viewed
        .clone()
        .enumerate()
        .filter_map(|(v, c)| {
            let control = script.get(&c.name.to_ascii_lowercase()).copied();
            Some(Key {
                id: control.map_or_else(|| Some(-1 - i32::try_from(v).ok()?), id)?,
                control,
                view: Some(v),
            })
        })
        .collect();
    let in_view: HashSet<String> = viewed.map(|v| v.name.to_ascii_lowercase()).collect();
    keys.extend(
        face.controls
            .iter()
            .enumerate()
            .filter(|(_, (_, name, _))| !in_view.contains(&name.to_ascii_lowercase()))
            .filter_map(|(n, _)| {
                Some(Key {
                    id: id(n)?,
                    control: Some(n),
                    view: None,
                })
            }),
    );
    keys
}

const UNTOUCHED: ControlLook<'static> = ControlLook {
    value: None,
    pars: &[],
    texts: &[],
    menu: &[],
    generation: 0,
};

fn decl<'a>(face: &'a Face, slot: u8, engine: &'a dyn Looks, key: Key) -> Option<Decl<'a>> {
    let view = key.view.and_then(|v| face.view.as_ref()?.controls.get(v));
    let control = key.control.and_then(|n| face.controls.get(n));
    let look = match control {
        Some(_) => engine.control_look(slot, key.id)?,
        None => UNTOUCHED,
    };
    let cells = control.map_or(Cells::Const, |c| c.2);
    Some(Decl {
        kind: view.map(|v| v.kind).or(control.map(|c| c.0.kind))?,
        params: view.map(|v| &*v.params).or(control.map(|c| &*c.0.params))?,
        view,
        name: view.map(|v| &*v.name).or(control.map(|c| &*c.1))?,
        cells,
        id: key.id,
        look,
        text: widget::text(engine, slot, cells),
    })
}

fn fnv_step(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x100_0000_01b3)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    generation: u32,
    value: Option<i64>,
    cells: u64,
}

impl Seen {
    fn of(d: &Decl<'_>, slot: u8, engine: &dyn Looks) -> Self {
        const FNV: u64 = 0xcbf2_9ce4_8422_2325;
        let cells = match d.cells {
            Cells::Int { base, len } | Cells::Real { base, len } if len > 1 => (base..base + len)
                .fold(FNV, |h, c| {
                    fnv_step(
                        h,
                        engine.script_cell_in(slot, c as usize).unwrap_or(0) as u64,
                    )
                }),
            Cells::Text { base, .. } => engine
                .script_text_in(slot, base as usize)
                .unwrap_or_default()
                .bytes()
                .fold(FNV, |h, b| fnv_step(h, u64::from(b))),
            _ => 0,
        };
        Self {
            generation: d.look.generation,
            value: d.look.value,
            cells,
        }
    }
}

/// A script's UI tree kept current across incremental [`Live::refresh`] calls.
pub struct Live {
    pub tree: ui::Interface,
    keys: Vec<Key>,
    seen: Vec<Seen>,
    page: Option<Page>,
    assets: HashMap<String, ui::AssetRef>,
    styles: HashMap<(i32, i32), ui::StyleRef>,
    native: Option<nui::Shown>,
}

/// Script `slot`'s performance view as `on init` left it.
///
/// # Errors
/// When the script built a tree the model rejects (bad nesting).
pub fn interface(
    face: &Face,
    slot: u8,
    engine: &dyn Looks,
    picture: &dyn Fn(&str) -> Option<ui::ImageMeta>,
) -> Result<ui::Interface, ui::Error> {
    Live::new(face, slot, engine, picture).map(|l| l.tree)
}

impl Live {
    /// Builds the tree, as [`interface`].
    ///
    /// # Errors
    /// When the script built a tree the model rejects (bad nesting).
    pub fn new(
        face: &Face,
        slot: u8,
        engine: &dyn Looks,
        picture: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Result<Self, ui::Error> {
        let (keys, decls): (Vec<_>, Vec<_>) = keys(face)
            .into_iter()
            .filter_map(|k| decl(face, slot, engine, k).map(|d| (k, d)))
            .unzip();
        let seen = decls.iter().map(|d| Seen::of(d, slot, engine)).collect();
        let mut bld = Builder {
            ui: ui::Interface {
                source: ui::Source::Ksp { slot },
                z_order: ui::ZOrder::Global,
                picture_sizing: ui::PictureSizing::IntrinsicWhenUnstretched,
                stock_skin: ui::StockSkin::Kontakt,
                text_policy: ui::TextPolicy::KONTAKT,
                table_style: ui::TableStyle::KONTAKT,
                ..Default::default()
            },
            assets: HashMap::new(),
            styles: HashMap::new(),
            picture,
            nui: Vec::new(),
        };
        let native = build(&mut bld, face, slot, engine, &decls)?;
        bld.ui.keybed = keybed::keybed(engine.keys());
        bld.ui.key_names = keybed::names(engine.keys());
        bld.ui.key_pressed = keybed::pressed(engine.keys(), engine.pressed_support());
        bld.ui.message = engine.message().to_owned();
        Ok(Self {
            tree: bld.ui,
            keys,
            seen,
            page: engine.page(slot).copied(),
            assets: bld.assets,
            styles: bld.styles,
            native,
        })
    }

    /// Rebuilds only the widgets and page that changed since the last call.
    pub fn refresh(
        &mut self,
        face: &Face,
        slot: u8,
        engine: &dyn Looks,
        picture: &dyn Fn(&str) -> Option<ui::ImageMeta>,
    ) -> Changes {
        let page = engine.page(slot).copied();
        let page = (page != self.page).then(|| {
            self.page = page;
            page
        });
        let (keybed, names) = (keybed::keybed(engine.keys()), keybed::names(engine.keys()));
        let pressed = keybed::pressed(engine.keys(), engine.pressed_support());
        let message = engine.message() != self.tree.message;
        if message {
            self.tree.message = engine.message().to_owned();
        }
        let keys = message
            || keybed != self.tree.keybed
            || names != self.tree.key_names
            || pressed != self.tree.key_pressed;
        if keys {
            (self.tree.keybed, self.tree.key_names, self.tree.key_pressed) =
                (keybed, names, pressed);
        }
        let mut changed = Vec::new();
        for (n, (&key, seen)) in self.keys.iter().zip(&mut self.seen).enumerate() {
            if let Some(d) = decl(face, slot, engine, key) {
                let now = Seen::of(&d, slot, engine);
                if now != *seen {
                    *seen = now;
                    changed.push((n, d));
                }
            }
        }
        let dirty = self.native.as_ref().is_some_and(nui::Shown::dirty);
        if changed.is_empty() && page.is_none() && !dirty {
            return Changes {
                keys,
                ..Changes::default()
            };
        }
        let mut bld = Builder {
            ui: std::mem::take(&mut self.tree),
            assets: std::mem::take(&mut self.assets),
            styles: std::mem::take(&mut self.styles),
            picture,
            nui: Vec::new(),
        };
        if let Some(page) = page {
            bld.ui.pages.clear();
            if let Some(page) = page {
                page_of(&mut bld, &page, face.view.as_ref());
            }
        }
        let mut out = Vec::with_capacity(changed.len());
        for (n, d) in &changed {
            let props = props(face, d);
            let mut w = widget(&mut bld, slot, d, &props, engine);
            if let Some(old) = bld.ui.widgets.get_mut(*n) {
                (w.parent, w.shows, w.spells) = (old.parent, old.shows, old.spells);
                w.hidden = w.hidden || self.native.is_some();
                *old = w;
                out.push(ui::WidgetRef(*n));
            }
        }
        if let Some(native) = &mut self.native {
            let decls: Vec<_> = changed.into_iter().map(|(_, d)| d).collect();
            out.extend(native.refresh(&mut bld, face, &decls));
        }
        (self.tree, self.assets, self.styles) = (bld.ui, bld.assets, bld.styles);
        Changes {
            page: page.is_some(),
            keys,
            widgets: out,
        }
    }

    /// The UI ids, array cells, and text cells read by [`Live::refresh`].
    #[must_use]
    pub fn reads(&self, face: &Face) -> (Vec<i32>, Vec<u32>, Vec<u32>) {
        let (mut ids, mut cells, mut texts) = (Vec::new(), Vec::new(), Vec::new());
        for (id, (_, _, c)) in self
            .keys
            .iter()
            .filter_map(|k| Some((k.id, face.controls.get(k.control?)?)))
        {
            ids.push(id);
            match *c {
                Cells::Int { base, len } | Cells::Real { base, len } if len > 1 => {
                    cells.extend(base..base + len);
                }
                Cells::Text { base, .. } => texts.push(base),
                _ => {}
            }
        }
        (ids, cells, texts)
    }
}

/// What one [`Live::refresh`] changed.
#[derive(Debug, Default, PartialEq)]
pub struct Changes {
    pub page: bool,
    pub keys: bool,
    pub widgets: Vec<ui::WidgetRef>,
}

impl Changes {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.page && !self.keys && self.widgets.is_empty()
    }
}

fn build(
    bld: &mut Builder<'_>,
    face: &Face,
    slot: u8,
    engine: &dyn Looks,
    decls: &[Decl<'_>],
) -> Result<Option<nui::Shown>, ui::Error> {
    if let Some(page) = engine.page(slot) {
        page_of(bld, page, face.view.as_ref());
    }
    let by_id: HashMap<i32, usize> = decls.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let by_name: HashMap<String, i32> = decls
        .iter()
        .map(|d| (d.name.to_ascii_lowercase(), d.id))
        .collect();
    let mut own_layer = Vec::with_capacity(decls.len());
    for (i, d) in decls.iter().enumerate() {
        let props = props(face, d);
        own_layer.push(props.int("$CONTROL_PAR_Z_LAYER").is_some());
        let mut w = widget(bld, slot, d, &props, engine);
        let parent = props.int("$CONTROL_PAR_PARENT_PANEL").or_else(|| {
            let name = d.view?.parent.as_deref()?;
            by_name.get(&name.to_ascii_lowercase()).copied()
        });
        if let Some(parent) = parent {
            match by_id.get(&parent) {
                Some(&p)
                    if p != i && decls.get(p).is_some_and(|d| d.kind == ControlKind::Panel) =>
                {
                    w.parent = Some(ui::WidgetRef(p));
                }
                _ => bld.unsupported(Some(i), "$CONTROL_PAR_PARENT_PANEL", parent.to_string()),
            }
        }
        for (&par, &value) in &props.ints {
            if !mapped(par) {
                bld.unsupported(Some(i), par, value.to_string());
            }
        }
        for (&par, &value) in &props.texts {
            if !mapped(par) {
                bld.unsupported(Some(i), par, value.into());
            }
        }
        bld.ui.widgets.push(w);
    }
    if let Err(ui::Error::ParentCycle(at)) = bld.ui.validate()
        && let Some(w) = bld.ui.widgets.get_mut(at.0)
    {
        let parent = w.parent.take();
        bld.unsupported(
            Some(at.0),
            "$CONTROL_PAR_PARENT_PANEL",
            format!("cycle via {:?}", parent.map(|p| p.0)),
        );
    }
    let tree: Vec<(Option<ui::WidgetRef>, i32)> =
        bld.ui.widgets.iter().map(|w| (w.parent, w.z)).collect();
    for (i, w) in bld.ui.widgets.iter_mut().enumerate().take(decls.len()) {
        let mut at = tree.get(i).and_then(|t| t.0);
        for _ in 0..decls.len() {
            let Some(&(parent, z)) = at.and_then(|p| tree.get(p.0)) else {
                break;
            };
            if at.is_some_and(|p| own_layer.get(p.0) == Some(&true)) {
                w.z = z;
            }
            at = parent;
        }
    }
    let at = |v: u32| by_id.get(&(FIRST_UI_ID + i32::try_from(v).ok()?)).copied();
    let links = face
        .shows
        .iter()
        .map(|l| (l, false))
        .chain(face.picks.iter().map(|l| (l, true)));
    for (&(picture, control), spells) in links {
        if let (Some(p), Some(c)) = (at(picture), at(control))
            && let Some(w) = bld.ui.widgets.get_mut(p)
        {
            match decls.get(c).map(|d| d.kind) {
                Some(ControlKind::Menu) if spells => w.spells = Some(ui::WidgetRef(c)),
                Some(ControlKind::Knob | ControlKind::Slider) if !spells => {
                    w.shows = Some(ui::WidgetRef(c));
                }
                _ => {}
            }
        }
    }
    let native = face
        .native
        .as_ref()
        .and_then(|n| nui::face(bld, face, n, decls));
    for skipped in face.view.iter().flat_map(|v| &v.skipped) {
        bld.unsupported(None, "performance view control", skipped.clone());
    }
    bld.ui.validate()?;
    Ok(native)
}

fn page_of(bld: &mut Builder<'_>, page: &Page, view: Option<&View>) {
    bld.ui.performance = page.performance || view.is_some();
    let or_view = |set: &str, view: Option<&String>| {
        (!set.is_empty())
            .then(|| set.to_owned())
            .or_else(|| view.cloned())
            .unwrap_or_default()
    };
    let wallpaper = or_view(
        page.wallpaper.as_str(),
        view.and_then(|v| v.wallpaper.as_ref()),
    );
    let icon = or_view(page.icon.as_str(), view.and_then(|v| v.icon.as_ref()));
    let background = ui::Background {
        image: bld.asset(&wallpaper),
        offset_y: page.skin_offset,
        origin_y: HEADER,
        above: 4,
        color: page
            .color
            .or(view.and_then(|v| v.color))
            .map(|c| ui::Rgba::rgb(c as u32))
            .or(Some(ui::Rgba::rgb(0xf0_efe4))),
        frame: u32::try_from(page.wallpaper_frame).unwrap_or(0),
    };
    bld.ui.icon = bld.asset(&icon);
    bld.ui.icon_hidden = page.icon_hide & HIDE_WHOLE_CONTROL != 0;
    let height_px = page.height_px.or(view
        .and_then(|v| v.height)
        .filter(|_| page.height_rows.is_none()));
    let height_rows = height_px
        .is_none()
        .then(|| page.height_rows.map(|r| r.max(1) as u32))
        .flatten();
    let height = match (height_px, height_rows) {
        (Some(px), _) => px.max(1) as u32,
        (None, Some(_)) => 0,
        (None, None) => 100,
    };
    let width = page
        .width_px
        .or(view.and_then(|v| v.width))
        .map_or(DEFAULT_WIDTH, |w| w.max(1) as u32);
    bld.ui.pages.push(ui::Page {
        name: page.title.as_str().into(),
        size: ui::Size {
            width: f64::from(width),
            height: f64::from(height),
        },
        background,
        height_rows,
    });
}

fn props<'a>(face: &'a Face, d: &'a Decl<'a>) -> Props<'a> {
    let view = d.view.into_iter();
    let look = &d.look;
    Props {
        ints: view
            .clone()
            .flat_map(|v| &v.ints)
            .map(|(p, v)| (p.as_str(), *v))
            .chain(
                look.pars
                    .iter()
                    .filter_map(|&(par, v)| Some((face.par_name(par)?, v))),
            )
            .collect(),
        texts: view
            .flat_map(|v| &v.texts)
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .chain(
                look.texts
                    .iter()
                    .filter_map(|(par, t)| Some((face.par_name(*par)?, t.as_str()))),
            )
            .collect(),
        entries: look
            .texts
            .iter()
            .filter(|(par, _)| *par >= kontra_engine::ENTRY)
            .filter_map(|(par, t)| {
                let (index, par) = (par / kontra_engine::ENTRY - 1, par % kontra_engine::ENTRY);
                Some((face.par_name(par)?, index, t.as_str()))
            })
            .collect(),
        face,
    }
}
