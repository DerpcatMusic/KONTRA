//! DecentSampler `<ui>` parser: extracts page dimensions, background artwork,
//! tabs, interactive controls (`<labeled-knob>`, `<control>`, `<button>`,
//! `<menu>`, `<label>`, `<image>`), keyboard colour ranges, and `<binding>`
//! parameter targets.

use std::str::FromStr;

use kontra_ir as ir;
use roxmltree::Node;

/// Default DecentSampler `<ui>` dimensions when omitted.
pub const DEFAULT_WIDTH: f64 = 812.0;
pub const DEFAULT_HEIGHT: f64 = 375.0;

/// Curve mapping a control's UI value range onto a physical IR parameter range.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum BindingMap {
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
}

/// A `<binding>` resolved onto KONTRA's live parameter address space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedBinding {
    pub scope: ir::Scope,
    pub addr: ir::ParamAddr,
    pub map: BindingMap,
}

/// Raw and resolved metadata for one `<binding>` child inside a UI control.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiBinding {
    pub binding_type: String,
    pub level: String,
    pub position: u16,
    pub effect_index: u8,
    pub tags: String,
    pub parameter: String,
    pub translation: String,
    pub out_min: Option<f32>,
    pub out_max: Option<f32>,
    pub fixed_value: Option<f32>,
    pub resolved: Option<ResolvedBinding>,
}

/// Value formatting / stepping mode declared on a DecentSampler control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ValueType {
    #[default]
    Float,
    Integer,
    Percent,
    MusicalTime,
    Note,
}

/// One `<state>` inside a `<button>`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ButtonState {
    pub name: String,
    pub main_image: Option<String>,
    pub hover_image: Option<String>,
    pub click_image: Option<String>,
    pub bindings: Vec<UiBinding>,
}

/// One `<option>` inside a `<menu>`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuOption {
    pub name: String,
    pub bindings: Vec<UiBinding>,
}

/// Visual widget kind authored inside a DecentSampler `<tab>`.
#[derive(Clone, Debug, PartialEq)]
pub enum ControlKind {
    LabeledKnob,
    Knob,
    Slider { vertical: bool },
    Button { states: Vec<ButtonState> },
    Menu { options: Vec<MenuOption> },
    Label,
    Image,
}

/// One widget parsed from a DecentSampler `<ui>` / `<tab>`.
#[derive(Clone, Debug, PartialEq)]
pub struct UiControl {
    pub id: String,
    pub label: String,
    pub kind: ControlKind,
    /// `[x, y, width, height]` in `<ui>` coordinates.
    pub rect: [f64; 4],
    pub min: f64,
    pub max: f64,
    pub value: f64,
    pub value_type: ValueType,
    pub text_color: Option<String>,
    pub text_size: Option<f32>,
    pub h_align: Option<String>,
    pub track_fg: Option<String>,
    pub track_bg: Option<String>,
    pub image: Option<String>,
    pub hover_image: Option<String>,
    pub click_image: Option<String>,
    pub skin_frames: u32,
    pub skin_horizontal: bool,
    pub bindings: Vec<UiBinding>,
}

/// One `<tab>` page inside `<ui>`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UiTab {
    pub name: String,
    pub bg_image: Option<String>,
    pub bg_color: Option<String>,
    pub controls: Vec<UiControl>,
}

/// A `<keyboard><color loNote="..." hiNote="..." color="..."/></keyboard>` range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyColor {
    pub lo_note: u8,
    pub hi_note: u8,
    pub color: String,
}

/// Complete parsed `<ui>` specification from a `.dspreset` XML document.
#[derive(Clone, Debug, PartialEq)]
pub struct UiSpec {
    pub width: f64,
    pub height: f64,
    pub bg_image: Option<String>,
    pub bg_color: Option<String>,
    pub tabs: Vec<UiTab>,
    pub keyboard: Vec<KeyColor>,
}

fn attr_str<'a>(node: Node<'a, '_>, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|n| node.attribute(*n))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn attr_parse<T: FromStr>(node: Node<'_, '_>, names: &[&str]) -> Option<T> {
    attr_str(node, names)?.parse::<T>().ok()
}

fn attr_f64(node: Node<'_, '_>, names: &[&str]) -> Option<f64> {
    attr_parse::<f64>(node, names).filter(|v| v.is_finite())
}

