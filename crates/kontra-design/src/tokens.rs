//! KONTRA design tokens: colours, two looks (`Kontra` and `Original`),
//! typography, spacing, radii, and motion.
//!
//! One base type size (`TEXT`) sets the entire scale; every space, corner,
//! hairline and control size derives from it so resizing reflows cleanly.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, PoisonError, RwLock};

use morf::motion::Ease;
use morf::prelude::*;
use morf::raw::*;
use morf::theme::{AccentScope, ColorTokens, Plane, ThemeSpec, derive as derive_theme};

// ---------------------------------------------------------------------------
// Type tokens
// ---------------------------------------------------------------------------

pub const TEXT: f32 = 12.0;
pub const SMALL: f32 = TEXT - 1.0;
pub const MICRO: f32 = TEXT - 2.0;
pub const HEADING: f32 = TEXT + 2.0;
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

/// Loads the bundled studio heading face (Google Sans Flex Head) at [`HEADING`].
#[must_use]
pub fn head_font() -> Option<Font> {
    HEAD_FONT.clone()
}

/// Loads the bundled studio brand face (Google Sans Flex Brand) at [`TEXT`].
#[must_use]
pub fn brand_font() -> Option<Font> {
    BRAND_FONT.clone()
}

/// Loads the bundled studio tabular monospace face (Geist Mono) at [`TEXT`].
#[must_use]
pub fn mono_font() -> Option<Font> {
    MONO_FONT.clone()
}

