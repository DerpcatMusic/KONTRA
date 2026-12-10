//! Falcon XML Info-page / Macro-page UI parser for `.uvip` / `.m5p` programs
//! that author their front panel in `<Properties>`, `<InfoPage>`/`<MacroPage>`,
//! and `<ControlSignalSources>/<ConstantModulation>` rather than a Lua
//! `<ScriptProcessor>`.

use roxmltree::Node;

/// Visual control kind authored on a Falcon Info/Macro page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MacroStyle {
    #[default]
    Knob,
    Slider,
    Button,
    OnOffButton,
    Menu,
    Label,
    Image,
}

/// One control or decorative element on a Falcon XML Info/Macro page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MacroControl {
    /// 0-based index among the program's macros (or `usize::MAX` for decorative elements).
    pub index: usize,
    pub name: String,
    pub display_name: String,
    pub style: MacroStyle,
    /// `[x, y, width, height]` in page points.
    pub rect: [f64; 4],
    /// Whether width and height were explicitly authored.
    pub sized: [bool; 2],
    /// Whether x and y were explicitly authored (vs auto-grid fallback).
    pub positioned: bool,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub bipolar: bool,
    pub visible: bool,
    pub image: Option<String>,
    pub colour: Option<String>,
    pub unit: String,
    pub items: Vec<String>,
}

/// A Falcon XML Info/Macro page extracted from a `<Program>` document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MacroPage {
    pub name: String,
    pub width: f64,
    pub height: f64,
    pub background: Option<String>,
    pub colour: Option<String>,
    pub controls: Vec<MacroControl>,
}

const DEFAULT_WIDTH: f64 = 720.0;
const DEFAULT_HEIGHT: f64 = 480.0;
const AUTO_COLS: usize = 4;
const AUTO_MARGIN_X: f64 = 24.0;
const AUTO_MARGIN_Y: f64 = 40.0;
const AUTO_PITCH_X: f64 = 168.0;
const AUTO_PITCH_Y: f64 = 96.0;
const AUTO_W: f64 = 148.0;
const AUTO_H: f64 = 76.0;

fn attr_str<'a>(node: Node<'a, '_>, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|name| node.attribute(*name))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn attr_num(node: Node<'_, '_>, names: &[&str]) -> Option<f64> {
    attr_str(node, names)?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn attr_flag(node: Node<'_, '_>, names: &[&str], default: bool) -> bool {
    match attr_str(node, names) {
        Some(v) => match v.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" => true,
            "0" | "false" | "no" => false,
            _ => default,
        },
        None => default,
    }
}

fn parse_style(node: Node<'_, '_>) -> MacroStyle {
    let raw = attr_str(node, &["Style", "ControlType", "WidgetType", "Type"])
        .unwrap_or_default()
        .to_ascii_lowercase();
    if raw.contains("slider") || raw.contains("fader") {
        MacroStyle::Slider
    } else if raw.contains("onoff") || raw.contains("toggle") || raw.contains("switch") {
        MacroStyle::OnOffButton
    } else if raw.contains("button") || raw.contains("momentary") {
        MacroStyle::Button
    } else if raw.contains("menu") || raw.contains("combo") || raw.contains("list") {
        MacroStyle::Menu
    } else if raw.contains("label") || raw.contains("text") {
        MacroStyle::Label
    } else if raw.contains("image") || raw.contains("picture") {
        MacroStyle::Image
    } else {
        MacroStyle::Knob
    }
}

fn is_exposed_macro(node: Node<'_, '_>) -> bool {
    if !attr_flag(node, &["Visible"], true) {
        return false;
    }
    if attr_flag(node, &["Public"], false) {
        return true;
    }
    let has_ui_meta = attr_num(node, &["X"]).is_some()
        || attr_num(node, &["Y"]).is_some()
        || attr_str(node, &["CustomImage", "Image", "DisplayName"]).is_some();
    if has_ui_meta {
        return true;
    }
    node.attribute("Name")
        .is_some_and(|n| n.starts_with("Macro"))
}

