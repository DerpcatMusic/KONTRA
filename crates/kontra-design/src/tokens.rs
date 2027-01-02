//! KONTRA design tokens: colours, two looks (`Kontra` and `Original`),
//! typography, spacing, radii, and motion.
//!
//! One base type size (`TEXT`) sets the entire scale; every space, corner,
//! hairline and control size derives from it so resizing reflows cleanly.
//! Each editor instance owns its own [`Look`] (bound per frame via [`with_look`]
//! or passed directly to [`Look::kit`] / [`Look::sync`]); there is no
//! process-global mutable theme state.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::LazyLock;

use crate::ui::Plane as Region;
use morf::geometry::vector::{ColorStop, Gradient};
use morf::prelude::*;
use morf::theme::contrast::{AA_TEXT, QUANTUM};
use morf::theme::{ColorTokens, Plane, ThemeSpec, derive as derive_theme, readable};
use morf_kit::tokens::{
    ColorThemeSpec, ResolvedTheme, ThemeOverrides, ensure_contrast, ensure_ink_on,
    srgb8_contrast_ratio,
};

// ---------------------------------------------------------------------------
// Type tokens
// ---------------------------------------------------------------------------

pub const TEXT: f32 = 12.0;
pub const SMALL: f32 = TEXT - 1.0;
pub const MICRO: f32 = TEXT - 2.0;
const HEADING: f32 = TEXT + 2.0;
const TITLE: f32 = TEXT * 5.0 / 3.0;
pub const WEIGHT_SEMIBOLD: f32 = 600.0;

/// Fallback typeface preserving broad Unicode coverage for library and sample names.
pub const NOTO_SANS: &[u8] = include_bytes!("../../../assets/NotoSans.ttf");

static DEFAULT_FONT: LazyLock<Option<Font>> =
    LazyLock::new(|| Some(morf_kit_data::studio_fonts::sans_body().with_size(TEXT)));
static HEAD_FONT: LazyLock<Option<Font>> =
    LazyLock::new(|| Some(morf_kit_data::studio_fonts::sans_head().with_size(HEADING)));
static BRAND_FONT: LazyLock<Option<Font>> =
    LazyLock::new(|| Some(morf_kit_data::studio_fonts::sans_brand().with_size(TEXT)));
static MONO_FONT: LazyLock<Option<Font>> =
    LazyLock::new(|| Some(morf_kit_data::studio_fonts::mono_regular().with_size(TEXT)));
static FALLBACK_FONT: LazyLock<Option<Font>> = LazyLock::new(|| {
    Font::from_bytes("Noto Sans", NOTO_SANS)
        .ok()
        .map(|f| f.with_size(TEXT))
});

/// Loads the bundled studio UI body face (Google Sans Flex Body) at [`TEXT`].
#[must_use]
pub fn default_font() -> Option<Font> {
    DEFAULT_FONT.clone()
}

/// Loads the bundled studio tabular monospace face (Geist Mono) at [`TEXT`].
#[must_use]
pub fn mono_font() -> Option<Font> {
    MONO_FONT.clone()
}

// ---------------------------------------------------------------------------
// Spacing tokens
// ---------------------------------------------------------------------------

/// A hairline: a seam between listed rows, a rule's width.
pub const HAIR: f32 = TEXT / 12.0;
/// A notch: an accent edge, a badge's inset and corner.
pub const NOTCH: f32 = TEXT / 6.0;
/// A mark: a stripe, a dot's radius, a thin bar's height.
pub const MARK: f32 = TEXT / 4.0;
/// Between the parts of one control.
pub const TIGHT: f32 = TEXT / 3.0;
/// Between sibling controls.
pub const SPACE: f32 = TEXT * 2.0 / 3.0;
/// Around a panel's content.
pub const INSET: f32 = TEXT;
/// A control's height: one line with room to aim at.
pub const CONTROL: f32 = TEXT * 2.0;
/// The browser sidebar's default width.
pub const SIDEBAR: f32 = TEXT * 22.0;

/// Padding on all four edges `(top, right, bottom, left)`.
#[must_use]
pub const fn edges(top: f32, right: f32, bottom: f32, left: f32) -> Padding {
    Padding::trbl(top, right, bottom, left)
}

pub const RADIUS_NONE: f32 = 0.0;
const RADIUS_NOTCH: f32 = NOTCH;

// ---------------------------------------------------------------------------
// Colour tokens & Instance-Scoped Look
// ---------------------------------------------------------------------------

/// KONTRA's two look modes: KONTRA's own tokenised graphite look and the
/// Original neutral studio look used around library instrument faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LookSet {
    #[default]
    Kontra,
    Original,
}

/// The editable colour tokens owned per editor instance. Every grey derives
/// from `ground`; MORF's surface roles and KONTRA's palettes follow from these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub ground: Color,
    /// Focus and the current view.
    pub accent: Color,
    /// Secondary text and glyphs.
    pub secondary: Color,
    pub warning: Color,
}

impl Default for Look {
    fn default() -> Self {
        Self::GRAPHITE
    }
}

/// The tokens Settings lists: `(key, label)`.
pub const TOKENS: [(&str, &str); 4] = [
    ("ground", "Background"),
    ("accent", "Accent"),
    ("secondary", "Secondary text"),
    ("warning", "Warning"),
];

/// Maximum chroma when leaning greys toward the accent hue.
const TINT: f32 = 0.04;
/// How far a seam between two regions of one plane sits over the stage, toward the ink.
const SEAM: f32 = 0.162;
/// The same for the frame of a selection, the keyboard focus, a menu or a dialog: 3:1 on a panel, as
/// WCAG 1.4.11 asks of a focus mark.
const FRAME: f32 = 0.365;
/// Lightness of the main text on a dark and on a light stage.
const INK: (f32, f32) = (0.92, 0.24);
/// A stage lighter than this is a light one. Same limit as MORF's own.
const LIGHT_STAGE: f32 = 0.6;
/// How far MORF's own page sits over the stage. Its ladder has other steps than KONTRA's; from here
/// its panel is KONTRA's panel, and its well and raised plane come close to theirs.
const PAGE: f32 = Region::Panel.lift() - 1.25 * morf::theme::spec::STEP;
/// Mute, and the hue of every other danger.
pub(crate) const MUTE: Color = Color::oklch(0.62, 0.16, 22.0);
/// The hue the categorical series starts from when the accent has none: sage, teal and slate.
const SERIES_HUE: f32 = 150.0;
/// Below this chroma a colour is grey and its hue means nothing.
const ACHROMATIC: f32 = 0.005;
/// Pure opaque black anchor used for dark keybed floors and scrims.
const BLACK: Color = Color::oklch(0.0, 0.0, 0.0);
impl Look {
    /// The default KONTRA look: neutral graphite with an achromatic steel accent. No hue in the
    /// chrome, so every colour on screen is an identity or a status.
    pub const GRAPHITE: Self = Self {
        ground: Color::oklch(0.178, 0.0, 0.0),
        accent: Color::oklch(0.74, 0.0, 0.0),
        secondary: Color::oklch(0.72, 0.0, 0.0),
        warning: Color::oklch(0.75, 0.13, 82.0),
    };

