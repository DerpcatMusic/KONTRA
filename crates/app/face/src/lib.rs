//! A KSP script's performance view as a `kontra_ui_model` tree, built once
//! per load from declarations and the control store after `on init`.

#[cfg(feature = "compat")]
use std::collections::{HashMap, HashSet};

#[cfg(feature = "compat")]
use kontra_engine::{ControlLook, Page};
#[cfg(feature = "compat")]
use kontra_ksp::{Cells, Control, ControlKind, FIRST_UI_ID, SYMBOL_BASE, Script};

#[cfg(feature = "compat")]
use crate::perf_view::{View, ViewControl};

pub mod color;
pub mod drum_kit;
pub mod native;
#[cfg(feature = "compat")]
pub mod perf_view;
pub mod registry;

#[cfg(feature = "compat")]
pub mod ample;
pub mod decentsampler;
#[cfg(feature = "compat")]
mod keybed;
#[cfg(feature = "compat")]
pub mod komplete_ui;
#[cfg(feature = "compat")]
mod looks;
pub mod lua;
#[cfg(all(feature = "compat", any(test, feature = "test-util")))]
#[doc(hidden)]
pub mod mock;
#[cfg(feature = "compat")]
pub mod nks;
#[cfg(feature = "compat")]
mod nui;
mod picture;
pub mod sfz;
#[cfg(feature = "compat")]
pub mod toontrack;
#[cfg(feature = "compat")]
mod waves;
#[cfg(feature = "compat")]
mod widget;

/// Open/native core instrument faces (`native` Auto-Macro, `drum_kit`, `sfz`, `decentsampler`).
pub mod core {
    pub use crate::{decentsampler, drum_kit, native, sfz};
}

/// Third-party compatibility instrument faces (`kontakt`/`perf_view`/`komplete_ui`/`nks`, `lua`, `ample`, `toontrack`).
#[cfg(feature = "compat")]
pub mod compat {
    pub use crate::{ample, komplete_ui, lua, nks, perf_view, toontrack};
}

#[cfg(feature = "compat")]
pub use komplete_ui::{KompleteUiError, KuiNode, KuiValue, build_komplete_ui, parse_komplete_ui};
#[cfg(feature = "compat")]
use kontra_ui_model as ui;
#[cfg(feature = "compat")]
pub use looks::{LOOK, Looks};
#[cfg(feature = "compat")]
pub use nks::{
    NksControlMeta, NksNavPageView, NksNavSlotView, NksNavSnapshot, NksParamStyle, NksParamType,
};
pub use picture::{Library, meta as picture_meta};
pub use registry::{
    CompatFaceDescriptor, DecentSamplerFaceProvider, FaceProvider, FaceRendererRegistry,
    FaceRequest, FaceTier, NativeFaceProvider, SfzFaceProvider,
};
#[cfg(feature = "compat")]
pub use waves::Waves;
#[cfg(feature = "compat")]
use widget::{Decl, widget};

#[cfg(feature = "compat")]
const DEFAULT_WIDTH: u32 = 633;
#[cfg(feature = "compat")]
const MAX_KONTAKT_WIDTH: u32 = 1000;
#[cfg(feature = "compat")]
const MIN_KONTAKT_HEIGHT: u32 = 50;
#[cfg(feature = "compat")]
const MAX_KONTAKT_HEIGHT: u32 = 750;
#[cfg(feature = "compat")]
const MAX_KONTAKT_ROWS: i32 = 8;
#[cfg(feature = "compat")]
const HEADER: u32 = 68;
#[cfg(feature = "compat")]
const HIDE_PART_BG: i32 = 1;
#[cfg(feature = "compat")]
const HIDE_PART_TITLE: i32 = 2;
#[cfg(feature = "compat")]
const HIDE_PART_VALUE: i32 = 4;
#[cfg(feature = "compat")]
const HIDE_PART_MOD_LIGHT: i32 = 8;
#[cfg(feature = "compat")]
const HIDE_WHOLE_CONTROL: i32 = 16;
#[cfg(feature = "compat")]
const HIDE_PART_CURSOR: i32 = 32;

/// Kontakt's 27 factory fonts: `(rgb, size, weight)`.
#[cfg(feature = "compat")]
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
#[cfg(feature = "compat")]
#[derive(Clone, Debug)]
pub struct Face {
    controls: Vec<(Control, Box<str>, Cells)>,
    shows: Vec<(u32, u32)>,
    picks: Vec<(u32, u32)>,
    symbols: Vec<Box<str>>,
    view: Option<View>,
    native: Option<nui::Native>,
    wallpaper: Option<String>,
    pub player: bool,
}

#[cfg(feature = "compat")]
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
        let wallpaper = data
            .iter()
            .find(|(n, _)| n == "program.wallpaper")
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).trim().to_owned())
            .filter(|s| !s.is_empty());
        Self {
            controls,
            shows: script.shows.clone(),
            picks: script.picks.clone(),
            symbols,
            view: perf_view::find(data).map(|(_, view)| view),
            native: nui::Native::of(data),
            wallpaper,
            player: false,
        }
    }

    #[must_use]
    pub fn has_view(&self) -> bool {
        self.view.is_some()
    }

    #[must_use]
    pub fn has_native(&self) -> bool {
        self.native.is_some()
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

    /// Returns `(control_name, ui_id)` pairs for all declared KSP UI controls on this face.
    #[must_use]
    pub fn control_ids(&self) -> Vec<(String, i32)> {
        self.controls
            .iter()
            .filter_map(|(ctrl, name, _)| {
                let id = FIRST_UI_ID + i32::try_from(ctrl.variable).ok()?;
                Some((name.to_string(), id))
            })
            .collect()
    }

    fn par_name(&self, par: i32) -> Option<&str> {
        let n = usize::try_from(par.checked_sub(SYMBOL_BASE)?).ok()?;
        self.symbols
            .get(n)
            .map(|s| &**s)
            .or_else(|| LOOK.get(n - self.symbols.len()).copied())
    }
}

#[cfg(feature = "compat")]
type ColorSlot = fn(&mut ui::Colors) -> &mut Option<ui::Rgba>;
#[cfg(feature = "compat")]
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

#[cfg(feature = "compat")]
const CARRIED: &[&str] = &[
    "$CONTROL_PAR_CUSTOM_ID",
    "$CONTROL_PAR_NUM_ITEMS",
    "$CONTROL_PAR_SELECTED_ITEM_IDX",
    "$CONTROL_PAR_KEY_SHIFT",
    "$CONTROL_PAR_KEY_ALT",
    "$CONTROL_PAR_KEY_CONTROL",
    "$CONTROL_PAR_TEXTLINE",
    "$CONTROL_PAR_IDENTIFIER",
    "$CONTROL_PAR_TYPE",
    "$CONTROL_PAR_NONE",
];

#[cfg(feature = "compat")]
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
    "pos_x_px",
    "pos_y_px",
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
    "$CONTROL_PAR_DND_BEHAVIOUR",
    "$CONTROL_PAR_MIDI_EXPORT_AREA_IDX",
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

#[cfg(feature = "compat")]
const STATE_FONTS: [&str; 6] = [
    "$CONTROL_PAR_FONT_TYPE",
    "$CONTROL_PAR_FONT_TYPE_ON",
    "$CONTROL_PAR_FONT_TYPE_OFF_PRESSED",
    "$CONTROL_PAR_FONT_TYPE_ON_PRESSED",
    "$CONTROL_PAR_FONT_TYPE_OFF_HOVER",
    "$CONTROL_PAR_FONT_TYPE_ON_HOVER",
];

