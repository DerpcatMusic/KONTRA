//! Falcon XML Info-page / Macro-page UI parser for `.uvip` / `.m5p` programs
//! that author their front panel in `<Properties>`, `<InfoPage>`/`<MacroPage>`,
//! and `<ControlSignalSources>`/`<Modulators>/<ConstantModulation>` rather than
//! a Lua `<ScriptProcessor>`.

use std::collections::{HashMap, HashSet};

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
    /// Live `ir::Source::Macro` ID (`128 * owner + n`), or `usize::MAX` for decorative elements.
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
    /// Authored filmstrip frame count (`0` means auto-detect from sidecar/aspect).
    pub frames: u32,
    /// Whether the filmstrip frames run horizontally instead of vertically.
    pub horizontal: bool,
    /// Optional JUCE `RectanglePlacement` bitmask.
    pub placement: Option<u32>,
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

fn attr_u32(node: Node<'_, '_>, names: &[&str]) -> Option<u32> {
    attr_str(node, names)?.parse::<u32>().ok()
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

fn parse_style_str(raw: &str) -> MacroStyle {
    let raw = raw.to_ascii_lowercase();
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

/// Checks whether `node` should appear on an auto-generated macro page,
/// aligned with [`crate::program::matrix::live_macro`] so non-`Public`
/// macros on scriptless programs are never emitted as dead controls.
fn is_exposed_macro(node: Node<'_, '_>, has_script: bool) -> bool {
    if !attr_flag(node, &["Visible"], true) {
        return false;
    }
    if attr_flag(node, &["Public"], false) {
        return true;
    }
    if !has_script {
        return false;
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

fn control_from_node(
    node: Node<'_, '_>,
    index: usize,
    default_style: MacroStyle,
    offset: [f64; 2],
) -> MacroControl {
    let props = node.children().find(|c| c.has_tag_name("Properties"));
    let pick_str =
        |names: &[&str]| attr_str(node, names).or_else(|| props.and_then(|p| attr_str(p, names)));
    let pick_num =
        |names: &[&str]| attr_num(node, names).or_else(|| props.and_then(|p| attr_num(p, names)));
    let pick_u32 =
        |names: &[&str]| attr_u32(node, names).or_else(|| props.and_then(|p| attr_u32(p, names)));
    let name = pick_str(&["Name"]).unwrap_or_default().to_owned();
    let display_name = pick_str(&["DisplayName", "Text"])
        .unwrap_or(name.as_str())
        .to_owned();
    let pick_flag = |names: &[&str], default: bool| -> bool {
        match pick_str(names) {
            Some(v) => match v.to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" => true,
                "0" | "false" | "no" => false,
                _ => default,
            },
            None => default,
        }
    };
    let bipolar = pick_flag(&["Bipolar"], false);
    let min = pick_num(&["Min", "MinValue"]).unwrap_or(if bipolar { -1.0 } else { 0.0 });
    let max = pick_num(&["Max", "MaxValue"]).unwrap_or(1.0);
    let value = pick_num(&["Value", "Default"]).unwrap_or(0.0);
    let x = pick_num(&["X", "PosX"]);
    let y = pick_num(&["Y", "PosY"]);
    let width = pick_num(&["Width", "W"]);
    let height = pick_num(&["Height", "H"]);
    let style = pick_str(&["Style", "ControlType", "WidgetType", "Type"])
        .map_or(default_style, parse_style_str);
    let items = pick_str(&["Items", "Choices"])
        .map(|s| s.split('|').map(|i| i.trim().to_owned()).collect())
        .unwrap_or_default();
    let frames =
        pick_u32(&["NumFrames", "Frames", "StripSteps", "FrameCount", "Steps"]).unwrap_or(0);
    let horizontal = pick_flag(&["Horizontal", "StripHorizontal"], false)
        || pick_str(&["Orientation", "StripOrientation"])
            .is_some_and(|s| s.eq_ignore_ascii_case("horizontal"));
    let placement = pick_u32(&["RectanglePlacement", "Placement"]);
    let positioned = x.is_some() || y.is_some() || offset[0] != 0.0 || offset[1] != 0.0;
    MacroControl {
        index,
        name,
        display_name,
        style,
        rect: [
            x.unwrap_or(0.0) + offset[0],
            y.unwrap_or(0.0) + offset[1],
            width.unwrap_or(0.0),
            height.unwrap_or(0.0),
        ],
        sized: [width.is_some(), height.is_some()],
        positioned,
        value,
        min,
        max,
        bipolar,
        visible: attr_flag(node, &["Visible"], true),
        image: pick_str(&["CustomImage", "Image", "StripImage", "BackgroundImage"])
            .map(str::to_owned),
        frames,
        horizontal,
        placement,
        colour: pick_str(&["Colour", "Color", "BackgroundColour"]).map(str::to_owned),
        unit: pick_str(&["Unit"]).unwrap_or_default().to_owned(),
        items,
    }
}

fn program_has_script(program: Node<'_, '_>) -> bool {
    let scripted = |owner: Node<'_, '_>| {
        owner
            .children()
            .filter(|c| c.has_tag_name("EventProcessors") || c.has_tag_name("Scripts"))
            .flat_map(|c| c.children())
            .any(|p| p.has_tag_name("ScriptProcessor") && !attr_flag(p, &["Bypass"], false))
    };
    if scripted(program) {
        return true;
    }
    program
        .children()
        .filter(|c| c.has_tag_name("Layers"))
        .flat_map(|c| c.children())
        .filter(Node::is_element)
        .any(scripted)
}

#[derive(Clone, Debug)]
struct LiveMacroEntry {
    macro_id: usize,
    control: MacroControl,
    exposed: bool,
}

fn collect_owner_macros(
    program: Node<'_, '_>,
    owner: Node<'_, '_>,
    has_script: bool,
    out: &mut Vec<LiveMacroEntry>,
) {
    for container in owner
        .children()
        .filter(|c| c.has_tag_name("ControlSignalSources") || c.has_tag_name("Modulators"))
    {
        for node in container.children().filter(Node::is_element) {
            if node.has_tag_name("ConstantModulation")
                && let Some(macro_id) =
                    crate::program::matrix::live_macro(program, node).map(usize::from)
            {
                let exposed = is_exposed_macro(node, has_script);
                let ctrl = control_from_node(node, macro_id, MacroStyle::Knob, [0.0, 0.0]);
                out.push(LiveMacroEntry {
                    macro_id,
                    control: ctrl,
                    exposed,
                });
            }
        }
    }
}

fn resolve_info_macro<'e>(
    node: Node<'_, '_>,
    by_name: &HashMap<String, usize>,
    by_id: &HashMap<usize, usize>,
    entries: &'e [LiveMacroEntry],
) -> Option<&'e LiveMacroEntry> {
    let props = node.children().find(|c| c.has_tag_name("Properties"));
    let pick_str =
        |names: &[&str]| attr_str(node, names).or_else(|| props.and_then(|p| attr_str(p, names)));
    let pick_u32 =
        |names: &[&str]| attr_u32(node, names).or_else(|| props.and_then(|p| attr_u32(p, names)));

    if let Some(id) = pick_u32(&["MacroIndex", "MacroId", "Index"])
        && let Some(&entry_idx) = by_id.get(&(id as usize))
    {
        return entries.get(entry_idx);
    }

    for key in [
        "Connection",
        "Macro",
        "Target",
        "Parameter",
        "MacroName",
        "Source",
        "Name",
        "DisplayName",
    ] {
        if let Some(raw) = pick_str(&[key]) {
            let trimmed = raw.trim();
            if let Some(&entry_idx) = by_name.get(&trimmed.to_ascii_lowercase()) {
                return entries.get(entry_idx);
            }
            // Also match dotted/path targets like `Program/Macro 1` or `Layer 1.Macro 2`.
            if let Some(tail) = trimmed.rsplit(['/', '.', ':']).next()
                && let Some(&entry_idx) = by_name.get(&tail.trim().to_ascii_lowercase())
            {
                return entries.get(entry_idx);
            }
        }
    }
    None
}

fn walk_info_container(
    container: Node<'_, '_>,
    offset: [f64; 2],
    by_name: &HashMap<String, usize>,
    by_id: &HashMap<usize, usize>,
    entries: &[LiveMacroEntry],
    bound_macros: &mut HashSet<usize>,
    out: &mut Vec<MacroControl>,
) {
    let mut seen_tabs = 0usize;
    for child in container.children().filter(Node::is_element) {
        let tag = child.tag_name().name();
        match tag {
            "Group" | "Panel" | "Tab" | "Container" | "Page" | "Section" => {
                if !attr_flag(child, &["Visible"], true) {
                    continue;
                }
                let hidden_tab = if tag == "Tab" {
                    let idx = seen_tabs;
                    seen_tabs += 1;
                    idx > 0
                } else {
                    false
                };
                let cx = attr_num(child, &["X", "PosX"]).unwrap_or(0.0);
                let cy = attr_num(child, &["Y", "PosY"]).unwrap_or(0.0);
                let before = out.len();
                walk_info_container(
                    child,
                    [offset[0] + cx, offset[1] + cy],
                    by_name,
                    by_id,
                    entries,
                    bound_macros,
                    out,
                );
                if hidden_tab {
                    for ctrl in out.iter_mut().skip(before) {
                        ctrl.visible = false;
                    }
                }
            }
            "Label" | "Image" | "Button" | "OnOffButton" | "Slider" | "Menu" | "Knob" | "Macro" => {
                let default_style = match tag {
                    "Label" => MacroStyle::Label,
                    "Image" => MacroStyle::Image,
                    "Button" => MacroStyle::Button,
                    "OnOffButton" => MacroStyle::OnOffButton,
                    "Slider" => MacroStyle::Slider,
                    "Menu" => MacroStyle::Menu,
                    _ => MacroStyle::Knob,
                };
                let is_decorative = matches!(default_style, MacroStyle::Label | MacroStyle::Image);
                let matched = (!is_decorative)
                    .then(|| resolve_info_macro(child, by_name, by_id, entries))
                    .flatten();
                let index = matched.map_or(usize::MAX, |e| e.macro_id);
                let mut ctrl = control_from_node(child, index, default_style, offset);
                if let Some(entry) = matched {
                    bound_macros.insert(entry.macro_id);
                    // Inherit numeric domain/initial value/unit from the ConstantModulation when
                    // the InfoPage element did not override them.
                    if attr_num(child, &["Min", "MinValue"]).is_none() {
                        ctrl.min = entry.control.min;
                    }
                    if attr_num(child, &["Max", "MaxValue"]).is_none() {
                        ctrl.max = entry.control.max;
                    }
                    if attr_num(child, &["Value", "Default"]).is_none() {
                        ctrl.value = entry.control.value;
                    }
                    if attr_str(child, &["Bipolar"]).is_none() {
                        ctrl.bipolar = entry.control.bipolar;
                    }
                    if ctrl.unit.is_empty() {
                        ctrl.unit.clone_from(&entry.control.unit);
                    }
                    if ctrl.display_name.is_empty() {
                        ctrl.display_name.clone_from(&entry.control.display_name);
                    }
                }
                out.push(ctrl);
            }
            _ => {}
        }
    }
}

/// Parses a Falcon XML Info/Macro page from a `.uvip` or `.m5p` XML string.
/// Returns `None` if the XML has no `<Program>` or no visible macro controls/background.
#[must_use]
pub fn parse_macro_page(xml: &str) -> Option<MacroPage> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let program = doc
        .descendants()
        .find(|n| n.is_element() && n.has_tag_name("Program"))?;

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
        .unwrap_or("Falcon Program")
        .to_owned();
    let width = pick_num(&["PanelWidth", "Width", "InfoPageWidth"]).unwrap_or(DEFAULT_WIDTH);
    let height = pick_num(&["PanelHeight", "Height", "InfoPageHeight"]).unwrap_or(DEFAULT_HEIGHT);
    let background =
        pick_str(&["CustomImage", "BackgroundImage", "InfoPageImage", "Image"]).map(str::to_owned);
    let colour =
        pick_str(&["BackgroundColour", "BackgroundColor", "Color", "Colour"]).map(str::to_owned);

    let has_script = program_has_script(program);

    // Collect program-level (owner 0) and layer-level (owner 1+layer) macros with
    // cumulative slot indices matching `matrix::live_macro`.
    let mut macro_entries = Vec::new();
    collect_owner_macros(program, program, has_script, &mut macro_entries);
    for layer in program
        .children()
        .filter(|c| c.has_tag_name("Layers"))
        .flat_map(|c| c.children())
        .filter(Node::is_element)
    {
        collect_owner_macros(program, layer, has_script, &mut macro_entries);
    }

    let mut by_name: HashMap<String, usize> = HashMap::new();
    let mut by_id: HashMap<usize, usize> = HashMap::new();
    for (idx, entry) in macro_entries.iter().enumerate() {
        by_id.insert(entry.macro_id, idx);
        if !entry.control.name.is_empty() {
            by_name
                .entry(entry.control.name.to_ascii_lowercase())
                .or_insert(idx);
        }
        if !entry.control.display_name.is_empty() {
            by_name
                .entry(entry.control.display_name.to_ascii_lowercase())
                .or_insert(idx);
        }
    }

    // Parse InfoPage / MacroPage (recursing into nested Group/Panel/Tab containers)
    // and track which macro IDs are already bound so we don't duplicate them.
    let mut info_controls = Vec::new();
    let mut bound_macros = HashSet::new();
    if let Some(info_node) = info {
        walk_info_container(
            info_node,
            [0.0, 0.0],
            &by_name,
            &by_id,
            &macro_entries,
            &mut bound_macros,
            &mut info_controls,
        );
    }

    let mut controls = Vec::new();
    for entry in macro_entries {
        if entry.exposed && !bound_macros.contains(&entry.macro_id) {
            controls.push(entry.control);
        }
    }
    controls.extend(info_controls);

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