    /// The Original look: deep neutral matte backdrop so library faces read
    /// with true colours and zero chromatic cast.
    pub const ORIGINAL: Self = Self {
        ground: Color::oklch(0.18, 0.0, 0.0),
        accent: Color::oklch(0.78, 0.06, 230.0),
        secondary: Color::oklch(0.68, 0.0, 0.0),
        warning: Color::oklch(0.75, 0.15, 105.0),
    };

    /// The presets Settings offers, the default first.
    pub const PRESETS: [(&str, Self); 4] = [
        ("Graphite", Self::GRAPHITE),
        (
            "Midnight",
            Self {
                ground: Color::oklch(0.2, 0.02, 260.0),
                accent: Color::oklch(0.78, 0.12, 250.0),
                secondary: Color::oklch(0.72, 0.01, 260.0),
                ..Self::GRAPHITE
            },
        ),
        (
            "Ember",
            Self {
                ground: Color::oklch(0.21, 0.012, 50.0),
                accent: Color::oklch(0.8, 0.13, 55.0),
                secondary: Color::oklch(0.73, 0.008, 60.0),
                ..Self::GRAPHITE
            },
        ),
        (
            "Moss",
            Self {
                ground: Color::oklch(0.21, 0.012, 150.0),
                accent: Color::oklch(0.8, 0.12, 150.0),
                secondary: Color::oklch(0.73, 0.008, 150.0),
                ..Self::GRAPHITE
            },
        ),
    ];

    /// The token `key` names ([`TOKENS`]).
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Color> {
        Some(match key {
            "ground" => self.ground,
            "accent" => self.accent,
            "secondary" => self.secondary,
            "warning" => self.warning,
            _ => return None,
        })
    }

    pub fn set(&mut self, key: &str, c: Color) {
        match key {
            "ground" => self.ground = c,
            "accent" => self.accent = c,
            "secondary" => self.secondary = c,
            "warning" => self.warning = c,
            _ => {}
        }
    }

    /// How far the greys lean toward the accent, 0..1.
    #[must_use]
    pub fn tint(&self) -> f32 {
        (self.ground.0.c / TINT).clamp(0.0, 1.0)
    }

    /// Leans the greys `t` (0..1) of the way toward the accent's hue.
    #[must_use]
    pub fn with_tint(self, t: f32) -> Self {
        let hue = if self.accent.0.c > ACHROMATIC {
            self.accent.0.h
        } else {
            self.ground.0.h
        };
        Self {
            ground: Color::oklch(self.ground.0.l, t.clamp(0.0, 1.0) * TINT, hue),
            ..self
        }
    }

    /// Converts this look into a declarative [`ThemeSpec`] for the unified
    /// `ThemeSpec -> derive -> ColorTokens` pipeline.
    #[must_use]
    pub const fn spec(&self) -> ThemeSpec {
        let g = self.ground.0;
        let l = if g.l > LIGHT_STAGE {
            (g.l - PAGE).max(LIGHT_STAGE + 0.001)
        } else {
            (g.l + PAGE).min(LIGHT_STAGE)
        };
        ThemeSpec::new(Color::oklch(l, g.c, g.h), self.accent)
    }

    /// Converts this look into a unified WCAG [`ColorThemeSpec`], routing
    /// KONTRA's tonal plane ladder, accent, secondary-text (`dim`), `warning`,
    /// `hairline`, and mute `danger` through [`ThemeOverrides`] *before*
    /// resolution so the final emitted `morf_kit::Palette` needs zero post-audit
    /// overwrites and passes [`morf_kit::Palette::audit_wcag`] directly.
    #[must_use]
    pub fn color_theme(&self) -> ColorThemeSpec {
        let derived = derive_theme(&self.spec());
        let light = derived.light;
        let base_stage = stage(&derived);
        let ink_l = if light { INK.1 } else { INK.0 };
        let accent = if self.accent.0.c < ACHROMATIC {
            // Shows as the same grey; `Palette::series` starts from this hue.
            Color::oklch(self.accent.0.l, 0.0, SERIES_HUE)
        } else {
            self.accent
        };
        let mut overrides = ThemeOverrides::EMPTY;
        overrides.well = Some(lifted(base_stage, Region::Well.lift(), light));
        overrides.canvas = Some(lifted(
            base_stage,
            Region::Well.lift() + morf_kit::tokens::SAFE_LADDER_STEP,
            light,
        ));
        overrides.surface = Some(lifted(base_stage, Region::Panel.lift(), light));
        overrides.raised = Some(lifted(base_stage, Region::Popup.lift(), light));
        overrides.overlay = Some(lifted(
            base_stage,
            Region::Popup.lift() + (Region::Popup.lift() - Region::Panel.lift()),
            light,
        ));
        overrides.hairline = Some(lifted(base_stage, SEAM, light));
        overrides.ink = Some(Color::oklch(ink_l, 0.0, self.ground.0.h));
        overrides.dim = Some(self.secondary);
        overrides.accent = Some(accent);
        overrides.warning = Some(self.warning);
        overrides.danger = Some(MUTE);
        ColorThemeSpec::new(self.spec()).with_overrides(overrides)
    }

    /// High-contrast variant of [`Self::color_theme`] (`>= 3:1` opaque borders and
    /// strengthened foreground contrast across every plane).
    #[must_use]
    pub fn color_theme_high_contrast(&self) -> ColorThemeSpec {
        self.color_theme().with_high_contrast(true)
    }

