//! Format-neutral description of a library's instrument interface.
//!
//! Plain data: no I/O, no decoded pixels, no runtime handles. Assets are
//! referenced by library-relative path and loaded lazily by the renderer.
//! Geometry is in source pixels at 1x; child [`Widget::rect`]s are relative
//! to their parent panel.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fmt;

pub use kontra_ir as ir;
use serde::{Deserialize, Serialize};

mod canvas;
mod ir_serde;
mod preset_name;
mod scroll;
mod value;
pub use canvas::{Paint, Seg};
pub use preset_name::{
    displayed_preset_family, preset_family, preset_family_for, preset_file_name, preset_owner,
};

macro_rules! reference {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub struct $name(pub usize);
    )*};
}

macro_rules! opt_rgba_struct {
    (
        $(#[$meta:meta])*
        pub struct $name:ident { $($field:ident),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub struct $name {
            $(pub $field: Option<Rgba>,)+
        }
    };
}

macro_rules! define_widget {
    (
        $(#[$meta:meta])*
        pub struct $name:ident {
            required: { $($rf:ident : $rt:ty),+ $(,)? }
            defaults: { $($(#[$fmeta:meta])* $df:ident : $dt:ty $(= $dv:expr)?),+ $(,)? }
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        pub struct $name {
            $(pub $rf: $rt,)+
            $($(#[$fmeta])* pub $df: $dt,)+
        }

        impl $name {
            /// A visible, enabled widget with no binding, text or images.
            pub fn new(name: impl Into<String>, page: PageRef, rect: Rect, kind: Kind) -> Self {
                Self {
                    name: name.into(),
                    page,
                    rect,
                    kind,
                    $($df: define_widget!(@default $($dv)?),)+
                }
            }
        }
    };
    (@default $dv:expr) => { $dv };
    (@default) => { Default::default() };
}

macro_rules! define_errors {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($variant:ident($ref_ty:ty) => $msg:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name {
            $($variant($ref_ty),)+
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                match self {
                    $(Self::$variant(r) => write!(f, $msg, r.0),)+
                }
            }
        }

        impl std::error::Error for $name {}
    };
}

macro_rules! ensure {
    ($cond:expr, $err:expr) => {
        if !($cond) {
            return Err($err);
        }
    };
}

reference! {
    /// Index into [`Interface::pages`].
    PageRef,
    /// Index into [`Interface::widgets`].
    WidgetRef,
    /// Index into [`Interface::assets`].
    AssetRef,
    /// Index into [`Interface::styles`].
    StyleRef,
}

/// Stable identity of a headless control owned by the engine's control service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ControlId(pub u128);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Interface {
    pub source: Source,
    pub performance: bool,
    pub z_order: ZOrder,
    pub picture_sizing: PictureSizing,
    pub stock_skin: StockSkin,
    pub text_policy: TextPolicy,
    pub table_style: TableStyle,
    pub pages: Vec<Page>,
    pub widgets: Vec<Widget>,
    pub paint_order: Option<Vec<WidgetRef>>,
    pub assets: Vec<Asset>,
    /// Optional per-asset [`ImageFit`] overrides (non-breaking side table).
    #[serde(default, with = "ir_serde::image_fits")]
    pub image_fits: HashMap<AssetRef, ImageFit>,
    pub styles: Vec<TextStyle>,
    pub icon: Option<AssetRef>,
    pub icon_hidden: bool,
    pub native_ui: Option<NativeUi>,
    pub keybed: Vec<(u8, Rgba)>,
    pub key_names: Vec<(u8, String)>,
    pub key_pressed: Option<Vec<u8>>,
    pub message: String,
    pub unsupported: Vec<Unsupported>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeUi {
    pub entry: String,
}

/// Diagnostic / telemetry tag identifying which frontend produced the interface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Source {
    #[default]
    Generated,
    Ksp {
        slot: u8,
    },
    PerformanceView,
    FalconLua,
    Kit,
}

/// How [`Widget::z`] orders widgets across container panels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZOrder {
    #[default]
    SiblingLocal,
    Global,
}

/// How an unstretched image's intrinsic size interacts with a widget's rect.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PictureSizing {
    #[default]
    IntrinsicWhenUnstretched,
    PreserveAuthoredRect,
}

/// Stock fallback appearance for controls that lack authored pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StockSkin {
    #[default]
    None,
    /// Classic hardware-style stock control skin (legacy KSP/Kontakt control chrome).
    #[serde(alias = "Kontakt")]
    Classic,
    /// Crisp vector minimal skin for SFZ, DecentSampler, Ample, Toontrack, and native `.kontra` UIs.
    Minimal,
}

impl StockSkin {
    /// Compatibility alias for [`StockSkin::Classic`].
    #[allow(non_upper_case_globals)]
    pub const Kontakt: Self = Self::Classic;
}

/// How a multi-line label pitches consecutive lines relative to its font size.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum LinePitch {
    Ratio(f64),
    FontLineHeight,
}

impl Default for LinePitch {
    fn default() -> Self {
        Self::Ratio(13.0 / 11.0)
    }
}

/// Default vertical anchor for single-line text when [`Widget::text_y`] is unset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VerticalAlign {
    #[default]
    Top,
    Middle,
}

/// How single-line text fits when wider than its widget's room.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum TextFit {
    #[default]
    StepDown,
    Squash {
        min_scale: f32,
    },
    Clip,
}

/// Interface-level typography layout, inset, and fitting policy.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextPolicy {
    pub line_pitch: LinePitch,
    pub vertical_align: VerticalAlign,
    pub label_inset: [f32; 2],
    pub control_inset: [f32; 2],
    pub menu_inset: [f32; 2],
    pub menu_arrow_height_factor: f32,
    pub fit: TextFit,
}

impl TextPolicy {
    pub const KONTAKT: Self = Self {
        line_pitch: LinePitch::Ratio(13.0 / 11.0),
        vertical_align: VerticalAlign::Top,
        label_inset: [7.0, 7.0],
        control_inset: [2.0, 2.0],
        menu_inset: [2.0, 2.0],
        menu_arrow_height_factor: 1.0,
        fit: TextFit::StepDown,
    };

    pub const FALCON_LUA: Self = Self {
        line_pitch: LinePitch::FontLineHeight,
        vertical_align: VerticalAlign::Middle,
        label_inset: [5.0, 5.0],
        control_inset: [2.0, 2.0],
        menu_inset: [6.0, 1.0],
        menu_arrow_height_factor: 1.0,
        fit: TextFit::Squash { min_scale: 0.7 },
    };
}

impl Default for TextPolicy {
    fn default() -> Self {
        Self::KONTAKT
    }
}

/// How [`Display::format_value`] renders numeric readouts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValueFormat {
    #[default]
    FixedPrecision,
    CompactTrimmed,
}

/// How a widget selects a frame from a strip [`ImageUse`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StripMode {
    #[default]
    Value,
    SixStateKontakt,
    TwoStateToggle,
    Fixed(u32),
}

/// How [`Kind::Table`] separates adjacent columns.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum TableGap {
    Adaptive,
    CellEdges {
        gap_px: f32,
        seamless_overlap_px: f32,
    },
}

/// Visual rendering policy for [`Kind::Table`] widgets.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TableStyle {
    pub frame_rim: bool,
    pub inner_edge: TableGap,
    pub min_zero_bar_px: f32,
    pub draw_zero_line: bool,
}

impl TableStyle {
    pub const KONTAKT: Self = Self {
        frame_rim: true,
        inner_edge: TableGap::Adaptive,
        min_zero_bar_px: 0.0,
        draw_zero_line: true,
    };

    pub const UVI: Self = Self {
        frame_rim: false,
        inner_edge: TableGap::CellEdges {
            gap_px: 1.0,
            seamless_overlap_px: 0.5,
        },
        min_zero_bar_px: 1.0,
        draw_zero_line: false,
    };
}

impl Default for TableStyle {
    fn default() -> Self {
        Self::KONTAKT
    }
}

/// Curve mapping a widget's value range onto a physical IR parameter range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum ParamMap {
    #[default]
    Direct,
    Linear {
        min: f32,
        max: f32,
    },
    Exponential {
        min: f32,
        max: f32,
    },
    Power {
        min: f32,
        max: f32,
        exponent: f32,
    },
}