/// Loads the bundled Noto Sans fallback face for non-Latin sample and library filenames.
#[must_use]
pub fn fallback_font() -> Option<Font> {
    FALLBACK_FONT.clone()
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

// Edit-tab control & readout column widths.
/// Minimum width of a studio rotary knob cell (label + knob + readout).
pub const EDITOR_KNOB_CELL_MIN_W: f32 = 68.0;
/// Compact percentage readout width in modulation rows.
pub const EDITOR_PCT_READOUT_W: f32 = 42.0;
/// Compact note-range label width (`Lo C3` / `Hi C5`).
pub const EDITOR_NOTE_LABEL_W: f32 = 44.0;
/// Root-note label width (`Root C3`).
pub const EDITOR_ROOT_LABEL_W: f32 = 54.0;
/// LFO waveform picker width.
pub const EDITOR_WAVE_PICKER_W: f32 = 92.0;
/// Output bus picker width.
pub const EDITOR_BUS_PICKER_W: f32 = 110.0;
/// Modulation target picker width.
pub const EDITOR_MOD_TARGET_W: f32 = 112.0;
/// Modulation source picker width.
pub const EDITOR_MOD_SOURCE_W: f32 = 118.0;
/// FX slot effect-type picker width.
pub const EDITOR_FX_PICKER_W: f32 = 148.0;
/// Compact Studio One-style Small FX UI drawer width inside the docked mixer.
pub const MIXER_FX_PANEL_W: f32 = TEXT * 20.0;
/// Compact rotary knob cell width inside the Small FX UI.
pub const MIXER_FX_KNOB_CELL_W: f32 = TEXT * 4.5;
/// Compact rotary knob diameter inside the Small FX UI.
pub const MIXER_FX_KNOB_SIZE: f32 = TEXT * 2.25;

// Ultra-thin stepped mixer console tokens (all derived from TEXT/CONTROL/spacing).
/// Parent instrument strip width (narrow).
pub const MIXER_PARENT_W: f32 = 60.0;
/// Child sub-mixer strip width (narrow, stepped slimmer than parent).
pub const MIXER_CHILD_W: f32 = 52.0;
/// Rack console channel (`Ch 1`..`Ch 16`) width (narrow).
pub const MIXER_CONSOLE_W: f32 = 60.0;
/// Master strip width (narrow; vertical name + dB tick rail + meter).
pub const MIXER_MASTER_W: f32 = 76.0;
/// Extra width added to every strip in Wide mode.
pub const MIXER_WIDE_EXTRA: f32 = TEXT * 1.5;
/// Compact top strip cap (parent chevron + count, console remove, master tag).
pub const MIXER_HEADER_H: f32 = 16.0;
/// Physical height step-down for child strips beneath their parent's top edge.
pub const MIXER_CHILD_STEP: f32 = MIXER_HEADER_H;
/// Maximum visible FX/send slot rows before collapsing into `+N` overflow.
pub const MIXER_FX_MAX_ROWS: usize = 4;
/// Height of one compact square FX/send slot row.
pub const MIXER_FX_SLOT_H: f32 = TEXT + TIGHT;
/// Compact flat square bipolar pan bar height.
pub const MIXER_PAN_H: f32 = TEXT;
/// Combined default height for FX bay + calibrated meter (`fx_h + fader_h`).
/// Kept constant at the default dock height so adding FX rows (1..=4) dynamically
/// shrinks the meters instead of jumping the dock.
pub const MIXER_CONTENT_DEFAULT_H: f32 = TEXT * 11.0;
/// Minimum calibrated meter/fader height when dragged compact.
pub const MIXER_METER_MIN_H: f32 = TEXT * 4.0 + TIGHT;
/// Narrow child meter well width (same outer width for Mono and Stereo).
pub const MIXER_METER_W_CHILD: f32 = TEXT * 2.5 + TIGHT;
/// Narrow parent/console/master meter well width.
pub const MIXER_METER_W_STRIP: f32 = TEXT * 3.0 + NOTCH;
/// Vertical bottom-to-top channel name rail width.
pub const MIXER_VLABEL_W: f32 = TEXT + NOTCH;
/// Master calibrated dB tick label column width (`0`, `-12`, `-24`, `-48`).
pub const MIXER_DB_SCALE_W: f32 = TEXT + SPACE - NOTCH;
/// Height of the `S | M` row.
pub const MIXER_SM_H: f32 = TEXT + TIGHT;
/// Height of the bottom output route / mode chip row.
pub const MIXER_ROUTE_H: f32 = TEXT + TIGHT;
/// Width of the inline send label beside a compact horizontal send bar.
pub const MIXER_SEND_LABEL_W: f32 = TEXT * 2.0;
/// Width of the inline square Mono/Stereo mode toggle button.
pub const MIXER_MODE_BTN_W: f32 = 12.0;
/// Width of the inline square FX overflow `+` / `+N` trigger button.
pub const MIXER_OVERFLOW_BTN_W: f32 = TEXT * 1.5;
/// Width of the hoisted FX/send overflow popover.
pub const MIXER_OVERFLOW_POPUP_W: f32 = TEXT * 15.0;
/// Square LED pip side inside an insert slot.
pub const MIXER_LED_SIZE: f32 = 4.0;
/// Square LED slot container width inside an insert slot.
pub const MIXER_LED_BOX_W: f32 = MIXER_LED_SIZE + NOTCH;
/// Square menu chevron button width inside an insert slot.
pub const MIXER_FX_CHEV_W: f32 = SPACE;
/// Height of vertical dividers inside the mixer toolbar.
pub const MIXER_TOOLBAR_RULE_H: f32 = CONTROL * 0.55;
/// Minimum vertical room kept for the rack/report work area above the dock.
pub const MIXER_WORK_MIN: f32 = CONTROL * 7.0;
/// Maximum scrollable height for the floating Small FX UI knob grid.
pub const MIXER_FX_POPUP_MAX_KNOBS_H: f32 = CONTROL * 8.5;
/// Live drag dB readout badge padding (horizontal).
pub const MIXER_LIVE_DB_PAD_X: f32 = TIGHT;
/// Live drag dB readout badge padding (vertical).
pub const MIXER_LIVE_DB_PAD_Y: f32 = NOTCH;
/// Vertical slot gap inside the compact FX bay.
pub const MIXER_FX_GAP: f32 = HAIR;
/// Fixed vertical dock chrome excluding FX bay height and meter height:
/// toolbar (`CONTROL`) + rule (`HAIR`) + dock pad (`2*TIGHT`) + strip pad
/// (`2*NOTCH`) + header cap + pan bar + S|M + route + internal `NOTCH` gaps.
pub const MIXER_CHROME_BASE: f32 = CONTROL
    + HAIR
    + TIGHT * 2.0
    + NOTCH * 2.0
    + MIXER_HEADER_H
    + MIXER_PAN_H
    + MIXER_SM_H
    + MIXER_ROUTE_H
    + NOTCH * 5.0;
/// Minimum horizontal inner width of a docked strip container when reading font/ticks.
pub const MIXER_EMPTY_FX_PAD_X: f32 = SPACE;
pub const MIXER_EMPTY_FX_PAD_Y: f32 = SPACE * 1.5;
/// Compact width for Master dB scale label rows.
pub const MIXER_DB_TICK_H: f32 = MICRO;

/// Padding on all four edges `(top, right, bottom, left)`.
#[must_use]
pub const fn edges(top: f32, right: f32, bottom: f32, left: f32) -> Padding {
    Padding::trbl(top, right, bottom, left)
}

pub const RADIUS_NONE: f32 = 0.0;
const RADIUS_NOTCH: f32 = NOTCH;

/// Advances a named motion tween using KONTRA's standard easing.
#[must_use]
pub fn tween(ui: &mut Ui, id: impl Into<Id>, target: f32, duration_s: f32) -> f32 {
    ui.tween_ease(id, target, duration_s, Ease::OutCubic)
}

// ---------------------------------------------------------------------------
// Colour tokens & Two Looks (KONTRA and Original)
// ---------------------------------------------------------------------------

/// KONTRA's two look modes: KONTRA's own tokenised graphite look and the
/// Original neutral studio look used around library instrument faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LookSet {
    #[default]
    Kontra,
    Original,
}

