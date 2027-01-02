//! The interface a script builds as it loads (`__ui` in the prelude), read
//! out as plain data for the editor, and the live reads of its widgets the
//! engine makes for each look.

use std::collections::HashMap;

use kontra_ui_model::{Paint, Rgba, Seg};
use kontra_vm::{PageGeom, Text, WidgetGeom, WidgetLook};
use mlua::{Lua, LuaString, Table, Value};

/// Shared path encoding for scripted instruments and imported native pages.
pub(crate) fn paints(out: Table) -> Vec<Paint> {
    let rgba = |t: &Table, k: &str| -> Option<Rgba> {
        let c = t.get::<Table>(k).ok()?;
        let ch = |k: &str, max: f64| (c.get::<f64>(k).unwrap_or(0.) * max).clamp(0., 255.) as u8;
        Some(Rgba {
            r: ch("r", 1.),
            g: ch("g", 1.),
            b: ch("b", 1.),
            a: ch("a", 255.),
        })
    };
    out.sequence_values::<Table>()
        .flatten()
        .map(|t| Paint {
            path: t
                .get::<Table>("path")
                .map(|p| {
                    p.sequence_values::<Table>()
                        .flatten()
                        .filter_map(seg)
                        .collect()
                })
                .unwrap_or_default(),
            fill: rgba(&t, "fill"),
            stroke: rgba(&t, "stroke").map(|c| (c, t.get::<f64>("width").unwrap_or(1.))),
        })
        .collect()
}

/// A path step the painter recorded: its op (M, L, C or Z), then its
/// coordinates.
fn seg(s: Table) -> Option<Seg> {
    let v = |i: usize| s.get::<f64>(i + 2).unwrap_or(0.);
    Some(match s.get::<String>(1).ok()?.as_str() {
        "M" => Seg::Move([v(0), v(1)]),
        "L" => Seg::Line([v(0), v(1)]),
        "C" => Seg::Cubic([v(0), v(1), v(2), v(3), v(4), v(5)]),
        "Z" => Seg::Close,
        _ => return None,
    })
}

/// Monotonic UI dirty counters read in O(1) without scanning widgets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiRevisions {
    /// Increments on any widget or page visual/value mutation.
    pub rev: u64,
    /// Increments on widget geometry, z-order, viewport, range, colour, or image-role mutations.
    pub geom_rev: u64,
    /// Increments on page size, background, performance flag, or widget creation.
    pub page_rev: u64,
}

/// The page a script built: its size, picture and colour, and its widgets
/// in the order it made them (a widget's index names it to the engine).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ui {
    /// The script asked for its own performance view.
    pub performance: bool,
    pub width: f64,
    pub height: f64,
    /// A picture path relative to the script's folder.
    pub background: Option<String>,
    /// `RRGGBB`, `AARRGGBB`, `0x...`, or named colour.
    pub colour: Option<String>,
    /// Script folder inside the bank (from `__dir.lua`), for resolving relative asset paths.
    pub script_dir: Option<String>,
    /// Dirty counters at snapshot time.
    pub revisions: UiRevisions,
    pub widgets: Vec<Widget>,
}

/// One widget as the script left it after loading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Widget {
    /// The constructor: `Knob`, `Menu`, `OnOffButton`, ...
    pub kind: String,
    /// Static vector art in local points, recorded at construction.
    pub paints: Vec<Paint>,
    pub name: String,
    /// The panel it was made in, by index.
    pub parent: Option<usize>,
    /// x, y, width, height, relative to the parent.
    pub rect: [f64; 4],
    /// Whether the script gave the width and height.
    pub sized: [bool; 2],
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub default: Option<f64>,
    pub integer: bool,
    pub vertical: bool,
    pub items: Vec<String>,
    /// What a label or button says, when the script set it (else its
    /// name, unless a picture draws it).
    pub text: String,
    pub tooltip: String,
    pub unit: String,
    pub visible: bool,
    pub enabled: bool,
    pub alpha: f64,
    pub persistent: bool,
    /// Pictures by role, relative to the script's folder.
    pub image: Option<String>,
    pub normal: Option<String>,
    pub pressed: Option<String>,
    /// What a button shows under the pointer, off and on.
    pub over: Option<String>,
    pub over_pressed: Option<String>,
    pub background: Option<String>,
    /// A slider's handle, moved along its track by the value.
    pub handle: Option<String>,
    /// A strip of value frames, and how many.
    pub strip: Option<(String, u32)>,
    /// True when the strip frames run horizontally left-to-right.
    pub strip_horizontal: bool,
    /// SVG asset path (`SVG{path, ...}`).
    pub svg: Option<String>,
    /// Explicit z-order (`z`, `zOrder`, `toFront`, `toBack`).
    pub z: i32,
    /// Viewport scroll offset (`Viewport:setViewPosition(x, y)`).
    pub viewport: Option<[i32; 2]>,
    /// Monotonic UI dirty revision when this widget last changed.
    pub revision: u64,
    /// Colours by field: background, text, fill.
    pub colours: [Option<String>; 3],
    pub cells: Vec<f64>,
    pub slider_colour: Option<String>,
    pub inner_edge: Option<bool>,
    pub fill_style: Option<String>,
    pub font_size: Option<f64>,
    pub font: Option<String>,
    pub align: Option<String>,
    /// Every other text, number or boolean property the script set on it
    /// (`displayName`, `interceptsMouseClicks`, `rectanglePlacement`, the
    /// class's own colours and flags...), by name: what the editor reads
    /// a class's attribute by without a field of its own.
    pub props: Vec<(String, String)>,
}

