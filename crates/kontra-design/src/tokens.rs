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

// ---------------------------------------------------------------------------
// Type tokens
// ---------------------------------------------------------------------------

/// Body text size in logical pixels. Every spacing and control token derives
/// from this scale.
pub const TEXT: f32 = 12.0;
/// Captions, readouts, and section titles.
pub const SMALL: f32 = TEXT - 1.0;
/// Compact labels (e.g. keybed octave tags, dense slot badges).
pub const MICRO: f32 = TEXT - 2.0;
/// Panel and sheet headings.
pub const HEADING: f32 = TEXT + 2.0;
/// Primary titles.
pub const TITLE: f32 = TEXT * 5.0 / 3.0;

pub const WEIGHT_REGULAR: f32 = 400.0;
pub const WEIGHT_MEDIUM: f32 = 500.0;
pub const WEIGHT_SEMIBOLD: f32 = 600.0;
pub const WEIGHT_BOLD: f32 = 700.0;

/// The bundled typeface every KONTRA view draws text with.
pub const NOTO_SANS: &[u8] = include_bytes!("../../../assets/NotoSans.ttf");

static DEFAULT_FONT: LazyLock<Option<Font>> = LazyLock::new(|| {
    Font::from_bytes("Noto Sans", NOTO_SANS)
        .ok()
        .map(|f| f.with_size(TEXT))
});