/// The editable colour tokens. Every grey derives from `ground`; MORF's
/// surface roles and KONTRA's component palettes follow from these.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub ground: Color,
    /// Focus and the current view.
    pub accent: Color,
    /// Secondary text and glyphs.
    pub secondary: Color,
    pub warning: Color,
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

impl Look {
    /// The default KONTRA look: neutral graphite greys.
    pub const GRAPHITE: Self = Self {
        ground: Color::oklch(0.22, 0.0, 0.0),
        accent: Color::oklch(0.86, 0.0, 0.0),
        secondary: Color::oklch(0.72, 0.0, 0.0),
        warning: Color::oklch(0.75, 0.15, 105.0),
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
        let hue = if self.accent.0.c > 0.005 {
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
        ThemeSpec::new(self.ground, self.accent)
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
            if let Some(c) = parse_hex(v) {
                look.set(k, c);
            }
        }
        look
    }
}

/// Complete resolved semantic token palette for a [`LookSet`].
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub look: LookSet,
    pub ground: Color,
    pub surface: Color,
    pub raised: Color,
    pub well: Color,
    pub ink: Color,
    pub secondary: Color,
    pub muted: Color,
    pub accent: Color,
    pub warning: Color,
    pub danger: Color,
    pub ok: Color,
    pub hairline: Color,
    pub border: Color,
    pub hover: Color,
    pub active: Color,
    pub scrim: Color,
    pub radius: f32,
    pub meter_ramp: [(f32, Color); 4],
    pub key_white: Color,
    pub key_white_unplayed: Color,
    pub key_black: Color,
    pub key_black_unplayed: Color,
    pub key_label: Color,
    pub key_held: Color,
    pub code_error_bg: Color,
    pub star: Color,
    pub hit: Color,
    pub card_scrim: Color,
    pub card_pill: Color,
}

/// Calibrates structural seams down to a gentle, calm OKLCH tonal step on both
/// dark and light looks so dividers never read as harsh bright wireframes.
fn calm_hairlines(mut d: ColorTokens) -> ColorTokens {
    d.hairline = d.plane(Plane::Page).mix(d.ink, 0.08);
    d.edge = d.plane(Plane::Panel).mix(d.ink, 0.09);
    d
}

/// Resolves the canonical [`ColorTokens`] derived from `set`'s [`ThemeSpec`].
#[must_use]
pub fn derived_tokens(set: LookSet) -> ColorTokens {
    match set {
        LookSet::Original => *ORIGINAL_TOKENS,
        LookSet::Kontra => {
            let gen_before = LOOK_GEN.load(Ordering::Acquire);
            if let Some(hit) = DERIVED_CACHE.with(|cache| {
                cache
                    .borrow()
                    .filter(|(g, _)| *g == gen_before)
                    .map(|(_, tok)| tok)
            }) {
                return hit;
            }
            let tok = calm_hairlines(derive_theme(&look().spec()));
            if LOOK_GEN.load(Ordering::Acquire) == gen_before {
                DERIVED_CACHE.with(|cache| {
                    *cache.borrow_mut() = Some((gen_before, tok));
                });
            }
            tok
        }
    }
}