/// The fields [`Widget`] reads by name; the rest are its `props`.
const HANDLED: [&str; 43] = [
    "kind",
    "name",
    "x",
    "y",
    "width",
    "height",
    "width_set",
    "height_set",
    "min",
    "max",
    "default",
    "integer",
    "vertical",
    "text",
    "tooltip",
    "unit",
    "visible",
    "enabled",
    "alpha",
    "persistent",
    "image",
    "normalImage",
    "pressedImage",
    "overImage",
    "overPressedImage",
    "backgroundImage",
    "handleImage",
    "stripImage",
    "stripSteps",
    "stripHorizontal",
    "svg",
    "z",
    "zOrder",
    "backgroundColour",
    "textColour",
    "fillColour",
    "sliderColour",
    "drawInnerEdge",
    "fillStyle",
    "fontSize",
    "font",
    "align",
    "items",
];

const UNITS: [&str; 14] = [
    "Generic",
    "Percent",
    "PercentNormalized",
    "Seconds",
    "MilliSeconds",
    "Hertz",
    "Decibels",
    "LinearGain",
    "UviFilter",
    "Pan",
    "Megabyte",
    "SemiTones",
    "Cents",
    "MidiKey",
];

/// What a widget's `unit` is: a `Unit` enumerator (0..=13) as its name, or raw text.
fn unit_symbol(unit: Option<String>) -> String {
    let Some(unit) = unit else {
        return String::new();
    };
    match unit.parse::<usize>() {
        Ok(n) => UNITS.get(n).copied().unwrap_or_default().to_owned(),
        Err(_) => unit,
    }
}