fn attr_f32(node: Node<'_, '_>, names: &[&str]) -> Option<f32> {
    attr_parse::<f32>(node, names).filter(|v| v.is_finite())
}

fn parse_value_type(raw: Option<&str>) -> ValueType {
    match raw.unwrap_or("float").trim().to_ascii_lowercase().as_str() {
        "int" | "integer" => ValueType::Integer,
        "percent" => ValueType::Percent,
        "musical_time" => ValueType::MusicalTime,
        "note" => ValueType::Note,
        _ => ValueType::Float,
    }
}

/// Parses a `<ui>` element into [`UiSpec`].
#[must_use]
pub fn parse_ui(node: Node<'_, '_>) -> UiSpec {
    let width = attr_f64(node, &["width"]).unwrap_or(DEFAULT_WIDTH).max(1.0);
    let height = attr_f64(node, &["height"])
        .unwrap_or(DEFAULT_HEIGHT)
        .max(1.0);
    let bg_image = attr_str(node, &["bgImage", "bgimage"]).map(str::to_owned);
    let bg_color = attr_str(node, &["bgColor", "bgcolor"]).map(str::to_owned);

    let mut tabs = Vec::new();
    let mut loose_controls = Vec::new();
    let mut keyboard = Vec::new();
    let mut next_id = 0usize;

    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "tab" => {
                tabs.push(parse_tab(child, &bg_image, &bg_color, &mut next_id));
            }
            "keyboard" => {
                parse_keyboard(child, &mut keyboard);
            }
            _ => {
                if let Some(ctrl) = parse_control(child, &mut next_id) {
                    loose_controls.push(ctrl);
                }
            }
        }
    }

    if !loose_controls.is_empty() {
        tabs.insert(
            0,
            UiTab {
                name: "Main".to_owned(),
                bg_image: bg_image.clone(),
                bg_color: bg_color.clone(),
                controls: loose_controls,
            },
        );
    }

    if tabs.is_empty() {
        tabs.push(UiTab {
            name: "Main".to_owned(),
            bg_image: bg_image.clone(),
            bg_color: bg_color.clone(),
            controls: Vec::new(),
        });
    }

    UiSpec {
        width,
        height,
        bg_image,
        bg_color,
        tabs,
        keyboard,
    }
}

fn parse_tab(
    node: Node<'_, '_>,
    default_bg_image: &Option<String>,
    default_bg_color: &Option<String>,
    next_id: &mut usize,
) -> UiTab {
    let name = attr_str(node, &["name"]).unwrap_or("Main").to_owned();
    let bg_image = attr_str(node, &["bgImage", "bgimage"])
        .map(str::to_owned)
        .or_else(|| default_bg_image.clone());
    let bg_color = attr_str(node, &["bgColor", "bgcolor"])
        .map(str::to_owned)
        .or_else(|| default_bg_color.clone());
    let mut controls = Vec::new();
    for child in node.children().filter(Node::is_element) {
        if let Some(ctrl) = parse_control(child, next_id) {
            controls.push(ctrl);
        }
    }
    UiTab {
        name,
        bg_image,
        bg_color,
        controls,
    }
}

fn parse_keyboard(node: Node<'_, '_>, out: &mut Vec<KeyColor>) {
    for child in node.children().filter(Node::is_element) {
        if !child.has_tag_name("color") {
            continue;
        }
        let Some(lo_note) = attr_parse::<u8>(child, &["loNote", "lo_note"]).map(|n| n.min(127))
        else {
            continue;
        };
        let hi_note = attr_parse::<u8>(child, &["hiNote", "hi_note"])
            .unwrap_or(lo_note)
            .min(127);
        let Some(color) = attr_str(child, &["color"]).map(str::to_owned) else {
            continue;
        };
        out.push(KeyColor {
            lo_note: lo_note.min(hi_note),
            hi_note: lo_note.max(hi_note),
            color,
        });
    }
}