/// Resolves the semantic palette for `set` via the unified
/// `ThemeSpec -> derive -> ColorTokens` pipeline (preserving user overrides on
/// `secondary` and `warning`).
#[must_use]
pub fn palette(set: LookSet) -> Palette {
    let base = match set {
        LookSet::Kontra => look(),
        LookSet::Original => Look::ORIGINAL,
    };
    let d = derived_tokens(set);
    Palette {
        look: set,
        ground: d.plane(Plane::Page),
        surface: d.plane(Plane::Panel),
        raised: d.plane(Plane::Raised),
        well: d.plane(Plane::Well),
        ink: d.ink,
        secondary: base.secondary,
        muted: d.dim,
        accent: base.accent,
        warning: base.warning,
        danger: d.accent(AccentScope::Danger).text,
        ok: d.accent(AccentScope::Positive).text,
        hairline: d.hairline,
        border: d.edge,
        hover: d.ink.with_alpha(srgb_alpha_to_linear(0.06, 0.906, true)),
        active: d.ink.with_alpha(srgb_alpha_to_linear(0.12, 0.906, true)),
        scrim: Color::from_rgba8(0, 0, 0, 205),
        radius: match set {
            LookSet::Kontra => RADIUS_NONE,
            LookSet::Original => RADIUS_NOTCH,
        },
        meter_ramp: [
            (0.0, d.accent(AccentScope::Danger).fill),
            (0.14, d.accent(AccentScope::Warn).fill),
            (0.45, d.accent(AccentScope::Positive).fill),
            (1.0, Color::oklch(0.54, 0.12, 145.0)),
        ],
        key_white: Color::oklch(0.64, 0.0, 0.0),
        key_white_unplayed: Color::oklch(0.40, 0.0, 0.0),
        key_black: Color::oklch(0.20, 0.0, 0.0),
        key_black_unplayed: Color::oklch(0.12, 0.0, 0.0),
        key_label: Color::oklch(0.35, 0.0, 0.0),
        key_held: base.accent,
        code_error_bg: Color::oklch(0.32, 0.09, 25.0),
        star: Color::oklch(0.80, 0.14, 80.0),
        hit: Color::oklch(0.80, 0.13, 235.0),
        card_scrim: Color::from_rgba8(15, 15, 20, 195),
        card_pill: Color::from_rgba8(20, 20, 26, 210),
    }
}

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