impl ParamMap {
    /// Converts this UI mapping into its canonical [`ir::Law`], or `None` for [`Self::Direct`].
    #[must_use]
    pub fn to_law(self) -> Option<ir::Law> {
        Some(match self {
            Self::Direct => return None,
            Self::Linear { min, max } => ir::Law::Linear { lo: min, hi: max },
            Self::Exponential { min, max } if min > 0.0 && max > 0.0 => {
                ir::Law::Exp { lo: min, hi: max }
            }
            Self::Power { min, max, exponent } if exponent.is_finite() && exponent > 0.0 => {
                ir::Law::Power {
                    lo: min,
                    hi: max,
                    exponent,
                }
            }
            Self::Exponential { min, max } | Self::Power { min, max, .. } => {
                ir::Law::Linear { lo: min, hi: max }
            }
        })
    }

    fn bounds(self) -> Option<(f32, f32)> {
        match self {
            Self::Direct => None,
            Self::Linear { min, max }
            | Self::Exponential { min, max }
            | Self::Power { min, max, .. } => Some((min, max)),
        }
    }
}

/// Direct, script-free binding from a UI widget to a format-neutral engine parameter.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamBinding {
    #[serde(with = "ir_serde::scope")]
    pub scope: ir::Scope,
    #[serde(with = "ir_serde::param_addr")]
    pub addr: ir::ParamAddr,
    pub map: ParamMap,
}

fn finite_nonzero_span(span: f64) -> bool {
    span.is_finite() && span != 0.0
}

impl ParamBinding {
    #[must_use]
    pub const fn new(scope: ir::Scope, addr: ir::ParamAddr) -> Self {
        Self {
            scope,
            addr,
            map: ParamMap::Direct,
        }
    }

    #[must_use]
    pub const fn with_map(scope: ir::Scope, addr: ir::ParamAddr, map: ParamMap) -> Self {
        Self { scope, addr, map }
    }

    /// Maps a widget value (in its authored `range`, if any) to the physical IR parameter value.
    #[must_use]
    pub fn to_physical(&self, widget_value: f64, range: Option<Range>) -> f32 {
        let Some(law) = self.map.to_law() else {
            return widget_value as f32;
        };
        let t = match range {
            Some(r) if finite_nonzero_span(r.max - r.min) => {
                ((widget_value - r.min) / (r.max - r.min)).clamp(0.0, 1.0)
            }
            Some(r) if r.min.is_finite() && r.min == r.max => 0.0,
            _ => widget_value.clamp(0.0, 1.0),
        };
        if let Some((min, max)) = self.map.bounds() {
            if t == 0.0 {
                return min;
            }
            if t == 1.0 {
                return max;
            }
        }
        law.eval_f64(t) as f32
    }

    /// Inverse of [`Self::to_physical`]: maps a physical IR parameter value back to widget units.
    #[must_use]
    pub fn from_physical(&self, physical: f32, range: Option<Range>) -> f64 {
        let Some(law) = self.map.to_law() else {
            return f64::from(physical);
        };
        let t = if let Some((min, max)) = self.map.bounds()
            && physical.is_finite()
            && finite_nonzero_span(f64::from(max) - f64::from(min))
        {
            law.inverse_f64(f64::from(physical)).unwrap_or(0.0)
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        match range {
            Some(r) if finite_nonzero_span(r.max - r.min) => {
                if t == 0.0 {
                    r.min
                } else if t == 1.0 {
                    r.max
                } else {
                    r.min + (r.max - r.min) * t
                }
            }
            Some(r) if r.min.is_finite() && r.min == r.max => r.min,
            _ => t,
        }
    }
}

/// One screen of the interface.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub name: String,
    pub size: Size,
    pub height_rows: Option<u32>,
    pub background: Background,
}

impl Page {
    /// The height it shows: its own and the rows above its y 0.
    #[must_use]
    pub fn shown_height(&self) -> f64 {
        self.size.height + f64::from(self.background.above)
    }
}

impl Background {
    /// The wallpaper row at the page's top edge.
    #[must_use]
    pub fn top_row(&self) -> u32 {
        self.origin_y.saturating_sub(self.above)
    }
}

/// What is drawn behind every widget on a page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Background {
    pub color: Option<Rgba>,
    pub image: Option<AssetRef>,
    pub offset_y: i32,
    pub origin_y: u32,
    pub above: u32,
    pub frame: u32,
}

/// Raw, immutable modifiers from the actual UI input edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiModifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub cmd: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiActivationOrigin {
    PointerDown,
    PointerUp,
    Keyboard,
    Accessibility,
}

/// A primary UI activation, distinct from a programmatic scalar value write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UiActivation {
    pub origin: UiActivationOrigin,
    pub modifiers: Option<UiModifiers>,
}

impl UiActivation {
    pub fn valid(self) -> bool {
        matches!(
            (self.origin, self.modifiers),
            (
                UiActivationOrigin::PointerDown
                    | UiActivationOrigin::PointerUp
                    | UiActivationOrigin::Keyboard,
                Some(_)
            ) | (UiActivationOrigin::Accessibility, None)
        )
    }
}

define_widget! {
    pub struct Widget {
        required: {
            name: String,
            page: PageRef,
            rect: Rect,
            kind: Kind,
        }
        defaults: {
            source_id: Option<i32>,
            parent: Option<WidgetRef>,
            shows: Option<WidgetRef>,
            spells: Option<WidgetRef>,
            context_menu: Option<WidgetRef>,
            placement: Placement,
            auto_size: bool,
            default_axes: [bool; 2],
            z: i32,
            hidden: bool,
            hide: Parts,
            enabled: bool = true,
            binding: Binding,
            text: String,
            text_y: Option<i32>,
            /// Optional per-widget horizontal text squash floor (`0.0 < s <= 1.0`),
            /// propagated from UVI `minimumHorizontalScale` to override [`TextPolicy::fit`].
            #[serde(default)]
            text_min_scale: Option<f32>,
            text_shift_on_press: bool,
            activate_on_press: bool,
            value_y: Option<i32>,
            value_text: Option<String>,
            tooltip: String,
            automation: Automation,
            drag: Option<Drag>,
            reports_release: bool,
            colors: Colors,
            table_inner_edge: Option<TableInnerEdge>,
            table_style: Option<TableStyle>,
            table_fill: Option<TableFill>,
            style: Option<StyleRef>,
            state_styles: [Option<StyleRef>; 6],
            images: Vec<ImageUse>,
            image_fit: ImageFit,
            components: Vec<ControlId>,
            initial_value: f64,
            opacity: f32 = 1.0,
            rotation: f64,
            intercepts_mouse: bool = true,
            viewport: Option<[i32; 2]>,
            mapper: Option<String>,
            menu_cycle: bool,
            menu_arrow: bool = true,
            menu_hierarchy: Option<Vec<MenuNode>>,
            rebuild_values: Vec<String>,
            highlight_boost: u8,
            popup_display: Option<bool>,
            active_index: Option<i32>,
            value: Option<Value>,
            waveform: Option<Waveform>,
            #[serde(default, alias = "uvi_wave_view_request")]
            wave_view_request: Option<WaveViewRequest>,
            meter: Option<MeterAddress>,
            #[serde(default, alias = "uvi_meter_request")]
            meter_request: Option<MeterRequest>,
            meter_range: Option<[i32; 2]>,
        }
    }
}

impl Widget {
    /// The image this widget uses in `role`, if any.
    pub fn image(&self, role: Role) -> Option<AssetRef> {
        self.images.iter().find(|i| i.role == role).map(|i| i.asset)
    }

    /// Frame extent including inset, and the axes that should keep an
    /// authored dimension. Used by both page sizing and widget layout.
    #[must_use]
    pub fn layout_picture(&self, assets: &[Asset]) -> Option<(Size, [bool; 2])> {
        self.images
            .iter()
            .filter(|image| image.role != Role::Handle)
            .find_map(|image| {
                let AssetKind::Image(meta) = &assets.get(image.asset.0)?.kind else {
                    return None;
                };
                let mut size = meta.size?;
                let mut keep = meta.stretch;
                // A single static KSP tab overlay can cover several rows (#1641).
                // Its image must not enlarge the scripted hit area over controls below.
                if image.role == Role::Strip
                    && image.strip_mode == StripMode::SixStateKontakt
                    && matches!(self.kind, Kind::Button { .. } | Kind::Switch)
                    && meta.frames == 1
                    && !meta.alpha
                    && !self.default_axes[1]
                    && self.rect.height > 0.
                    && size.height > self.rect.height
                {
                    keep[1] = true;
                    keep[0] |= !self.default_axes[0] && self.rect.width > 0.;
                }
                size.width += f64::from(image.inset[0]);
                size.height += f64::from(image.inset[1]);
                // A value edit wider than its picture keeps the room the script
                // gave its title and value; the picture keeps its own size.
                if matches!(self.kind, Kind::ValueEdit { .. })
                    && !self.default_axes[0]
                    && self.rect.width > size.width
                {
                    keep[0] = true;
                }
                Some((size, keep))
            })
    }