    /// Resolves the WCAG-verified [`ResolvedTheme`] for this instance look
    /// (thread-local cached by value).
    #[must_use]
    pub fn resolved(self) -> ResolvedTheme {
        cached_for(self, |c| c.resolved)
    }

    /// The tokens as `#rrggbb`, for the host to save.
    #[must_use]
    pub fn tokens(&self) -> BTreeMap<String, String> {
        TOKENS
            .iter()
            .filter_map(|&(k, _)| Some((k.to_owned(), hex(self.get(k)?))))
            .collect()
    }

    /// The default with each saved token that parses put back.
    #[must_use]
    pub fn from_tokens(tokens: &BTreeMap<String, String>) -> Self {
        let mut look = Self::GRAPHITE;
        for (k, v) in tokens {
            if let Some(c) = morf_kit_entry::parse_hex(v) {
                look.set(k, c);
            }
        }
        look
    }

    /// Derives MORF's 5-plane [`ColorTokens`] for this instance look (thread-local cached by value).
    #[must_use]
    pub fn derived_tokens(self) -> ColorTokens {
        cached_for(self, |c| c.derived)
    }

    /// Resolves the semantic [`Palette`] for this instance look under `set`.
    ///
    /// Piano-key chrome and accents derive directly from the WCAG-verified
    /// [`ResolvedTheme`] and tonal ladder (`well`, `raised`, `ink`) so every
    /// preset and user ground harmonizes cleanly in both dark and light modes.
    #[must_use]
    pub fn palette_for(self, set: LookSet) -> Palette {
        let (c, r) = cached_for(self, |cache| (cache.kit.color, cache.resolved));
        let (dark_pole, light_pole) = if r.light {
            (c.ink, c.well)
        } else {
            (c.well, c.ink)
        };
        let key_white = dark_pole.mix(light_pole, 0.61);
        let key_white_unplayed = dark_pole.mix(light_pole, 0.28);
        let key_black = dark_pole;
        let key_black_unplayed = dark_pole.mix(BLACK, 0.40);
        let key_label = ensure_key_ink(dark_pole.mix(light_pole, 0.21), key_white);
        Palette {
            ground: c.canvas,
            surface: c.surface,
            raised: c.raised,
            well: c.well,
            ink: c.ink,
            secondary: c.dim,
            accent: c.accent,
            warning: c.warning,
            danger: c.danger,
            ok: c.success,
            hairline: c.hairline,
            radius: match set {
                LookSet::Kontra => RADIUS_NONE,
                LookSet::Original => RADIUS_NOTCH,
            },
            key_white,
            key_white_unplayed,
            key_black,
            key_black_unplayed,
            key_label,
            key_held: r.accent.fill,
            star: r.warning.text,
            hit: r.info.text,
            card_pill: c.well.with_alpha(0.82),
        }
    }

    /// Resolves the semantic [`Palette`] for this instance look (`LookSet::Kontra`).
    #[must_use]
    pub fn palette(self) -> Palette {
        self.palette_for(LookSet::Kontra)
    }

    /// Builds `morf_kit::Tokens` for this instance look (thread-local cached by value).
    #[must_use]
    pub fn kit(self) -> morf_kit::Tokens {
        cached_for(self, |c| c.kit.clone())
    }

    /// Pushes this instance look's derived [`ColorTokens`] into `ui`'s
    /// emit-time 5-plane resolver (updating `ui`'s per-instance `theme_gen`).
    pub fn sync(self, ui: &mut Ui) {
        ui.set_color_tokens(&self.derived_tokens());
    }

    /// Creates a MORF 2 [`Ui`] configured with this instance look and studio fonts.
    #[must_use]
    pub fn ui(self) -> Ui {
        let mut ui = Ui::new(morf::Look::StudioDark);
        use_fonts(&mut ui);
        self.sync(&mut ui);
        ui
    }
}

/// Complete resolved semantic token palette for a [`Look`].
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub ground: Color,
    pub surface: Color,
    pub raised: Color,
    pub well: Color,
    pub ink: Color,
    pub secondary: Color,
    pub accent: Color,
    pub warning: Color,
    pub danger: Color,
    pub ok: Color,
    pub hairline: Color,
    pub radius: f32,
    pub key_white: Color,
    pub key_white_unplayed: Color,
    pub key_black: Color,
    pub key_black_unplayed: Color,
    pub key_label: Color,
    pub key_held: Color,
    pub star: Color,
    pub hit: Color,
    pub card_pill: Color,
}

struct LookCache {
    look: Look,
    resolved: ResolvedTheme,
    derived: ColorTokens,
    kit: morf_kit::Tokens,
    kit_hair: morf_kit::Tokens,
    kit_box_unfocused: morf_kit::Tokens,
    kit_nudge: morf_kit::Tokens,
}

thread_local! {
    static ACTIVE_LOOK: Cell<Look> = const { Cell::new(Look::GRAPHITE) };
    static LOOK_CACHE: RefCell<Option<Rc<LookCache>>> = const { RefCell::new(None) };
}

/// `stage` moved by `lift` toward the ink. Every plane and line is one of these, so the order holds
/// on any background the user picks.
fn lifted(stage: Color, lift: f32, light: bool) -> Color {
    let (l, c, h) = (stage.0.l, stage.0.c, stage.0.h);
    let l = if light { l - lift } else { l + lift };
    Color::oklch(l.clamp(0.0, 1.0), c, h)
}

/// `lift` over the stage of `t`.
pub(crate) fn over_stage(t: &morf_kit::Tokens, lift: f32) -> Color {
    let light = t.color.well.0.l > t.color.ink.0.l;
    let stage = lifted(t.color.well, -Region::Well.lift(), light);
    lifted(stage, lift, light)
}

/// The 1 px frame of a selection, the keyboard focus, a menu or a dialog.
pub(crate) fn frame(t: &morf_kit::Tokens) -> Color {
    over_stage(t, FRAME)
}

/// How far over its overlay `morf_kit_controls::bar_slider` fills a neutral resting bar.
const BAR_STEP: f32 = 0.035;