/// Whether KSP parameter `par` is carried or intentionally ignored (case-insensitive).
#[cfg(feature = "compat")]
pub fn mapped(par: &str) -> bool {
    let has = |list: &[&str]| list.iter().any(|p| p.eq_ignore_ascii_case(par));
    has(MAPPED)
        || has(CARRIED)
        || has(&STATE_FONTS)
        || COLORS.iter().any(|(c, _)| c.eq_ignore_ascii_case(par))
        || nks::is_nks_param(par)
}

#[cfg(feature = "compat")]
struct Props<'a> {
    ints: HashMap<&'a str, i32>,
    texts: HashMap<&'a str, &'a str>,
    entries: Vec<(&'a str, i32, &'a str)>,
    face: &'a Face,
}

#[cfg(feature = "compat")]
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

#[cfg(feature = "compat")]
type StyleKey = (i32, i32, Option<String>);

#[cfg(feature = "compat")]
struct Builder<'p> {
    ui: ui::Interface,
    assets: HashMap<String, ui::AssetRef>,
    styles: HashMap<StyleKey, ui::StyleRef>,
    picture: &'p dyn Fn(&str) -> Option<ui::ImageMeta>,
    nui: Vec<nui::Slot>,
    tool: Option<&'p str>,
}

#[cfg(feature = "compat")]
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

    fn resolve_picture_path(&self, name: &str) -> String {
        let normalized_raw = name.replace('\\', "/");
        let mut leading_parents = 0usize;
        let mut parts: Vec<&str> = Vec::new();
        for seg in normalized_raw.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    if parts.pop().is_none() {
                        leading_parents += 1;
                    }
                }
                s => parts.push(s),
            }
        }
        // Strip leading relative container prefixes such as
        // `../Atmoraffe.nkr/Resources/pictures/wallpaper.png`.
        if let Some(nkr_idx) = parts.iter().position(|s| {
            s.len() > 4
                && s.get(s.len() - 4..)
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(".nkr"))
        }) && nkr_idx + 1 < parts.len()
        {
            parts.drain(..=nkr_idx);
            leading_parents = 0;
        }
        let clean = parts.join("/");
        let lower = clean.to_ascii_lowercase();
        if lower.ends_with(".png")
            || lower.ends_with(".tga")
            || lower.ends_with(".jpg")
            || lower.ends_with(".jpeg")
            || lower.ends_with(".webp")
            || lower.ends_with(".svg")
        {
            return if clean
                .get(.."resources/".len())
                .is_some_and(|p| p.eq_ignore_ascii_case("resources/"))
            {
                let rest = clean.get("resources/".len()..).unwrap_or_default();
                format!("Resources/{rest}")
            } else if let Some(rest) = clean
                .get(.."pictures/".len())
                .filter(|p| p.eq_ignore_ascii_case("pictures/"))
                .and_then(|_| clean.get("pictures/".len()..))
            {
                format!("Resources/pictures/{rest}")
            } else if leading_parents > 0 {
                // Preserve leading `../` segments for legacy loose relative
                // wallpapers (e.g. `../Wallpaper.tga`, `../../Skin.png`) so the
                // resource loader can resolve them relative to the instrument file.
                let prefix = "../".repeat(leading_parents);
                let loose = format!("Resources/pictures/{prefix}{clean}");
                // Some saved wallpapers refer to an unpacked Samples tree.
                // A .txt sidecar alone does not establish that a picture exists.
                const BASE: &str = "samples/resources/pictures/";
                if lower.starts_with(BASE)
                    && let Some(relative) = clean.get(BASE.len()..)
                    && (self.picture)(&loose).is_none_or(|meta| meta.size.is_none())
                {
                    let packed = format!("Resources/pictures/{relative}");
                    if (self.picture)(&packed).is_some_and(|meta| meta.size.is_some()) {
                        return packed;
                    }
                }
                loose
            } else {
                format!("Resources/pictures/{clean}")
            };
        }
        let stem = if let Some(rest) = clean
            .get(.."resources/pictures/".len())
            .filter(|p| p.eq_ignore_ascii_case("resources/pictures/"))
            .and_then(|_| clean.get("resources/pictures/".len()..))
        {
            rest
        } else if let Some(rest) = clean
            .get(.."pictures/".len())
            .filter(|p| p.eq_ignore_ascii_case("pictures/"))
            .and_then(|_| clean.get("pictures/".len()..))
        {
            rest
        } else {
            &clean
        };
        let png = picture_path(stem);
        if self.assets.contains_key(&png) || (self.picture)(&png).is_some() {
            return png;
        }
        let tga = format!("Resources/pictures/{stem}.tga");
        if self.assets.contains_key(&tga) || (self.picture)(&tga).is_some() {
            return tga;
        }
        png
    }

    fn asset(&mut self, name: &str) -> Option<ui::AssetRef> {
        if name.is_empty() {
            return None;
        }
        let path = self.resolve_picture_path(name);
        Some(self.file_asset(path))
    }

    fn file_asset(&mut self, path: String) -> ui::AssetRef {
        self.register_asset(path, |p, pic| {
            ui::AssetKind::Image(pic(p).unwrap_or_default())
        })
    }

    fn font_asset(&mut self, name: &str) -> ui::AssetRef {
        let path = self.resolve_picture_path(name);
        self.register_asset(path, |_, _| ui::AssetKind::BitmapFont)
    }

    fn style(&mut self, font: i32, align: i32, bitmap: Option<&str>) -> ui::StyleRef {
        let key: StyleKey = (font, align, bitmap.map(str::to_owned));
        if let Some(&s) = self.styles.get(&key) {
            return s;
        }
        let bitmap = bitmap.map(|name| self.font_asset(name));
        let styles = &mut self.ui.styles;
        *self.styles.entry(key).or_insert_with(|| {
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
                color: factory.map_or(ui::Rgba::rgb(0xfe_fefe), |&(c, _, _)| ui::Rgba::rgb(c)),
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
#[cfg(feature = "compat")]
#[must_use]
pub fn picture_path(name: &str) -> String {
    format!("Resources/pictures/{name}.png")
}

/// KSP colours are `0xRRGGBB`, or `0xAARRGGBB` when the top byte is set.
#[cfg(feature = "compat")]
fn color(v: i32) -> ui::Rgba {
    crate::color::from_ksp_argb(v)
}

#[cfg(feature = "compat")]
fn unit(n: i32) -> &'static str {
    const UNITS: [&str; 7] = ["", "dB", "Hz", "%", "ms", "oct", "st"];
    usize::try_from(n)
        .ok()
        .and_then(|i| UNITS.get(i).copied())
        .unwrap_or("")
}

#[cfg(feature = "compat")]
#[derive(Clone, Copy, Debug)]
struct Key {
    id: i32,
    control: Option<usize>,
    view: Option<usize>,
}

#[cfg(feature = "compat")]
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

#[cfg(feature = "compat")]
const UNTOUCHED: ControlLook<'static> = ControlLook {
    value: None,
    pars: &[],
    texts: &[],
    menu: &[],
    generation: 0,
};

#[cfg(feature = "compat")]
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

#[cfg(feature = "compat")]
fn fnv_step(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x100_0000_01b3)
}

#[cfg(feature = "compat")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seen {
    generation: u32,
    value: Option<i64>,
    cells: u64,
}

#[cfg(feature = "compat")]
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
#[cfg(feature = "compat")]
pub struct Live {
    pub tree: ui::Interface,
    keys: Vec<Key>,
    seen: Vec<Seen>,
    page: Option<Page>,
    assets: HashMap<String, ui::AssetRef>,
    styles: HashMap<StyleKey, ui::StyleRef>,
    native: Option<nui::Shown>,
    tool: Option<String>,
    by_id: HashMap<i32, usize>,
    own_layer: Vec<bool>,
    base_z: Vec<i32>,
    auto_grid: Vec<Option<(u32, u32)>>,
    nks: HashMap<usize, NksControlMeta>,
}