    /// A button or switch whose picture carries the label (no text, has strip).
    pub fn label_in_image(&self) -> bool {
        matches!(self.kind, Kind::Button { .. } | Kind::Switch)
            && self.text.trim().is_empty()
            && self.image(Role::Strip).is_some()
    }

    /// The widget's numeric value range, when its kind has one.
    #[must_use]
    pub fn range(&self) -> Option<Range> {
        match self.kind {
            Kind::Knob { range, .. }
            | Kind::Slider { range, .. }
            | Kind::ValueEdit { range, .. }
            | Kind::Table { range, .. } => Some(range),
            Kind::Button { .. } | Kind::Switch => Some(Range {
                min: 0.0,
                max: 1.0,
                default: 0.0,
                step: Some(1.0),
            }),
            _ => None,
        }
    }
}

/// How a widget's position is given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Placement {
    #[default]
    Pixels,
    Grid {
        column: u32,
        row: u32,
    },
}

/// How the host sees a control.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Automation {
    pub name: Option<String>,
    pub short_name: Option<String>,
    pub allowed: bool,
    pub id: Option<u32>,
}

impl Default for Automation {
    fn default() -> Self {
        Self {
            name: None,
            short_name: None,
            allowed: true,
            id: None,
        }
    }
}

/// Source-owned widget state; arrays and strings retain their authored types.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Integer(i32),
    Real(f64),
    Text(String),
    Integers(Vec<i32>),
    Reals(Vec<f64>),
    DropPath { kind: DropKind, path: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DropKind {
    Audio,
    Midi,
    Array,
}

/// A physical meter tap, using the source's group, effect slot and bus identities.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MeterAddress {
    pub group: i32,
    pub slot: i32,
    pub channel: u8,
    pub bus: Option<i32>,
}

/// Authored element identity for a meter tap, independent of DSP packing or UI order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MeterScope {
    Program,
    Layer { ordinal: u32 },
    Keygroup,
    Oscillator,
}

/// Compatibility alias for [`MeterScope`].
pub type UviMeterScope = MeterScope;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MeterRequest {
    pub element_id: u32,
    pub element_node: u32,
    pub scope: MeterScope,
    pub bus_id: u32,
    pub use_output: bool,
    pub display_as_mono: bool,
}

/// Compatibility alias for [`MeterRequest`].
pub type UviMeterRequest = MeterRequest;

/// Attached source zone and waveform properties.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waveform {
    pub zone: i32,
    pub flags: u32,
    pub cursor_us: i64,
    pub table: Vec<i32>,
    pub highlighted: Option<u32>,
    pub midi_start_note: u8,
    pub peaks: Vec<[i8; 2]>,
    pub length_us: i64,
    pub xray: bool,
    pub density: Vec<u16>,
    pub frames: Vec<Vec<i8>>,
    pub frame: usize,
    pub alpha: [Option<u8>; 5],
}

/// Bands a waveform column's samples are counted in.
pub const WAVE_BINS: usize = 64;
/// Points a wavetable frame is drawn through.
pub const FRAME_POINTS: usize = 256;

/// Exact authored WaveView display request.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaveViewRequest {
    pub sample: WaveViewSample,
    pub script_directory: Option<String>,
    pub binding: WaveViewBinding,
    pub colors: WaveViewColors,
}

/// Compatibility alias for [`WaveViewRequest`].
pub type UviWaveViewRequest = WaveViewRequest;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaveViewSample {
    #[default]
    Unspecified,
    Cleared,
    Manual(String),
    Unsupported {
        type_name: String,
    },
}

/// Compatibility alias for [`WaveViewSample`].
pub type UviWaveViewSample = WaveViewSample;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaveViewBinding {
    #[default]
    Unspecified,
    Oscillator {
        element_id: u32,
        element_node: u32,
    },
    Unsupported {
        type_name: String,
    },
}

/// Compatibility alias for [`WaveViewBinding`].
pub type UviWaveViewBinding = WaveViewBinding;

opt_rgba_struct! {
    /// Authored WaveView color requests.
    pub struct WaveViewColors {
        playback_cursor, high_wave, low_wave, axis,
        channel_separator, sample_name, sample_name_background,
    }
}

/// Compatibility alias for [`WaveViewColors`].
pub type UviWaveViewColors = WaveViewColors;

/// The drag gesture of a continuous control.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drag {
    pub axis: Orientation,
    pub sweep: Sweep,
}

/// How far a drag travels to sweep a control's whole range, in view points at 100%.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Sweep {
    Points(f64),
    Lengths(f64),
}

opt_rgba_struct! {
    /// Colours of the stock drawing.
    pub struct Colors {
        background, on, off, bar, outline, arrow, peak, overload,
        zero_line, wave, wave_cursor, slice_markers, wave_end, wavetable, wavetable_end,
    }
}

/// Table separator policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableInnerEdge {
    pub visible: bool,
    pub color: Option<Rgba>,
}

/// Supported authored table background/bar drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TableFill {
    Solid,
}

/// Parts of a control hidden individually.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parts {
    pub background: bool,
    pub value: bool,
    pub title: bool,
    pub unit: bool,
}

/// What a widget is, with the data only that kind has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Panel,
    Knob {
        range: Range,
        display: Display,
    },
    Slider {
        range: Range,
        orientation: Orientation,
    },
    Button {
        momentary: bool,
    },
    Switch,
    Menu {
        items: Vec<MenuItem>,
    },
    Label,
    ValueEdit {
        range: Range,
        display: Display,
        arrows: bool,
    },
    Table {
        columns: u32,
        range: Range,
        bipolar: bool,
        cells: Vec<f64>,
        steps_shown: Option<u32>,
    },
    Xy {
        cursors: u32,
        sensitivity: [Option<u32>; 2],
        mouse_mode: Option<i32>,
    },
    Waveform,
    Wavetable {
        three_d: bool,
        parallax: [i32; 2],
    },
    LevelMeter {
        orientation: Orientation,
        channel: Option<u8>,
        bus: Option<u8>,
    },
    FileSelector {
        base_path: Option<String>,
        files: Files,
        column_width: Option<u32>,
        tops: Vec<u32>,
    },
    TextEdit,
    Image,
    MouseArea {
        takes: [u16; 3],
        drag: bool,
    },
    Shape(Shape),
    Canvas(Vec<Paint>),
}

/// A [`Kind::Shape`]'s outline.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Rect {
        radius: f64,
    },
    Ring {
        thickness: f64,
        start: f64,
        sweep: f64,
    },
}

impl Kind {
    /// Whether this kind can contain widgets.
    pub fn is_container(&self) -> bool {
        matches!(self, Self::Panel)
    }
}

/// A numeric value range, in the control's own units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub step: Option<f64>,
}

/// How a numeric value reads as text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub ratio: f64,
    pub unit: String,
    pub format: ValueFormat,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            ratio: 1.0,
            unit: String::new(),
            format: ValueFormat::FixedPrecision,
        }
    }
}

impl Display {
    /// Formats a readout only; the raw value and edit conversion remain unchanged.
    pub fn format_value(&self, value: f64, integer: bool) -> String {
        if self.format == ValueFormat::CompactTrimmed {
            return format_compact(&self.unit, value, integer);
        }
        let value = value / if self.ratio == 0. { 1. } else { self.ratio };
        let number = if value.fract() == 0. {
            format!("{value}")
        } else {
            format!("{value:.2}")
        };
        format!("{number} {}", self.unit).trim().to_owned()
    }
}