/// The resting fill painted by a `ParamKind::Bar` or `ParamKind::Level` control under
/// [`crate::ui::bar_tokens`]: `BAR_STEP` over [`morf_kit::Tone::Overlay`] toward the ink for
/// neutral accents.
#[must_use]
pub fn bar_fill(t: &morf_kit::Tokens) -> Color {
    let well = t.tone(morf_kit::Tone::Well);
    let accent = t.tone(morf_kit::Tone::Dim);
    let dark_well = well.0.l < 0.5;
    let l = if accent.0.c < 0.02 {
        let top = t.tone(morf_kit::Tone::Overlay).0.l;
        if dark_well {
            top + BAR_STEP
        } else {
            top - BAR_STEP
        }
    } else if dark_well {
        accent.0.l.clamp(0.42, 0.50)
    } else {
        accent.0.l.clamp(0.68, 0.78)
    };
    Color::oklch(l, accent.0.c, accent.0.h)
}

/// The stage under MORF's page: the look's ground, moved only where no text could be read on it.
fn stage(d: &ColorTokens) -> Color {
    lifted(d.plane(Plane::Page), -PAGE, d.light)
}

/// Aligns the emitter [`ColorTokens`] text and seam roles with the WCAG-verified [`ResolvedTheme`].
fn sync_derived(resolved: &ResolvedTheme, mut d: ColorTokens) -> ColorTokens {
    d.ink = resolved.palette.ink;
    d.dim = resolved.palette.dim;
    d.hairline = resolved.palette.hairline;
    d.edge = resolved.edge;
    d
}

fn build_kit_tokens(resolved: &ResolvedTheme) -> morf_kit::Tokens {
    let mut t = morf_kit::Tokens::for_family(morf_kit::Family::Graphite);
    resolved.apply_to(&mut t);
    t.text = morf_kit::TypeScale {
        micro: MICRO,
        caption: SMALL,
        label: TEXT,
        body: TEXT + 1.0,
        title: TITLE,
    };
    t.size.control = CONTROL;
    t.size.line = CONTROL;
    t.size.knob = CONTROL / 1.25;
    t.fonts.body = DEFAULT_FONT.clone();
    t.fonts.head = HEAD_FONT.clone();
    t.fonts.brand = BRAND_FONT.clone();
    t.fonts.mono = MONO_FONT.clone();
    t.chrome.field.border = None;
    t.chrome.field.border_width = 0.0;
    t.chrome.button.border = None;
    t.chrome.button.border_width = 0.0;
    t.chrome.toggle.border = None;
    t.chrome.toggle.border_width = 0.0;
    t.chrome.panel.border = None;
    t.chrome.panel.border_width = 0.0;
    t.chrome.panel.radius = RADIUS_NONE;
    t.chrome.focus_width = HAIR;
    t
}

fn cached_rc(look: Look) -> Rc<LookCache> {
    LOOK_CACHE.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.as_ref().is_some_and(|c| c.look != look) {
            *slot = None;
        }
        let cache = slot.get_or_insert_with(|| {
            let resolved = look.color_theme().resolve();
            let derived = sync_derived(&resolved, derive_theme(&look.spec()));
            let kit = build_kit_tokens(&resolved);
            let mut kit_hair = kit.clone();
            kit_hair.space = morf_kit::Space::on(HAIR);
            let mut kit_box_unfocused = kit.clone();
            kit_box_unfocused.stroke.regular = 0.0;
            let mut kit_nudge = kit.clone();
            kit_nudge.chrome.field.fill = morf_kit::Tone::Surface;
            kit_nudge.chrome.field.hover_fill = morf_kit::Tone::Raised;
            Rc::new(LookCache {
                look,
                resolved,
                derived,
                kit,
                kit_hair,
                kit_box_unfocused,
                kit_nudge,
            })
        });
        Rc::clone(cache)
    })
}

fn cached_for<R>(look: Look, f: impl FnOnce(&LookCache) -> R) -> R {
    let cache = cached_rc(look);
    f(&cache)
}

/// Borrows the cached `morf_kit::Tokens` for the active look without cloning.
pub fn with_kit<R>(f: impl FnOnce(&morf_kit::Tokens) -> R) -> R {
    cached_for(look(), |c| f(&c.kit))
}

/// Borrows the cached hairline-spaced `morf_kit::Tokens` for the active look without cloning.
pub(crate) fn with_kit_hair<R>(f: impl FnOnce(&morf_kit::Tokens) -> R) -> R {
    cached_for(look(), |c| f(&c.kit_hair))
}

/// Borrows the cached nudge-field `morf_kit::Tokens` for the active look without cloning.
pub(crate) fn with_kit_nudge<R>(f: impl FnOnce(&morf_kit::Tokens) -> R) -> R {
    cached_for(look(), |c| f(&c.kit_nudge))
}

/// Runs `f` with `t` adjusted to `stroke.regular = 0.0`, borrowing the cached copy
/// whenever `t` matches the active look cache instead of cloning `Tokens` per box param.
pub(crate) fn with_box_unfocused<R>(
    t: &morf_kit::Tokens,
    f: impl FnOnce(&morf_kit::Tokens) -> R,
) -> R {
    if t.stroke.regular == 0.0 {
        return f(t);
    }
    let cached = LOOK_CACHE.with(|cell| {
        let slot = cell.borrow();
        slot.as_ref().and_then(|c| {
            let same = c.kit.color == t.color
                && c.kit.stroke.regular == t.stroke.regular
                && c.kit.space == t.space
                && c.kit.size == t.size
                && c.kit.text == t.text
                && c.kit.chrome == t.chrome;
            same.then(|| Rc::clone(c))
        })
    });
    if let Some(c) = cached {
        return f(&c.kit_box_unfocused);
    }
    let mut owned = t.clone();
    owned.stroke.regular = 0.0;
    f(&owned)
}

struct LookGuard(Look);

impl Drop for LookGuard {
    fn drop(&mut self) {
        ACTIVE_LOOK.with(|c| c.set(self.0));
    }
}

/// Runs `f` with `look` bound as the active instance look on the current thread,
/// restoring the previous look on return (including unwind).
pub fn with_look<R>(look: Look, f: impl FnOnce() -> R) -> R {
    let prev = ACTIVE_LOOK.with(|c| c.replace(look));
    let _guard = LookGuard(prev);
    f()
}

/// The active instance look bound for the current frame (defaults to [`Look::GRAPHITE`]).
#[must_use]
pub fn look() -> Look {
    ACTIVE_LOOK.with(Cell::get)
}

/// Pushes the active instance look's derived [`ColorTokens`] into `ui`.
pub fn sync(ui: &mut Ui) {
    look().sync(ui);
}