fn parse_control(node: Node<'_, '_>, next_id: &mut usize) -> Option<UiControl> {
    let tag = node.tag_name().name();
    let (default_w, default_h, kind) = match tag {
        "labeled-knob" => (80.0, 96.0, ControlKind::LabeledKnob),
        "control" => {
            let style = attr_str(node, &["style", "type"])
                .unwrap_or("rotary_horizontal_vertical")
                .to_ascii_lowercase();
            let orientation = attr_str(node, &["orientation"])
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_slider = style.contains("linear") || style.contains("slider");
            if is_slider {
                let vertical = orientation == "vertical"
                    || style.contains("vertical")
                    || (!orientation.contains("horizontal") && !style.contains("horizontal"));
                let (dw, dh) = if vertical {
                    (32.0, 120.0)
                } else {
                    (120.0, 32.0)
                };
                (dw, dh, ControlKind::Slider { vertical })
            } else {
                (64.0, 64.0, ControlKind::Knob)
            }
        }
        "button" => {
            let mut states = Vec::new();
            for st in node
                .children()
                .filter(|c| c.is_element() && c.has_tag_name("state"))
            {
                states.push(ButtonState {
                    name: attr_str(st, &["name"]).unwrap_or("").to_owned(),
                    main_image: attr_str(st, &["mainImage", "image"]).map(str::to_owned),
                    hover_image: attr_str(st, &["hoverImage"]).map(str::to_owned),
                    click_image: attr_str(st, &["clickImage"]).map(str::to_owned),
                    bindings: collect_bindings(st),
                });
            }
            (80.0, 32.0, ControlKind::Button { states })
        }
        "menu" => {
            let mut options = Vec::new();
            for opt in node
                .children()
                .filter(|c| c.is_element() && c.has_tag_name("option"))
            {
                options.push(MenuOption {
                    name: attr_str(opt, &["name", "text"]).unwrap_or("").to_owned(),
                    bindings: collect_bindings(opt),
                });
            }
            (120.0, 28.0, ControlKind::Menu { options })
        }
        "label" => (120.0, 24.0, ControlKind::Label),
        "image" => (64.0, 64.0, ControlKind::Image),
        _ => return None,
    };

    let idx = *next_id;
    *next_id += 1;

    let x = attr_f64(node, &["x"]).unwrap_or(0.0);
    let y = attr_f64(node, &["y"]).unwrap_or(0.0);
    let width = attr_f64(node, &["width"]).unwrap_or(default_w).max(1.0);
    let height = attr_f64(node, &["height"]).unwrap_or(default_h).max(1.0);
    let min = attr_f64(node, &["minValue", "min"]).unwrap_or(0.0);
    let max = attr_f64(node, &["maxValue", "max"]).unwrap_or(1.0);
    let value = attr_f64(node, &["value", "defaultValue"]).unwrap_or(min);
    let label = attr_str(node, &["label", "text", "placeholderText", "parameterName"])
        .unwrap_or("")
        .to_owned();
    let id = attr_str(node, &["parameterName", "name", "id"])
        .map(str::to_owned)
        .unwrap_or_else(|| format!("ds_{tag}_{idx}"));

    let image =
        attr_str(node, &["customSkinImage", "mainImage", "path", "image"]).map(str::to_owned);
    let hover_image = attr_str(node, &["hoverImage"]).map(str::to_owned);
    let click_image = attr_str(node, &["clickImage"]).map(str::to_owned);
    let skin_frames = attr_parse::<u32>(node, &["customSkinNumFrames", "numFrames"])
        .unwrap_or(1)
        .max(1);
    let skin_horizontal = attr_str(node, &["customSkinImageOrientation"])
        .is_some_and(|s| s.eq_ignore_ascii_case("horizontal"));

    Some(UiControl {
        id,
        label,
        kind,
        rect: [x, y, width, height],
        min,
        max,
        value,
        value_type: parse_value_type(attr_str(node, &["valueType"])),
        text_color: attr_str(node, &["textColor", "color"]).map(str::to_owned),
        text_size: attr_f32(node, &["textSize", "fontSize"]),
        h_align: attr_str(node, &["hAlign", "alignment"]).map(str::to_owned),
        track_fg: attr_str(node, &["trackForegroundColor"]).map(str::to_owned),
        track_bg: attr_str(node, &["trackBackgroundColor"]).map(str::to_owned),
        image,
        hover_image,
        click_image,
        skin_frames,
        skin_horizontal,
        bindings: collect_bindings(node),
    })
}

fn collect_bindings(node: Node<'_, '_>) -> Vec<UiBinding> {
    node.children()
        .filter(|c| c.is_element() && c.has_tag_name("binding"))
        .map(parse_binding)
        .collect()
}