/// Converts a single sRGB channel (`0..=1`) to linear light.
#[inline]
fn srgb_to_lin(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts a single linear-light channel (`0..=1`) to sRGB.
#[inline]
fn lin_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Calibrates a sRGB-authored overlay alpha (`0..=1`) for linear-light compositing.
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
pub fn linear_alpha(c: Color, alpha_srgb: f32) -> f32 {
    let lin = c.to_linear_rgba();
    let lum = (0.2126 * lin.r + 0.7152 * lin.g + 0.0722 * lin.b).clamp(0.0, 1.0);
    srgb_alpha_to_linear(alpha_srgb, lin_to_srgb(lum), c.0.l >= 0.45)
}

/// `c` with its alpha scaled by sRGB-calibrated `alpha` (0..1), as a [`Fill`].
#[must_use]
pub fn fade_color(c: Color, alpha: f32) -> Fill {
    let a_lin = linear_alpha(c, alpha);
    Fill::from(c.with_alpha((c.0.a * a_lin).clamp(0.0, 1.0)))
}

/// Fades a semantic ink/surface tone using KONTRA's active palette.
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

/// `#rrggbb` (the `#` optional) as a colour.
#[must_use]
pub fn parse_hex(s: &str) -> Option<Color> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(s.get(i..i + 2)?, 16).ok();
    Some(Color::from_rgba8(byte(0)?, byte(2)?, byte(4)?, 255))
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

static LOOK: RwLock<Look> = RwLock::new(Look::GRAPHITE);
static LOOK_GEN: AtomicU64 = AtomicU64::new(0);
static ORIGINAL_TOKENS: LazyLock<ColorTokens> =
    LazyLock::new(|| calm_hairlines(derive_theme(&Look::ORIGINAL.spec())));

thread_local! {
    static DERIVED_CACHE: RefCell<Option<(u64, ColorTokens)>> = const { RefCell::new(None) };
    static KIT_CACHE: RefCell<Option<(u64, morf_kit::Tokens)>> = const { RefCell::new(None) };
}

/// The colours in use.
#[must_use]
pub fn look() -> Look {
    *LOOK.read().unwrap_or_else(PoisonError::into_inner)
}

/// Uses `look` everywhere from the next frame on.
pub fn set_look(look: Look) {
    *LOOK.write().unwrap_or_else(PoisonError::into_inner) = look;
    LOOK_GEN.fetch_add(1, Ordering::Release);
}

/// Pushes the active [`ThemeSpec`]-derived [`ColorTokens`] into `ui`'s
/// emit-time 5-plane resolver.
pub fn sync(ui: &mut Ui) {
    ui.set_color_tokens(&derived_tokens(LookSet::Kontra));
}

/// Gives `ui` KONTRA's typeface, and its fallback for non-Latin names, once.
pub fn use_fonts(ui: &mut Ui) {
    if std::mem::replace(ui.local::<bool>("kontra.fonts"), true) {
        return;
    }
    if let Some(font) = default_font() {
        ui.set_default_font(font);
    }
    if let Some(fb) = fallback_font() {
        ui.fallback_font(fb);
    }
}

/// Creates a MORF 2 [`Ui`] configured with KONTRA's derived 5-plane
/// [`ColorTokens`], studio UI font (Google Sans Flex Body), and Noto Sans
/// fallback for non-Latin library and sample names.
#[must_use]
pub fn ui() -> Ui {
    let mut ui = Ui::new(morf::Look::HighContrast);
    use_fonts(&mut ui);
    sync(&mut ui);
    ui
}

/// A colour picked in OKLCH (lightness 0..1, chroma, hue in degrees), as
/// the colour editor sets it.
#[must_use]
pub fn oklch(l: f32, c: f32, h: f32) -> Color {
    Color::oklch(l, c, h)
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
    Fill::from(look().secondary)
}

/// Ground canvas fill.
#[must_use]
pub fn ground() -> Fill {
    Fill::from(palette(LookSet::Kontra).ground)
}

/// Elevated panel/chrome fill (`lift(1)`).
#[must_use]
pub fn surface() -> Fill {
    Fill::from(palette(LookSet::Kontra).surface)
}

/// Raised surface fill (`lift(2)`).
#[must_use]
pub fn raised() -> Fill {
    Fill::from(palette(LookSet::Kontra).raised)
}

/// Recessed field/well fill.
#[must_use]
pub fn well() -> Fill {
    Fill::from(palette(LookSet::Kontra).well)
}

/// Primary ink fill.
#[must_use]
pub fn ink() -> Fill {
    Fill::from(palette(LookSet::Kontra).ink)
}

/// Danger fill.
#[must_use]
pub fn danger() -> Fill {
    Fill::from(palette(LookSet::Kontra).danger)
}

/// Success/OK fill.
#[must_use]
pub fn ok() -> Fill {
    Fill::from(palette(LookSet::Kontra).ok)
}

/// Resolves any [`Fill`] against KONTRA's active palette.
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

/// Hairline separator / border fill.
#[must_use]
pub fn hairline() -> Fill {
    Fill::from(palette(LookSet::Kontra).hairline)
}

/// Surface `steps` above ground.
#[must_use]
pub fn lift(steps: i32) -> Fill {
    let g = palette(LookSet::Kontra).ground;
    let l = (g.0.l + steps as f32 * 0.035).clamp(0.05, 0.98);
    Fill::from(Color::oklch(l, g.0.c, g.0.h))
}

/// Part `slot`'s colour: hues a golden angle apart, skipping amber so
/// warnings stay unmistakable.
#[must_use]
pub fn part_color(slot: usize) -> Color {
    Color::oklch(0.7, 0.1, part_hue(slot))
}

fn patch_tinted(slot: usize, dl_dark: f32, dl_light: f32, chroma: f32) -> Fill {
    let g = palette(LookSet::Kontra).ground.0.l;
    let l = if g < 0.5 {
        (g + dl_dark).clamp(0.05, 0.96)
    } else {
        (g + dl_light).clamp(0.05, 0.96)
    };
    Fill::from(Color::oklch(l, chroma.min(0.025), part_hue(slot)))
}

/// Subtle low-chroma patch-tinted background for a parent instrument strip.
#[must_use]
pub fn patch_parent_bg(slot: usize) -> Fill {
    patch_tinted(slot, 0.055, -0.050, 0.018)
}

/// One tonal step darker low-chroma tint for child sub-mixer strips under patch `slot`.
#[must_use]
pub fn patch_child_bg(slot: usize) -> Fill {
    patch_tinted(slot, 0.028, -0.026, 0.015)
}

/// Deeper low-chroma tint for Aux return strips under patch `slot`.
#[must_use]
pub fn patch_aux_bg(slot: usize) -> Fill {
    patch_tinted(slot, 0.016, -0.018, 0.012)
}

/// Recessed slot well background tinted softly to patch `slot`.
#[must_use]
pub fn patch_slot_bg(slot: usize) -> Fill {
    patch_tinted(slot, -0.008, -0.070, 0.013)
}

/// Soft active/hover slot background tinted to patch `slot`.
#[must_use]
pub fn patch_slot_active_bg(slot: usize) -> Fill {
    patch_tinted(slot, 0.095, -0.095, 0.024)
}

/// Subtle control surface background (S/M/route) tinted to patch `slot`.
#[must_use]
pub fn patch_ctrl_bg(slot: usize) -> Fill {
    patch_tinted(slot, 0.044, -0.040, 0.016)
}

/// Subtle hairline border tint for active/focused patch controls.
#[must_use]
pub fn patch_edge(slot: usize) -> Fill {
    patch_tinted(slot, 0.16, -0.18, 0.025)
}

/// Distinct hue tint for an FX/strip dock floor, one step deeper than `surface()`.
#[must_use]
pub fn mixer_floor() -> Fill {
    let g = palette(LookSet::Kontra).ground;
    let dl = if g.0.l < 0.5 { -0.015 } else { -0.02 };
    Fill::from(Color::oklch((g.0.l + dl).clamp(0.04, 0.96), g.0.c, g.0.h))
}

fn part_hue(slot: usize) -> f32 {
    const AMBER: (f64, f64) = (40.0, 105.0);
    let arc = 360.0 - (AMBER.1 - AMBER.0);
    let t = (145.0 + slot as f64 * 137.507_764) % arc;
    ((AMBER.1 + t) % 360.0) as f32
}

/// Category accent colour for a mixer FX module (Studio One-style visual coding:
/// EQ/Filter cyan, Dynamics amber, Time/Reverb violet, Modulation teal, Drive coral, Utility slate).
#[must_use]
pub fn fx_category_color(name: &str) -> Color {
    match name {
        "EQ" | "Console EQ" | "Filter" | "Cascade Filter" | "Clocked Filter" | "Formant"
        | "Wah" | "Auto-Wah" | "Spectral Morph" => Color::oklch(0.70, 0.13, 215.0),
        "Compressor" | "Limiter" | "Multiband Comp" | "Gate" | "Gater" | "Transient"
        | "Channel Strip" => Color::oklch(0.72, 0.14, 70.0),
        "Reverb" | "Combo Reverb" | "Convolution" | "Delay" | "Dual Delay" | "Pitch Delay"
        | "Reverse Grain" | "Pitch Stretch" => Color::oklch(0.68, 0.14, 290.0),
        "Chorus" | "Flanger" | "Phaser" | "Rotary" | "Tremolo" | "Vibrato" | "Detune"
        | "Ring Mod" => Color::oklch(0.70, 0.13, 165.0),
        "Shaper" | "Saturator" | "Clipper" | "Overdrive" | "Lo-Fi" | "Amp" | "High-Gain Amp"
        | "Cabinet" | "EP Preamp" | "Fuzz" | "Big Fuzz" | "Chainsaw" => {
            Color::oklch(0.66, 0.17, 28.0)
        }
        _ => Color::oklch(0.66, 0.06, 235.0),
    }
}

/// Soft category-tinted border fill for the Studio One-style Small FX UI faceplate.
#[must_use]
pub fn fx_category_border(name: &str) -> Fill {
    Fill::from(fx_category_color(name).with_alpha(0.45))
}

/// Distinct console channel colour (`Ch 1`..`Ch 16`): cool studio bus palette
/// separated visually from warm instrument part strips.
#[must_use]
pub fn channel_color(index: usize) -> Color {
    const HUES: [f32; 8] = [205.0, 185.0, 225.0, 165.0, 245.0, 195.0, 265.0, 150.0];
    let hue = HUES.get(index % HUES.len()).copied().unwrap_or(205.0);
    Color::oklch(0.66, 0.11, hue)
}

/// The kit's tokens in KONTRA's live look: flat `Family::Graphite` chrome,
/// Graphite palette, body face and control sizes.
#[must_use]
pub fn kit() -> morf_kit::Tokens {
    let gen_before = LOOK_GEN.load(Ordering::Acquire);
    if let Some(hit) = KIT_CACHE.with(|cache| {
        let borrow = cache.borrow();
        borrow
            .as_ref()
            .filter(|(g, _)| *g == gen_before)
            .map(|(_, t)| t.clone())
    }) {
        return hit;
    }
    let d = derived_tokens(LookSet::Kontra);
    let p = palette(LookSet::Kontra);
    let mut t = morf_kit::Tokens::for_family(morf_kit::Family::Graphite);
    t.color = morf_kit::Palette::from_color_tokens(&d, AccentScope::Primary);
    t.color.dim = p.secondary;
    t.color.accent = p.accent;
    t.color.on_accent = on_color(p.accent);
    t.color.warning = p.warning;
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
    t.fonts.body = default_font();
    t.fonts.head = head_font();
    t.fonts.brand = brand_font();
    t.fonts.mono = mono_font();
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
    if LOOK_GEN.load(Ordering::Acquire) == gen_before {
        KIT_CACHE.with(|cache| {
            *cache.borrow_mut() = Some((gen_before, t.clone()));
        });
    }
    t
}

/// Kit tokens with `Tone::Ink` overridden to `ink_color` (for vector `art` and colour bars).
#[must_use]
pub fn kit_with_ink(ink_color: Color) -> morf_kit::Tokens {
    let mut t = kit();
    t.color.ink = ink_color;
    t
}

/// Kit tokens with tight `TIGHT` (4 px) peer spacing for compact kit containers.
#[must_use]
pub fn kit_tight() -> morf_kit::Tokens {
    let mut t = kit();
    t.space = morf_kit::Space::on(TIGHT);
    t
}

/// Kit tokens with hairline `HAIR` (1 px) peer spacing for dense strips and rows.
#[must_use]
pub fn kit_hair() -> morf_kit::Tokens {
    let mut t = kit();
    t.space = morf_kit::Space::on(HAIR);
    t
}

/// Kit tokens with semi-transparent modal scrim canvas for overlay backdrops.
#[must_use]
pub fn kit_scrim() -> morf_kit::Tokens {
    let mut t = kit();
    let g = palette(LookSet::Kontra).ground;
    t.color.canvas = g.with_alpha(linear_alpha(g, 0.6));
    t
}

#[inline]
fn color_stop(offset: f32, c: Color) -> ColorStop {
    ColorStop {
        offset,
        rgba: c.to_linear_rgba().to_array(),
    }
}

/// Smooth 135° dark moody fallback gradient token for a library card without artwork.
#[must_use]
pub fn card_fallback_gradient(name: &str) -> Gradient {
    let hue = name
        .bytes()
        .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let [r, g, b] = [0u32, 8, 16].map(|s| 0.14 + 0.16 * ((hue >> s) & 0xff) as f32 / 255.0);
    Gradient::box_linear(
        135.0,
        [
            color_stop(0.0, srgb(r, g, b)),
            color_stop(1.0, srgb(r * 0.45, g * 0.45, b * 0.45)),
        ],
    )
}

/// Smooth 180° vertical dark scrim gradient token rising from a library card's foot.
#[must_use]
pub fn card_scrim_gradient(foot: f32) -> Gradient {
    let black = Color::from_rgba8(0, 0, 0, 255);
    Gradient::box_linear(
        180.0,
        [
            color_stop(0.0, Color::from_rgba8(0, 0, 0, 0)),
            color_stop(
                0.45,
                black.with_alpha(srgb_alpha_to_linear(foot * 0.35, 0.0, false)),
            ),
            color_stop(
                1.0,
                black.with_alpha(srgb_alpha_to_linear(foot, 0.0, false)),
            ),
        ],
    )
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

/// Kit tokens for transparent/surface-matched inline drag-values (`nudge`).
#[must_use]
pub fn kit_for_nudge() -> morf_kit::Tokens {
    let mut t = kit();
    t.chrome.field.fill = morf_kit::Tone::Surface;
    t.chrome.field.hover_fill = morf_kit::Tone::Raised;
    t
}

/// Neutral contrast ink for badges/pills on coloured backgrounds.
#[must_use]
pub fn on_color(bg: Color) -> Color {
    if bg.0.l > 0.62 {
        Color::oklch(0.14, 0.0, 0.0)
    } else {
        Color::oklch(0.95, 0.0, 0.0)
    }
}

/// Held black-key face colour.
#[must_use]
pub fn key_black_held() -> Color {
    Color::oklch(0.60, 0.0, 0.0)
}

/// Tints an articulation/part colour for a white or black key on the keybed.
#[must_use]
pub fn key_tint_color(c: Color, black: bool, is_switch: bool) -> Color {
    match (black, is_switch) {
        (false, true) => Color::oklch(0.90, c.0.c * 0.5, c.0.h),
        (false, false) => Color::oklch(0.68, c.0.c * 0.25, c.0.h),
        (true, true) => Color::oklch(0.32, c.0.c * 0.7, c.0.h),
        (true, false) => Color::oklch(0.22, c.0.c * 0.25, c.0.h),
    }
}

/// Light key label ink for dark-tinted white keys.
#[must_use]
pub fn key_label_light() -> Color {
    Color::oklch(0.88, 0.0, 0.0)
}

/// Crisp dark border ink for black piano keys.
#[must_use]
pub fn key_black_border() -> Color {
    Color::from_rgba8(0, 0, 0, 210)
}

/// Kontakt-style key tinting over ivory white or ebony black keys.
#[must_use]
pub fn tint_key(c: Color, black: bool) -> Color {
    let l = c.0.l;
    let ch = c.0.c;
    let h = c.0.h;
    let alpha = c.0.a.clamp(0.0, 1.0);
    // Achromatic colours: preserve intentional KSP `$KEY_COLOR_BLACK` inversions
    // (`0x2D2D2D` on white, `0xC6C6C6` on black) and neutral white/black overrides.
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
        // Dark shaded ebony tint: smoothly maps both bright raw tints
        // (Toontrack `#4E9AF1`, UVI `setKeyColour`) and already-dark KSP
        // black-key colours into [0.26, 0.40] without double-darkening.
        let black_l = (0.26 + l.clamp(0.0, 1.0) * 0.14).clamp(0.26, 0.40);
        let black_c = ch.min(0.10) * alpha;
        Color::oklch(black_l, black_c, h)
    } else {
        // Pastel tint over ivory white: Kontakt 8's measured white-key palette
        // sits in L ∈ [0.73, 0.86], C ≤ 0.11.
        let white_l = (0.76 + (l - 0.5).clamp(0.0, 0.5) * 0.20).clamp(0.76, 0.86);
        let white_c = ch.min(0.10) * alpha;
        Color::oklch(white_l, white_c, h)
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
    fn tokens_round_trip_through_hex() {
        for (name, l) in Look::PRESETS {
            let back = Look::from_tokens(&l.tokens());
            for (k, _) in TOKENS {
                let a = l.get(k);
                let b = back.get(k);
                assert_eq!(a.map(hex), b.map(hex), "{name} {k}");
            }
        }
        assert_eq!(parse_hex("#ff8000").map(hex).as_deref(), Some("#ff8000"));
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
    fn default_font_is_cached_with_stable_face_and_fast() {
        let first = default_font().expect("bundled Google Sans Flex Body must parse");
        let first_face = first.face.as_ref().expect("default_font must carry a face");
        let head = head_font().expect("bundled Google Sans Flex Head must parse");
        let brand = brand_font().expect("bundled Google Sans Flex Brand must parse");
        let mono = mono_font().expect("bundled Geist Mono must parse");
        let fb = fallback_font().expect("bundled Noto Sans fallback must parse");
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

        // kit() must reuse the cached studio font faces and keep body/mono distinct.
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
}