/// Gives `ui` KONTRA's typeface, and its fallback for non-Latin names, once.
pub fn use_fonts(ui: &mut Ui) {
    if std::mem::replace(ui.local::<bool>("kontra.fonts"), true) {
        return;
    }
    if let Some(font) = DEFAULT_FONT.clone() {
        ui.set_default_font(font);
    }
    if let Some(fb) = FALLBACK_FONT.clone() {
        ui.fallback_font(fb);
    }
}

/// Creates a MORF 2 [`Ui`] configured with the active look and studio fonts.
#[must_use]
pub fn ui() -> Ui {
    look().ui()
}

/// Resolves the semantic palette for `set` under the active instance look.
#[must_use]
pub fn palette(set: LookSet) -> Palette {
    match set {
        LookSet::Kontra => look().palette_for(LookSet::Kontra),
        LookSet::Original => Look::ORIGINAL.palette_for(LookSet::Original),
    }
}

/// Kit tokens in the active instance look.
#[must_use]
pub fn kit() -> morf_kit::Tokens {
    look().kit()
}

/// Focus and active-view accent colour.
#[must_use]
pub fn accent() -> Color {
    look().accent
}

/// Warning colour token.
#[must_use]
pub fn warning() -> Color {
    look().warning
}

/// Secondary text and glyph fill.
#[must_use]
pub fn secondary() -> Fill {
    Fill::from(palette(LookSet::Kontra).secondary)
}

/// Primary ink fill.
#[must_use]
pub fn ink() -> Fill {
    Fill::from(palette(LookSet::Kontra).ink)
}

/// Resolves any [`Fill`] against KONTRA's active instance palette.
#[must_use]
pub fn resolve_fill(fill: &Fill) -> Color {
    let p = palette(LookSet::Kontra);
    match fill {
        Fill::Color(c) => *c,
        Fill::Paint(_) => p.ink,
        Fill::Role(role) => match role {
            Role::Background | Role::OnAccent => p.ground,
            Role::Surface | Role::Plane | Role::Wash(_) => p.surface,
            Role::Raised => p.raised,
            Role::Field => p.well,
            Role::Level(d) | Role::Lift(d) => {
                let g = p.ground;
                Color::oklch(
                    (g.0.l + (*d as f32) * 0.035).clamp(0.05, 0.98),
                    g.0.c,
                    g.0.h,
                )
            }
            Role::Primary | Role::Accent | Role::AccentWash(_) | Role::AccentText => p.accent,
            Role::Secondary | Role::Tertiary | Role::Dim | Role::Edge => p.secondary,
            Role::Ink => p.ink,
            Role::Warning => p.warning,
            Role::Danger => p.danger,
            Role::Success => p.ok,
        },
    }
}

// ---------------------------------------------------------------------------
// Colour math, patch tints, stage colours & gradients
// ---------------------------------------------------------------------------

/// Deterministic palette colour for profiler stage index `stage` (0..7).
#[must_use]
pub fn stage_color(stage: usize) -> Color {
    const HUES: [(f32, f32, f32); 7] = [
        (0.70, 0.13, 285.0),
        (0.72, 0.12, 235.0),
        (0.72, 0.14, 165.0),
        (0.74, 0.14, 130.0),
        (0.76, 0.14, 85.0),
        (0.72, 0.15, 45.0),
        (0.68, 0.12, 15.0),
    ];
    let (l, c, h) = HUES
        .get(stage % HUES.len())
        .copied()
        .unwrap_or((0.72, 0.12, 235.0));
    Color::oklch(l, c, h)
}

/// Colours for source code on [`Region::Well`]: calm hues told apart by hue, not by glare. Each reads
/// at 4.5:1 or more on the well of any look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyntaxPalette {
    /// `on init`, `end on`: the callbacks a script is made of.
    pub callback: Color,
    pub keyword: Color,
    pub builtin: Color,
    pub variable: Color,
    pub number: Color,
    pub string: Color,
    pub comment: Color,
}

impl SyntaxPalette {
    /// The most chroma a code colour has.
    const CHROMA: f32 = 0.06;