fn parse_binding(node: Node<'_, '_>) -> UiBinding {
    let binding_type = attr_str(node, &["type"]).unwrap_or("").to_ascii_lowercase();
    let level = attr_str(node, &["level"])
        .unwrap_or("instrument")
        .to_ascii_lowercase();
    let position = attr_parse::<u16>(node, &["position"]).unwrap_or(0);
    let effect_index = attr_parse::<u8>(node, &["effectIndex"])
        .or_else(|| {
            matches!(level.as_str(), "instrument" | "")
                .then(|| attr_parse::<u8>(node, &["position"]))
                .flatten()
        })
        .unwrap_or(0);
    let tags = attr_str(node, &["tags"]).unwrap_or("").to_owned();
    let parameter = attr_str(node, &["parameter"]).unwrap_or("").to_owned();
    let translation = attr_str(node, &["translation"])
        .unwrap_or("linear")
        .to_ascii_lowercase();
    let out_min = attr_f32(node, &["translationOutputMin"]);
    let out_max = attr_f32(node, &["translationOutputMax"]);
    let fixed_value = attr_f32(node, &["translationValue"]);

    let resolved = resolve_binding(&level, position, effect_index, &parameter, out_min, out_max);

    UiBinding {
        binding_type,
        level,
        position,
        effect_index,
        tags,
        parameter,
        translation,
        out_min,
        out_max,
        fixed_value,
        resolved,
    }
}