fn format_compact(unit: &str, value: f64, integer: bool) -> String {
    let number = |v: f64, int: bool| {
        if int {
            format!("{v:.0}")
        } else {
            format!("{v:.3}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        }
    };
    let (scaled, suffix) = match unit {
        "Percent" => (value, "%"),
        "PercentNormalized" => (value * 100., "%"),
        "Seconds" if value.abs() < 1. => (value * 1000., "ms"),
        "Seconds" => (value, "s"),
        "MilliSeconds" if value.abs() > 1000. => (value / 1000., "s"),
        "MilliSeconds" => (value, "ms"),
        "Hertz" if value.abs() > 1000. => (value / 1000., "kHz"),
        "Hertz" => (value, "Hz"),
        "Decibels" => (value, "dB"),
        "LinearGain" if value <= 0. => return "-inf dB".into(),
        "LinearGain" => (20. * value.log10(), "dB"),
        "Pan" if value == 0. => return "Center".into(),
        "SemiTones" => (value, "st"),
        "Cents" if value.abs() > 100. => (value / 100., "st"),
        "Cents" => (value, "ct"),
        "Megabyte" => (value, "MB"),
        "MidiKey" => {
            let key = value.round() as i32;
            let name = moose_dsp::note::NAMES
                .get(key.rem_euclid(12) as usize)
                .copied()
                .unwrap_or_default();
            return format!("{name}{}", key.div_euclid(12) - 2);
        }
        "" | "Generic" | "UviFilter" | "Pan" => return number(value, integer),
        suffix => (value, suffix),
    };
    format!("{} {suffix}", number(scaled + 0., false))
}

mod geometry;
pub use geometry::*;

/// How a library's interface is drawn: its two looks. Both lay out the
/// same controls in the same places on the same pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Presentation {
    /// The library's own pictures, as its sampler draws them.
    #[default]
    Original,
    /// KONTRA's own controls on the library's wallpaper and
    /// [`Role::Background`] art.
    Kontra,
}

impl Presentation {
    pub const ALL: [Self; 2] = [Self::Original, Self::Kontra];
    pub const LABELS: [&str; 2] = ["Original", "KONTRA"];
}

/// Documented back-to-front type priority within one global Z layer.
fn global_paint_rank(kind: &Kind) -> u8 {
    match kind {
        Kind::Panel => 0,
        Kind::FileSelector { .. } => 1,
        Kind::Waveform => 2,
        Kind::Wavetable { .. } => 3,
        Kind::LevelMeter { .. } => 4,
        Kind::Label | Kind::Image | Kind::Shape(_) | Kind::Canvas(_) => 5,
        Kind::Knob { .. } => 6,
        Kind::Slider { .. } => 7,
        Kind::Switch => 8,
        Kind::Button { .. } => 9,
        Kind::ValueEdit { .. } => 10,
        Kind::Menu { .. } => 11,
        Kind::Table { .. } => 12,
        Kind::Xy { .. } => 13,
        Kind::TextEdit => 14,
        Kind::MouseArea { .. } => 15,
    }
}

impl Interface {
    /// Records an explicit [`ImageFit`] override for `asset`.
    pub fn set_image_fit(&mut self, asset: AssetRef, fit: ImageFit) {
        self.image_fits.insert(asset, fit);
    }

    /// Resolves the effective [`ImageFit`] for `widget` drawing `asset`.
    #[must_use]
    pub fn image_fit(&self, widget: &Widget, asset: AssetRef) -> ImageFit {
        if widget.image_fit != ImageFit::Fill {
            widget.image_fit
        } else {
            self.image_fits
                .get(&asset)
                .copied()
                .unwrap_or(ImageFit::Fill)
        }
    }

    /// Which assets `presentation` draws, indexed like [`Self::assets`].
    pub fn needed_assets(&self, presentation: Presentation) -> Vec<bool> {
        let mut keep = vec![false; self.assets.len()];
        let mut mark = |a: AssetRef| {
            if let Some(k) = keep.get_mut(a.0) {
                *k = true;
            }
        };
        for a in self
            .pages
            .iter()
            .filter_map(|p| p.background.image)
            .chain(self.icon)
        {
            mark(a);
        }
        let vector = presentation == Presentation::Kontra;
        for w in &self.widgets {
            for i in &w.images {
                if !(vector && i.role.replaced_by_vector() && !w.label_in_image()) {
                    mark(i.asset);
                }
            }
        }
        for s in &self.styles {
            match s.font {
                Font::File(a) => mark(a),
                Font::Bitmap(a) if !vector => mark(a),
                _ => {}
            }
        }
        keep
    }

    /// Whether `widget` and every panel containing it are shown.
    pub fn visible(&self, widget: WidgetRef) -> bool {
        let mut at = Some(widget);
        for _ in 0..=self.widgets.len() {
            let Some(w) = at.and_then(|w| self.widgets.get(w.0)) else {
                return true;
            };
            if w.hidden {
                return false;
            }
            at = w.parent;
        }
        false
    }

    /// `widget`'s rectangle in page coordinates.
    pub fn page_rect(&self, widget: WidgetRef) -> Rect {
        let Some(w) = self.widgets.get(widget.0) else {
            return Rect::default();
        };
        let (mut rect, mut parent) = (w.rect, w.parent);
        for _ in 0..self.widgets.len() {
            let Some(p) = parent.and_then(|p| self.widgets.get(p.0)) else {
                break;
            };
            let [vx, vy] = p.viewport.unwrap_or([0, 0]);
            rect.x += p.rect.x - f64::from(vx);
            rect.y += p.rect.y - f64::from(vy);
            parent = p.parent;
        }
        rect
    }

    /// `page`'s widgets back to front. Requires a [validated](Self::validate) interface.
    pub fn draw_order(&self, page: PageRef) -> Vec<WidgetRef> {
        self.draw_order_impl(page, false)
    }

    /// Visible widgets on `page` in exact paint order, pruning hidden subtrees
    /// directly under hierarchical parent-tree z-ordering.
    #[must_use]
    pub fn draw_order_visible(&self, page: PageRef) -> Vec<WidgetRef> {
        self.draw_order_impl(page, true)
    }

    fn draw_order_impl(&self, page: PageRef, visible_only: bool) -> Vec<WidgetRef> {
        if let Some(order) = &self.paint_order {
            return order
                .iter()
                .copied()
                .filter(|&w| {
                    self.widgets
                        .get(w.0)
                        .is_some_and(|wd| wd.page == page && (!visible_only || self.visible(w)))
                })
                .collect();
        }
        if self.z_order == ZOrder::Global {
            let mut out: Vec<_> = self
                .widgets
                .iter()
                .enumerate()
                .filter(|&(n, w)| w.page == page && (!visible_only || self.visible(WidgetRef(n))))
                .map(|(n, _)| WidgetRef(n))
                .collect();
            let page_size = self.pages.get(page.0).map(|p| p.size);
            let rank = |w: &Widget| -> i16 {
                // A full-page label/image is page wallpaper: keep it behind a
                // file selector without raising file selectors above ordinary
                // labels and controls.
                let covers_page = page_size.is_some_and(|size| {
                    matches!(w.kind, Kind::Label | Kind::Image)
                        && w.rect.x <= 0.0
                        && w.rect.y <= 0.0
                        && w.rect.width >= size.width
                        && w.rect.height >= size.height
                        && size.width > 0.0
                        && size.height > 0.0
                });
                // A non-full-page picture-only `ui_label` with empty text and
                // visible background art acts as a decorative card/strip
                // backdrop (e.g. Shreddage 3.5 Console's `$ChannelBG0`/`1`).
                // Paint it behind level meters and text labels on the same Z
                // layer while preserving declaration order among sibling
                // picture backdrops (e.g. `$ChannelOutputBG0` over `$ChannelBG0`).
                let picture_backdrop = matches!(w.kind, Kind::Label)
                    && !w.hide.background
                    && w.text.is_empty()
                    && w.value_text.is_none()
                    && w.images.iter().any(|img| img.role == Role::Background);
                if covers_page {
                    1
                } else if picture_backdrop {
                    7
                } else {
                    i16::from(global_paint_rank(&w.kind)) * 2
                }
            };
            out.sort_by_key(|n| {
                let w = self.widgets.get(n.0);
                (w.map(|w| (w.z, rank(w))), n.0)
            });
            return out;
        }
        let root = self.widgets.len();
        let buckets = root + 1;
        let mut counts = vec![0u32; buckets];
        for w in &self.widgets {
            if w.page != page || (visible_only && w.hidden) {
                continue;
            }
            let parent = w.parent.map_or(root, |p| p.0);
            if let Some(c) = counts.get_mut(parent) {
                *c += 1;
            }
        }
        let mut starts = Vec::with_capacity(buckets + 1);
        let mut total = 0usize;
        for &c in &counts {
            starts.push(total);
            total += c as usize;
        }
        starts.push(total);
        let mut flat = vec![WidgetRef(0); total];
        let mut cursor: Vec<usize> = starts.iter().take(buckets).copied().collect();
        for (n, w) in self.widgets.iter().enumerate() {
            if w.page != page || (visible_only && w.hidden) {
                continue;
            }
            let parent = w.parent.map_or(root, |p| p.0);
            if let Some(pos) = cursor.get_mut(parent) {
                if let Some(slot) = flat.get_mut(*pos) {
                    *slot = WidgetRef(n);
                }
                *pos += 1;
            }
        }
        for pair in starts.windows(2) {
            if let [s, e] = *pair
                && e > s + 1
                && let Some(slice) = flat.get_mut(s..e)
            {
                slice.sort_by_key(|w| (self.widgets.get(w.0).map(|w| w.z), w.0));
            }
        }
        let mut out = Vec::with_capacity(if visible_only { total.min(256) } else { total });
        let mut stack: Vec<WidgetRef> = starts
            .get(root)
            .zip(starts.get(root + 1))
            .and_then(|(&s, &e)| flat.get(s..e))
            .map(|slice| slice.iter().rev().copied().collect())
            .unwrap_or_default();
        while let Some(w) = stack.pop() {
            out.push(w);
            if let Some((&s, &e)) = starts.get(w.0).zip(starts.get(w.0 + 1))
                && s < e
                && let Some(slice) = flat.get(s..e)
            {
                stack.extend(slice.iter().rev().copied());
            }
        }
        out
    }

    /// Checks every reference, panel nesting and asset kinds.
    pub fn validate(&self) -> Result<(), Error> {
        let asset = |a: AssetRef, image: bool| match self.assets.get(a.0) {
            None => Err(Error::MissingAsset(a)),
            Some(x) if matches!(x.kind, AssetKind::Image(_)) != image => Err(Error::AssetKind(a)),
            Some(_) => Ok(()),
        };
        for (n, p) in self.pages.iter().enumerate() {
            ensure!(p.size.valid(), Error::PageGeometry(PageRef(n)));
            if let Some(a) = p.background.image {
                asset(a, true)?;
            }
        }
        for (n, a) in self.assets.iter().enumerate() {
            ensure!(
                !matches!(a.kind, AssetKind::Image(m) if m.size.is_some_and(|s| !s.valid())),
                Error::AssetGeometry(AssetRef(n))
            );
        }
        if let Some(order) = &self.paint_order {
            let mut seen = vec![false; self.widgets.len()];
            for &w in order {
                let at = seen.get_mut(w.0).ok_or(Error::MissingWidget(w))?;
                ensure!(!*at, Error::DuplicatePaintWidget(w));
                *at = true;
            }
        }
        for s in &self.styles {
            if let Font::Bitmap(a) | Font::File(a) = s.font {
                asset(a, false)?;
            }
        }
        if let Some(a) = self.icon {
            asset(a, true)?;
        }
        for (n, w) in self.widgets.iter().enumerate() {
            let at = WidgetRef(n);
            ensure!(w.rect.valid(), Error::WidgetGeometry(at));
            ensure!(w.page.0 < self.pages.len(), Error::MissingPage(at));
            if let Binding::SwitchPage(target) = w.binding {
                ensure!(target.0 < self.pages.len(), Error::MissingPage(at));
            }
            ensure!(
                w.style.is_none_or(|s| s.0 < self.styles.len()),
                Error::MissingStyle(at)
            );
            for i in &w.images {
                asset(i.asset, true)?;
            }
            if let Some(m) = w.context_menu {
                ensure!(m.0 < self.widgets.len(), Error::MissingWidget(m));
            }
            if let Some(p) = w.parent {
                let parent = self.widgets.get(p.0).ok_or(Error::MissingParent(at))?;
                ensure!(parent.kind.is_container(), Error::ParentNotPanel(at));
                ensure!(parent.page == w.page, Error::ParentOnOtherPage(at));
            }
            let mut up = w.parent;
            for _ in 0..self.widgets.len() {
                let Some(p) = up else { break };
                up = self
                    .widgets
                    .get(p.0)
                    .ok_or(Error::MissingParent(at))?
                    .parent;
            }
            ensure!(up.is_none(), Error::ParentCycle(at));
            ensure!(self.page_rect(at).valid(), Error::WidgetGeometry(at));
        }
        if let Some(w) = self
            .unsupported
            .iter()
            .filter_map(|u| u.widget)
            .find(|w| w.0 >= self.widgets.len())
        {
            return Err(Error::MissingWidget(w));
        }
        Ok(())
    }
}

define_errors! {
    /// Why an [`Interface`] is malformed.
    pub enum Error {
        PageGeometry(PageRef) => "page {} has invalid geometry",
        WidgetGeometry(WidgetRef) => "widget {} has invalid geometry",
        AssetGeometry(AssetRef) => "asset {} has invalid geometry",
        DuplicatePaintWidget(WidgetRef) => "widget {} repeats in paint order",
        MissingAsset(AssetRef) => "asset {} does not exist",
        AssetKind(AssetRef) => "asset {} is the wrong kind for its use",
        MissingPage(WidgetRef) => "widget {} is on a page that does not exist",
        MissingStyle(WidgetRef) => "widget {} names a text style that does not exist",
        MissingParent(WidgetRef) => "widget {} names a widget that does not exist",
        MissingWidget(WidgetRef) => "widget {} does not exist",
        ParentNotPanel(WidgetRef) => "widget {}'s parent is not a panel",
        ParentOnOtherPage(WidgetRef) => "widget {}'s parent is on another page",
        ParentCycle(WidgetRef) => "widget {} is inside itself",
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn kontakt_picture_strip_uses_all_six_responsive_states() {
        assert_eq!(
            [false, true]
                .into_iter()
                .flat_map(|on| {
                    [(false, false), (true, true), (false, true)]
                        .map(|(held, hover)| kontakt_picture_frame(on, held, hover, 6))
                })
                .collect::<Vec<_>>(),
            [0, 2, 4, 1, 3, 5]
        );
        for frames in 0..=2 {
            assert_eq!(
                kontakt_picture_frame(true, true, true, frames),
                frames.saturating_sub(1)
            );
            assert_eq!(kontakt_picture_frame(false, false, true, frames), 0);
        }
    }
    use super::*;

    #[test]
    fn value_format_policies_format_fixed_and_compact_readouts() {
        let display = Display {
            ratio: 100.,
            unit: "dB".into(),
            format: ValueFormat::FixedPrecision,
        };
        assert_eq!(display.format_value(123., true), "1.23 dB");
        assert_eq!(display.format_value(123., false), "1.23 dB");
        assert_eq!(
            Display {
                ratio: 0.,
                unit: String::new(),
                format: ValueFormat::FixedPrecision,
            }
            .format_value(1.125, false),
            "1.12"
        );
        let compact = Display {
            format: ValueFormat::CompactTrimmed,
            ..Display::default()
        };
        assert_eq!(compact.format_value(1.125, false), "1.125");
        assert_eq!(compact.format_value(1.6, true), "2");
    }

    #[test]
    fn falcon_units_read_as_the_reference_lists_them() {
        let at = |unit: &str, v: f64| {
            Display {
                ratio: 0.,
                unit: unit.into(),
                format: ValueFormat::CompactTrimmed,
            }
            .format_value(v, false)
        };
        assert_eq!(at("Seconds", 0.25), "250 ms");
        assert_eq!(at("Hertz", 2500.), "2.5 kHz");
        assert_eq!(at("Cents", 50.), "50 ct");
        assert_eq!(at("Cents", 250.), "2.5 st");
        assert_eq!(at("Megabyte", 12.), "12 MB");
        assert_eq!(at("MidiKey", 60.), "C3");
        assert_eq!(at("MidiKey", 21.), "A-1");
    }

    #[test]
    fn binding_uses_tiny_and_fixed_authored_widget_ranges() {
        let binding = ParamBinding::with_map(
            ir::Scope::Instrument,
            ir::ParamAddr::Volume,
            ParamMap::Linear { min: 0., max: 1. },
        );
        let tiny = Some(Range {
            min: 0.,
            max: 1e-16,
            ..Range::default()
        });
        assert_eq!(binding.to_physical(1e-16, tiny), 1.);
        assert_eq!(binding.from_physical(0.5, tiny), 5e-17);
        let fixed = Some(Range {
            min: 0.25,
            max: 0.25,
            ..Range::default()
        });
        assert_eq!(binding.to_physical(0.25, fixed), 0.);
        assert_eq!(binding.from_physical(0.75, fixed), 0.25);
        assert_eq!(binding.to_physical(0.25, None), 0.25);
    }

    #[test]
    fn binding_returns_declared_physical_endpoints_exactly() {
        for (map, end) in [
            (ParamMap::Linear { min: 1e20, max: 1. }, 1.),
            (
                ParamMap::Power {
                    min: 1e20,
                    max: 1.,
                    exponent: 2.,
                },
                1.,
            ),
            (
                ParamMap::Exponential {
                    min: 1e20,
                    max: -1.,
                },
                -1.,
            ),
            (ParamMap::Exponential { min: 1e20, max: 1. }, 1.),
        ] {
            let binding = ParamBinding::with_map(ir::Scope::Instrument, ir::ParamAddr::Volume, map);
            assert_eq!(binding.to_physical(0., None), 1e20);
            assert_eq!(binding.to_physical(1., None), end);
        }
    }

    #[test]
    fn invalid_power_exponents_are_linear_in_both_directions() {
        for exponent in [-1.0, 0.0, f32::INFINITY, f32::NAN] {
            let binding = ParamBinding::with_map(
                ir::Scope::Instrument,
                ir::ParamAddr::Volume,
                ParamMap::Power {
                    min: 0.0,
                    max: 2.0,
                    exponent,
                },
            );
            assert_eq!(binding.to_physical(0.25, None), 0.5);
            assert_eq!(binding.from_physical(0.5, None), 0.25);
        }
    }

    #[test]
    fn inverse_respects_distinct_tiny_endpoints() {
        for map in [
            ParamMap::Linear {
                min: 0.0,
                max: 1e-16,
            },
            ParamMap::Exponential {
                min: 1e-17,
                max: 1e-16,
            },
            ParamMap::Power {
                min: 0.0,
                max: 1e-16,
                exponent: 2.0,
            },
        ] {
            let binding = ParamBinding::with_map(ir::Scope::Instrument, ir::ParamAddr::Volume, map);
            assert_eq!(
                binding.from_physical(binding.to_physical(1.0, None), None),
                1.0
            );
            assert_eq!(binding.from_physical(f32::NAN, None), 0.0);
        }
    }

    #[test]
    fn param_binding_maps_direct_linear_exponential_and_power_curves() {
        let range = Some(Range {
            min: 0.0,
            max: 100.0,
            default: 50.0,
            step: None,
        });
        let direct = ParamBinding::new(ir::Scope::Instrument, ir::ParamAddr::Volume);
        assert!((direct.to_physical(-6.0, range) - -6.0).abs() < 1e-6);
        assert!((direct.from_physical(-6.0, range) - -6.0).abs() < 1e-6);

        let linear = ParamBinding::with_map(
            ir::Scope::Instrument,
            ir::ParamAddr::Pan,
            ParamMap::Linear {
                min: -1.0,
                max: 1.0,
            },
        );
        assert!((linear.to_physical(50.0, range) - 0.0).abs() < 1e-6);
        assert!((linear.from_physical(0.5, range) - 75.0).abs() < 1e-5);

        let exp = ParamBinding::with_map(
            ir::Scope::Group(0),
            ir::ParamAddr::FilterCutoff { insert: 0 },
            ParamMap::Exponential {
                min: 20.0,
                max: 20_000.0,
            },
        );
        let mid_hz = exp.to_physical(50.0, range);
        assert!((mid_hz - (20.0_f32 * 20_000.0_f32).sqrt()).abs() < 1e-2);
        assert!((exp.from_physical(mid_hz, range) - 50.0).abs() < 1e-4);

        let power = ParamBinding::with_map(
            ir::Scope::Group(0),
            ir::ParamAddr::FilterResonance { insert: 0 },
            ParamMap::Power {
                min: 0.0,
                max: 1.0,
                exponent: 2.0,
            },
        );
        assert!((power.to_physical(50.0, range) - 0.25).abs() < 1e-6);
        assert!((power.from_physical(0.25, range) - 50.0).abs() < 1e-4);
    }

    fn image(path: &str, frames: u32) -> Asset {
        Asset {
            path: path.into(),
            kind: AssetKind::Image(ImageMeta {
                frames,
                ..ImageMeta::default()
            }),
        }
    }

    /// Wallpaper, a panel with a background picture holding a strip knob, and a loose label.
    fn sample() -> Interface {
        let page = PageRef(0);
        let mut panel = Widget::new("$panel", page, Rect::new(10, 20, 200, 100), Kind::Panel);
        panel
            .images
            .push(ImageUse::new(AssetRef(1), Role::Background));
        panel.z = 1;
        let mut knob = Widget::new(
            "$cutoff",
            page,
            Rect::new(5, 6, 40, 40),
            Kind::Knob {
                range: Range {
                    max: 1_000_000.0,
                    ..Range::default()
                },
                display: Display::default(),
            },
        );
        knob.parent = Some(WidgetRef(0));
        knob.binding = Binding::Control(ControlId(7));
        knob.images.push(ImageUse::new(AssetRef(2), Role::Strip));
        let label = Widget::new("$title", page, Rect::new(0, 0, 100, 20), Kind::Label);
        Interface {
            source: Source::Ksp { slot: 0 },
            z_order: ZOrder::Global,
            stock_skin: StockSkin::Kontakt,
            pages: vec![Page {
                name: "Main".into(),
                size: Size {
                    width: 633.0,
                    height: 400.0,
                },
                background: Background {
                    image: Some(AssetRef(0)),
                    ..Background::default()
                },

                ..Page::default()
            }],
            widgets: vec![panel, knob, label],
            assets: vec![
                image("wallpaper.png", 1),
                image("panel_bg.png", 1),
                image("knob.png", 101),
            ],
            ..Interface::default()
        }
    }

    #[test]
    fn kontra_keeps_wallpaper_and_backgrounds_only() {
        let ui = sample();
        ui.validate().unwrap();
        assert_eq!(ui.needed_assets(Presentation::Original), [true, true, true]);
        assert_eq!(ui.needed_assets(Presentation::Kontra), [true, true, false]);
    }

    #[test]
    fn ksp_child_z_layer_crosses_parent_boundaries() {
        let mut ui = sample();
        ui.widgets[1].z = 5;
        ui.widgets[2].z = 2;
        assert_eq!(
            ui.draw_order(PageRef(0)),
            [WidgetRef(0), WidgetRef(2), WidgetRef(1)]
        );
        ui.widgets[1].z = 2;
        assert_eq!(
            ui.draw_order(PageRef(0)),
            [WidgetRef(0), WidgetRef(2), WidgetRef(1)],
            "a label remains behind a knob within the same Kontakt layer"
        );
        ui.widgets[0].hidden = true;
        assert!(
            !ui.visible(WidgetRef(1)),
            "global layers retain inherited hiding"
        );
    }

    #[test]
    fn kontakt_layers_use_native_type_priority_before_declaration_order() {
        let mut ui = sample();
        ui.widgets = vec![
            Widget::new(
                "menu",
                PageRef(0),
                Rect::new(0, 0, 20, 20),
                Kind::Menu { items: vec![] },
            ),
            Widget::new(
                "slider",
                PageRef(0),
                Rect::new(0, 0, 20, 20),
                Kind::Slider {
                    range: Range::default(),
                    orientation: Orientation::Vertical,
                },
            ),
            Widget::new(
                "first-label",
                PageRef(0),
                Rect::new(0, 0, 20, 20),
                Kind::Label,
            ),
            Widget::new(
                "second-label",
                PageRef(0),
                Rect::new(0, 0, 20, 20),
                Kind::Label,
            ),
            Widget::new(
                "meter",
                PageRef(0),
                Rect::new(0, 0, 20, 20),
                Kind::LevelMeter {
                    orientation: Orientation::Vertical,
                    channel: None,
                    bus: None,
                },
            ),
        ];
        // NI's documented top-to-bottom priority is Menu, Slider, Label, Meter.
        // The two labels retain their declaration-order tie break.
        assert_eq!(
            ui.draw_order(PageRef(0)),
            [
                WidgetRef(4),
                WidgetRef(2),
                WidgetRef(3),
                WidgetRef(1),
                WidgetRef(0)
            ]
        );
        ui.widgets[4].z = 1;
        assert_eq!(
            ui.draw_order(PageRef(0)),
            [
                WidgetRef(2),
                WidgetRef(3),
                WidgetRef(1),
                WidgetRef(0),
                WidgetRef(4)
            ]
        );
        ui.z_order = ZOrder::Global;
        assert_eq!(
            ui.draw_order(PageRef(0)),
            [
                WidgetRef(2),
                WidgetRef(3),
                WidgetRef(1),
                WidgetRef(0),
                WidgetRef(4)
            ]
        );
    }

    #[test]
    fn file_selector_draws_above_full_page_background_labels_only() {
        let mut ui = sample();
        let page = ui.pages[0].size;
        if let Some(label) = ui.widgets.get_mut(2) {
            label.rect = Rect::new(0, 0, page.width.ceil() as u32, page.height.ceil() as u32);
        }
        ui.widgets.push(Widget::new(
            "browser",
            PageRef(0),
            Rect::new(0, 0, 20, 20),
            Kind::FileSelector {
                base_path: None,
                files: Files::Midi,
                column_width: None,
                tops: Vec::new(),
            },
        ));
        let order = ui.draw_order(PageRef(0));
        let browser = order.iter().position(|w| w.0 == 3).unwrap();
        let label = order.iter().position(|w| w.0 == 2).unwrap();
        assert!(
            browser > label,
            "file selector is above full-page wallpaper labels: {order:?}"
        );
        ui.widgets[2].rect = Rect::new(0, 0, 20, 20);
        ui.widgets.push(Widget::new(
            "small_label",
            PageRef(0),
            Rect::new(0, 0, 20, 20),
            Kind::Label,
        ));
        let order = ui.draw_order(PageRef(0));
        let browser = order.iter().position(|w| w.0 == 3).unwrap();
        let small = order.iter().position(|w| w.0 == 4).unwrap();
        assert!(
            browser < small,
            "ordinary labels keep their native priority above file selectors: {order:?}"
        );
    }

    #[test]
    fn picture_backdrop_labels_paint_behind_text_labels_and_level_meters() {
        // Reproduces Shreddage 3.5 Console (slot 1): `$ChannelName0` ("DI") and
        // `$ChannelLeftLevel0` are declared before `$ChannelBG0` (opaque
        // picture-only backdrop label), while `$ChannelOutputBG0` (sibling
        // picture label) is declared after `$ChannelBG0`. All share `z == 0`.
        let mut ui = sample();
        let page = PageRef(0);
        ui.z_order = ZOrder::Global;
        let page_size = ui.pages[0].size;

        let mut bg = Widget::new(
            "$BG",
            page,
            Rect::new(0, 0, page_size.width as u32, page_size.height as u32),
            Kind::Label,
        );
        bg.images.push(ImageUse::new(AssetRef(0), Role::Background));

        let mut name = Widget::new(
            "$ChannelName0",
            page,
            Rect::new(27, 580, 70, 15),
            Kind::Label,
        );
        name.text = "DI".into();
        name.hide.background = true;

        let meter = Widget::new(
            "$ChannelLeftLevel0",
            page,
            Rect::new(43, 432, 3, 129),
            Kind::LevelMeter {
                orientation: Orientation::Vertical,
                channel: Some(0),
                bus: Some(1),
            },
        );

        let mut channel_bg = Widget::new(
            "$ChannelBG0",
            page,
            Rect::new(6, 153, 107, 449),
            Kind::Label,
        );
        channel_bg
            .images
            .push(ImageUse::new(AssetRef(1), Role::Background));

        let mut output_bg = Widget::new(
            "$ChannelOutputBG0",
            page,
            Rect::new(13, 535, 22, 28),
            Kind::Label,
        );
        output_bg
            .images
            .push(ImageUse::new(AssetRef(1), Role::Background));

        let mut status_bar = Widget::new("$Display", page, Rect::new(0, 617, 600, 20), Kind::Label);
        status_bar.text = "Console v2.0".into();
        status_bar
            .images
            .push(ImageUse::new(AssetRef(1), Role::Background));

        let slider = Widget::new(
            "$ChannelVolume0",
            page,
            Rect::new(49, 430, 22, 134),
            Kind::Slider {
                range: Range::default(),
                orientation: Orientation::Vertical,
            },
        );

        ui.widgets = vec![bg, name, meter, channel_bg, output_bg, status_bar, slider];
        // Expected back-to-front:
        // 0 ($BG, covers_page=1)
        // -> 3 ($ChannelBG0, picture_backdrop=7, decl 3)
        // -> 4 ($ChannelOutputBG0, picture_backdrop=7, decl 4)
        // -> 2 ($ChannelLeftLevel0, LevelMeter=8)
        // -> 1 ($ChannelName0, text Label=10, decl 1)
        // -> 5 ($Display, picture+text Label=10, decl 5)
        // -> 6 ($ChannelVolume0, Slider=14)
        assert_eq!(
            ui.draw_order(page),
            [
                WidgetRef(0),
                WidgetRef(3),
                WidgetRef(4),
                WidgetRef(2),
                WidgetRef(1),
                WidgetRef(5),
                WidgetRef(6),
            ]
        );

        // Explicit CONTROL_PAR_Z_LAYER still overrides same-layer paint rank.
        ui.widgets[3].z = 1;
        assert_eq!(
            ui.draw_order(page).last().copied(),
            Some(WidgetRef(3)),
            "explicit z_layer=1 lifts a picture backdrop above z=0 widgets"
        );
    }

    #[test]
    fn sibling_local_panels_draw_before_children_and_by_z() {
        let mut ui = sample();
        ui.z_order = ZOrder::SiblingLocal;
        // Label (z 0) before the panel (z 1); the knob straight after its panel.
        assert_eq!(
            ui.draw_order(PageRef(0)),
            [WidgetRef(2), WidgetRef(0), WidgetRef(1)]
        );
        assert_eq!(ui.page_rect(WidgetRef(1)), Rect::new(15, 26, 40, 40));
    }

    #[test]
    fn hidden_panel_hides_children() {
        let mut ui = sample();
        assert!(ui.visible(WidgetRef(1)));
        ui.widgets[0].hidden = true;
        assert!(!ui.visible(WidgetRef(1)));
    }

    #[test]
    fn rejects_bad_nesting() {
        let mut ui = sample();
        ui.widgets[2].parent = Some(WidgetRef(1));
        assert_eq!(ui.validate(), Err(Error::ParentNotPanel(WidgetRef(2))));
        let mut ui = sample();
        ui.widgets[0].parent = Some(WidgetRef(0));
        assert_eq!(ui.validate(), Err(Error::ParentCycle(WidgetRef(0))));
        let mut ui = sample();
        ui.styles.push(TextStyle {
            font: Font::Bitmap(AssetRef(2)),
            size: None,
            color: Rgba::rgb(0),
            align: Align::Left,
            ..TextStyle::default()
        });
        assert_eq!(ui.validate(), Err(Error::AssetKind(AssetRef(2))));
    }

    #[test]
    fn authored_order_preserves_ids_and_explicit_empty_traversal() {
        let mut ui = sample();
        let declarations = ui.widgets.clone();
        ui.paint_order = Some(vec![WidgetRef(2), WidgetRef(0), WidgetRef(1)]);
        assert_eq!(ui.validate(), Ok(()));
        assert_eq!(ui.draw_order(PageRef(0)), ui.paint_order.clone().unwrap());
        assert_eq!(ui.widgets, declarations);
        ui.paint_order = Some(vec![]);
        assert!(ui.draw_order(PageRef(0)).is_empty());
        ui.paint_order = Some(vec![WidgetRef(1), WidgetRef(1)]);
        assert_eq!(
            ui.validate(),
            Err(Error::DuplicatePaintWidget(WidgetRef(1)))
        );
        ui.paint_order = Some(vec![WidgetRef(3)]);
        assert_eq!(ui.validate(), Err(Error::MissingWidget(WidgetRef(3))));
    }

    #[test]
    fn fractional_geometry_is_finite_through_parent_resolution() {
        let mut ui = sample();
        ui.widgets[0].rect.x = 10.25;
        ui.widgets[1].rect.x = 5.125;
        assert_eq!(ui.validate(), Ok(()));
        assert_eq!(ui.page_rect(WidgetRef(1)).x, 15.375);
        ui.widgets[1].rect.width = -0.25;
        assert_eq!(ui.validate(), Err(Error::WidgetGeometry(WidgetRef(1))));
        ui.widgets[1].rect.width = f64::NAN;
        assert_eq!(ui.validate(), Err(Error::WidgetGeometry(WidgetRef(1))));
        ui.widgets[1].rect.width = 40.;
        ui.pages[0].size.height = f64::INFINITY;
        assert_eq!(ui.validate(), Err(Error::PageGeometry(PageRef(0))));
        ui.pages[0].size.height = 400.;
        ui.widgets[0].rect.x = f64::MAX;
        ui.widgets[1].rect.x = f64::MAX;
        assert_eq!(ui.validate(), Err(Error::WidgetGeometry(WidgetRef(1))));
        ui.widgets[0].rect.x = 10.;
        ui.widgets[1].rect.x = 5.;
        if let AssetKind::Image(meta) = &mut ui.assets[0].kind {
            meta.size = Some(Size {
                width: f64::NAN,
                height: 10.,
            });
        }
        assert_eq!(ui.validate(), Err(Error::AssetGeometry(AssetRef(0))));
    }

    #[test]
    fn velocity_from_is_monotonic_and_clamped_to_midi_range() {
        // Center: dead center is loudest, distance toward edge decreases velocity.
        let c = VelocityFrom::Center;
        assert_eq!(c.velocity(0.5, 0.5), 127);
        assert!(c.velocity(0.5, 0.5) > c.velocity(0.75, 0.5));
        assert!(c.velocity(0.75, 0.5) > c.velocity(1.0, 0.5));
        assert!(c.velocity(0.0, 0.0) >= 1);
        assert_eq!(c.velocity(f64::NAN, f64::INFINITY), 127);

        // Vertical & Horizontal: strictly increasing along axis, spanning 1..=127.
        assert_eq!(VelocityFrom::Vertical.velocity(0.5, 0.0), 1);
        assert_eq!(VelocityFrom::Vertical.velocity(0.5, 1.0), 127);
        assert!(
            VelocityFrom::Vertical.velocity(0.5, 0.8) > VelocityFrom::Vertical.velocity(0.5, 0.2)
        );
        assert_eq!(VelocityFrom::Horizontal.velocity(0.0, 0.5), 1);
        assert_eq!(VelocityFrom::Horizontal.velocity(1.0, 0.5), 127);

        // Fixed: clamped to 1..=127.
        assert_eq!(VelocityFrom::Fixed(0).velocity(0.5, 0.5), 1);
        assert_eq!(VelocityFrom::Fixed(96).velocity(0.1, 0.9), 96);
        assert_eq!(VelocityFrom::Fixed(200).velocity(0.5, 0.5), 127);
    }

    #[test]
    fn highlight_and_alpha_hit_shape_validate_cleanly() {
        let mut ui = sample();
        ui.widgets[1].images.push(
            ImageUse::new(AssetRef(1), Role::Highlight)
                .with_hit_shape(HitShape::Alpha { threshold: 220 }),
        );
        ui.widgets[1].binding = Binding::Note {
            key: 38,
            velocity: VelocityFrom::Center,
        };
        ui.widgets[2].binding = Binding::Rebuild {
            option: "drum.Snare".into(),
            value: "14LBB1".into(),
        };
        ui.widgets[1].context_menu = Some(WidgetRef(2));
        assert_eq!(ui.validate(), Ok(()));
        assert_eq!(ui.needed_assets(Presentation::Kontra), [true, true, false]);
        ui.widgets[1].context_menu = Some(WidgetRef(99));
        assert_eq!(ui.validate(), Err(Error::MissingWidget(WidgetRef(99))));
    }

    #[test]
    fn draw_order_visible_matches_filtered_csr_order_and_prunes_hidden_subtrees() {
        let mut ui = Interface::default();
        ui.pages.push(Page {
            size: Size {
                width: 400.,
                height: 300.,
            },
            ..Default::default()
        });
        // 0: visible root panel (z = 2)
        let mut p_vis = Widget::new(
            "vis_panel",
            PageRef(0),
            Rect::new(0, 0, 200, 200),
            Kind::Panel,
        );
        p_vis.z = 2;
        ui.widgets.push(p_vis);
        // 1: hidden root panel (z = 1) with unhidden children that must be pruned
        let mut p_hid = Widget::new(
            "hid_panel",
            PageRef(0),
            Rect::new(0, 0, 200, 200),
            Kind::Panel,
        );
        p_hid.z = 1;
        p_hid.hidden = true;
        ui.widgets.push(p_hid);
        // 2: child of hidden panel (not itself hidden)
        let mut c_hid = Widget::new(
            "hid_child",
            PageRef(0),
            Rect::new(10, 10, 20, 20),
            Kind::Label,
        );
        c_hid.parent = Some(WidgetRef(1));
        ui.widgets.push(c_hid);
        // 3: child of visible panel (z = 5)
        let mut c_hi = Widget::new("vis_hi", PageRef(0), Rect::new(10, 10, 20, 20), Kind::Label);
        c_hi.parent = Some(WidgetRef(0));
        c_hi.z = 5;
        ui.widgets.push(c_hi);
        // 4: child of visible panel (z = 1)
        let mut c_lo = Widget::new("vis_lo", PageRef(0), Rect::new(30, 10, 20, 20), Kind::Label);
        c_lo.parent = Some(WidgetRef(0));
        c_lo.z = 1;
        ui.widgets.push(c_lo);

        for z_order in [ZOrder::default(), ZOrder::Global] {
            ui.z_order = z_order;
            let expected: Vec<WidgetRef> = ui
                .draw_order(PageRef(0))
                .into_iter()
                .filter(|&w| ui.visible(w))
                .collect();
            assert_eq!(ui.draw_order_visible(PageRef(0)), expected);
            assert!(!expected.contains(&WidgetRef(1)));
            assert!(!expected.contains(&WidgetRef(2)));
        }
    }

    #[test]
    fn native_interface_with_macro_switch_page_and_param_roundtrips_json() {
        let mut iface = Interface {
            source: Source::Generated,
            performance: true,
            stock_skin: StockSkin::Minimal,
            text_policy: TextPolicy::FALCON_LUA,
            pages: vec![
                Page {
                    name: "Main".into(),
                    size: Size {
                        width: 640.0,
                        height: 360.0,
                    },
                    ..Default::default()
                },
                Page {
                    name: "FX".into(),
                    size: Size {
                        width: 640.0,
                        height: 360.0,
                    },
                    ..Default::default()
                },
            ],
            assets: vec![Asset {
                path: "bg.png".into(),
                kind: AssetKind::Image(ImageMeta::default()),
            }],
            ..Default::default()
        };
        iface.set_image_fit(AssetRef(0), ImageFit::Contain);

        let mut macro_knob = Widget::new(
            "macro_0",
            PageRef(0),
            Rect::new(24, 48, 64, 64),
            Kind::Knob {
                range: Range {
                    min: 0.0,
                    max: 1.0,
                    default: 0.5,
                    step: Some(0.01),
                },
                display: Display::default(),
            },
        );
        macro_knob.binding = Binding::Macro(0);
        iface.widgets.push(macro_knob);

        let mut page_btn = Widget::new(
            "fx_tab",
            PageRef(0),
            Rect::new(100, 8, 80, 24),
            Kind::Button { momentary: false },
        );
        page_btn.binding = Binding::SwitchPage(PageRef(1));
        iface.widgets.push(page_btn);

        let mut param_slider = Widget::new(
            "cutoff",
            PageRef(1),
            Rect::new(24, 48, 120, 24),
            Kind::Slider {
                range: Range {
                    min: 20.0,
                    max: 20_000.0,
                    default: 1000.0,
                    step: None,
                },
                orientation: Orientation::Horizontal,
            },
        );
        param_slider.binding = Binding::Param(ParamBinding::with_map(
            ir::Scope::Group(0),
            ir::ParamAddr::FilterCutoff { insert: 0 },
            ParamMap::Exponential {
                min: 20.0,
                max: 20_000.0,
            },
        ));
        param_slider.wave_view_request = Some(WaveViewRequest {
            sample: WaveViewSample::Manual("piano.wav".into()),
            ..Default::default()
        });
        param_slider.meter_request = Some(MeterRequest {
            element_id: 1,
            element_node: 2,
            scope: MeterScope::Program,
            bus_id: 0,
            use_output: true,
            display_as_mono: false,
        });
        iface.widgets.push(param_slider);

        assert_eq!(iface.validate(), Ok(()));
        let json = serde_json::to_string(&iface).unwrap();
        let decoded: Interface = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, iface);
        assert_eq!(StockSkin::Kontakt, StockSkin::Classic);
    }

    #[test]
    fn validate_rejects_switch_page_out_of_bounds() {
        let mut iface = Interface {
            pages: vec![Page {
                name: "Only".into(),
                size: Size {
                    width: 400.0,
                    height: 200.0,
                },
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut btn = Widget::new(
            "bad_tab",
            PageRef(0),
            Rect::new(0, 0, 50, 20),
            Kind::Button { momentary: false },
        );
        btn.binding = Binding::SwitchPage(PageRef(2));
        iface.widgets.push(btn);
        assert_eq!(iface.validate(), Err(Error::MissingPage(WidgetRef(0))));
    }
}