    /// The palette for the well of `t`.
    #[must_use]
    pub fn of(t: &morf_kit::Tokens) -> Self {
        let well = Region::Well.color(t);
        let dark = well.0.l < LIGHT_STAGE;
        let tone = |lift: f32, chroma: f32, hue: f32| {
            let l = if dark { 0.76 + lift } else { 0.44 - lift };
            readable(Color::oklch(l, chroma, hue), &[well], AA_TEXT + QUANTUM)
        };
        let c = Self::CHROMA;
        // Hues skip 15 to 105, which stand for danger and warnings.
        Self {
            callback: tone(0.04, c, 195.0),
            keyword: tone(0.0, c, 295.0),
            builtin: tone(0.0, c, 245.0),
            variable: tone(0.10, 0.0, 0.0),
            number: tone(0.02, c, 345.0),
            string: tone(0.0, c, 145.0),
            comment: tone(-0.16, 0.0, 0.0),
        }
    }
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

#[inline]
fn srgb_alpha_to_linear(a_srgb: f32, fg_srgb: f32, light: bool) -> f32 {
    let a = a_srgb.clamp(0.0, 1.0);
    if a <= 0.0 || a >= 1.0 {
        return a;
    }
    let bg_srgb = if light { 0.115 } else { 0.55 };
    let bg_lin = srgb_to_lin(bg_srgb);
    let fg_lin = srgb_to_lin(if light {
        fg_srgb.max(bg_srgb + 0.05)
    } else {
        fg_srgb.min(bg_srgb - 0.05)
    });
    let target_lin = srgb_to_lin(a * fg_srgb + (1.0 - a) * bg_srgb);
    let (num, den) = if light {
        (target_lin - bg_lin, fg_lin - bg_lin)
    } else {
        (bg_lin - target_lin, bg_lin - fg_lin)
    };
    (num / den.max(1e-4)).clamp(0.0, 1.0)
}

/// Converts a sRGB-authored overlay alpha (`0..=1`) for colour `c` into the
/// perceptually matched linear-light alpha for MORF 2's compositor.
#[must_use]
pub(crate) fn linear_alpha(c: Color, alpha_srgb: f32) -> f32 {
    let lin = c.to_linear_rgba();
    let lum = (0.2126 * lin.r + 0.7152 * lin.g + 0.0722 * lin.b).clamp(0.0, 1.0);
    srgb_alpha_to_linear(alpha_srgb, lin_to_srgb(lum), c.0.l >= 0.45)
}

/// `c` with its alpha scaled by sRGB-calibrated `alpha` (0..1), as a [`Fill`].
#[must_use]
pub(crate) fn fade_color(c: Color, alpha: f32) -> Fill {
    let a_lin = linear_alpha(c, alpha);
    Fill::from(c.with_alpha((c.0.a * a_lin).clamp(0.0, 1.0)))
}

/// Fades a semantic ink/surface tone using KONTRA's active instance palette.
#[must_use]
pub fn fade(role: Role, alpha: f32) -> Fill {
    fade_color(resolve_fill(&Fill::Role(role)), alpha)
}

/// `c` as `#rrggbb`.
#[must_use]
pub fn hex(c: Color) -> String {
    let [r, g, b, _] = c.to_srgb_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Builds a `Color` from normalised sRGB channels (0..1) and opaque alpha.
#[must_use]
pub fn srgb(r: f32, g: f32, b: f32) -> Color {
    srgba(r, g, b, 1.0)
}

/// Builds a `Color` from normalised sRGB channels (0..1) and alpha (0..1).
#[must_use]
pub fn srgba(r: f32, g: f32, b: f32, a: f32) -> Color {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color::from_rgba8(u(r), u(g), u(b), u(a))
}

fn part_hue(slot: usize) -> f32 {
    const AMBER: (f64, f64) = (40.0, 105.0);
    let arc = 360.0 - (AMBER.1 - AMBER.0);
    let t = (145.0 + slot as f64 * 137.507_764) % arc;
    ((AMBER.1 + t) % 360.0) as f32
}

/// Part `slot`'s colour: hues a golden angle apart, skipping amber so warnings stay unmistakable.
#[must_use]
pub fn part_color(slot: usize) -> Color {
    Color::oklch(0.68, 0.085, part_hue(slot))
}

#[inline]
fn color_stop(offset: f32, c: Color) -> ColorStop {
    ColorStop {
        offset,
        rgba: c.to_linear_rgba().to_array(),
    }
}

/// Smooth 180° vertical dark scrim gradient token rising from a library card's foot.
#[must_use]
pub(crate) fn card_scrim_gradient(foot: f32) -> Gradient {
    Gradient::box_linear(
        180.0,
        [
            color_stop(0.0, Color::TRANSPARENT),
            color_stop(
                0.45,
                BLACK.with_alpha(srgb_alpha_to_linear(foot * 0.35, 0.0, false)),
            ),
            color_stop(
                1.0,
                BLACK.with_alpha(srgb_alpha_to_linear(foot, 0.0, false)),
            ),
        ],
    )
}

/// Half black over the whole editor, behind a dialog.
#[must_use]
pub(crate) fn scrim() -> Color {
    BLACK.with_alpha(srgb_alpha_to_linear(0.5, 0.0, false))
}

/// Smooth 90° horizontal fade-out wash gradient token over a part header banner.
#[must_use]
pub fn banner_wash_gradient() -> Gradient {
    let surf = palette(LookSet::Kontra).surface;
    let c0 = surf.with_alpha(linear_alpha(surf, 0.55));
    let c1 = surf.with_alpha(linear_alpha(surf, 0.20));
    let c2 = surf.with_alpha(0.0);
    Gradient::box_linear(
        90.0,
        [
            color_stop(0.0, c0),
            color_stop(0.5, c1),
            color_stop(1.0, c2),
        ],
    )
}

#[must_use]
pub(crate) fn key_black_held(pal: &Palette) -> Color {
    pal.key_black.mix(pal.key_held, 0.72)
}

/// Guarantees `>= 4.5:1` 8-bit sRGB text contrast for a piano key label on `face`.
#[must_use]
fn ensure_key_ink(preferred: Color, face: Color) -> Color {
    let candidate = ensure_contrast(preferred, &[face], AA_TEXT);
    if srgb8_contrast_ratio(candidate, face) >= f64::from(AA_TEXT) {
        candidate
    } else {
        ensure_ink_on(face)
    }
}

#[must_use]
fn key_label_light(pal: &Palette) -> Color {
    if pal.ink.0.l > pal.well.0.l {
        pal.ink
    } else {
        pal.well
    }
}

/// WCAG AA (`>= 4.5:1`) octave label ink derived against the actual painted piano key `face`.
#[must_use]
pub(crate) fn key_label_on(pal: &Palette, face: Color) -> Color {
    let preferred = if face.0.l > 0.55 {
        pal.key_label
    } else {
        key_label_light(pal)
    };
    ensure_key_ink(preferred, face)
}

#[must_use]
pub(crate) fn key_black_border(pal: &Palette) -> Color {
    pal.well.mix(BLACK, 0.65).with_alpha(0.82)
}

#[must_use]
pub(crate) fn key_tint(c: Color, black: bool, is_switch: bool) -> Color {
    let (l, m) = match (black, is_switch) {
        (false, true) => (0.90, 0.5),
        (false, false) => (0.68, 0.25),
        (true, true) => (0.32, 0.7),
        (true, false) => (0.22, 0.25),
    };
    Color::oklch(l, c.0.c * m, c.0.h)
}

/// Kontakt-style key tinting over ivory white or ebony black keys.
#[must_use]
pub(crate) fn tint_key(c: Color, black: bool) -> Color {
    let (l, ch, h, alpha) = (c.0.l, c.0.c, c.0.h, c.0.a.clamp(0.0, 1.0));
    if ch < 0.015 {
        return if black {
            if l > 0.72 {
                Color::oklch(l.clamp(0.76, 0.84), 0.0, 0.0)
            } else {
                Color::oklch(l.clamp(0.14, 0.28), 0.0, 0.0)
            }
        } else if l < 0.35 {
            Color::oklch(l.clamp(0.24, 0.32), 0.0, 0.0)
        } else {
            Color::oklch(l.clamp(0.76, 0.92), 0.0, 0.0)
        };
    }
    if black {
        let black_l = (0.26 + l.clamp(0.0, 1.0) * 0.14).clamp(0.26, 0.40);
        Color::oklch(black_l, ch.min(0.10) * alpha, h)
    } else {
        let white_l = (0.76 + (l - 0.5).clamp(0.0, 0.5) * 0.20).clamp(0.76, 0.86);
        Color::oklch(white_l, ch.min(0.10) * alpha, h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_colours_skip_amber_and_differ() {
        let hues: Vec<f32> = (0..16).map(part_hue).collect();
        assert!(hues.iter().all(|h| !(40.0..105.0).contains(h)), "{hues:?}");
        assert!(hues.windows(2).all(|w| w.first() != w.last()), "{hues:?}");
    }

    #[test]
    fn default_look_is_neutral_grey() {
        assert!(Look::GRAPHITE.ground.0.c.abs() < 1e-6);
        assert!(Look::ORIGINAL.ground.0.c.abs() < 1e-6);
    }

    #[test]
    fn default_look_keeps_its_plane_and_ink_hierarchy() {
        use morf::theme::contrast::{AA_TEXT, NON_TEXT, contrast_ratio};

        let t = Look::GRAPHITE.kit();
        let c = &t.color;
        for plane in Region::ALL.map(|p| p.color(&t)) {
            let [ink, dim, accent] = [c.ink, c.dim, c.accent].map(|f| contrast_ratio(f, plane));
            assert!(dim >= AA_TEXT && accent >= NON_TEXT, "{dim} {accent}");
            assert!(ink > dim * 1.5, "ink {ink} must lead dim {dim}");
        }
        assert!(contrast_ratio(c.on_accent, c.accent) >= AA_TEXT);
        assert!(contrast_ratio(c.hairline, c.surface) < NON_TEXT);
        // A filled button must not outshine the text around it.
        assert!(c.accent.0.l < c.ink.0.l);
    }

    #[test]
    fn code_colours_are_calm_distinct_and_readable_on_every_well() {
        use morf::theme::contrast::contrast_ratio;

        let light = Look {
            ground: Color::oklch(0.92, 0.0, 0.0),
            secondary: Color::oklch(0.42, 0.0, 0.0),
            ..Look::GRAPHITE
        };
        let looks = Look::PRESETS.map(|(_, look)| look);
        for look in looks.into_iter().chain([light, Look::ORIGINAL]) {
            let t = look.kit();
            let p = SyntaxPalette::of(&t);
            let all = [
                p.callback, p.keyword, p.builtin, p.variable, p.number, p.string, p.comment,
            ];
            let well = Region::Well.color(&t);
            for (i, c) in all.into_iter().enumerate() {
                assert!(contrast_ratio(c, well) >= AA_TEXT, "{i} {c:?} on {well:?}");
                assert!(c.0.c <= SyntaxPalette::CHROMA + 1e-3, "{i} is neon: {c:?}");
                for other in all.into_iter().skip(i + 1) {
                    assert_ne!(hex(c), hex(other), "two kinds look alike");
                }
            }
        }
    }

    #[test]
    fn tokens_round_trip_through_hex() {
        for (name, l) in Look::PRESETS {
            let back = Look::from_tokens(&l.tokens());
            for (k, _) in TOKENS {
                assert_eq!(l.get(k).map(hex), back.get(k).map(hex), "{name} {k}");
            }
        }
        assert_eq!(
            morf_kit_entry::parse_hex("#ff8000").map(hex).as_deref(),
            Some("#ff8000")
        );
    }

    #[test]
    fn both_look_sets_resolve_distinct_palettes() {
        let k = palette(LookSet::Kontra);
        let o = palette(LookSet::Original);
        assert_ne!(k.ground, o.ground);
        assert_eq!(k.radius, RADIUS_NONE);
        assert_eq!(o.radius, RADIUS_NOTCH);
    }

    #[test]
    fn concurrent_instances_never_clobber_each_others_look() {
        use std::sync::{Arc, Barrier};

        let light_look = Look {
            ground: Color::oklch(0.92, 0.01, 240.0),
            accent: Color::oklch(0.45, 0.16, 250.0),
            secondary: Color::oklch(0.42, 0.0, 0.0),
            warning: Look::GRAPHITE.warning,
        };
        let barrier = Arc::new(Barrier::new(2));

        let b_a = Arc::clone(&barrier);
        let t_a = std::thread::spawn(move || {
            let mut ui = Look::GRAPHITE.ui();
            let expected_canvas = Look::GRAPHITE.kit().color.canvas;
            let expected_accent = Look::GRAPHITE.accent;
            b_a.wait();
            for _ in 0..100 {
                with_look(Look::GRAPHITE, || {
                    sync(&mut ui);
                    assert_eq!(look(), Look::GRAPHITE);
                    assert_eq!(kit().color.canvas, expected_canvas);
                    assert_eq!(accent(), expected_accent);
                    assert_eq!(
                        ui.color_tokens().plane(Plane::Page),
                        Look::GRAPHITE.derived_tokens().plane(Plane::Page)
                    );
                });
            }
        });

        let b_b = Arc::clone(&barrier);
        let t_b = std::thread::spawn(move || {
            let mut ui = light_look.ui();
            let expected_canvas = light_look.kit().color.canvas;
            let expected_accent = light_look.accent;
            b_b.wait();
            for _ in 0..100 {
                with_look(light_look, || {
                    sync(&mut ui);
                    assert_eq!(look(), light_look);
                    assert_eq!(kit().color.canvas, expected_canvas);
                    assert_eq!(accent(), expected_accent);
                    assert_eq!(
                        ui.color_tokens().plane(Plane::Page),
                        light_look.derived_tokens().plane(Plane::Page)
                    );
                });
            }
        });

        t_a.join().expect("thread A must succeed");
        t_b.join().expect("thread B must succeed");
    }

    #[test]
    fn interleaved_same_thread_instances_restore_look_and_stay_isolated() {
        let midnight = Look::PRESETS[1].1;
        let mut ui_a = Look::GRAPHITE.ui();
        let mut ui_b = Look::ORIGINAL.ui();

        assert_eq!(look(), Look::GRAPHITE);
        with_look(Look::ORIGINAL, || {
            assert_eq!(look(), Look::ORIGINAL);
            with_look(midnight, || {
                assert_eq!(look(), midnight);
                assert_ne!(kit().color.accent, Look::GRAPHITE.accent);
            });
            assert_eq!(look(), Look::ORIGINAL);
            sync(&mut ui_b);
        });
        assert_eq!(look(), Look::GRAPHITE);
        sync(&mut ui_a);

        assert_ne!(
            ui_a.color_tokens().plane(Plane::Page),
            ui_b.color_tokens().plane(Plane::Page)
        );
    }

    #[test]
    fn default_font_is_cached_with_stable_face_and_fast() {
        let first = default_font().expect("bundled Google Sans Flex Body must parse");
        let first_face = first.face.as_ref().expect("default_font must carry a face");
        let head = HEAD_FONT.clone().expect("Google Sans Flex Head");
        let brand = BRAND_FONT.clone().expect("Google Sans Flex Brand");
        let mono = mono_font().expect("bundled Geist Mono must parse");
        let fb = FALLBACK_FONT.clone().expect("bundled Noto Sans fallback");
        let start = std::time::Instant::now();
        for _ in 0..1_000 {
            let next = default_font().expect("cached font");
            let next_face = next.face.as_ref().expect("cached face");
            assert!(
                std::sync::Arc::ptr_eq(first_face, next_face),
                "default_font() must return the same Arc<FontFace> across calls"
            );
        }
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_millis(5),
            "1,000 cached default_font() calls took {elapsed:?} (must be < 5 ms)"
        );

        let k1 = kit();
        let k2 = kit();
        assert!(std::sync::Arc::ptr_eq(
            k1.fonts.body.as_ref().unwrap().face.as_ref().unwrap(),
            first_face,
        ));
        assert!(std::sync::Arc::ptr_eq(
            k1.fonts.head.as_ref().unwrap().face.as_ref().unwrap(),
            head.face.as_ref().unwrap(),
        ));
        assert!(std::sync::Arc::ptr_eq(
            k1.fonts.brand.as_ref().unwrap().face.as_ref().unwrap(),
            brand.face.as_ref().unwrap(),
        ));
        assert!(std::sync::Arc::ptr_eq(
            k2.fonts.mono.as_ref().unwrap().face.as_ref().unwrap(),
            mono.face.as_ref().unwrap(),
        ));
        assert!(
            !std::sync::Arc::ptr_eq(first_face, mono.face.as_ref().unwrap()),
            "UI sans and mono faces must be distinct (Google Sans Flex vs Geist Mono)"
        );
        assert!(fb.face.is_some());
    }

    #[test]
    fn all_looks_and_adversarial_seeds_pass_wcag_and_derive_keybed_chrome() {
        let neutral_light = Look {
            ground: Color::oklch(0.92, 0.0, 0.0),
            secondary: Color::oklch(0.42, 0.0, 0.0),
            ..Look::GRAPHITE
        };
        let dark_on_dark = Look {
            ground: Color::oklch(0.18, 0.01, 240.0),
            accent: Color::oklch(0.18, 0.02, 240.0),
            secondary: Color::oklch(0.20, 0.0, 0.0),
            warning: Color::oklch(0.20, 0.05, 82.0),
        };
        let light_on_light = Look {
            ground: Color::oklch(0.94, 0.01, 90.0),
            accent: Color::oklch(0.92, 0.02, 90.0),
            secondary: Color::oklch(0.90, 0.0, 0.0),
            warning: Color::oklch(0.90, 0.05, 82.0),
        };
        let cases = Look::PRESETS.into_iter().map(|(_, l)| l).chain([
            Look::ORIGINAL,
            neutral_light,
            dark_on_dark,
            light_on_light,
        ]);
        for look in cases {
            let resolved = look.resolved();
            assert!(
                resolved.audit_wcag().is_ok(),
                "ResolvedTheme WCAG audit failed for {look:?}: {:?}",
                resolved.audit_wcag()
            );
            // Final emitted `morf_kit::Palette` (base, dialog, and menu) must pass `audit_wcag()` directly.
            let kit = look.kit();
            assert!(
                kit.color.audit_wcag().is_ok(),
                "Final emitted Palette WCAG audit failed for {look:?}: {:?}",
                kit.color.audit_wcag()
            );
            let dialog = crate::ui::dialog(&kit);
            assert!(
                dialog.color.audit_wcag().is_ok(),
                "Dialog Palette WCAG audit failed for {look:?}: {:?}",
                dialog.color.audit_wcag()
            );
            let menu = crate::ui::menu(&kit);
            assert!(
                menu.color.audit_wcag().is_ok(),
                "Menu Palette WCAG audit failed for {look:?}: {:?}",
                menu.color.audit_wcag()
            );
            // High-contrast variant (including dialog/menu palettes) must also pass WCAG.
            let hc = look.color_theme_high_contrast().resolve();
            assert!(
                hc.audit_wcag().is_ok(),
                "High-contrast WCAG audit failed for {look:?}: {:?}",
                hc.audit_wcag()
            );
            let hc_kit = build_kit_tokens(&hc);
            assert!(
                crate::ui::dialog(&hc_kit).color.audit_wcag().is_ok()
                    && crate::ui::menu(&hc_kit).color.audit_wcag().is_ok(),
                "High-contrast dialog/menu WCAG audit failed for {look:?}"
            );
            let p = look.palette();
            assert!(
                p.key_white.0.l > p.key_white_unplayed.0.l
                    && p.key_white_unplayed.0.l > p.key_black.0.l
                    && p.key_black.0.l > p.key_black_unplayed.0.l,
                "keybed hierarchy broken for {look:?}: w={} wu={} b={} bu={}",
                p.key_white.0.l,
                p.key_white_unplayed.0.l,
                p.key_black.0.l,
                p.key_black_unplayed.0.l
            );
            // Octave labels must achieve >= 4.5:1 8-bit sRGB contrast on every key face.
            let label_on_white = srgb8_contrast_ratio(p.key_label, p.key_white);
            assert!(
                label_on_white >= f64::from(AA_TEXT),
                "pal.key_label on key_white contrast {label_on_white:.2} < 4.5 for {look:?}"
            );
            for (name, face) in [
                ("key_white", p.key_white),
                ("key_white_unplayed", p.key_white_unplayed),
                ("key_black", p.key_black),
                ("key_black_unplayed", p.key_black_unplayed),
                ("key_held", p.key_held),
                ("key_black_held", key_black_held(&p)),
            ] {
                let ink = key_label_on(&p, face);
                let ratio = srgb8_contrast_ratio(ink, face);
                assert!(
                    ratio >= f64::from(AA_TEXT),
                    "key_label_on({name}) contrast {ratio:.2} < 4.5 for {look:?}"
                );
            }
        }
    }
}