/// Script `slot`'s performance view as `on init` left it.
///
/// # Errors
/// When the script built a tree the model rejects (bad nesting).
#[cfg(feature = "compat")]
pub fn interface(
    face: &Face,
    slot: u8,
    engine: &dyn Looks,
    picture: &dyn Fn(&str) -> Option<ui::ImageMeta>,
) -> Result<ui::Interface, ui::Error> {
    Live::new(face, slot, engine, picture).map(|l| l.tree)
}

#[cfg(feature = "compat")]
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
            tool: face.native.as_ref().and_then(|n| n.tool.as_deref()),
        };
        let (native, by_id, own_layer, base_z, auto_grid, nks) =
            build(&mut bld, face, slot, engine, &decls)?;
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
            tool: bld.tool.map(str::to_owned),
            by_id,
            own_layer,
            base_z,
            auto_grid,
            nks,
        })
    }

    /// Stored `$CONTROL_PAR_NKS_*` metadata for `widget`, sorted by parameter name.
    #[must_use]
    pub fn nks_metadata(&self, widget: ui::WidgetRef) -> &[(String, String)] {
        self.nks
            .get(&widget.0)
            .map_or(&[], |m| m.raw_entries.as_slice())
    }

    /// Typed live NKS2 control descriptor (`$CONTROL_PAR_NKS_TYPE`, `_STYLE`,
    /// `_NUM_VALUES`, `_STR_VALUES`) for `widget`.
    #[must_use]
    pub fn nks_control(&self, widget: ui::WidgetRef) -> Option<&NksControlMeta> {
        self.nks.get(&widget.0)
    }

    /// Typed live NKS2 control descriptor looked up by KSP `control_id` (`get_ui_id`).
    #[must_use]
    pub fn nks_control_by_id(&self, control_id: i32) -> Option<&NksControlMeta> {
        let &idx = self.by_id.get(&control_id)?;
        self.nks.get(&idx)
    }

    /// All live NKS2-annotated controls on this interface.
    pub fn nks_controls(&self) -> impl Iterator<Item = &NksControlMeta> {
        self.nks.values()
    }

    /// Builds a complete NKS2 navigation & parameter-mapping snapshot by joining
    /// the engine's live [`kontra_engine::NksNavState`] with this face's
    /// [`NksControlMeta`] descriptors.
    #[must_use]
    pub fn nks_nav_snapshot(&self, nav: &kontra_engine::NksNavState) -> NksNavSnapshot {
        let by_id: HashMap<i32, &NksControlMeta> =
            self.nks.values().map(|m| (m.control_id, m)).collect();
        NksNavSnapshot::build(nav, &by_id)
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
        let engine_keys = engine.keys();
        let support = engine.pressed_support();
        let message = engine.message() != self.tree.message;
        if message {
            self.tree.message = engine.message().to_owned();
        }
        let mut keys = message;
        if !keybed::keybed_eq(engine_keys, &self.tree.keybed) {
            self.tree.keybed = keybed::keybed(engine_keys);
            keys = true;
        }
        if !keybed::names_eq(engine_keys, &self.tree.key_names) {
            self.tree.key_names = keybed::names(engine_keys);
            keys = true;
        }
        if !keybed::pressed_eq(engine_keys, support, self.tree.key_pressed.as_deref()) {
            self.tree.key_pressed = keybed::pressed(engine_keys, support);
            keys = true;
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
        let siblings = self
            .native
            .as_mut()
            .map(|n| n.changes(face, engine))
            .unwrap_or_default();
        let dirty = self.native.as_ref().is_some_and(nui::Shown::dirty);
        if changed.is_empty() && page.is_none() && !dirty && siblings.is_empty() {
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
            tool: self.tool.as_deref(),
        };
        if let Some(page) = page {
            bld.ui.pages.clear();
            if let Some(page) = page {
                page_of(
                    &mut bld,
                    &page,
                    face.view.as_ref(),
                    face.wallpaper.as_deref(),
                    self.native.is_some(),
                );
            }
        }
        let mut out = Vec::with_capacity(changed.len());
        let mut hierarchy_changed = false;
        for (n, d) in &changed {
            let props = props(face, d);
            let mut w = widget(&mut bld, slot, d, &props, engine, true);
            let new_own_layer = props.int("$CONTROL_PAR_Z_LAYER").is_some();
            let new_base_z = w.z;
            let resolved_parent = match props.int("$CONTROL_PAR_PARENT_PANEL") {
                Some(0) => Some(None),
                Some(parent_id) => match self.by_id.get(&parent_id).copied() {
                    Some(p)
                        if p != *n
                            && bld
                                .ui
                                .widgets
                                .get(p)
                                .is_some_and(|pw| matches!(pw.kind, ui::Kind::Panel)) =>
                    {
                        Some(Some(ui::WidgetRef(p)))
                    }
                    _ => None,
                },
                None => None,
            };
            let display_name = w
                .automation
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(d.name);
            if let Some(meta) =
                nks::extract_nks_control(ui::WidgetRef(*n), d.id, display_name, &props)
            {
                self.nks.insert(*n, meta);
            } else {
                self.nks.remove(n);
            }
            if let Some(old) = bld.ui.widgets.get_mut(*n) {
                let next_parent = resolved_parent.unwrap_or(old.parent);
                if next_parent != old.parent
                    || self.own_layer.get(*n).copied() != Some(new_own_layer)
                    || self.base_z.get(*n).copied() != Some(new_base_z)
                {
                    hierarchy_changed = true;
                }
                if let Some(slot_own) = self.own_layer.get_mut(*n) {
                    *slot_own = new_own_layer;
                }
                if let Some(slot_z) = self.base_z.get_mut(*n) {
                    *slot_z = new_base_z;
                }
                (w.parent, w.shows, w.spells) = (next_parent, old.shows, old.spells);
                apply_placement(&mut w, d, &props, self.auto_grid.get(*n).copied().flatten());
                w.hidden = w.hidden || self.native.is_some();
                *old = w;
                out.push(ui::WidgetRef(*n));
            }
        }
        if hierarchy_changed {
            if let Err(ui::Error::ParentCycle(at)) = bld.ui.validate()
                && let Some(w) = bld.ui.widgets.get_mut(at.0)
            {
                w.parent = None;
            }
            let count = self.own_layer.len().min(bld.ui.widgets.len());
            let tree_z: Vec<(Option<ui::WidgetRef>, i32)> = bld
                .ui
                .widgets
                .iter()
                .zip(self.base_z.iter())
                .take(count)
                .map(|(w, &z)| (w.parent, z))
                .collect();
            for (i, w) in bld.ui.widgets.iter_mut().enumerate().take(count) {
                let eff_z = effective_z(&tree_z, &self.own_layer, i);
                if w.z != eff_z {
                    w.z = eff_z;
                    let wref = ui::WidgetRef(i);
                    if !out.contains(&wref) {
                        out.push(wref);
                    }
                }
            }
        } else {
            // Preserve inherited panel Z_LAYER on rebuilt children even when
            // no parent/layer metadata changed.
            let count = self.own_layer.len().min(bld.ui.widgets.len());
            let tree_z: Vec<(Option<ui::WidgetRef>, i32)> = bld
                .ui
                .widgets
                .iter()
                .zip(self.base_z.iter())
                .take(count)
                .map(|(w, &z)| (w.parent, z))
                .collect();
            for &(n, _) in &changed {
                if let Some(w) = bld.ui.widgets.get_mut(n) {
                    w.z = effective_z(&tree_z, &self.own_layer, n);
                }
            }
        }
        if let Some(native) = &mut self.native {
            let decls: Vec<_> = changed.into_iter().map(|(_, d)| d).collect();
            out.extend(native.refresh(&mut bld, face, &decls, siblings));
        } else {
            expand_bottom_clipping(&mut bld.ui);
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
#[cfg(feature = "compat")]
#[derive(Debug, Default, PartialEq)]
pub struct Changes {
    pub page: bool,
    pub keys: bool,
    pub widgets: Vec<ui::WidgetRef>,
}

#[cfg(feature = "compat")]
impl Changes {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.page && !self.keys && self.widgets.is_empty()
    }
}

#[cfg(feature = "compat")]
type Built = (
    Option<nui::Shown>,
    HashMap<i32, usize>,
    Vec<bool>,
    Vec<i32>,
    Vec<Option<(u32, u32)>>,
    HashMap<usize, NksControlMeta>,
);

/// Effective Z-layer of widget `i`: an ancestor panel's explicit `Z_LAYER`
/// overrides its descendants (measured in Kontakt 8, `host/tests/ui.rs`).
#[cfg(feature = "compat")]
fn effective_z(tree_z: &[(Option<ui::WidgetRef>, i32)], own_layer: &[bool], i: usize) -> i32 {
    let Some(&(mut at, mut eff_z)) = tree_z.get(i) else {
        return 0;
    };
    for _ in 0..tree_z.len() {
        let Some(&(parent, z)) = at.and_then(|p| tree_z.get(p.0)) else {
            break;
        };
        if at.is_some_and(|p| own_layer.get(p.0) == Some(&true)) {
            eff_z = z;
        }
        at = parent;
    }
    eff_z
}

/// Applies mixed single-axis grid/pixel margins and auto-grid fallback once
/// `w.parent` is resolved.
#[cfg(feature = "compat")]
fn apply_placement(
    w: &mut ui::Widget,
    d: &Decl<'_>,
    props: &Props<'_>,
    auto_cell: Option<(u32, u32)>,
) {
    let has_pos = props.int("$CONTROL_PAR_POS_X").is_some()
        || props.int("$CONTROL_PAR_POS_Y").is_some()
        || props.int("$CONTROL_PAR_GRID_X").is_some()
        || props.int("$CONTROL_PAR_GRID_Y").is_some();
    if !has_pos {
        if w.parent.is_none()
            && d.view.is_none()
            && d.kind != ControlKind::Panel
            && let Some((column, row)) = auto_cell
        {
            w.placement = ui::Placement::Grid { column, row };
        }
        return;
    }
    if w.placement == ui::Placement::Pixels && w.parent.is_none() {
        if props.int("$CONTROL_PAR_GRID_X").is_some_and(|c| c >= 1)
            && props.int("pos_x_px") == Some(0)
        {
            w.rect.x += 66.0;
        }
        if props.int("$CONTROL_PAR_GRID_Y").is_some_and(|r| r >= 1)
            && props.int("pos_y_px") == Some(0)
        {
            w.rect.y += 2.0;
        }
    }
}

#[cfg(feature = "compat")]
fn build(
    bld: &mut Builder<'_>,
    face: &Face,
    slot: u8,
    engine: &dyn Looks,
    decls: &[Decl<'_>],
) -> Result<Built, ui::Error> {
    if let Some(page) = engine.page(slot) {
        page_of(
            bld,
            page,
            face.view.as_ref(),
            face.wallpaper.as_deref(),
            face.native.is_some(),
        );
    }
    let by_id: HashMap<i32, usize> = decls.iter().enumerate().map(|(i, d)| (d.id, i)).collect();
    let by_name: HashMap<String, i32> = decls
        .iter()
        .map(|d| (d.name.to_ascii_lowercase(), d.id))
        .collect();
    let mut own_layer = Vec::with_capacity(decls.len());
    let mut base_z = Vec::with_capacity(decls.len());
    let mut auto_grid = Vec::with_capacity(decls.len());
    let mut auto_slot: u32 = 0;
    let mut nks = HashMap::new();
    for (i, d) in decls.iter().enumerate() {
        let props = props(face, d);
        own_layer.push(props.int("$CONTROL_PAR_Z_LAYER").is_some());
        let mut w = widget(bld, slot, d, &props, engine, false);
        base_z.push(w.z);
        let display_name = w
            .automation
            .name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(d.name);
        if let Some(meta) = nks::extract_nks_control(ui::WidgetRef(i), d.id, display_name, &props) {
            nks.insert(i, meta);
        }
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
        let unplaced_top = w.parent.is_none()
            && d.view.is_none()
            && d.kind != ControlKind::Panel
            && props.int("$CONTROL_PAR_POS_X").is_none()
            && props.int("$CONTROL_PAR_POS_Y").is_none()
            && props.int("$CONTROL_PAR_GRID_X").is_none()
            && props.int("$CONTROL_PAR_GRID_Y").is_none();
        let auto_cell = if unplaced_top {
            let cell = ((auto_slot % 6) + 1, (auto_slot / 6) + 1);
            auto_slot += 1;
            Some(cell)
        } else {
            None
        };
        auto_grid.push(auto_cell);
        apply_placement(&mut w, d, &props, auto_cell);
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
    let tree_z: Vec<(Option<ui::WidgetRef>, i32)> = bld
        .ui
        .widgets
        .iter()
        .zip(base_z.iter())
        .map(|(w, &z)| (w.parent, z))
        .collect();
    for (i, w) in bld.ui.widgets.iter_mut().enumerate().take(decls.len()) {
        w.z = effective_z(&tree_z, &own_layer, i);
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
        .and_then(|n| nui::face(bld, face, n, slot, decls, engine));
    if face.native.is_some()
        && native.is_none()
        && let Some(page) = engine.page(slot)
    {
        bld.ui.pages.clear();
        page_of(
            bld,
            page,
            face.view.as_ref(),
            face.wallpaper.as_deref(),
            false,
        );
    }
    for skipped in face.view.iter().flat_map(|v| &v.skipped) {
        bld.unsupported(None, "performance view control", skipped.clone());
    }
    if native.is_none() {
        expand_bottom_clipping(&mut bld.ui);
    }
    bld.ui.validate()?;
    Ok((native, by_id, own_layer, base_z, auto_grid, nks))
}

/// Safely expands a non-NUI Kontakt page's height by up to 16 px when a visible
/// interactive control horizontally within `[0, page.width)` strictly crosses
/// the bottom edge (`y < page.height && y + h > page.height`), e.g. Pacific's
/// `$5o41d` Release knob (`+7 px`) and Vista's `$s00ny` slider (`+4 px`).
/// Off-screen drawers (`x >= page.width`) and hidden controls are ignored.
#[cfg(feature = "compat")]
fn expand_bottom_clipping(ui: &mut ui::Interface) {
    const MAX_BOTTOM_MARGIN: f64 = 16.0;
    let Some(page) = ui.pages.first() else {
        return;
    };
    if page.height_rows.is_some() || page.size.height <= 0.0 || page.size.width <= 0.0 {
        return;
    }
    let page_w = page.size.width;
    let page_h = page.size.height;
    let mut needed_h = page_h;
    for i in 0..ui.widgets.len() {
        let wref = ui::WidgetRef(i);
        let Some(w) = ui.widgets.get(i) else {
            continue;
        };
        if w.page != ui::PageRef(0) || w.placement != ui::Placement::Pixels || !ui.visible(wref) {
            continue;
        }
        let interactive = matches!(
            w.kind,
            ui::Kind::Knob { .. }
                | ui::Kind::Slider { .. }
                | ui::Kind::Button { .. }
                | ui::Kind::Switch
                | ui::Kind::Menu { .. }
                | ui::Kind::ValueEdit { .. }
                | ui::Kind::Table { .. }
                | ui::Kind::Xy { .. }
        );
        if !interactive {
            continue;
        }
        let r = ui.page_rect(wref);
        let (ew, eh) = effective_control_size(ui, w, r);
        if ew <= 0.0 || eh <= 0.0 {
            continue;
        }
        let in_x = r.x < page_w && r.x + ew > 0.0;
        let crosses_bottom = r.y < page_h && r.y + eh > page_h;
        if in_x && crosses_bottom {
            let overflow = r.y + eh - page_h;
            if overflow <= MAX_BOTTOM_MARGIN {
                needed_h = needed_h.max(r.y + eh);
            }
        }
    }
    if needed_h > page_h
        && let Some(page) = ui.pages.first_mut()
    {
        page.size.height = needed_h.min(f64::from(MAX_KONTAKT_HEIGHT));
    }
}

#[cfg(feature = "compat")]
fn effective_control_size(ui: &ui::Interface, w: &ui::Widget, r: ui::Rect) -> (f64, f64) {
    let mut ew = r.width;
    let mut eh = r.height;
    let (def_w, def_h) = match &w.kind {
        ui::Kind::Knob { .. } => (85.0, 52.0),
        ui::Kind::Table { .. } => (87.0, 18.0),
        ui::Kind::Xy { .. } => (87.0, 30.0),
        _ => (85.0, 18.0),
    };
    let pic = w.layout_picture(&ui.assets);
    let mut stock = [false; 2];
    if w.auto_size {
        let axes = if w.default_axes == [false; 2] {
            [true; 2]
        } else {
            w.default_axes
        };
        if axes[0] && ew == 0.0 {
            ew = def_w;
            stock[0] = true;
        }
        if axes[1] && eh == 0.0 {
            eh = def_h;
            stock[1] = true;
        }
    }
    if let Some((size, stretch)) = pic.filter(|_| !matches!(w.kind, ui::Kind::Xy { .. })) {
        if !stretch[0] || stock[0] {
            ew = size.width;
        }
        if !stretch[1] || stock[1] {
            eh = size.height;
        }
    }
    (ew, eh)
}

#[cfg(feature = "compat")]
fn page_of(
    bld: &mut Builder<'_>,
    page: &Page,
    view: Option<&View>,
    face_wallpaper: Option<&str>,
    has_native: bool,
) {
    bld.ui.performance = page.performance || view.is_some() || has_native;
    let or_view = |set: &str, view: Option<&String>| {
        (!set.is_empty())
            .then(|| set.to_owned())
            .or_else(|| view.cloned())
            .unwrap_or_default()
    };
    let image = (!has_native)
        .then(|| {
            let mut wallpaper = or_view(
                page.wallpaper.as_str(),
                view.and_then(|v| v.wallpaper.as_ref()),
            );
            if wallpaper.is_empty()
                && let Some(wp) = face_wallpaper
            {
                wallpaper = wp.to_owned();
            }
            bld.asset(&wallpaper)
        })
        .flatten();
    let icon = or_view(page.icon.as_str(), view.and_then(|v| v.icon.as_ref()));
    let background = ui::Background {
        image,
        offset_y: page.skin_offset,
        origin_y: if has_native { 0 } else { HEADER },
        above: if has_native || view.is_some() { 0 } else { 4 },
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
        .then(|| {
            page.height_rows.map(|r| {
                if has_native {
                    r.max(1) as u32
                } else {
                    r.clamp(1, MAX_KONTAKT_ROWS) as u32
                }
            })
        })
        .flatten();
    let height = match (height_px, height_rows) {
        (Some(px), _) => {
            if has_native {
                px.max(1) as u32
            } else {
                px.clamp(MIN_KONTAKT_HEIGHT as i32, MAX_KONTAKT_HEIGHT as i32) as u32
            }
        }
        (None, Some(_)) => 0,
        (None, None) => {
            if has_native {
                600
            } else {
                100
            }
        }
    };
    let width = page.width_px.or(view.and_then(|v| v.width)).map_or(
        if has_native { 970 } else { DEFAULT_WIDTH },
        |w| {
            if has_native {
                w.max(1) as u32
            } else {
                w.clamp(DEFAULT_WIDTH as i32, MAX_KONTAKT_WIDTH as i32) as u32
            }
        },
    );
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

#[cfg(feature = "compat")]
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

#[cfg(test)]
#[cfg(feature = "compat")]
mod tests {
    use super::*;
    use crate::mock::MockLooks;

    fn par_id(face: &Face, name: &str) -> i32 {
        if let Some(v) = kontra_ksp::constant(name) {
            return v;
        }
        if let Some(i) = face
            .symbols
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
        {
            return SYMBOL_BASE + i as i32;
        }
        let k = LOOK
            .iter()
            .position(|l| l.eq_ignore_ascii_case(name))
            .expect("par in LOOK");
        SYMBOL_BASE + (face.symbols.len() + k) as i32
    }

    #[test]
    fn move_control_px_zero_stays_at_pixel_origin_and_declared_grid_sizes_apply() {
        let script = kontra_ksp::compile(
            "on init
                declare ui_label $lbl(6, 2)
                declare ui_table %tbl[4](4, 3, 100)
                declare ui_waveform $wf(5, 4)
            end on",
            &[],
        )
        .unwrap();
        let face = Face::of(&script, &[]);
        let mut engine = MockLooks::default();
        let lbl = face.control_id("$lbl").unwrap();
        // Simulate move_control($lbl, 1, 1) followed by move_control_px($lbl, 0, 0).
        engine.set(lbl, par_id(&face, "$CONTROL_PAR_GRID_X"), 1);
        engine.set(lbl, par_id(&face, "$CONTROL_PAR_GRID_Y"), 1);
        engine.set(lbl, par_id(&face, "$CONTROL_PAR_POS_X"), 0);
        engine.set(lbl, par_id(&face, "$CONTROL_PAR_POS_Y"), 0);
        engine.set(lbl, par_id(&face, "pos_x_px"), 1);
        engine.set(lbl, par_id(&face, "pos_y_px"), 1);

        let live = Live::new(&face, 0, &engine, &|_| None).unwrap();
        let w_lbl = live.tree.widgets.iter().find(|w| w.name == "$lbl").unwrap();
        assert_eq!(w_lbl.placement, ui::Placement::Pixels);
        assert_eq!((w_lbl.rect.x, w_lbl.rect.y), (0., 0.));
        assert_eq!((w_lbl.rect.width, w_lbl.rect.height), (552., 42.));
        let w_tbl = live.tree.widgets.iter().find(|w| w.name == "%tbl").unwrap();
        assert_eq!((w_tbl.rect.width, w_tbl.rect.height), (368., 63.));
        // Unmoved top-level controls auto-place sequentially on the 6-column grid.
        assert_eq!(w_tbl.placement, ui::Placement::Grid { column: 1, row: 1 });
        let w_wf = live.tree.widgets.iter().find(|w| w.name == "$wf").unwrap();
        assert_eq!((w_wf.rect.width, w_wf.rect.height), (460., 84.));
        assert_eq!(w_wf.placement, ui::Placement::Grid { column: 2, row: 1 });
    }

    #[test]
    fn live_refresh_preserves_panel_z_layer_when_child_value_updates() {
        let script = kontra_ksp::compile(
            "on init
                declare ui_panel $p
                declare ui_button $b
                set_control_par(get_ui_id($p), $CONTROL_PAR_Z_LAYER, 1)
                set_control_par(get_ui_id($b), $CONTROL_PAR_PARENT_PANEL, get_ui_id($p))
            end on",
            &[],
        )
        .unwrap();
        let face = Face::of(&script, &[]);
        let mut engine = MockLooks::default();
        let p = face.control_id("$p").unwrap();
        let b = face.control_id("$b").unwrap();
        engine.set(p, par_id(&face, "$CONTROL_PAR_Z_LAYER"), 1);
        engine.set(b, par_id(&face, "$CONTROL_PAR_PARENT_PANEL"), p);
        engine.set_value(b, 0);

        let mut live = Live::new(&face, 0, &engine, &|_| None).unwrap();
        let idx = live
            .tree
            .widgets
            .iter()
            .position(|w| w.name == "$b")
            .unwrap();
        assert_eq!(live.tree.widgets[idx].z, 1);

        // User clicks $b: only its value changes (hierarchy_changed == false).
        engine.set_value(b, 1);
        let changes = live.refresh(&face, 0, &engine, &|_| None);
        assert!(changes.widgets.contains(&ui::WidgetRef(idx)));
        assert_eq!(
            live.tree.widgets[idx].z, 1,
            "child inside z-layered panel must retain panel z on value refresh"
        );
    }

    #[test]
    fn tga_fallback_and_program_wallpaper_and_nui_rows_height() {
        let script = kontra_ksp::compile(
            "on init
                declare ui_label $pic(1, 1)
            end on",
            &[],
        )
        .unwrap();
        let face = Face::of(
            &script,
            &[("program.wallpaper".into(), b"old_skin.tga".to_vec())],
        );
        let mut engine = MockLooks::default();
        let pic = face.control_id("$pic").unwrap();
        engine.set_text(pic, par_id(&face, "$CONTROL_PAR_PICTURE"), "legacy_knob");
        let meta = |path: &str| {
            path.ends_with(".tga").then_some(ui::ImageMeta {
                size: Some(ui::Size {
                    width: 48.,
                    height: 48.,
                }),
                ..Default::default()
            })
        };
        let live = Live::new(&face, 0, &engine, &meta).unwrap();
        let bg = live.tree.pages[0]
            .background
            .image
            .expect("program wallpaper");
        assert_eq!(
            live.tree.assets[bg.0].path,
            "Resources/pictures/old_skin.tga"
        );
        let w = live.tree.widgets.iter().find(|w| w.name == "$pic").unwrap();
        assert_eq!(
            live.tree.assets[w.images[0].asset.0].path,
            "Resources/pictures/legacy_knob.tga"
        );

        // NUI with set_ui_height(4) resolves 4 * 68 = 272 instead of collapsing to 0,
        // and sets above = 0, origin_y = 0.
        let nui_src = br#"local ui = require "native_ui"
            local kontakt = require "kontakt"
            local function Child()
                local k = kontakt.connect_parameter("k")
                return @ui.Rectangle { color = ui.Color.red }
                    .on_tap_gesture(complete = function() k:set_value(1) end)
            end
            return function()
                return @Child {}
            end"#;
        let script2 = kontra_ksp::compile(
            "on init
                declare ui_knob $k(0, 100, 1)
            end on",
            &[],
        )
        .unwrap();
        let face2 = Face::of(
            &script2,
            &[
                ("native_ui.entry".into(), b"main".to_vec()),
                ("native_ui/main.nui".into(), nui_src.to_vec()),
            ],
        );
        let mut engine2 = MockLooks::default();
        engine2.page.height_rows = Some(4);
        let k = face2.control_id("$k").unwrap();
        engine2.set_value(k, 0);
        let mut live2 = Live::new(&face2, 0, &engine2, &|_| None).unwrap();
        assert_eq!(live2.tree.pages[0].size.height, 272.);
        assert_eq!(live2.tree.pages[0].background.above, 0);
        assert_eq!(live2.tree.pages[0].background.origin_y, 0);
        let rect = live2
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "Rectangle")
            .unwrap();
        assert_eq!(rect.rect.height, 272.);

        // Verify prelude.lua recycles callback IDs across 100 incremental updates.
        for step in 1..=100i64 {
            engine2.set_value(k, step);
            live2.refresh(&face2, 0, &engine2, &|_| None);
        }
        let tap = live2
            .tree
            .widgets
            .iter()
            .find(|w| w.name.starts_with(nui::TAP))
            .expect("tap area present");
        let max_cb: u32 = tap
            .name
            .strip_prefix(nui::TAP)
            .unwrap()
            .split_whitespace()
            .filter_map(|s| s.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
        assert!(
            max_cb <= 4,
            "callback IDs must be recycled across 100 updates, got {max_cb}"
        );
    }

    #[test]
    fn hide_part_mod_light_post_init_cursor_clamping_and_midi_drag_label() {
        let src = r#"
on init
    make_perfview
    set_ui_width_px(200)
    set_ui_height_px(1200)
    declare ui_knob $k (0, 100, 1)
    declare ui_xy ?pad[2]
    declare ui_label $drag (1, 1)
    declare ui_button $btn
end on
"#;
        let script = kontra_ksp::compile(src, &[]).expect("compile KSP");
        let face = Face::of(&script, &[]);
        let mut engine = MockLooks::default();
        engine.page.performance = true;
        engine.page.width_px = Some(200);
        engine.page.height_px = Some(1200);

        let k_id = face.control_id("$k").unwrap();
        let pad_id = face.control_id("?pad").unwrap();
        let drag_id = face.control_id("$drag").unwrap();
        let hide_par = par_id(&face, "$CONTROL_PAR_HIDE");
        let dnd_par = par_id(&face, "$CONTROL_PAR_DND_BEHAVIOUR");
        let area_par = par_id(&face, "$CONTROL_PAR_MIDI_EXPORT_AREA_IDX");

        engine.set(k_id, hide_par, HIDE_PART_MOD_LIGHT);
        engine.set(pad_id, hide_par, HIDE_PART_CURSOR);
        engine.set(drag_id, dnd_par, 1);
        engine.set(drag_id, area_par, 3);

        let mut live = Live::new(&face, 0, &engine, &|_| None).expect("Live::new");
        // Width clamped to 633..=1000, height clamped to 50..=750.
        assert_eq!(live.tree.pages[0].size.width, 633.0);
        assert_eq!(live.tree.pages[0].size.height, 750.0);

        // HIDE_PART_MOD_LIGHT (8) sets hide.unit on knob.
        let kw = live.tree.widgets.iter().find(|w| w.name == "$k").unwrap();
        assert!(kw.hide.unit, "HIDE_PART_MOD_LIGHT must set hide.unit");

        // On init, HIDE_PART_CURSOR leaves cursors drawn (hide.unit == false).
        let pad = live.tree.widgets.iter().find(|w| w.name == "?pad").unwrap();
        assert!(
            !pad.hide.unit,
            "init-time HIDE_PART_CURSOR keeps cursors visible"
        );

        // Latching ui_button forbids automation by default.
        let btn = live.tree.widgets.iter().find(|w| w.name == "$btn").unwrap();
        assert!(
            !btn.automation.allowed,
            "ui_button must disallow automation"
        );

        // ui_label MIDI drag-out exposes export area index 3.
        let drag = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$drag")
            .unwrap();
        assert_eq!(drag.active_index, Some(3));

        // Post-init refresh with HIDE_PART_CURSOR hides XY cursors.
        engine.set(pad_id, hide_par, HIDE_PART_CURSOR);
        live.refresh(&face, 0, &engine, &|_| None);
        let pad_after = live.tree.widgets.iter().find(|w| w.name == "?pad").unwrap();
        assert!(
            pad_after.hide.unit,
            "post-init HIDE_PART_CURSOR must suppress XY cursor drawing"
        );
    }

    #[test]
    fn custom_and_nckp_string_fonts_use_opaque_fallback_ink_and_resolve_tga_sheets() {
        let raw_nckp = br#"{"value":{"performanceView":{"size":{"width":633,"height":300},
        "controls":[
          {"index":6,"value":{"common":{"id":"lbl_a","size":{"width":120,"height":20}},
            "text":{"string":"PARTICLES","font":{"type":"noire_sans","alignment":0}}}},
          {"index":6,"value":{"common":{"id":"lbl_b","size":{"width":120,"height":20}},
            "text":{"string":"COLOR","font":{"type":"noire_serif","alignment":0}}}},
          {"index":6,"value":{"common":{"id":"lbl_num","size":{"width":120,"height":20}},
            "text":{"string":"PLAIN","font":{"type":99,"alignment":1}}}}
        ]}}}"#;
        let script = kontra_ksp::compile("on init\nend on", &[]).expect("compile empty KSP");
        let face = Face::of(&script, &[("view.nckp".to_owned(), raw_nckp.to_vec())]);
        let view = face.view.as_ref().expect("parsed .nckp view");
        assert!(
            view.skipped.is_empty(),
            "string .nckp fonts must map without skipped diagnostics: {:?}",
            view.skipped
        );
        let engine = MockLooks::default();
        let pic_probe = |path: &str| -> Option<ui::ImageMeta> {
            (path == "Resources/pictures/noire_sans.tga").then(ui::ImageMeta::default)
        };
        let live = Live::new(&face, 0, &engine, &pic_probe).expect("Live::new");
        assert!(
            live.tree.unsupported.is_empty(),
            "string .nckp fonts must not emit unsupported entries: {:?}",
            live.tree.unsupported
        );

        let wa = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$lbl_a")
            .expect("$lbl_a");
        let wb = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$lbl_b")
            .expect("$lbl_b");
        let wn = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$lbl_num")
            .expect("$lbl_num");
        assert_ne!(
            wa.style, wb.style,
            "two distinct .nckp string bitmap fonts must not collide on (0, align)"
        );
        let sa = &live.tree.styles[wa.style.expect("style a").0];
        let sb = &live.tree.styles[wb.style.expect("style b").0];
        let sn = &live.tree.styles[wn.style.expect("style num").0];
        assert_eq!(sa.color.a, 255, "custom font fallback ink must be opaque");
        assert_eq!(sb.color.a, 255, "custom font fallback ink must be opaque");
        assert_eq!(sn.color, ui::Rgba::rgb(0xfe_fefe));

        let ui::Font::Bitmap(asset_a) = sa.font else {
            panic!("expected Bitmap font for noire_sans, got {:?}", sa.font);
        };
        assert_eq!(
            live.tree.assets[asset_a.0].path,
            "Resources/pictures/noire_sans.tga"
        );
        let ui::Font::Bitmap(asset_b) = sb.font else {
            panic!("expected Bitmap font for noire_serif, got {:?}", sb.font);
        };
        assert_eq!(
            live.tree.assets[asset_b.0].path,
            "Resources/pictures/noire_serif.png"
        );
    }

    #[test]
    fn ksp_integer_font_type_overrides_nckp_string_font_name() {
        let raw_nckp = br#"{"value":{"performanceView":{"size":{"width":633,"height":300},
        "controls":[
          {"index":6,"value":{"common":{"id":"lbl_override","size":{"width":120,"height":20}},
            "text":{"string":"OVERRIDE","font":{"type":"noire_sans","alignment":0}}}}
        ]}}}"#;
        let ksp_src = "on init
            make_perfview
            declare ui_label $lbl_override (1, 1)
            set_control_par(get_ui_id($lbl_override), $CONTROL_PAR_FONT_TYPE, 14)
        end on";
        let script = kontra_ksp::compile(ksp_src, &[]).expect("compile KSP");
        let face = Face::of(&script, &[("view.nckp".to_owned(), raw_nckp.to_vec())]);
        let mut engine = MockLooks::default();
        engine.page.performance = true;
        let lbl_id = face.control_id("$lbl_override").expect("control id");
        let font_par = par_id(&face, "$CONTROL_PAR_FONT_TYPE");
        engine.set(lbl_id, font_par, 14);
        let live = Live::new(&face, 0, &engine, &|_| None).expect("Live::new");
        let w = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$lbl_override")
            .expect("$lbl_override");
        let style = &live.tree.styles[w.style.expect("style").0];
        assert!(
            matches!(style.font, ui::Font::Stock(_)),
            "KSP integer $CONTROL_PAR_FONT_TYPE=14 must override .nckp string font_name, got {:?}",
            style.font
        );
    }

    #[test]
    fn bottom_edge_expansion_accommodates_clipped_controls_and_ignores_offscreen_drawers() {
        let script = kontra_ksp::compile(
            "on init
                make_perfview
                set_ui_height_px(185)
                declare ui_knob $rel(0, 100, 1)
                declare ui_button $drawer_mute
                declare ui_button $hidden_ctrl
                declare ui_button $far_below
            end on",
            &[],
        )
        .expect("compile KSP");
        let face = Face::of(&script, &[]);
        let mut engine = MockLooks::default();
        engine.page.performance = true;
        engine.page.height_px = Some(185);
        engine.page.width_px = Some(633);

        let pos_x = par_id(&face, "$CONTROL_PAR_POS_X");
        let pos_y = par_id(&face, "$CONTROL_PAR_POS_Y");
        let hide = par_id(&face, "$CONTROL_PAR_HIDE");

        // Pacific-like Release knob at (240, 140), auto-sized 85x52 -> bottom 192 (+7px <= 16px).
        let rel = face.control_id("$rel").unwrap();
        engine.set(rel, pos_x, 240);
        engine.set(rel, pos_y, 140);

        // Morphology-like off-screen slide-out drawer at x = 960 >= page width: must NOT expand.
        let drawer = face.control_id("$drawer_mute").unwrap();
        engine.set(drawer, pos_x, 960);
        engine.set(drawer, pos_y, 180);

        // Hidden control intersecting bottom edge: must NOT expand.
        let hidden = face.control_id("$hidden_ctrl").unwrap();
        engine.set(hidden, pos_x, 10);
        engine.set(hidden, pos_y, 180);
        engine.set(hidden, hide, HIDE_WHOLE_CONTROL);

        // Control overflowing by > 16px (e.g. y = 183, h = 18 -> bottom 201, +16? no, y=184 -> +17):
        // must NOT trigger unbounded expansion.
        let far = face.control_id("$far_below").unwrap();
        engine.set(far, pos_x, 10);
        engine.set(far, pos_y, 184);

        let live = Live::new(&face, 0, &engine, &|_| None).expect("Live::new");
        let page = live.tree.pages.first().expect("page 0");
        assert_eq!(
            page.size.height, 192.0,
            "visible interactive control crossing bottom within 16px should expand page height to 192"
        );
        assert_eq!(page.shown_height(), 196.0);

        // Verify off-screen drawer alone leaves page height untouched at 185.
        engine.set(rel, pos_y, 100);
        let live2 = Live::new(&face, 0, &engine, &|_| None).expect("Live::new");
        assert_eq!(
            live2.tree.pages[0].size.height, 185.0,
            "off-screen/hidden/>16px controls must not expand page height"
        );
    }

    // Resource paths and dimensions reported in KONTRA #1641, also covered by PR #1666.
    #[test]
    fn kontakt_overlay_prefers_readable_loose_wallpaper_then_packed_picture() {
        let loose = "Resources/pictures/../Samples/Resources/pictures/skins/room.png";
        let packed = "Resources/pictures/skins/room.png";
        let resolve = |has_loose: Option<bool>, has_packed: bool| {
            let lookup = |path: &str| {
                let present = match path {
                    p if p == loose => has_loose?,
                    p if p == packed => has_packed,
                    _ => return None,
                };
                Some(ui::ImageMeta {
                    size: present.then_some(ui::Size {
                        width: 632.,
                        height: 2898.,
                    }),
                    ..Default::default()
                })
            };
            Builder {
                ui: ui::Interface::default(),
                assets: HashMap::new(),
                styles: HashMap::new(),
                picture: &lookup,
                nui: Vec::new(),
                tool: None,
            }
            .resolve_picture_path(r"..\Samples\Resources\pictures\skins\room.png")
        };
        assert_eq!(resolve(Some(true), true), loose);
        assert_eq!(resolve(Some(false), true), packed);
        assert_eq!(resolve(None, true), packed);
        assert_eq!(resolve(Some(false), false), loose);
    }

    #[test]
    fn kontakt_overlay_near_bottom_keeps_authored_page_height() {
        let mut tab = ui::Widget::new(
            "$tab",
            ui::PageRef(0),
            ui::Rect::new(12, 80, 92, 22),
            ui::Kind::Switch,
        );
        tab.placement = ui::Placement::Pixels;
        tab.default_axes = [false; 2];
        let mut strip = ui::ImageUse::new(ui::AssetRef(0), ui::Role::Strip);
        strip.strip_mode = ui::StripMode::SixStateKontakt;
        strip.inset = [1., 1.];
        tab.images.push(strip);
        let mut tree = ui::Interface {
            source: ui::Source::Ksp { slot: 0 },
            pages: vec![ui::Page {
                size: ui::Size {
                    width: 633.,
                    height: 185.,
                },
                ..Default::default()
            }],
            widgets: vec![tab],
            assets: vec![ui::Asset {
                path: "tab.png".into(),
                kind: ui::AssetKind::Image(ui::ImageMeta {
                    size: Some(ui::Size {
                        width: 89.,
                        height: 114.,
                    }),
                    frames: 1,
                    alpha: false,
                    ..Default::default()
                }),
            }],
            ..Default::default()
        };
        expand_bottom_clipping(&mut tree);
        assert_eq!(tree.pages[0].size.height, 185.);
        // With no authored height, the same picture must expand the page.
        tree.widgets[0].default_axes[1] = true;
        tree.widgets[0].auto_size = true;
        tree.widgets[0].rect.height = 0.;
        expand_bottom_clipping(&mut tree);
        assert_eq!(tree.pages[0].size.height, 195.);
    }

    #[test]
    fn resolve_picture_path_normalizes_relative_nkr_and_parent_segments() {
        let script = kontra_ksp::compile("on init\n  make_perfview\nend on", &[]).unwrap();
        let face = Face::of(
            &script,
            &[(
                "program.wallpaper".into(),
                b"../Atmoraffe.nkr/Resources/pictures/wallpaper.png".to_vec(),
            )],
        );
        let engine = MockLooks::default();
        let live = Live::new(&face, 0, &engine, &|p| {
            (p == "Resources/pictures/wallpaper.png").then(|| ui::ImageMeta {
                size: Some(ui::Size {
                    width: 633.0,
                    height: 300.0,
                }),
                ..Default::default()
            })
        })
        .expect("Live::new");
        let wp = live.tree.pages[0]
            .background
            .image
            .expect("program wallpaper");
        assert_eq!(
            live.tree.assets[wp.0].path,
            "Resources/pictures/wallpaper.png"
        );
        assert!(matches!(
            live.tree.assets[wp.0].kind,
            ui::AssetKind::Image(ref m) if m.size.is_some()
        ));

        // Also check Windows backslash & nested `..` normalization directly.
        let pic = |_p: &str| None;
        let bld = Builder {
            ui: ui::Interface::default(),
            assets: HashMap::new(),
            styles: HashMap::new(),
            picture: &pic,
            nui: Vec::new(),
            tool: None,
        };
        assert_eq!(
            bld.resolve_picture_path(r"..\Atmoraffe.nkr\Resources\pictures\wallpaper.PNG"),
            "Resources/pictures/wallpaper.PNG"
        );
        assert_eq!(
            bld.resolve_picture_path("éabc/knob.svg"),
            "Resources/pictures/éabc/knob.svg"
        );
        assert_eq!(
            bld.resolve_picture_path("../pictures/bg.png"),
            "Resources/pictures/bg.png"
        );
        assert_eq!(
            bld.resolve_picture_path("sub/../knob.png"),
            "Resources/pictures/knob.png"
        );
        assert_eq!(
            bld.resolve_picture_path("../Wallpaper.tga"),
            "Resources/pictures/../Wallpaper.tga"
        );
        assert_eq!(
            bld.resolve_picture_path(r"..\..\Skin.png"),
            "Resources/pictures/../../Skin.png"
        );
    }

    #[test]
    fn ui_table_prefers_runtime_control_par_max_value() {
        let script = kontra_ksp::compile(
            "on init\n  make_perfview\n  declare ui_table %outs[5](1, 1, $NUM_OUTPUT_CHANNELS)\nend on",
            &[],
        )
        .expect("ui_table with runtime $NUM_OUTPUT_CHANNELS compiles");
        let face = Face::of(&script, &[]);
        let mut engine = MockLooks::default();
        let ui_id = face.control_id("%outs").unwrap();
        engine.set(ui_id, par_id(&face, "$CONTROL_PAR_MAX_VALUE"), 16);
        let live = Live::new(&face, 0, &engine, &|_| None).expect("Live::new");
        let w = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "%outs")
            .expect("%outs widget");
        assert!(
            matches!(w.kind, ui::Kind::Table { ref range, bipolar: false, .. } if range.min == 0.0 && range.max == 16.0),
            "ui_table range should honor runtime $CONTROL_PAR_MAX_VALUE, got {:?}",
            w.kind
        );

        // Negative runtime $CONTROL_PAR_MAX_VALUE produces a bipolar table range.
        engine.set(ui_id, par_id(&face, "$CONTROL_PAR_MAX_VALUE"), -12);
        let live_bipolar = Live::new(&face, 0, &engine, &|_| None).expect("Live::new bipolar");
        let w_bipolar = live_bipolar
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "%outs")
            .expect("%outs bipolar widget");
        assert!(
            matches!(w_bipolar.kind, ui::Kind::Table { ref range, bipolar: true, .. } if range.min == -12.0 && range.max == 12.0),
            "negative runtime $CONTROL_PAR_MAX_VALUE should produce bipolar range, got {:?}",
            w_bipolar.kind
        );
    }

    #[test]
    fn pictured_menu_uses_six_state_strip_by_default_and_fixed_when_picture_state_set() {
        let script = kontra_ksp::compile(
            "on init
                make_perfview
                declare ui_menu $m_dynamic
                declare ui_menu $m_fixed
                set_control_par_str(get_ui_id($m_dynamic), $CONTROL_PAR_PICTURE, \"menu_strip\")
                set_control_par_str(get_ui_id($m_fixed), $CONTROL_PAR_PICTURE, \"menu_strip\")
                set_control_par(get_ui_id($m_fixed), $CONTROL_PAR_PICTURE_STATE, 3)
            end on",
            &[],
        )
        .unwrap();
        let face = Face::of(&script, &[]);
        let dyn_id = face.control_id("$m_dynamic").expect("$m_dynamic id");
        let fix_id = face.control_id("$m_fixed").expect("$m_fixed id");
        let pic_par = par_id(&face, "$CONTROL_PAR_PICTURE");
        let state_par = par_id(&face, "$CONTROL_PAR_PICTURE_STATE");
        let mut engine = MockLooks::default();
        engine.set_text(dyn_id, pic_par, "menu_strip");
        engine.set_text(fix_id, pic_par, "menu_strip");
        engine.set(fix_id, state_par, 3);
        let live = Live::new(&face, 0, &engine, &|_| {
            Some(ui::ImageMeta {
                frames: 6,
                size: Some(ui::Size {
                    width: 60.0,
                    height: 20.0,
                }),
                ..Default::default()
            })
        })
        .expect("Live::new");
        let dynamic = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$m_dynamic")
            .expect("$m_dynamic widget");
        assert_eq!(dynamic.images[0].strip_mode, ui::StripMode::SixStateKontakt);
        assert_eq!(dynamic.images[0].frame, None);

        let fixed = live
            .tree
            .widgets
            .iter()
            .find(|w| w.name == "$m_fixed")
            .expect("$m_fixed widget");
        assert_eq!(fixed.images[0].strip_mode, ui::StripMode::Fixed(3));
        assert_eq!(fixed.images[0].frame, Some(3));
    }
}