fn resolve_binding(
    level: &str,
    position: u16,
    effect_index: u8,
    parameter: &str,
    out_min: Option<f32>,
    out_max: Option<f32>,
) -> Option<ResolvedBinding> {
    let norm = parameter.trim().to_ascii_uppercase();
    let is_group = level == "group";
    let scope = if is_group {
        ir::Scope::Group(position)
    } else {
        ir::Scope::Instrument
    };
    let group_scope = ir::Scope::Group(if is_group { position } else { 0 });

    let linear_or_direct = |def_min: Option<f32>, def_max: Option<f32>| match (
        out_min.or(def_min),
        out_max.or(def_max),
    ) {
        (Some(min), Some(max)) => BindingMap::Linear { min, max },
        _ => BindingMap::Direct,
    };

    let (resolved_scope, addr, map) = match norm.as_str() {
        "AMP_VOLUME" | "GROUP_VOLUME" => {
            (scope, ir::ParamAddr::Volume, linear_or_direct(None, None))
        }
        "PAN" | "GROUP_PAN" => {
            let map = match (out_min, out_max) {
                (Some(lo), Some(hi)) if lo.abs() > 1.0 || hi.abs() > 1.0 => BindingMap::Linear {
                    min: (lo / 100.0).clamp(-1.0, 1.0),
                    max: (hi / 100.0).clamp(-1.0, 1.0),
                },
                (Some(min), Some(max)) => BindingMap::Linear { min, max },
                _ => BindingMap::Linear {
                    min: -1.0,
                    max: 1.0,
                },
            };
            (scope, ir::ParamAddr::Pan, map)
        }
        "PITCH" | "GLOBAL_TUNING" | "GROUP_TUNING" => {
            (scope, ir::ParamAddr::Pitch, linear_or_direct(None, None))
        }
        "ENV_ATTACK" => (
            group_scope,
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Attack,
            },
            linear_or_direct(None, None),
        ),
        "ENV_DECAY" => (
            group_scope,
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Decay,
            },
            linear_or_direct(None, None),
        ),
        "ENV_SUSTAIN" => (
            group_scope,
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Sustain,
            },
            linear_or_direct(None, None),
        ),
        "ENV_RELEASE" => (
            group_scope,
            ir::ParamAddr::EnvelopeStage {
                envelope: None,
                stage: ir::EnvStage::Release,
            },
            linear_or_direct(None, None),
        ),
        "FX_FILTER_FREQUENCY" | "FX_CUTOFF" => {
            let map = match (out_min, out_max) {
                (Some(min), Some(max)) if min > 0.0 && max > 0.0 => {
                    BindingMap::Exponential { min, max }
                }
                (Some(min), Some(max)) => BindingMap::Linear { min, max },
                _ => BindingMap::Exponential {
                    min: 20.0,
                    max: 20_000.0,
                },
            };
            (
                group_scope,
                ir::ParamAddr::FilterCutoff {
                    insert: effect_index,
                },
                map,
            )
        }
        "FX_FILTER_RESONANCE" | "FX_FILTER_Q" | "FX_RESONANCE" => (
            group_scope,
            ir::ParamAddr::FilterResonance {
                insert: effect_index,
            },
            linear_or_direct(Some(0.05), Some(1.5)),
        ),
        "FX_FILTER_GAIN" => (
            group_scope,
            ir::ParamAddr::EqBandGain {
                insert: effect_index,
                band: 0,
            },
            linear_or_direct(Some(-24.0), Some(24.0)),
        ),
        "FX_REVERB_WET_LEVEL" | "FX_DELAY_WET_LEVEL" | "FX_MIX" | "FX_WET_LEVEL" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::Output,
            },
            linear_or_direct(Some(0.0), Some(1.0)),
        ),
        "FX_DRY_LEVEL" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::Dry,
            },
            linear_or_direct(Some(0.0), Some(1.0)),
        ),
        "FX_REVERB_ROOM_SIZE" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::ReverbSeconds,
            },
            match (out_min, out_max) {
                (Some(lo), Some(hi)) => BindingMap::Linear {
                    min: 0.4 + lo.clamp(0.0, 1.0) * 5.6,
                    max: 0.4 + hi.clamp(0.0, 1.0) * 5.6,
                },
                _ => BindingMap::Linear { min: 0.4, max: 6.0 },
            },
        ),
        "FX_REVERB_DAMPING" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::ReverbDamping,
            },
            linear_or_direct(Some(0.0), Some(1.0)),
        ),
        "FX_REVERB_PREDELAY" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::ReverbPredelay,
            },
            linear_or_direct(Some(0.0), Some(250.0)),
        ),
        "FX_DELAY_TIME" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::DelayMs,
            },
            match (out_min, out_max) {
                (Some(lo), Some(hi)) => BindingMap::Linear {
                    min: lo * 1000.0,
                    max: hi * 1000.0,
                },
                _ => BindingMap::Linear {
                    min: 1.0,
                    max: 2000.0,
                },
            },
        ),
        "FX_DELAY_CUTOFF" | "FX_FEEDBACK_CUTOFF" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::DelayDampingHz,
            },
            linear_or_direct(Some(20.0), Some(22_000.0)),
        ),
        "FX_DRIVE" | "FX_GAIN" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::ShaperAmount,
            },
            linear_or_direct(Some(0.0), Some(1.0)),
        ),
        "FX_BIT_DEPTH" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::CrushBits,
            },
            linear_or_direct(Some(1.0), Some(24.0)),
        ),
        "FX_SAMPLE_RATE_REDUCTION" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::CrushRate,
            },
            linear_or_direct(Some(0.03), Some(1.0)),
        ),
        "FX_MOD_RATE" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::ModRate,
            },
            linear_or_direct(Some(0.05), Some(10.0)),
        ),
        "FX_MOD_DEPTH" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::PhaserExponent,
            },
            linear_or_direct(Some(0.0), Some(3.453_877_6)),
        ),
        "FX_PHASER_FEEDBACK" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::PhaserFeedback,
            },
            linear_or_direct(Some(-0.99), Some(0.99)),
        ),
        "FX_COMPRESSOR_THRESHOLD" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::CompressorThreshold,
            },
            linear_or_direct(Some(-60.0), Some(0.0)),
        ),
        "FX_COMPRESSOR_RATIO" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::CompressorRatio,
            },
            linear_or_direct(Some(1.0), Some(20.0)),
        ),
        "FX_COMPRESSOR_ATTACK" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::CompressorAttack,
            },
            linear_or_direct(Some(0.1), Some(200.0)),
        ),
        "FX_COMPRESSOR_RELEASE" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::CompressorRelease,
            },
            linear_or_direct(Some(5.0), Some(2000.0)),
        ),
        "FX_COMPRESSOR_OUTPUT_GAIN" | "FX_COMPRESSOR_MAKEUP" => (
            scope,
            ir::ParamAddr::EffectParam {
                insert: effect_index,
                param: ir::EffectParam::CompressorMakeup,
            },
            linear_or_direct(Some(-24.0), Some(24.0)),
        ),
        _ => return None,
    };

    Some(ResolvedBinding {
        scope: resolved_scope,
        addr,
        map,
    })
}
