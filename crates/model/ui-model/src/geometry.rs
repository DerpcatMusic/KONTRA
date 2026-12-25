use std::collections::hash_map::Entry;

use super::*;

/// How pointer hit-testing tests a widget that draws an image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HitShape {
    /// The widget's bounding rectangle.
    #[default]
    Rect,
    /// Pixels whose image alpha is at least `threshold` (`0..=255`).
    Alpha { threshold: u8 },
}

/// How an image scales within its drawn bounding rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageFit {
    /// Stretch non-uniformly to fill the target rectangle.
    #[default]
    Fill,
    /// Scale uniformly to fit inside the target rectangle, preserving aspect ratio.
    Contain,
    /// Scale uniformly to cover the target rectangle, preserving aspect ratio.
    Cover,
    /// Draw at intrinsic pixel size without scaling.
    Intrinsic,
}

/// A bitmap a widget is drawn with, and what it is for.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageUse {
    pub asset: AssetRef,
    pub role: Role,
    /// A fixed frame (`PICTURE_STATE`); `None` lets the value choose.
    pub frame: Option<u32>,
    /// Which of the widget's parts it draws (XY pad cursor index; 0 otherwise).
    pub part: u32,
    /// Source-pixel `[x, y]` inset inside the widget bounds before drawing.
    pub inset: [f32; 2],
    /// How this image selects its active strip frame.
    pub strip_mode: StripMode,
    /// Pointer hit shape for this image (default: bounding rectangle).
    pub hit_shape: HitShape,
}

impl ImageUse {
    pub const fn new(asset: AssetRef, role: Role) -> Self {
        Self {
            asset,
            role,
            frame: None,
            part: 0,
            inset: [0.0, 0.0],
            strip_mode: StripMode::Value,
            hit_shape: HitShape::Rect,
        }
    }

    /// Returns this image use with an explicit pointer hit shape.
    #[must_use]
    pub const fn with_hit_shape(mut self, hit_shape: HitShape) -> Self {
        self.hit_shape = hit_shape;
        self
    }
}

/// What an image does for its widget; decides what [`Presentation::Kontra`] keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    /// Static artwork kept in both presentations (panel/label background, logo).
    Background,
    /// Animation frames of a control's value (knob/slider/button/switch strip).
    Strip,
    /// Separately drawn moving part: slider handle, XY cursor, meter fill.
    Handle,
    Pressed,
    Hover,
    HoverPressed,
    /// Overlay drawn on top of the widget's artwork while hovered or pressed.
    Highlight,
}

impl Role {
    /// Whether vector controls replace this image.
    pub fn replaced_by_vector(self) -> bool {
        !matches!(self, Self::Background | Self::Highlight)
    }
}

/// A file the interface draws with, loaded on demand by the renderer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    /// Library-relative resource path, e.g. `"pictures/knob_big.png"`.
    pub path: String,
    pub kind: AssetKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum AssetKind {
    Image(ImageMeta),
    BitmapFont,
    TrueTypeFont,
}

/// Layout of an image, from source metadata.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImageMeta {
    pub frames: u32,
    pub axis: Orientation,
    pub alpha: bool,
    pub size: Option<Size>,
    pub stretch: [bool; 2],
    pub margins: Margins,
}

impl Default for ImageMeta {
    fn default() -> Self {
        Self {
            frames: 1,
            axis: Orientation::Vertical,
            alpha: true,
            size: None,
            stretch: [false; 2],
            margins: Margins::default(),
        }
    }
}

/// 6-state switch/button/dropdown strips: off, on, off/on pressed, off/on hover.
/// Short legacy strips fall back to off/on; a held pointer wins over hover.
pub fn kontakt_picture_frame(on: bool, held: bool, hovered: bool, frames: usize) -> usize {
    let modifier = if frames < 6 {
        0
    } else if held {
        2
    } else if hovered {
        4
    } else {
        0
    };
    (usize::from(on) + modifier).min(frames.saturating_sub(1))
}