/// Loads the bundled default `morf::Font`, at the body size [`TEXT`].
#[must_use]
pub fn default_font() -> Option<Font> {
    DEFAULT_FONT.clone()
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

/// Padding on all four edges `(top, right, bottom, left)`.
#[must_use]
pub const fn edges(top: f32, right: f32, bottom: f32, left: f32) -> Padding {
    Padding::trbl(top, right, bottom, left)
}

// ---------------------------------------------------------------------------
// Radii tokens
// ---------------------------------------------------------------------------

/// Crisp square chrome (KONTRA's graphite look).
pub const RADIUS_NONE: f32 = 0.0;
/// Subtle badge / indicator corner.
pub const RADIUS_NOTCH: f32 = NOTCH;
/// Soft container corner.
pub const RADIUS_SMALL: f32 = TIGHT;
/// Control corner (Original look / pill-like chips).
pub const RADIUS_CONTROL: f32 = TIGHT;
/// Fully rounded pill.
pub const RADIUS_PILL: f32 = CONTROL;

// ---------------------------------------------------------------------------
// Motion tokens
// ---------------------------------------------------------------------------

/// Fast micro-interaction transition (120 ms).
pub const MOTION_FAST: f32 = 0.12;
/// Standard panel / sidebar reveal (180 ms).
pub const MOTION_DEFAULT: f32 = 0.18;
/// Modal / sheet entrance (280 ms).
pub const MOTION_SLOW: f32 = 0.28;
/// Standard deceleration curve.
pub const EASE_STANDARD: Ease = Ease::OutCubic;
/// Emphasized curve for panels.
pub const EASE_EMPHASIZED: Ease = Ease::OutQuad;

/// Advances a named motion tween using KONTRA's standard easing.
#[must_use]
pub fn tween(ui: &mut Ui, id: impl Into<Id>, target: f32, duration_s: f32) -> f32 {
    ui.tween_ease(id, target, duration_s, EASE_STANDARD)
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

/// Resolves the semantic palette for `set` (incorporating the active user
/// [`look`] for [`LookSet::Kontra`]).
#[must_use]
pub fn palette(set: LookSet) -> Palette {
    let base = match set {
        LookSet::Kontra => look(),
        LookSet::Original => Look::ORIGINAL,
    };
    let l = base.ground.0.l;
    let c = base.ground.0.c;
    let h = base.ground.0.h;
    const STEP: f32 = 0.035;
    Palette {
        look: set,
        ground: base.ground,
        surface: Color::oklch((l + STEP).min(0.95), c, h),
        raised: Color::oklch((l + STEP * 2.0).min(0.98), c, h),
        well: Color::oklch((l - STEP).max(0.05), c, h),
        ink: Color::oklch(0.93, 0.0, 0.0),
        secondary: base.secondary,
        muted: Color::oklch(0.55, c, h),
        accent: base.accent,
        warning: base.warning,
        danger: Color::oklch(0.62, 0.2, 25.0),
        ok: Color::oklch(0.72, 0.14, 145.0),
        hairline: Color::oklch(0.93, 0.0, 0.0).with_alpha(srgb_alpha_to_linear_light(0.08, 0.906)),
        border: Color::oklch(0.93, 0.0, 0.0).with_alpha(srgb_alpha_to_linear_light(0.14, 0.906)),
        hover: Color::oklch(0.93, 0.0, 0.0).with_alpha(srgb_alpha_to_linear_light(0.06, 0.906)),
        active: Color::oklch(0.93, 0.0, 0.0).with_alpha(srgb_alpha_to_linear_light(0.12, 0.906)),
        scrim: Color::from_rgba8(0, 0, 0, 205),
        radius: match set {
            LookSet::Kontra => RADIUS_NONE,
            LookSet::Original => RADIUS_NOTCH,
        },
        meter_ramp: [
            (0.0, Color::oklch(0.62, 0.22, 25.0)),
            (0.14, Color::oklch(0.78, 0.16, 95.0)),
            (0.45, Color::oklch(0.74, 0.15, 145.0)),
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

/// Muted cover placeholder fill derived from a library's name hash.
#[must_use]
pub fn card_tint(seed: u64) -> Color {
    let hue = (seed % 360) as f32;
    Color::oklch(0.32, 0.06, hue)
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

/// Calibrates a MORF-1 sRGB-blended alpha for a light foreground over dark
/// studio surfaces so linear-light compositing produces the exact same sRGB
/// pixel brightness (`#2c2c2c` hairlines, `#3c3c3c`/`#2e2e2e` chips, etc.).
#[inline]
fn srgb_alpha_to_linear_light(a_srgb: f32, fg_srgb: f32) -> f32 {
    let a = a_srgb.clamp(0.0, 1.0);
    if a <= 0.0 {
        return 0.0;
    }
    if a >= 1.0 {
        return 1.0;
    }
    const BG_SRGB: f32 = 0.115;
    let bg_lin = srgb_to_lin(BG_SRGB);
    let fg_lin = srgb_to_lin(fg_srgb.max(BG_SRGB + 0.05));
    let target_srgb = a * fg_srgb + (1.0 - a) * BG_SRGB;
    let target_lin = srgb_to_lin(target_srgb);
    ((target_lin - bg_lin) / (fg_lin - bg_lin).max(1e-4)).clamp(0.0, 1.0)
}

/// Calibrates a MORF-1 sRGB-blended alpha for a dark foreground (scrim, meter
/// cover, banner wash) over brighter content so linear-light compositing
/// produces the exact same sRGB darkening.
#[inline]
fn srgb_alpha_to_linear_dark(a_srgb: f32, fg_srgb: f32) -> f32 {
    let a = a_srgb.clamp(0.0, 1.0);
    if a <= 0.0 {
        return 0.0;
    }
    if a >= 1.0 {
        return 1.0;
    }
    const BG_SRGB: f32 = 0.55;
    let bg_lin = srgb_to_lin(BG_SRGB);
    let fg_lin = srgb_to_lin(fg_srgb.min(BG_SRGB - 0.05));
    let target_srgb = a * fg_srgb + (1.0 - a) * BG_SRGB;
    let target_lin = srgb_to_lin(target_srgb);
    ((bg_lin - target_lin) / (bg_lin - fg_lin).max(1e-4)).clamp(0.0, 1.0)
}

/// Converts a sRGB-authored overlay alpha (`0..=1`) for colour `c` into the
/// perceptually matched linear-light alpha for MORF 2's compositor.
#[must_use]
pub fn linear_alpha(c: Color, alpha_srgb: f32) -> f32 {
    let lin = c.to_linear_rgba();
    let lum = (0.2126 * lin.r + 0.7152 * lin.g + 0.0722 * lin.b).clamp(0.0, 1.0);
    let fg_srgb = lin_to_srgb(lum);
    if c.0.l >= 0.45 {
        srgb_alpha_to_linear_light(alpha_srgb, fg_srgb)
    } else {
        srgb_alpha_to_linear_dark(alpha_srgb, fg_srgb)
    }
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
    let p = palette(LookSet::Kontra);
    let base = match role {
        Role::Background | Role::OnAccent => p.ground,
        Role::Surface | Role::Plane | Role::Wash(_) => p.surface,
        Role::Raised | Role::Field | Role::Level(_) | Role::Lift(_) => p.raised,
        Role::Primary | Role::Accent | Role::AccentWash(_) | Role::AccentText => p.accent,
        Role::Secondary | Role::Tertiary | Role::Dim | Role::Edge => p.secondary,
        Role::Ink => p.ink,
        Role::Warning => p.warning,
        Role::Danger => p.danger,
        Role::Success => p.ok,
    };
    fade_color(base, alpha)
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

thread_local! {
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

/// Puts the current [`look`] on `ui` when it changed.
// MORF2-GAP(kit): dynamic Ui theme re-theming (Ui::set_theme not yet exposed).
pub fn sync(_ui: &mut Ui) {}

/// Creates a MORF 2 [`Ui`] configured with KONTRA's neutral high-contrast
/// surface look and bundled Noto Sans default font.
#[must_use]
pub fn ui() -> Ui {
    let mut ui = Ui::new(morf::Look::HighContrast);
    if let Some(font) = default_font() {
        ui.set_default_font(font);
    }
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
        Fill::Paint(paint) => match paint.as_ref() {
            Paint::Solid(rgba) => Color::from_linear_rgba(morf::theme::LinearRgba::new(
                rgba[0], rgba[1], rgba[2], rgba[3],
            )),
            Paint::Gradient(_) => p.ink,
        },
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
    let p = palette(LookSet::Kontra);
    let mut t = morf_kit::Tokens::graphite();
    t.color = morf_kit::Palette {
        canvas: p.ground,
        surface: p.surface,
        raised: p.raised,
        field: p.well,
        well: p.well,
        ink: p.ink,
        dim: p.secondary,
        accent: p.accent,
        on_accent: on_color(p.accent),
        success: p.ok,
        warning: p.warning,
        danger: p.danger,
        hairline: p.hairline,
    };
    t.text = morf_kit::TypeScale {
        micro: MICRO,
        caption: SMALL,
        label: TEXT,
        body: TEXT + 1.0,
        title: TITLE,
    };
    t.size.control = CONTROL;
    t.size.knob = CONTROL / 1.25;
    t.fonts.body = default_font();
    t.fonts.mono = default_font();
    t.chrome.field.border = None;
    t.chrome.field.border_width = 0.0;
    t.chrome.button.border = None;
    t.chrome.button.border_width = 0.0;
    t.chrome.toggle.border = None;
    t.chrome.toggle.border_width = 0.0;
    t.chrome.focus_width = HAIR;
    if LOOK_GEN.load(Ordering::Acquire) == gen_before {
        KIT_CACHE.with(|cache| {
            *cache.borrow_mut() = Some((gen_before, t.clone()));
        });
    }
    t
}

/// Kit tokens with `Tone::Ink` overridden to `ink_color` (for vector `art`).
#[must_use]
pub fn kit_with_ink(ink_color: Color) -> morf_kit::Tokens {
    let mut t = kit();
    t.color.ink = ink_color;
    t
}

/// Kit tokens with an explicit `Tone::Raised` colour (e.g. `lift(3)` for track fills).
#[must_use]
pub fn kit_for_track() -> morf_kit::Tokens {
    let mut t = kit();
    let g = t.color.canvas;
    t.color.raised = Color::oklch((g.0.l + 0.105).clamp(0.05, 0.98), g.0.c, g.0.h);
    t
}

/// Kit tokens with `Tone::Accent`, `Tone::Ink`, and `Tone::Raised` explicitly set (for multi-tone `art`).
#[must_use]
pub fn kit_for_art(accent_c: Color, ink_c: Color, raised_c: Color) -> morf_kit::Tokens {
    let mut t = kit();
    t.color.accent = accent_c;
    t.color.ink = ink_c;
    t.color.raised = raised_c;
    t
}

/// 6-stop studio dB meter gradient colour at `t` (`0.0` = +12 dB top, `1.0` = -60 dB bottom).
#[must_use]
pub fn meter_band_color(t: f32) -> Color {
    const STOPS: [(f32, [f32; 3]); 6] = [
        (0.0, [0.60, 0.22, 24.0]),
        (0.1467, [0.64, 0.21, 28.0]),
        (0.1667, [0.78, 0.17, 78.0]),
        (0.3067, [0.76, 0.16, 120.0]),
        (0.62, [0.68, 0.16, 146.0]),
        (1.0, [0.54, 0.13, 154.0]),
    ];
    let t = t.clamp(0.0, 1.0);
    for [(t0, a), (t1, b)] in STOPS.array_windows() {
        if t <= *t1 {
            let u = ((t - t0) / (t1 - t0).max(1e-5)).clamp(0.0, 1.0);
            return Color::oklch(
                a[0] + (b[0] - a[0]) * u,
                a[1] + (b[1] - a[1]) * u,
                a[2] + (b[2] - a[2]) * u,
            );
        }
    }
    let last = STOPS.last().map_or([0.54, 0.13, 154.0], |s| s.1);
    Color::oklch(last[0], last[1], last[2])
}

/// Active fill colour for sliders and wedges (`hover` lifts brightness).
#[must_use]
pub fn slider_lit_color(hover: bool) -> Color {
    Color::oklch(if hover { 0.88 } else { 0.80 }, 0.0, 0.0)
}

/// Crisp tick thumb colour for flat sliders and wheels.
#[must_use]
pub fn slider_thumb_color() -> Color {
    Color::oklch(0.85, 0.0, 0.0)
}

/// Crisp white pan tick colour for `pan_wedges` (`centered` uses slightly softer neutral).
#[must_use]
pub fn pan_tick_color() -> Color {
    Color::oklch(0.92, 0.0, 0.0)
}

/// Neutral centre tick colour for `pan_wedges` when at `C`.
#[must_use]
pub fn pan_center_tick_color() -> Color {
    Color::oklch(0.86, 0.0, 0.0)
}

// ---------------------------------------------------------------------------
// Cached vector/gradient primitives (`canvas_keyed`, zero per-frame allocs)
// ---------------------------------------------------------------------------

#[inline]
fn stop(offset: f32, c: Color) -> ColorStop {
    ColorStop {
        offset,
        rgba: c.to_linear_rgba().to_array(),
    }
}

#[inline]
fn g_rect(x: f32, y: f32, w: f32, h: f32) -> morf::geometry::Rect {
    morf::geometry::Rect { x, y, w, h }
}

#[inline]
fn g_pt(x: f32, y: f32) -> morf::geometry::Point {
    morf::geometry::Point { x, y }
}

/// Smooth 135° dark moody fallback gradient for a library card without artwork,
/// matching pre-MORF-2 KONTRA (`0.14 + 0.16 * byte/255` -> `* 0.45`).
#[must_use]
pub fn card_fallback(name: &str) -> El {
    let hue = name
        .bytes()
        .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
    let [r, g, b] = [0u32, 8, 16].map(|s| 0.14 + 0.16 * ((hue >> s) & 0xff) as f32 / 255.0);
    let c0 = srgb(r, g, b);
    let c1 = srgb(r * 0.45, g * 0.45, b * 0.45);
    let key = CanvasKey::new(0x4b43_4642).color(c0).color(c1).finish();
    canvas_keyed(key, move |rect| {
        let mut p = Path::new();
        p.rect(g_rect(0.0, 0.0, rect.w, rect.h));
        let grad = Gradient::linear(
            g_pt(0.0, 0.0),
            g_pt(rect.w, rect.h),
            [stop(0.0, c0), stop(1.0, c1)],
        );
        vec![Draw::Fill {
            path: p,
            paint: Paint::Gradient(grad),
            rule: FillRule::NonZero,
        }]
    })
}

/// Smooth 180° vertical dark scrim gradient rising from a library card's foot.
#[must_use]
pub fn card_scrim(foot: f32) -> El {
    let a_mid = srgb_alpha_to_linear_dark(foot * 0.35, 0.0);
    let a_bot = srgb_alpha_to_linear_dark(foot, 0.0);
    let c0 = Color::from_rgba8(0, 0, 0, 0);
    let c1 = Color::from_rgba8(0, 0, 0, 255).with_alpha(a_mid);
    let c2 = Color::from_rgba8(0, 0, 0, 255).with_alpha(a_bot);
    let key = CanvasKey::new(0x4b43_5343).f32(a_mid).f32(a_bot).finish();
    canvas_keyed(key, move |rect| {
        let mut p = Path::new();
        p.rect(g_rect(0.0, 0.0, rect.w, rect.h));
        let grad = Gradient::linear(
            g_pt(0.0, 0.0),
            g_pt(0.0, rect.h),
            [stop(0.0, c0), stop(0.45, c1), stop(1.0, c2)],
        );
        vec![Draw::Fill {
            path: p,
            paint: Paint::Gradient(grad),
            rule: FillRule::NonZero,
        }]
    })
}

/// Smooth 90° horizontal fade-out wash over a part header's library banner artwork.
#[must_use]
pub fn banner_wash() -> El {
    let surf = palette(LookSet::Kontra).surface;
    let c0 = surf.with_alpha(linear_alpha(surf, 0.55));
    let c1 = surf.with_alpha(linear_alpha(surf, 0.20));
    let c2 = surf.with_alpha(0.0);
    let key = CanvasKey::new(0x4b42_5753).color(c0).color(c1).finish();
    canvas_keyed(key, move |rect| {
        let mut p = Path::new();
        p.rect(g_rect(0.0, 0.0, rect.w, rect.h));
        let grad = Gradient::linear(
            g_pt(0.0, 0.0),
            g_pt(rect.w, 0.0),
            [stop(0.0, c0), stop(0.5, c1), stop(1.0, c2)],
        );
        vec![Draw::Fill {
            path: p,
            paint: Paint::Gradient(grad),
            rule: FillRule::NonZero,
        }]
    })
}

/// Smooth continuous 6-stop vertical studio dB gradient bar (`+12 dB red -> 0 dB
/// amber -> -12 dB lime -> -24..-60 dB studio green`), matching pre-MORF-2 KONTRA.
#[must_use]
pub fn meter_gradient_bar(clip_stop: f32) -> El {
    let clip_stop = clip_stop.clamp(0.05, 0.45);
    let s1 = (clip_stop - 0.02).max(0.02);
    let s3 = (clip_stop + 0.14).min(0.65);
    let key = CanvasKey::new(0x4b4d_4752).f32(clip_stop).finish();
    canvas_keyed(key, move |rect| {
        let mut p = Path::new();
        p.rect(g_rect(0.0, 0.0, rect.w, rect.h));
        let stops = [
            stop(0.0, Color::oklch(0.60, 0.22, 24.0)),
            stop(s1, Color::oklch(0.64, 0.21, 28.0)),
            stop(clip_stop, Color::oklch(0.78, 0.17, 78.0)),
            stop(s3, Color::oklch(0.76, 0.16, 120.0)),
            stop(0.62, Color::oklch(0.68, 0.16, 146.0)),
            stop(1.0, Color::oklch(0.54, 0.13, 154.0)),
        ];
        let grad = Gradient::linear(g_pt(0.0, 0.0), g_pt(0.0, rect.h), stops);
        vec![Draw::Fill {
            path: p,
            paint: Paint::Gradient(grad),
            rule: FillRule::NonZero,
        }]
    })
}

/// Closed circular KONTRA K-knob face (dark domed disc, full 360° subtle hairline
/// rim + subtle 270° value arc, and crisp radial white pointer line), matching
/// pre-MORF-2 `Knob::k()`.
#[must_use]
pub fn k_knob_face(norm: f32, hovered: bool) -> El {
    let pal = palette(LookSet::Kontra);
    let g = pal.ground;
    let body_top = Color::oklch((g.0.l + 0.115).clamp(0.08, 0.96), g.0.c, g.0.h);
    let body_bot = Color::oklch((g.0.l + 0.085).clamp(0.06, 0.94), g.0.c, g.0.h);
    let rim_col = Color::oklch(if hovered { 0.56 } else { 0.44 }, g.0.c, g.0.h);
    let arc_col = pal.accent.with_alpha(if hovered { 0.92 } else { 0.72 });
    let ptr_col = pal.ink;
    let t = norm.clamp(0.0, 1.0);
    let key = CanvasKey::new(0x4b4b_4e42)
        .f32(t)
        .bool(hovered)
        .color(body_top)
        .color(arc_col)
        .finish();
    canvas_keyed(key, move |rect| {
        let side = rect.w.min(rect.h);
        let r = side * 0.5;
        let cx = rect.w * 0.5;
        let cy = rect.h * 0.5;
        let rim_r = (r - 1.0).max(1.0);
        let face_r = (rim_r - 1.2).max(1.0);

        let mut draws = Vec::with_capacity(4);

        // Full 360° closed circular dark disc (subtle top-down dome).
        let mut disc = Path::new();
        disc.circle(g_pt(cx, cy), face_r);
        let dome = Gradient::linear(
            g_pt(cx, cy - face_r),
            g_pt(cx, cy + face_r),
            [stop(0.0, body_top), stop(1.0, body_bot)],
        );
        draws.push(Draw::Fill {
            path: disc,
            paint: Paint::Gradient(dome),
            rule: FillRule::NonZero,
        });

        // Full 360° subtle hairline rim (no broken C-shaped gap!).
        let mut rim = Path::new();
        rim.circle(g_pt(cx, cy), rim_r);
        draws.push(Draw::Stroke {
            path: rim,
            paint: Paint::Solid(rim_col.to_linear_rgba().to_array()),
            style: StrokeStyle {
                width: 1.0,
                cap: Cap::Round,
                join: Join::Round,
                miter_limit: 4.0,
                dash: Vec::new(),
                dash_offset: 0.0,
            },
        });

        // Subtle 270° active sweep along the rim from 135° to current value.
        if t > 0.005 {
            let steps = ((t * 36.0).ceil() as usize).max(2);
            let mut arc = Path::new();
            let a0 = std::f32::consts::PI * 0.75;
            let sweep = std::f32::consts::PI * 1.5 * t;
            for i in 0..=steps {
                let ang = a0 + sweep * (i as f32 / steps as f32);
                let p = g_pt(cx + ang.cos() * rim_r, cy + ang.sin() * rim_r);
                if i == 0 {
                    arc.move_to(p);
                } else {
                    arc.line_to(p);
                }
            }
            draws.push(Draw::Stroke {
                path: arc,
                paint: Paint::Solid(arc_col.to_linear_rgba().to_array()),
                style: StrokeStyle {
                    width: 1.1,
                    cap: Cap::Round,
                    join: Join::Round,
                    miter_limit: 4.0,
                    dash: Vec::new(),
                    dash_offset: 0.0,
                },
            });
        }

        // Crisp radial white pointer line from inner centre to near rim.
        let angle = std::f32::consts::PI * (0.75 + 1.5 * t);
        let mut ptr = Path::new();
        ptr.move_to(g_pt(
            cx + angle.cos() * (r * 0.20),
            cy + angle.sin() * (r * 0.20),
        ));
        ptr.line_to(g_pt(
            cx + angle.cos() * (r * 0.78),
            cy + angle.sin() * (r * 0.78),
        ));
        draws.push(Draw::Stroke {
            path: ptr,
            paint: Paint::Solid(ptr_col.to_linear_rgba().to_array()),
            style: StrokeStyle {
                width: (r * 0.13).clamp(1.1, 1.8),
                cap: Cap::Round,
                join: Join::Round,
                miter_limit: 4.0,
                dash: Vec::new(),
                dash_offset: 0.0,
            },
        });

        draws
    })
}

/// Converts HSV (`h: 0..360`, `s: 0..1`, `v: 0..1`) to sRGB `[r, g, b]` in `0..1`.
#[must_use]
pub fn hsv_to_srgb(hsv: [f32; 3]) -> [f32; 3] {
    let h = hsv[0].rem_euclid(360.0) / 60.0;
    let s = hsv[1].clamp(0.0, 1.0);
    let v = hsv[2].clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r + m, g + m, b + m]
}

/// Converts a `Color` to HSV `[h: 0..360, s: 0..1, v: 0..1]`.
#[must_use]
pub fn color_to_hsv(c: Color) -> [f32; 3] {
    let [r8, g8, b8, _] = c.to_srgb_rgba8();
    let (r, g, b) = (
        f32::from(r8) / 255.0,
        f32::from(g8) / 255.0,
        f32::from(b8) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= 1e-6 {
        180.0
    } else if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let s = if max <= 1e-6 { 0.0 } else { d / max };
    [h, s, max]
}

/// 2D HSV Saturation–Value square with white-to-hue horizontal ramp, transparent-to-black
/// vertical ramp, and crisp circular handle ring.
#[must_use]
pub fn hsv_sv_square(hue_deg: f32, sat: f32, val: f32) -> El {
    let [r, g, b] = hsv_to_srgb([hue_deg, 1.0, 1.0]);
    let pure = srgb(r, g, b);
    let white = Color::from_rgba8(255, 255, 255, 255);
    let black = Color::from_rgba8(0, 0, 0, 255);
    let trans_black = Color::from_rgba8(0, 0, 0, 0);
    let ring_dark = Color::from_rgba8(0, 0, 0, 180);
    let s = sat.clamp(0.0, 1.0);
    let v = val.clamp(0.0, 1.0);
    let key = CanvasKey::new(0x4b48_5356)
        .f32(hue_deg)
        .f32(s)
        .f32(v)
        .finish();
    canvas_keyed(key, move |rect| {
        let mut p_bg = Path::new();
        p_bg.rounded_rect(g_rect(0.0, 0.0, rect.w, rect.h), 4.0);
        let mut p_val = Path::new();
        p_val.rounded_rect(g_rect(0.0, 0.0, rect.w, rect.h), 4.0);
        let grad_sat = Gradient::linear(
            g_pt(0.0, 0.0),
            g_pt(rect.w, 0.0),
            [stop(0.0, white), stop(1.0, pure)],
        );
        // Sampled mid-stop keeps linear-light black ramp visually faithful to sRGB SV square.
        let mid_black = black.with_alpha(srgb_alpha_to_linear_dark(0.5, 0.0));
        let grad_val = Gradient::linear(
            g_pt(0.0, 0.0),
            g_pt(0.0, rect.h),
            [
                stop(0.0, trans_black),
                stop(0.5, mid_black),
                stop(1.0, black),
            ],
        );
        let cx = s * rect.w;
        let cy = (1.0 - v) * rect.h;
        let mut outer = Path::new();
        outer.circle(g_pt(cx, cy), 6.0);
        let mut inner = Path::new();
        inner.circle(g_pt(cx, cy), 5.0);
        vec![
            Draw::Fill {
                path: p_bg,
                paint: Paint::Gradient(grad_sat),
                rule: FillRule::NonZero,
            },
            Draw::Fill {
                path: p_val,
                paint: Paint::Gradient(grad_val),
                rule: FillRule::NonZero,
            },
            Draw::Stroke {
                path: outer,
                paint: Paint::Solid(ring_dark.to_linear_rgba().to_array()),
                style: StrokeStyle {
                    width: 2.0,
                    cap: Cap::Round,
                    join: Join::Round,
                    miter_limit: 4.0,
                    dash: Vec::new(),
                    dash_offset: 0.0,
                },
            },
            Draw::Stroke {
                path: inner,
                paint: Paint::Solid(white.to_linear_rgba().to_array()),
                style: StrokeStyle {
                    width: 2.0,
                    cap: Cap::Round,
                    join: Join::Round,
                    miter_limit: 4.0,
                    dash: Vec::new(),
                    dash_offset: 0.0,
                },
            },
        ]
    })
}

/// Full-spectrum rainbow Hue pill bar (`0..360°`) with circular indicator ring.
#[must_use]
pub fn hsv_hue_bar(hue_deg: f32) -> El {
    let t = (hue_deg.rem_euclid(360.0) / 360.0).clamp(0.0, 1.0);
    let white = Color::from_rgba8(255, 255, 255, 255);
    let ring_dark = Color::from_rgba8(0, 0, 0, 180);
    let key = CanvasKey::new(0x4b48_5545).f32(t).finish();
    canvas_keyed(key, move |rect| {
        let bar_h = (rect.h - 4.0).max(6.0);
        let y0 = (rect.h - bar_h) * 0.5;
        let rad = bar_h * 0.5;
        let mut pill = Path::new();
        pill.rounded_rect(g_rect(0.0, y0, rect.w, bar_h), rad);
        let stops: Vec<ColorStop> = (0..=6)
            .map(|k| {
                let [r, g, b] = hsv_to_srgb([k as f32 * 60.0, 1.0, 1.0]);
                stop(k as f32 / 6.0, srgb(r, g, b))
            })
            .collect();
        let grad = Gradient::linear(g_pt(0.0, y0), g_pt(rect.w, y0), stops);
        let ring_r = (bar_h * 0.5 + 1.0).max(5.0);
        let cx = ring_r + t * (rect.w - ring_r * 2.0).max(0.0);
        let cy = rect.h * 0.5;
        let mut outer = Path::new();
        outer.circle(g_pt(cx, cy), ring_r + 1.0);
        let mut inner = Path::new();
        inner.circle(g_pt(cx, cy), ring_r);
        vec![
            Draw::Fill {
                path: pill,
                paint: Paint::Gradient(grad),
                rule: FillRule::NonZero,
            },
            Draw::Stroke {
                path: outer,
                paint: Paint::Solid(ring_dark.to_linear_rgba().to_array()),
                style: StrokeStyle {
                    width: 2.0,
                    cap: Cap::Round,
                    join: Join::Round,
                    miter_limit: 4.0,
                    dash: Vec::new(),
                    dash_offset: 0.0,
                },
            },
            Draw::Stroke {
                path: inner,
                paint: Paint::Solid(white.to_linear_rgba().to_array()),
                style: StrokeStyle {
                    width: 2.0,
                    cap: Cap::Round,
                    join: Join::Round,
                    miter_limit: 4.0,
                    dash: Vec::new(),
                    dash_offset: 0.0,
                },
            },
        ]
    })
}

/// Horizontal fader cap body colour inside `fader_meter`.
#[must_use]
pub fn fader_cap_color(hover: bool) -> Color {
    Color::oklch(if hover { 0.45 } else { 0.36 }, 0.0, 0.0)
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
        let first = default_font().expect("bundled Noto Sans must parse");
        let first_face = first.face.as_ref().expect("default_font must carry a face");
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

        // kit() must also reuse the exact same cached FontFace.
        let k1 = kit();
        let k2 = kit();
        assert!(std::sync::Arc::ptr_eq(
            k1.fonts.body.as_ref().unwrap().face.as_ref().unwrap(),
            first_face,
        ));
        assert!(std::sync::Arc::ptr_eq(
            k2.fonts.mono.as_ref().unwrap().face.as_ref().unwrap(),
            first_face,
        ));
    }
}