/// A Lua number or boolean, as a number.
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Integer(i) => Some(*i as f64),
        Value::Number(n) => Some(*n),
        Value::Boolean(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

/// Reads `__ui` from a state whose script body ran.
pub(crate) fn read(lua: &Lua) -> Ui {
    let Ok(root) = lua.globals().raw_get::<Table>("__ui") else {
        return Ui::default();
    };
    let text = |t: &Table, k: &str| match t.raw_get::<Value>(k) {
        Ok(Value::String(s)) => Some(s.to_string_lossy()),
        Ok(v @ (Value::Integer(_) | Value::Number(_))) => number(&v).map(|n| n.to_string()),
        _ => None,
    };
    let num = |t: &Table, k: &str| number(&t.raw_get::<Value>(k).ok()?);
    let flag = |t: &Table, k: &str, or: bool| match t.raw_get::<Value>(k) {
        Ok(Value::Boolean(b)) => b,
        _ => or,
    };
    let list: Vec<Table> = root
        .raw_get::<Table>("widgets")
        .map(|t| t.sequence_values::<Table>().flatten().collect())
        .unwrap_or_default();
    let index: HashMap<usize, usize> = list
        .iter()
        .enumerate()
        .map(|(n, t)| (t.to_pointer() as usize, n))
        .collect();
    let widgets = list
        .iter()
        .map(|w| {
            let parent = match w.raw_get::<Value>("__parent") {
                Ok(Value::Table(p)) => index.get(&(p.to_pointer() as usize)).copied(),
                _ => None,
            };
            let mut props: Vec<(String, String)> = w
                .pairs::<String, Value>()
                .flatten()
                .filter(|(k, _)| !k.starts_with("__") && !HANDLED.contains(&k.as_str()))
                .filter_map(|(k, v)| match v {
                    Value::String(s) => Some((k, s.to_string_lossy())),
                    Value::Boolean(b) => Some((k, b.to_string())),
                    Value::Integer(_) | Value::Number(_) => Some((k, number(&v)?.to_string())),
                    _ => None,
                })
                .collect();
            if let Some(scope) = text(w, "__meter_scope") {
                props.push(("meterScope".into(), scope));
            }
            if let Some(ord) = num(w, "__meter_ordinal") {
                props.push(("meterOrdinal".into(), ord.to_string()));
            }
            if let Some(slot) = num(w, "__osc_slot") {
                props.push(("oscSlot".into(), slot.to_string()));
            }
            for (internal, public) in [
                ("__backgroundColourOn", "backgroundColourOn"),
                ("__backgroundColourOff", "backgroundColourOff"),
                ("__textColourOn", "textColourOn"),
                ("__textColourOff", "textColourOff"),
                ("__displayText", "displayText"),
            ] {
                if let Some(val) = text(w, internal) {
                    props.push((public.into(), val));
                }
            }
            props.sort();
            let t2 = |a: &str, b: &str| text(w, a).or_else(|| text(w, b));
            let n2 = |a: &str, b: &str| num(w, a).or_else(|| num(w, b));
            let f2 = |a: &str, b: &str, or: bool| match w.raw_get::<Value>(a) {
                Ok(Value::Boolean(v)) => v,
                _ => flag(w, b, or),
            };
            Widget {
                paints: w
                    .raw_get::<Table>("__paints")
                    .map(paints)
                    .unwrap_or_default(),
                props,
                parent,
                rect: [
                    n2("__x", "x").unwrap_or(0.),
                    n2("__y", "y").unwrap_or(0.),
                    n2("__width", "width").unwrap_or(0.),
                    n2("__height", "height").unwrap_or(0.),
                ],
                sized: [
                    f2("__width_set", "width_set", false),
                    f2("__height_set", "height_set", false),
                ],
                value: num(w, "__value").unwrap_or(0.),
                min: num(w, "min").unwrap_or(0.),
                max: num(w, "max").unwrap_or(1.),
                default: num(w, "default"),
                integer: flag(w, "integer", false),
                vertical: flag(w, "vertical", false),
                items: w
                    .raw_get::<Table>("items")
                    .map(|t| t.sequence_values::<String>().flatten().collect())
                    .unwrap_or_default(),
                text: t2("__text", "text")
                    .filter(|t| !t.is_empty())
                    .unwrap_or_default(),
                tooltip: text(w, "tooltip").unwrap_or_default(),
                unit: unit_symbol(text(w, "unit")),
                visible: f2("__visible", "visible", true),
                enabled: f2("__enabled", "enabled", true),
                alpha: n2("__alpha", "alpha").unwrap_or(1.),
                persistent: flag(w, "persistent", true),
                image: t2("__image", "image"),
                normal: t2("__normalImage", "normalImage"),
                pressed: t2("__pressedImage", "pressedImage"),
                over: t2("__overImage", "overImage"),
                over_pressed: t2("__overPressedImage", "overPressedImage"),
                background: t2("__backgroundImage", "backgroundImage"),
                handle: t2("__handleImage", "handleImage"),
                strip: t2("__stripImage", "stripImage").map(|p| {
                    (
                        p,
                        n2("__stripSteps", "stripSteps").map_or(1, |n| n.max(1.) as u32),
                    )
                }),
                strip_horizontal: f2("__stripHorizontal", "stripHorizontal", false),
                svg: t2("__svg", "svg"),
                z: n2("__z", "z").map_or(0, |z| z.round() as i32),
                viewport: match (num(w, "viewX"), num(w, "viewY")) {
                    (Some(x), Some(y)) => Some([x.round() as i32, y.round() as i32]),
                    _ => None,
                },
                revision: num(w, "__rev").map_or(0, |r| r.max(0.) as u64),
                colours: [
                    t2("__backgroundColour", "backgroundColour"),
                    t2("__textColour", "textColour"),
                    t2("__fillColour", "fillColour"),
                ],
                cells: w
                    .raw_get::<Table>("values")
                    .map(|t| {
                        t.sequence_values::<Value>()
                            .flatten()
                            .filter_map(|v| number(&v))
                            .collect()
                    })
                    .unwrap_or_default(),
                slider_colour: t2("__sliderColour", "sliderColour"),
                inner_edge: match w.raw_get::<Value>("drawInnerEdge") {
                    Ok(Value::Boolean(b)) => Some(b),
                    _ => None,
                },
                fill_style: text(w, "fillStyle"),
                font_size: num(w, "fontSize"),
                font: text(w, "font"),
                align: text(w, "align"),
                kind: text(w, "kind").unwrap_or_default(),
                name: text(w, "name").unwrap_or_default(),
            }
        })
        .collect();
    Ui {
        performance: flag(&root, "performance", false),
        width: num(&root, "width").unwrap_or(720.),
        height: num(&root, "height").unwrap_or(480.),
        background: text(&root, "background"),
        colour: text(&root, "colour"),
        script_dir: text(&root, "script_dir").filter(|d| !d.is_empty()),
        revisions: UiRevisions {
            rev: num(&root, "__rev").map_or(0, |r| r.max(0.) as u64),
            geom_rev: num(&root, "__geom_rev").map_or(0, |r| r.max(0.) as u64),
            page_rev: num(&root, "__page_rev").map_or(0, |r| r.max(0.) as u64),
        },
        widgets,
    }
}

macro_rules! lua_keys {
    ($($field:ident: $lit:literal),+ $(,)?) => {
        /// What a machine keeps to read its widgets without allocating: the list
        /// and the field names, made once.
        pub(crate) struct Reads {
            ui: Table,
            widgets: Table,
            $($field: LuaString,)+
        }

        impl Reads {
            pub(crate) fn new(lua: &Lua) -> Option<Self> {
                let ui = lua.globals().raw_get::<Table>("__ui").ok()?;
                let widgets = ui.raw_get::<Table>("widgets").ok()?;
                Some(Self {
                    ui,
                    widgets,
                    $($field: lua.create_string($lit).ok()?,)+
                })
            }
        }
    };
}

lua_keys! {
    value: "__value",
    route_base: "__route_base",
    routed_at: "__routed_at",
    writes: "__writes",
    visible: "__visible",
    enabled: "__enabled",
    text: "__text",
    values: "values",
    items: "items",
    revision: "__items_revision",
    alpha: "__alpha",
    display: "__displayText",
    image: "__image",
    rev: "__rev",
    geom_rev: "__geom_rev",
    page_rev: "__page_rev",
    x: "__x",
    y: "__y",
    width: "__width",
    height: "__height",
    width_set: "__width_set",
    height_set: "__height_set",
    z: "__z",
    view_x: "viewX",
    view_y: "viewY",
    page_w: "width",
    page_h: "height",
}

fn write_text(s: LuaString, out: &mut Text, reject_cut: bool) -> bool {
    let Ok(s) = s.to_str() else { return false };
    let (text, cut) = Text::from_str_cut(&s);
    if reject_cut && cut {
        return false;
    }
    *out = text;
    true
}

impl Reads {
    /// A menu's selected item, as its items now read.
    fn item(&self, w: &Table) -> Option<LuaString> {
        let items = w.raw_get::<Table>(&self.items).ok()?;
        let at = number(&w.raw_get::<Value>(&self.value).ok()?)?;
        match items.raw_get::<Value>(at as i64).ok()? {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    fn table(&self, n: u32) -> Option<Table> {
        self.widgets.raw_get::<Table>(i64::from(n) + 1).ok()
    }

    /// Monotonic dirty counters for the entire UI (O(1), allocation-free).
    pub(crate) fn revisions(&self) -> UiRevisions {
        let rev = |k: &LuaString| {
            self.ui
                .raw_get::<Value>(k)
                .ok()
                .as_ref()
                .and_then(number)
                .map_or(0, |r| r.max(0.) as u64)
        };
        UiRevisions {
            rev: rev(&self.rev),
            geom_rev: rev(&self.geom_rev),
            page_rev: rev(&self.page_rev),
        }
    }

    /// Monotonic revision at which widget `n` was last modified (O(1), allocation-free).
    pub(crate) fn widget_revision(&self, n: u32) -> u64 {
        self.table(n)
            .and_then(|w| w.raw_get::<Value>(&self.rev).ok())
            .as_ref()
            .and_then(number)
            .map_or(0, |r| r.max(0.) as u64)
    }

    /// Match __control_mod's ownership rule. A later explicit write sets
    /// the new base even when the displayed value stays the same.
    pub(crate) fn widget_saved_value(&self, n: u32) -> Option<f64> {
        let w = self.table(n)?;
        let num = |k: &LuaString| w.raw_get::<Value>(k).ok().as_ref().and_then(number);
        if let Some(base) = num(&self.route_base)
            && num(&self.routed_at) == Some(num(&self.writes).unwrap_or(0.))
        {
            return Some(base);
        }
        Some(num(&self.value).unwrap_or(0.))
    }

    /// Widget `n` (from 0) as it stands.
    pub(crate) fn widget(&self, n: u32) -> Option<WidgetLook> {
        let w = self.table(n)?;
        let flag = |k: &LuaString| !matches!(w.raw_get::<Value>(k), Ok(Value::Boolean(false)));
        let num = |k: &LuaString| w.raw_get::<Value>(k).ok().as_ref().and_then(number);
        Some(WidgetLook {
            value: num(&self.value).unwrap_or(0.),
            visible: flag(&self.visible),
            enabled: flag(&self.enabled),
            items: num(&self.revision).map_or(0, |r| r as u32),
            alpha: num(&self.alpha).map_or(1., |a| a.clamp(0., 1.) as f32),
        })
    }

    /// Widget `n`'s runtime geometry, z-order, and scroll viewport (allocation-free).
    pub(crate) fn widget_geom(&self, n: u32) -> Option<WidgetGeom> {
        let w = self.table(n)?;
        let num = |k: &LuaString| w.raw_get::<Value>(k).ok().as_ref().and_then(number);
        let flag = |k: &LuaString| matches!(w.raw_get::<Value>(k), Ok(Value::Boolean(true)));
        let viewport = match (num(&self.view_x), num(&self.view_y)) {
            (Some(vx), Some(vy)) => Some([vx.round() as i32, vy.round() as i32]),
            _ => None,
        };
        Some(WidgetGeom {
            x: num(&self.x).unwrap_or(0.),
            y: num(&self.y).unwrap_or(0.),
            width: num(&self.width).unwrap_or(0.),
            height: num(&self.height).unwrap_or(0.),
            sized: [flag(&self.width_set), flag(&self.height_set)],
            z: num(&self.z).map_or(0, |z| z.round() as i32),
            viewport,
        })
    }

    /// Runtime page dimensions from `__ui` (allocation-free).
    pub(crate) fn page_geom(&self) -> Option<PageGeom> {
        let num = |k: &LuaString| self.ui.raw_get::<Value>(k).ok().as_ref().and_then(number);
        Some(PageGeom {
            width: num(&self.page_w)?,
            height: num(&self.page_h)?,
        })
    }

    /// Copy a table's numeric cells into preallocated storage.
    pub(crate) fn cells(&self, n: u32, out: &mut [f64]) -> bool {
        let Some(values) = self
            .table(n)
            .and_then(|w| w.raw_get::<Table>(&self.values).ok())
        else {
            return false;
        };
        for (i, dst) in out.iter_mut().enumerate() {
            let Ok(v) = values.raw_get::<Value>(i as i64 + 1) else {
                return false;
            };
            let Some(v) = number(&v) else { return false };
            *dst = v;
        }
        true
    }

    /// Menu `n`'s item `i` (from 0) into `out`; false past its last.
    pub(crate) fn item_text(&self, n: u32, i: u32, out: &mut Text) -> bool {
        let Some(Ok(Value::String(s))) = self
            .table(n)
            .and_then(|w| w.raw_get::<Table>(&self.items).ok())
            .map(|items| items.raw_get::<Value>(i64::from(i) + 1))
        else {
            return false;
        };
        write_text(s, out, false)
    }

    /// Widget `n`'s text: `displayText`, its own `text`, or a menu's selected item.
    pub(crate) fn text(&self, n: u32, out: &mut Text) -> bool {
        let Some(w) = self.table(n) else { return false };
        let string = |k: &LuaString| match w.raw_get::<Value>(k) {
            Ok(Value::String(s)) => Some(s),
            _ => None,
        };
        let Some(s) = string(&self.display)
            .or_else(|| string(&self.text))
            .or_else(|| self.item(&w))
        else {
            return false;
        };
        write_text(s, out, false)
    }

    /// Widget `n`'s `image` path as it stands.
    pub(crate) fn image(&self, n: u32, out: &mut Text) -> bool {
        let Some(Ok(Value::String(s))) = self.table(n).map(|w| w.raw_get::<Value>(&self.image))
        else {
            return false;
        };
        // A path longer than a `Text` is not published cut short.
        write_text(s, out, true)
    }
}

#[cfg(test)]
mod tests {
    use kontra_vm::{Foreign, HostApi, HostCall, HostValue, Step, Text};

    use crate::{Callbacks, compile};

    struct Quiet;

    impl HostApi for Quiet {
        fn call(&mut self, _: HostCall<'_>) -> HostValue {
            HostValue::Nothing
        }
    }

    #[test]
    fn canvas_follows_a_live_control_without_repainting_its_paths() {
        let compiled = compile(
            r#"
            local k = Knob{"Position", 0, 0, 100}
            local dot = Kontra.canvas({0, 8, 12, 12}, function(g, w, h)
                g.fill_style = Kontra.rgba(40, 90, 180)
                g:draw_circle(w / 2, h / 2, 5)
            end)
            k.changed = function(self) dot.x = self.value end
        "#,
            &[],
            &[],
        )
        .unwrap();
        let w = &compiled.ui.widgets[1];
        assert_eq!(w.rect, [0., 8., 12., 12.]);
        assert_eq!(w.paints[0].path.len(), 6);
        let mut m = compiled.machine();
        m.stage_widget(0, 74., None);
        let co = m.start(Callbacks::WIDGET, 0).unwrap();
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        assert_eq!(m.widget_geom(1).unwrap().x, 74.);
    }

    #[test]
    fn canvas_rejects_invalid_geometry_and_unfinished_paths() {
        for code in [
            "g:move_to(1, 2)",
            "g.fill_style = Kontra.rgba(1,2,3) g:close_path() g:draw_path()",
            "g.fill_style = Kontra.rgba(1,2,3) g:move_to(1,2) g:draw_path()",
            "g.fill_style = Kontra.rgba(1,2,3) g:draw_circle(2,2,1) g:draw_circle(0/0,0,0)",
            "g.fill_style = Kontra.rgba(1,2,3) g:draw_path()",
            "g.stroke_style = Kontra.rgba(1,2,3) g.dash_pattern = {math.huge} g:draw_line(0,0,1,1)",
            "g.stroke_style = Kontra.rgba(1,2,3) g.dash_pattern = {0/0} g:draw_line(0,0,1,1)",
            "g:draw_line(0, 0, 0/0, 2)",
            "g:draw_line(0, 0, 2, 2)",
        ] {
            let source = format!("Kontra.canvas({{0,0,10,10}}, function(g) {code} end)");
            assert!(compile(&source, &[], &[]).is_err(), "{source}");
        }
    }

    #[test]
    fn velocity_controls_change_only_their_own_register() {
        use kontra_vm::Action;
        struct Notes {
            key: i32,
            played: Vec<(i64, i64)>,
        }
        impl HostApi for Notes {
            fn call(&mut self, call: HostCall<'_>) -> HostValue {
                HostValue::Int(match call.action {
                    Action::EventNote => self.key,
                    Action::EventVelocity => 100,
                    Action::EventId => 1,
                    Action::PlayNote => {
                        self.played.push((call.ints[0], call.ints[1]));
                        2
                    }
                    _ => 0,
                })
            }
        }
        for script in [
            include_str!("../../../../assets/scripts/velocity.luau"),
            include_str!("../../../../assets/scripts/custom-velocity.luau"),
        ] {
            let mut m = compile(script, &[], &[]).unwrap().machine();
            let mut notes = Notes {
                key: 59,
                played: Vec::new(),
            };
            for (id, value) in [(0, -15.), (3, 30.)] {
                m.stage_widget(id, value, None);
                let co = m.start(Callbacks::WIDGET, 0).unwrap();
                assert_eq!(m.run(co, &mut notes), Step::Done);
            }
            for key in [59, 60] {
                notes.key = key;
                let co = m.start(Callbacks::NOTE, 0).unwrap();
                assert_eq!(m.run(co, &mut notes), Step::Done);
            }
            assert_eq!(m.faults().bad_code, 0, "{}", m.faults().last_error.as_str());
            assert_eq!(notes.played, [(59, 85), (60, 127)]);
        }
    }

    #[test]
    fn auto_layout_wraps_and_cannot_grow_from_control_callbacks() {
        let compiled = compile(
            r#"
            function __restore() end
            local first = Kontra.knob("First")
            assert(not pcall(function() first.value = 0/0 end))
            assert(first.value == 0)
            for i = 2, 5 do Kontra.knob("Knob" .. i) end
            first.changed = function(self)
                Kontra.knob("Late")
            end
        "#,
            &[],
            &[],
        )
        .unwrap();
        let widgets = &compiled.ui.widgets;
        assert_eq!(widgets.len(), 15);
        assert_eq!(widgets[12].rect[0], widgets[0].rect[0]);
        assert!(widgets[12].rect[1] > widgets[0].rect[1] + widgets[0].rect[3]);
        let mut m = compiled.machine();
        m.stage_widget(0, 1., None);
        let co = m.start(Callbacks::WIDGET, 0).unwrap();
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        assert!(m.faults().bad_code > 0);
        assert_eq!(m.widget_geom(2).unwrap().x, 146.);
    }

    #[test]
    fn a_page_lists_its_widgets_and_a_moved_one_runs_its_changed() {
        let source = r#"
            setSize(600, 300) setBackground("../art/back.png")
            local p = Panel{"Main", bounds={10, 20, 300, 200}, backgroundImage="../art/p.png"}
            local k = p:Knob{"Cutoff", 0.5, 0, 2, pos={5, 6}}
            k:setStripImage("../art/knob.png", 64)
            local on = OnOffButton{"Hold", false, normalImage="../art/off.png"}
            local shown = Label{"Shown", text="-"}
            k.changed = function(self) shown.text = string.format("%.2f", self.value) end
            on.changed = function(self) p.visible = not self.value end
        "#;
        let compiled = compile(source, &[], &[]).unwrap();
        let ui = &compiled.ui;
        assert_eq!((ui.width, ui.height), (600., 300.));
        assert_eq!(ui.background.as_deref(), Some("../art/back.png"));
        let names: Vec<_> = ui.widgets.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(names, ["Main", "Cutoff", "Hold", "Shown"]);
        let knob = &ui.widgets[1];
        assert_eq!(
            (knob.parent, knob.rect, knob.sized),
            (Some(0), [5., 6., 0., 0.], [false; 2])
        );
        assert_eq!(knob.strip, Some(("../art/knob.png".into(), 64)));
        assert_eq!((knob.min, knob.max, knob.integer), (0., 2., false));
        assert_eq!(ui.widgets[0].rect, [10., 20., 300., 200.]);

        let mut m = compiled.machine();
        let moved = |m: &mut Box<dyn kontra_vm::Machine>, n: u32, v: f64| {
            m.stage_widget(n, v, None);
            let co = m.start(Callbacks::WIDGET, 0).expect("start");
            assert_eq!(m.run(co, &mut Quiet), Step::Done);
            assert_eq!(m.faults().bad_code, 0);
        };
        moved(&mut m, 1, 0.25);
        assert_eq!(m.widget(1).map(|w| w.value), Some(0.25));
        let mut text = Text::EMPTY;
        assert!(m.widget_text(3, &mut text));
        assert_eq!(text.as_str(), "0.25");
        // A button's 1 is `true`: its `changed` hides the panel.
        moved(&mut m, 2, 1.);
        assert_eq!(m.widget(2).map(|w| w.value), Some(1.));
        assert_eq!(m.widget(0).map(|w| w.visible), Some(false));
    }

    /// A widget moved or sized after it is made draws there, as V Winds'
    /// tuning layout moves its ADV PITCH BEND and USE MPE menus.
    #[test]
    fn a_widget_moved_after_it_is_made_draws_where_it_moved() {
        let compiled = compile(
            r#"
            local m = Menu{"adv", {"NO", "YES"}, pos={250, 140}, size={70, 15}}
            m.pos = {138.5, 140}
            m.size = {46, 15}
            local k = Knob{"k", 0, 0, 1}
            k.bounds = {1, 2, 3, 4}
            local t = Table{"t", 3, 0}
        "#,
            &[],
            &[],
        )
        .unwrap();
        let rect = |i: usize| compiled.ui.widgets[i].rect;
        assert_eq!(rect(0), [138.5, 140., 46., 15.]);
        assert_eq!(rect(1), [1., 2., 3., 4.]);
        assert_eq!(compiled.ui.widgets[1].sized, [true; 2]);
        assert_eq!(rect(2), [0.; 4], "a table's size is its cell count");
    }

    #[test]
    fn table_cells_keep_fractional_values_and_follow_script_writes() {
        let compiled = compile(r#"
            local t = Table{"curve", 3, 0.25, -1, 1, false, sliderColour="deb25d", drawInnerEdge=false, fillStyle="solid"}
            t:setValue(2, -0.75)
            local b = Button{"change"}
            local label = Label{"result", text="none"}
            t.changed = function(self, index) label.text = tostring(index) .. ":" .. tostring(self:getValue(index)) end
            b.changed = function() t:setValue(3, 0.5) end
        "#, &[], &[]).unwrap();
        let t = &compiled.ui.widgets[0];
        assert_eq!((t.min, t.max, t.integer), (-1., 1., false));
        assert_eq!(t.cells, [0.25, -0.75, 0.25]);
        assert_eq!(t.slider_colour.as_deref(), Some("deb25d"));
        assert_eq!(t.inner_edge, Some(false));
        let mut machine = compiled.machine();
        let mut cells = [0.; 3];
        assert!(machine.widget_cells(0, &mut cells));
        assert_eq!(cells, [0.25, -0.75, 0.25]);
        machine.stage_widget(1, 1., None);
        let co = machine.start(Callbacks::WIDGET, 0).expect("start");
        assert_eq!(machine.run(co, &mut Quiet), Step::Done);
        assert!(machine.widget_cells(0, &mut cells));
        assert_eq!(cells, [0.25, -0.75, 0.5]);
        machine.stage_widget(0, 0.875, Some(1));
        let co = machine.start(Callbacks::WIDGET, 0).expect("start");
        assert_eq!(machine.run(co, &mut Quiet), Step::Done);
        assert!(machine.widget_cells(0, &mut cells));
        assert_eq!(cells, [0.25, 0.875, 0.5]);
        let mut text = Text::EMPTY;
        assert!(machine.widget_text(2, &mut text));
        assert_eq!(text.as_str(), "2:0.875");
    }

    #[test]
    fn a_picture_set_in_on_init_shows_on_the_page_read_after_init() {
        let source = r#"
            local b = OnOffButton{"B", false}
            function onInit() b.normalImage = "../art/off.png" setBackground("../art/bg.png") end
        "#;
        let compiled = compile(source, &[], &[]).unwrap();
        assert_eq!(compiled.ui.widgets[0].normal, None);
        let mut m = compiled.machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        let page = m
            .own_page()
            .and_then(|p| p.downcast::<crate::Ui>().ok())
            .unwrap();
        assert_eq!(page.widgets[0].normal.as_deref(), Some("../art/off.png"));
        assert_eq!(page.background.as_deref(), Some("../art/bg.png"));
    }

    #[test]
    fn what_on_save_returns_comes_back_to_on_load_after_a_save() {
        let source = r#"
            level = 1
            function onSave() return {level = level, seats = {5, 6}, name = 'a "b"'} end
            function onLoad(data) level = data.level + #data.seats end
        "#;
        let mut m = compile(source, &[], &[]).unwrap().machine();
        let mut room = [0u8; 256];
        let len = m.save_state(&mut room).expect("a state");
        let state = std::str::from_utf8(&room[..len]).unwrap().to_owned();
        assert!(m.save_state(&mut [0u8; 4]).is_none(), "too small");
        let saved = [format!("{}={state}", crate::STATE)];
        let mut m = compile(source, &[], &saved).unwrap().machine();
        let co = m.start(Callbacks::INIT, 0).expect("start");
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        let mut room = [0u8; 256];
        let len = m.save_state(&mut room).unwrap();
        let again = std::str::from_utf8(&room[..len]).unwrap();
        assert!(again.contains(r#"["level"]=3"#), "{state} then {again}");
        assert!(again.contains(r#""a \"b\"""#), "{again}");
    }

    #[test]
    fn constructor_scalar_xywh_and_post_init_width_height_mark_sized() {
        let compiled = compile(
            r#"
            local a = Knob{"A", 0.5, 0, 1, x = 12, y = 34, width = 56, height = 78}
            local b = Knob{"B", 0.5, 0, 1, w = 44, h = 22, pos = {7, 9}}
            local c = Knob{"C", 0.5, 0, 1}
            c.x = 100
            c.y = 200
            c.width = 90
            c.height = 45
            local d = Panel{"D", x = 5, y = 6}
            d.w = 300
            d.h = 150
        "#,
            &[],
            &[],
        )
        .unwrap();
        let w = &compiled.ui.widgets;
        assert_eq!(w[0].rect, [12., 34., 56., 78.]);
        assert_eq!(w[0].sized, [true, true]);
        assert_eq!(w[1].rect, [7., 9., 44., 22.]);
        assert_eq!(w[1].sized, [true, true]);
        assert_eq!(w[2].rect, [100., 200., 90., 45.]);
        assert_eq!(w[2].sized, [true, true]);
        assert_eq!(w[3].rect, [5., 6., 300., 150.]);
        assert_eq!(w[3].sized, [true, true]);
    }

    #[test]
    fn table_size_table_assignment_and_cell_resize_do_not_collide() {
        let compiled = compile(
            r#"
            local t = Table{"T", 4, 0.25, 0, 1, false, size = {160, 48}, pos = {10, 20}}
            t.size = {200, 60}
            t.length = 6
        "#,
            &[],
            &[],
        )
        .unwrap();
        let t = &compiled.ui.widgets[0];
        assert_eq!(t.rect, [10., 20., 200., 60.]);
        assert_eq!(t.sized, [true, true]);
        assert_eq!(t.cells.len(), 6);
    }

    #[test]
    fn widget_method_setters_z_order_horizontal_strip_and_viewport() {
        let compiled = compile(
            r#"
            local k = Knob{"K", 0.5, 0, 1}
            k:setBounds(11, 22, 33, 44)
            k:setStripImage("../art/strip.png", 16, true)
            k:toFront()
            local b = Button{"B"}
            b:setPosition(50, 60)
            b:setSize(70, 24)
            b:setVisible(false)
            b:setEnabled(false)
            b:setAlpha(0.5)
            b:setText("Go")
            b:setNormalImage("off.png")
            b:setPressedImage("on.png")
            b:toBack()
            local vp = Viewport{"VP", bounds = {0, 0, 200, 100}}
            vp:setViewPosition(15, 25)
        "#,
            &[(
                "__dir.lua".into(),
                r#"return "Presets/Bank/Scripts""#.into(),
            )],
            &[],
        )
        .unwrap();
        assert_eq!(
            compiled.ui.script_dir.as_deref(),
            Some("Presets/Bank/Scripts")
        );
        let k = &compiled.ui.widgets[0];
        assert_eq!(k.rect, [11., 22., 33., 44.]);
        assert_eq!(k.sized, [true, true]);
        assert_eq!(k.strip, Some(("../art/strip.png".into(), 16)));
        assert!(k.strip_horizontal);
        assert!(k.z > 0);
        let b = &compiled.ui.widgets[1];
        assert_eq!(b.rect, [50., 60., 70., 24.]);
        assert_eq!((b.visible, b.enabled, b.alpha), (false, false, 0.5));
        assert_eq!(b.text, "Go");
        assert_eq!(b.normal.as_deref(), Some("off.png"));
        assert_eq!(b.pressed.as_deref(), Some("on.png"));
        assert!(b.z < 0);
        assert_eq!(compiled.ui.widgets[2].viewport, Some([15, 25]));
    }

    #[test]
    fn ui_revisions_stay_constant_on_noop_note_and_bump_only_on_visual_writes() {
        use kontra_vm::Machine as _;
        let compiled = compile(
            r#"
            local a = Knob{"A", 0.25, 0, 1, bounds = {0, 0, 40, 40}}
            local b = Label{"B", text = "idle", bounds = {50, 0, 80, 20}}
            local hits = 0
            function onNote() hits = hits + 1 end
            a.changed = function(self)
                b:setPosition(self.value * 100, 10)
                setSize(800, 500)
            end
        "#,
            &[],
            &[],
        )
        .unwrap();
        let mut m = compiled.build_lua_machine();
        let rev0 = m.ui_revisions();
        let b_rev0 = m.widget_revision(1);

        // Non-visual onNote callback must NOT bump any UI revision.
        let co = m.start(Callbacks::NOTE, 0).expect("note");
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        assert_eq!(m.ui_revisions(), rev0);
        assert!(!m.widget_dirty_since(0, rev0.rev));
        assert!(!m.widget_dirty_since(1, rev0.rev));

        // Moving widget A runs changed -> moves B and resizes page -> bumps all revs.
        m.stage_widget(0, 0.75, None);
        let co = m.start(Callbacks::WIDGET, 0).expect("widget");
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        let rev1 = m.ui_revisions();
        assert!(rev1.rev > rev0.rev);
        assert!(rev1.geom_rev > rev0.geom_rev);
        assert!(rev1.page_rev > rev0.page_rev);
        assert!(m.widget_revision(1) > b_rev0);
        assert!(m.widget_dirty_since(1, rev0.rev));
    }

    #[test]
    fn xy_pad_step_modulation_and_file_selector_work_end_to_end() {
        use kontra_vm::Machine as _;
        let compiled = compile(
            r#"
            makePerformanceView()
            local kx = Knob{"X", 25, 0, 100}
            local ky = Knob{"Y", 0.5, 0, 1}
            local xy = XY{kx, ky, bounds = {10, 10, 100, 100}}
            local sm = StepModulation{"Steps", 8, 0.25, 0, 1}
            local fs = FileSelector{"Files", basepath = "audio", files = {"a.wav", "b.wav", "c.wav"}}
            fs:setFiles({"a.wav", "b.wav", "c.wav"})
            fs:next()
            fs:next()
            fs:prev()
            "#,
            &[],
            &[],
        )
        .unwrap();
        let mut m = compiled.build_lua_machine();
        let page = *m
            .own_page()
            .expect("ui page")
            .downcast::<super::Ui>()
            .expect("Ui");
        // XY initialized normalized values from kx (25/100 = 0.25) and ky (0.5).
        assert_eq!(page.widgets[2].kind, "XY");
        assert_eq!(page.widgets[2].cells, vec![0.25, 0.5]);
        // StepModulation initialized 8 cells at 0.25.
        assert_eq!(page.widgets[3].kind, "StepModulation");
        assert_eq!(page.widgets[3].cells.len(), 8);
        assert!((page.widgets[3].cells[0] - 0.25).abs() < 1e-6);
        // FileSelector prev/next stepped 1 -> 2 -> 3 -> 2 ("b.wav").
        assert_eq!(page.widgets[4].kind, "FileSelector");
        assert_eq!(page.widgets[4].text, "b.wav");

        // Write cell 0 (X) and cell 1 (Y) via stage_widget -> updates kx and ky!
        m.stage_widget(2, 0.8, Some(0));
        let co = m.start(Callbacks::WIDGET, 0).expect("xy x");
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        m.stage_widget(2, 0.2, Some(1));
        let co = m.start(Callbacks::WIDGET, 0).expect("xy y");
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        assert!((m.widget(0).unwrap().value - 80.0).abs() < 1e-6);
        assert!((m.widget(1).unwrap().value - 0.2).abs() < 1e-6);

        // Write StepModulation cell 2 -> updates cell 2!
        m.stage_widget(3, 0.9, Some(2));
        let co = m.start(Callbacks::WIDGET, 0).expect("step");
        assert_eq!(m.run(co, &mut Quiet), Step::Done);
        let mut cells = [0.0_f64; 8];
        assert!(m.widget_cells(3, &mut cells));
        assert!((cells[2] - 0.9).abs() < 1e-6);
    }
}