fn control_from_node(node: Node<'_, '_>, index: usize, default_style: MacroStyle) -> MacroControl {
    let props = node.children().find(|c| c.has_tag_name("Properties"));
    let pick_str =
        |names: &[&str]| attr_str(node, names).or_else(|| props.and_then(|p| attr_str(p, names)));
    let pick_num =
        |names: &[&str]| attr_num(node, names).or_else(|| props.and_then(|p| attr_num(p, names)));
    let name = pick_str(&["Name"]).unwrap_or_default().to_owned();
    let display_name = pick_str(&["DisplayName", "Text"])
        .unwrap_or(name.as_str())
        .to_owned();
    let bipolar = attr_flag(node, &["Bipolar"], false);
    let min = pick_num(&["Min", "MinValue"]).unwrap_or(if bipolar { -1.0 } else { 0.0 });
    let max = pick_num(&["Max", "MaxValue"]).unwrap_or(1.0);
    let value = pick_num(&["Value", "Default"]).unwrap_or(0.0);
    let x = pick_num(&["X", "PosX"]);
    let y = pick_num(&["Y", "PosY"]);
    let width = pick_num(&["Width", "W"]);
    let height = pick_num(&["Height", "H"]);
    let style = if pick_str(&["Style", "ControlType", "WidgetType", "Type"]).is_some() {
        parse_style(node)
    } else {
        default_style
    };
    let items = pick_str(&["Items", "Choices"])
        .map(|s| s.split('|').map(|i| i.trim().to_owned()).collect())
        .unwrap_or_default();
    MacroControl {
        index,
        name,
        display_name,
        style,
        rect: [
            x.unwrap_or(0.0),
            y.unwrap_or(0.0),
            width.unwrap_or(0.0),
            height.unwrap_or(0.0),
        ],
        sized: [width.is_some(), height.is_some()],
        positioned: x.is_some() || y.is_some(),
        value,
        min,
        max,
        bipolar,
        visible: attr_flag(node, &["Visible"], true),
        image: pick_str(&["CustomImage", "BackgroundImage", "Image"]).map(str::to_owned),
        colour: pick_str(&["Color", "Colour", "BackgroundColour", "BackgroundColor"])
            .map(str::to_owned),
        unit: pick_str(&["Unit"]).unwrap_or_default().to_owned(),
        items,
    }
}

/// Parses a Falcon XML Info/Macro page from decoded `.uvip`/`.m5p` XML text.
/// Returns `None` when the XML contains no `<Program>` or no macro/Info-page UI.
#[must_use]
pub fn parse_macro_page(xml: &str) -> Option<MacroPage> {
    let doc = uvi_file::parse_program_xml(xml).ok()?;
    let root = doc.root_element();
    let program = if root.has_tag_name("Program") {
        root
    } else {
        root.children().find(|n| n.has_tag_name("Program"))?
    };

    let props = program.children().find(|c| c.has_tag_name("Properties"));
    let info = program
        .children()
        .find(|c| c.has_tag_name("InfoPage") || c.has_tag_name("MacroPage"));

    let pick_str = |names: &[&str]| {
        info.and_then(|n| attr_str(n, names))
            .or_else(|| props.and_then(|n| attr_str(n, names)))
            .or_else(|| attr_str(program, names))
    };
    let pick_num = |names: &[&str]| {
        info.and_then(|n| attr_num(n, names))
            .or_else(|| props.and_then(|n| attr_num(n, names)))
            .or_else(|| attr_num(program, names))
    };

    let name = attr_str(program, &["DisplayName", "Name"])
        .unwrap_or("Info")
        .to_owned();
    let width = pick_num(&["Width", "PanelWidth"]).unwrap_or(DEFAULT_WIDTH);
    let height = pick_num(&["Height", "PanelHeight"]).unwrap_or(DEFAULT_HEIGHT);
    let background = pick_str(&["CustomImage", "BackgroundImage", "Image"]).map(str::to_owned);
    let colour =
        pick_str(&["BackgroundColour", "BackgroundColor", "Color", "Colour"]).map(str::to_owned);

    let mut controls = Vec::new();
    for container in program
        .children()
        .filter(|c| c.has_tag_name("ControlSignalSources") || c.has_tag_name("Modulators"))
    {
        for (slot_idx, node) in container.children().filter(Node::is_element).enumerate() {
            if node.has_tag_name("ConstantModulation") && is_exposed_macro(node) {
                controls.push(control_from_node(node, slot_idx, MacroStyle::Knob));
            }
        }
    }

    if let Some(info_node) = info {
        for child in info_node.children().filter(Node::is_element) {
            let default_style = match child.tag_name().name() {
                "Label" => MacroStyle::Label,
                "Image" => MacroStyle::Image,
                "Button" => MacroStyle::Button,
                "OnOffButton" => MacroStyle::OnOffButton,
                "Slider" => MacroStyle::Slider,
                "Menu" => MacroStyle::Menu,
                "Knob" | "Macro" => MacroStyle::Knob,
                _ => continue,
            };
            controls.push(control_from_node(child, usize::MAX, default_style));
        }
    }

    if controls.is_empty() && background.is_none() {
        return None;
    }

    let mut auto_slot = 0usize;
    let mut max_y = height;
    for ctrl in &mut controls {
        if !ctrl.positioned {
            let col = auto_slot % AUTO_COLS;
            let row = auto_slot / AUTO_COLS;
            ctrl.rect[0] = AUTO_MARGIN_X + (col as f64) * AUTO_PITCH_X;
            ctrl.rect[1] = AUTO_MARGIN_Y + (row as f64) * AUTO_PITCH_Y;
            auto_slot += 1;
        }
        if !ctrl.sized[0] && ctrl.image.is_none() {
            ctrl.rect[2] = AUTO_W;
            ctrl.sized[0] = true;
        }
        if !ctrl.sized[1] && ctrl.image.is_none() {
            ctrl.rect[3] = AUTO_H;
            ctrl.sized[1] = true;
        }
        max_y = max_y.max(ctrl.rect[1] + ctrl.rect[3] + AUTO_MARGIN_Y);
    }

    Some(MacroPage {
        name,
        width: width.max(1.0),
        height: max_y.max(1.0),
        background,
        colour,
        controls,
    })
}