/// Fixed edges of a stretchable image, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Margins {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub font: Font,
    /// Pixel size; `None` for the font's own.
    pub size: Option<f32>,
    /// Variable-font weight axis (`wght`, e.g. `600.0`, `700.0`); `None` uses the face default.
    pub weight: Option<f32>,
    /// Optional per-style horizontal `[left, right]` inset in source pixels, overriding [`TextPolicy`].
    pub inset: Option<[f32; 2]>,
    pub color: Rgba,
    pub align: Align,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Font {
    /// The renderer's interface face.
    #[default]
    Default,
    /// A source's numbered stock font (`$CONTROL_PAR_FONT_TYPE` 0..=25).
    Stock(i32),
    /// A font named by the source.
    Named(String),
    /// A bitmap font asset. [`Presentation::Kontra`] draws [`Font::Default`] instead.
    Bitmap(AssetRef),
    File(AssetRef),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Align {
    Left,
    #[default]
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    /// Opaque, from `0xRRGGBB`.
    pub const fn rgb(packed: u32) -> Self {
        Self {
            r: (packed >> 16) as u8,
            g: (packed >> 8) as u8,
            b: packed as u8,
            a: 255,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub(super) fn valid(self) -> bool {
        self.width.is_finite() && self.height.is_finite() && self.width >= 0. && self.height >= 0.
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Self {
        Self {
            x: x as f64,
            y: y as f64,
            width: width as f64,
            height: height as f64,
        }
    }

    pub(super) fn valid(self) -> bool {
        [
            self.x,
            self.y,
            self.width,
            self.height,
            self.x + self.width,
            self.y + self.height,
        ]
        .into_iter()
        .all(f64::is_finite)
            && self.width >= 0.
            && self.height >= 0.
    }
}

/// Source UI meaning with no IR representation, e.g. an unknown control property.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unsupported {
    pub widget: Option<WidgetRef>,
    pub feature: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MenuItem {
    pub text: String,
    pub value: i32,
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuNode {
    pub label: String,
    pub item_index: Option<usize>,
    pub children: Vec<MenuNode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuHierarchyError {
    EmptySegment,
    DuplicatePath,
    LeafIsAlsoBranch,
    RendererLimit,
}

/// Slash-delimited menu hierarchy, preserving original item indices and order.
/// Ambiguous cases return an explicit error rather than choosing a value silently.
pub fn menu_hierarchy(items: &[MenuItem]) -> Result<Vec<MenuNode>, MenuHierarchyError> {
    struct Node {
        label: String,
        item_index: Option<usize>,
        children: Vec<usize>,
    }

    fn materialize(at: usize, nodes: &mut [Node]) -> Option<MenuNode> {
        let node = nodes.get_mut(at)?;
        let label = std::mem::take(&mut node.label);
        let item_index = node.item_index;
        let children = std::mem::take(&mut node.children)
            .into_iter()
            .filter_map(|child| materialize(child, nodes))
            .collect();
        Some(MenuNode {
            label,
            item_index,
            children,
        })
    }

    let mut roots = Vec::new();
    let mut nodes = Vec::<Node>::new();
    let mut lookup = std::collections::HashMap::<(Option<usize>, &str), usize>::new();

    for (item_index, item) in items.iter().enumerate().filter(|(_, item)| item.visible) {
        let parts: Vec<_> = item.text.split('/').take(33).collect();
        if parts.iter().any(|part| part.is_empty()) {
            return Err(MenuHierarchyError::EmptySegment);
        }
        if parts.len() > 32 {
            return Err(MenuHierarchyError::RendererLimit);
        }
        let mut parent = None;
        for (depth, &label) in parts.iter().enumerate() {
            let at = match lookup.entry((parent, label)) {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(slot) => {
                    if nodes.len() >= 16_384 {
                        return Err(MenuHierarchyError::RendererLimit);
                    }
                    let at = nodes.len();
                    nodes.push(Node {
                        label: label.into(),
                        item_index: None,
                        children: Vec::new(),
                    });
                    slot.insert(at);
                    if let Some(p) = parent.and_then(|p| nodes.get_mut(p)) {
                        p.children.push(at);
                    } else {
                        roots.push(at);
                    }
                    at
                }
            };
            let Some(node) = nodes.get_mut(at) else {
                break;
            };
            if depth + 1 == parts.len() {
                if node.item_index.is_some() {
                    return Err(MenuHierarchyError::DuplicatePath);
                }
                if !node.children.is_empty() {
                    return Err(MenuHierarchyError::LeafIsAlsoBranch);
                }
                node.item_index = Some(item_index);
                break;
            }
            if node.item_index.is_some() {
                return Err(MenuHierarchyError::LeafIsAlsoBranch);
            }
            parent = Some(at);
        }
    }

    Ok(roots
        .into_iter()
        .filter_map(|at| materialize(at, &mut nodes))
        .collect())
}

/// How a click inside a note trigger derives its MIDI velocity (`1..=127`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VelocityFrom {
    /// Fixed MIDI velocity (clamped to `1..=127`).
    Fixed(u8),
    /// Radial distance from the widget center (center = loudest, rim = softer).
    #[default]
    Center,
    /// Vertical position inside the widget (bottom = loudest, top = softest).
    Vertical,
    /// Horizontal position inside the widget (right = loudest, left = softest).
    Horizontal,
}

impl VelocityFrom {
    /// Maps normalized widget-local coordinates `(u, v)` in `0.0..=1.0` to a MIDI velocity `1..=127`.
    #[must_use]
    pub fn velocity(self, u: f64, v: f64) -> u8 {
        let u = if u.is_finite() {
            u.clamp(0.0, 1.0)
        } else {
            0.5
        };
        let v = if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.5
        };
        match self {
            Self::Fixed(vel) => vel.clamp(1, 127),
            Self::Center => {
                let r = ((u - 0.5).hypot(v - 0.5) * 2.0).clamp(0.0, 1.0);
                (127.0 - r * 100.0).round().clamp(1.0, 127.0) as u8
            }
            Self::Vertical => (1.0 + v * 126.0).round().clamp(1.0, 127.0) as u8,
            Self::Horizontal => (1.0 + u * 126.0).round().clamp(1.0, 127.0) as u8,
        }
    }
}

/// What a widget shows and edits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Binding {
    #[default]
    None,
    Control(ControlId),
    Variable {
        script: u8,
        name: String,
    },
    Param(ParamBinding),
    Meter {
        bus: Option<u32>,
        channel: u8,
    },
    /// Triggers a MIDI note with velocity derived from click position.
    Note {
        key: u8,
        velocity: VelocityFrom,
    },
    /// Sets a load-time translator option and rebuilds the instrument.
    Rebuild {
        option: String,
        value: String,
    },
    /// Emits a MIDI 1.0 Control Change message (`0..=127`) when moved.
    Cc {
        cc: u8,
    },
    /// Switches the active interface page (native multi-page Performance UIs).
    SwitchPage(PageRef),
    /// Drives a native `.kontra` performance macro (`0..`).
    Macro(u16),
}

/// Which files a file selector lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Files {
    #[default]
    Any,
    Audio,
    Midi,
    Data,
}

impl Files {
    /// What file type `kind` lists: MIDI (2), arrays (3), audio (4), else [`Files::Any`].
    #[must_use]
    pub fn of_type(kind: i32) -> Self {
        match kind {
            2 => Self::Midi,
            3 => Self::Data,
            4 => Self::Audio,
            _ => Self::Any,
        }
    }

    /// The file extensions it lists.
    #[must_use]
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Self::Any | Self::Midi => &["mid", "midi"],
            Self::Audio => &["wav", "aif", "aiff", "ncw", "flac", "ogg"],
            Self::Data => &["nka"],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Orientation {
    #[default]
    Vertical,
    Horizontal,
}
