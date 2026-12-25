//! DecentSampler `.dspreset` `<ui>` builder producing a [`kontra_ui_model::Interface`].

use std::collections::HashMap;

use kontra_ui_model as ui;

/// Plain-data DecentSampler `<ui>` specification consumed by [`build`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceSpec {
    pub width: f64,
    pub height: f64,
    pub bg_image: Option<String>,
    pub bg_color: Option<String>,
    pub tabs: Vec<FaceTab>,
    pub keyboard: Vec<FaceKeyColor>,
}

/// One `<tab>` page inside a DecentSampler `<ui>`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceTab {
    pub name: String,
    pub bg_image: Option<String>,
    pub bg_color: Option<String>,
    pub controls: Vec<FaceControl>,
}

/// One `<keyboard><color .../></keyboard>` range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FaceKeyColor {
    pub lo_note: u8,
    pub hi_note: u8,
    pub color: String,
}

/// One `<state>` inside a DecentSampler `<button>`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceButtonState {
    pub name: String,
    pub main_image: Option<String>,
    pub hover_image: Option<String>,
    pub click_image: Option<String>,
}

/// Control kind for a DecentSampler widget.
#[derive(Clone, Debug, PartialEq)]
pub enum FaceKind {
    LabeledKnob,
    Knob,
    Slider { vertical: bool },
    Button { states: Vec<FaceButtonState> },
    Menu { options: Vec<String> },
    Label,
    Image,
}

/// One control on a DecentSampler `<tab>`.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceControl {
    pub id: String,
    pub label: String,
    pub kind: FaceKind,
    pub rect: [f64; 4],
    pub min: f64,
    pub max: f64,
    pub value: f64,
    pub integer: bool,
    pub unit: String,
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
    pub binding: Option<ui::ParamBinding>,
}

const DEFAULT_TEXT: ui::Rgba = ui::Rgba::rgb(0xE8_EA_ED);
const DEFAULT_ACCENT: ui::Rgba = ui::Rgba::rgb(0x4C_9A_FF);
const DEFAULT_BG: ui::Rgba = ui::Rgba::rgb(0x1E_21_26);

/// Parses a DecentSampler ARGB/RGB hex or named colour (`FF112233`, `#112233`, `"white"`).
#[must_use]
pub fn parse_color(raw: &str) -> Option<ui::Rgba> {
    crate::color::parse_color(raw)
}

fn parse_align(raw: Option<&str>) -> ui::Align {
    match raw.unwrap_or("center").trim().to_ascii_lowercase().as_str() {
        "left" => ui::Align::Left,
        "right" => ui::Align::Right,
        _ => ui::Align::Center,
    }
}

fn clean_path(raw: &str) -> Option<String> {
    let normalized = raw.trim().replace('\\', "/");
    if normalized.is_empty() || normalized.starts_with('/') {
        return None;
    }
    let p = std::path::Path::new(&normalized);
    if p.is_absolute()
        || p.components().any(|c| {
            matches!(
                c,
                std::path::Component::ParentDir
                    | std::path::Component::RootDir
                    | std::path::Component::Prefix(_)
            )
        })
    {
        return None;
    }
    Some(normalized)
}

/// Converts a parsed DecentSampler `<ui>` specification into a [`ui::Interface`].
#[must_use]
pub fn from_ui_spec(
    spec: &kontra_format_decentsampler::ui::UiSpec,
    meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
) -> ui::Interface {
    use kontra_format_decentsampler::ui as ds_ui;

    let map_binding = |bindings: &[ds_ui::UiBinding]| -> Option<ui::ParamBinding> {
        let resolved = bindings.iter().find_map(|b| b.resolved)?;
        let map = match resolved.map {
            ds_ui::BindingMap::Direct => ui::ParamMap::Direct,
            ds_ui::BindingMap::Linear { min, max } => ui::ParamMap::Linear { min, max },
            ds_ui::BindingMap::Exponential { min, max } => ui::ParamMap::Exponential { min, max },
        };
        Some(ui::ParamBinding::with_map(
            resolved.scope,
            resolved.addr,
            map,
        ))
    };

    let face_spec = FaceSpec {
        width: spec.width,
        height: spec.height,
        bg_image: spec.bg_image.clone(),
        bg_color: spec.bg_color.clone(),
        tabs: spec
            .tabs
            .iter()
            .map(|tab| FaceTab {
                name: tab.name.clone(),
                bg_image: tab.bg_image.clone(),
                bg_color: tab.bg_color.clone(),
                controls: tab
                    .controls
                    .iter()
                    .map(|c| {
                        let (kind, fallback_binding) = match &c.kind {
                            ds_ui::ControlKind::LabeledKnob => (FaceKind::LabeledKnob, None),
                            ds_ui::ControlKind::Knob => (FaceKind::Knob, None),
                            ds_ui::ControlKind::Slider { vertical } => (
                                FaceKind::Slider {
                                    vertical: *vertical,
                                },
                                None,
                            ),
                            ds_ui::ControlKind::Button { states } => {
                                let fb = states.iter().find_map(|s| map_binding(&s.bindings));
                                let f_states = states
                                    .iter()
                                    .map(|s| FaceButtonState {
                                        name: s.name.clone(),
                                        main_image: s.main_image.clone(),
                                        hover_image: s.hover_image.clone(),
                                        click_image: s.click_image.clone(),
                                    })
                                    .collect();
                                (FaceKind::Button { states: f_states }, fb)
                            }
                            ds_ui::ControlKind::Menu { options } => {
                                let fb = options.iter().find_map(|o| map_binding(&o.bindings));
                                let names = options.iter().map(|o| o.name.clone()).collect();
                                (FaceKind::Menu { options: names }, fb)
                            }
                            ds_ui::ControlKind::Label => (FaceKind::Label, None),
                            ds_ui::ControlKind::Image => (FaceKind::Image, None),
                        };
                        let unit = match c.value_type {
                            ds_ui::ValueType::Percent => "Percent".to_owned(),
                            ds_ui::ValueType::Note => "MidiKey".to_owned(),
                            _ => String::new(),
                        };
                        FaceControl {
                            id: c.id.clone(),
                            label: c.label.clone(),
                            kind,
                            rect: c.rect,
                            min: c.min,
                            max: c.max,
                            value: c.value,
                            integer: c.value_type == ds_ui::ValueType::Integer,
                            unit,
                            text_color: c.text_color.clone(),
                            text_size: c.text_size,
                            h_align: c.h_align.clone(),
                            track_fg: c.track_fg.clone(),
                            track_bg: c.track_bg.clone(),
                            image: c.image.clone(),
                            hover_image: c.hover_image.clone(),
                            click_image: c.click_image.clone(),
                            skin_frames: c.skin_frames,
                            skin_horizontal: c.skin_horizontal,
                            binding: map_binding(&c.bindings).or(fallback_binding),
                        }
                    })
                    .collect(),
            })
            .collect(),
        keyboard: spec
            .keyboard
            .iter()
            .map(|k| FaceKeyColor {
                lo_note: k.lo_note,
                hi_note: k.hi_note,
                color: k.color.clone(),
            })
            .collect(),
    };
    build(&face_spec, meta)
}

/// Builds a [`kontra_ui_model::Interface`] from a parsed DecentSampler [`FaceSpec`].
#[must_use]
pub fn build(spec: &FaceSpec, picture: &dyn Fn(&str) -> Option<ui::ImageMeta>) -> ui::Interface {
    let mut tree = ui::Interface {
        source: ui::Source::Generated,
        performance: true,
        z_order: ui::ZOrder::SiblingLocal,
        picture_sizing: ui::PictureSizing::PreserveAuthoredRect,
        stock_skin: ui::StockSkin::Minimal,
        text_policy: ui::TextPolicy::FALCON_LUA,
        ..Default::default()
    };

    let mut assets: HashMap<(String, u32, bool, [bool; 2]), usize> = HashMap::new();
    let mut add_asset = |tree: &mut ui::Interface,
                         raw_path: &str,
                         frames: u32,
                         horizontal: bool,
                         stretch: [bool; 2]|
     -> Option<ui::AssetRef> {
        let path = clean_path(raw_path)?;
        let frames = frames.max(1);
        let at = *assets
            .entry((path.clone(), frames, horizontal, stretch))
            .or_insert_with(|| {
                let mut meta = picture(&path).unwrap_or_default();
                let axis = if horizontal {
                    ui::Orientation::Horizontal
                } else {
                    ui::Orientation::Vertical
                };
                if frames > 1 && meta.frames <= 1 {
                    meta.size = meta.size.map(|s| match axis {
                        ui::Orientation::Horizontal => ui::Size {
                            width: (s.width / f64::from(frames)).floor(),
                            height: s.height,
                        },
                        ui::Orientation::Vertical => ui::Size {
                            width: s.width,
                            height: (s.height / f64::from(frames)).floor(),
                        },
                    });
                }
                meta.frames = frames;
                meta.axis = axis;
                meta.stretch = stretch;
                tree.assets.push(ui::Asset {
                    path,
                    kind: ui::AssetKind::Image(meta),
                });
                tree.assets.len() - 1
            });
        Some(ui::AssetRef(at))
    };

    let tabs: Vec<FaceTab> = if spec.tabs.is_empty() {
        vec![FaceTab {
            name: "Main".to_owned(),
            bg_image: spec.bg_image.clone(),
            bg_color: spec.bg_color.clone(),
            controls: Vec::new(),
        }]
    } else {
        spec.tabs.clone()
    };

    let tab_bar_h = if tabs.len() > 1 { 26.0 } else { 0.0 };
    let page_size = ui::Size {
        width: spec.width.max(1.0),
        height: spec.height.max(1.0) + tab_bar_h,
    };

    let Some(first_tab) = tabs.first() else {
        return tree;
    };
    let bg_img = first_tab
        .bg_image
        .as_deref()
        .or(spec.bg_image.as_deref())
        .and_then(|p| add_asset(&mut tree, p, 1, false, [true; 2]));
    let bg_color = first_tab
        .bg_color
        .as_deref()
        .or(spec.bg_color.as_deref())
        .and_then(parse_color)
        .or_else(|| bg_img.is_none().then_some(DEFAULT_BG));

    tree.pages.push(ui::Page {
        name: if first_tab.name.is_empty() {
            "Main".to_owned()
        } else {
            first_tab.name.clone()
        },
        size: page_size,
        height_rows: None,
        background: ui::Background {
            color: bg_color,
            image: bg_img,
            ..Default::default()
        },
    });

    // Multi-tab DecentSampler faces render all tabs onto `PageRef(0)` inside per-tab panels
    // so every tab is reachable via the top switcher bar without changing `PageRef(0)` callers.
    if tabs.len() > 1 {
        let btn_w = (page_size.width / tabs.len() as f64).clamp(64.0, 140.0);
        for (tab_idx, tab) in tabs.iter().enumerate() {
            let mut btn = ui::Widget::new(
                format!("ds_tab_btn_{tab_idx}"),
                ui::PageRef(0),
                ui::Rect {
                    x: tab_idx as f64 * btn_w,
                    y: 0.0,
                    width: btn_w - 2.0,
                    height: tab_bar_h - 2.0,
                },
                ui::Kind::Button { momentary: false },
            );
            btn.text = if tab.name.is_empty() {
                format!("Tab {}", tab_idx + 1)
            } else {
                tab.name.clone()
            };
            btn.initial_value = if tab_idx == 0 { 1.0 } else { 0.0 };
            btn.value = Some(ui::Value::Integer(i32::from(tab_idx == 0)));
            btn.colors.background = Some(if tab_idx == 0 {
                ui::Rgba::rgb(0x004a_7ca8)
            } else {
                ui::Rgba::rgb(0x0028_2c34)
            });
            tree.widgets.push(btn);
        }
    }

    for (tab_idx, tab) in tabs.iter().enumerate() {
        let parent = if tabs.len() > 1 {
            let panel_idx = tree.widgets.len();
            let mut panel = ui::Widget::new(
                format!("ds_tab_panel_{tab_idx}"),
                ui::PageRef(0),
                ui::Rect {
                    x: 0.0,
                    y: tab_bar_h,
                    width: spec.width.max(1.0),
                    height: spec.height.max(1.0),
                },
                ui::Kind::Panel,
            );
            panel.hidden = tab_idx != 0;
            if tab_idx > 0
                && let Some(tbg) = tab
                    .bg_image
                    .as_deref()
                    .and_then(|p| add_asset(&mut tree, p, 1, false, [true; 2]))
            {
                panel
                    .images
                    .push(ui::ImageUse::new(tbg, ui::Role::Background));
            }
            if tab_idx > 0 {
                panel.colors.background = tab.bg_color.as_deref().and_then(parse_color);
            }
            tree.widgets.push(panel);
            Some(ui::WidgetRef(panel_idx))
        } else {
            None
        };
        for ctrl in &tab.controls {
            let before = tree.widgets.len();
            emit_control(&mut tree, ui::PageRef(0), ctrl, &mut add_asset);
            if let Some(p) = parent {
                for w in tree.widgets.iter_mut().skip(before) {
                    w.parent = Some(p);
                }
            }
        }
    }

    // Populate keybed colours from `<keyboard><color .../></keyboard>`.
    let mut key_map: HashMap<u8, ui::Rgba> = HashMap::new();
    for kc in &spec.keyboard {
        let Some(rgba) = parse_color(&kc.color) else {
            continue;
        };
        for note in kc.lo_note..=kc.hi_note.min(127) {
            key_map.insert(note, rgba);
        }
    }
    let mut keybed: Vec<(u8, ui::Rgba)> = key_map.into_iter().collect();
    keybed.sort_by_key(|(note, _)| *note);
    tree.keybed = keybed;

    tree
}

fn emit_control(
    tree: &mut ui::Interface,
    page: ui::PageRef,
    ctrl: &FaceControl,
    add_asset: &mut impl FnMut(&mut ui::Interface, &str, u32, bool, [bool; 2]) -> Option<ui::AssetRef>,
) {
    let rect = ui::Rect {
        x: ctrl.rect[0],
        y: ctrl.rect[1],
        width: ctrl.rect[2].max(1.0),
        height: ctrl.rect[3].max(1.0),
    };
    let range = ui::Range {
        min: ctrl.min,
        max: if (ctrl.max - ctrl.min).abs() > f64::EPSILON {
            ctrl.max
        } else {
            ctrl.min + 1.0
        },
        default: ctrl.value,
        step: ctrl.integer.then_some(1.0),
    };
    let display = ui::Display {
        ratio: 1.0,
        unit: ctrl.unit.clone(),
        format: ui::ValueFormat::CompactTrimmed,
    };

    let (kind, menu_cycle, initial_value, value) = match &ctrl.kind {
        FaceKind::LabeledKnob | FaceKind::Knob => (
            ui::Kind::Knob { range, display },
            false,
            ctrl.value,
            Some(if ctrl.integer {
                ui::Value::Integer(ctrl.value.round() as i32)
            } else {
                ui::Value::Real(ctrl.value)
            }),
        ),
        FaceKind::Slider { vertical } => (
            ui::Kind::Slider {
                range,
                orientation: if *vertical {
                    ui::Orientation::Vertical
                } else {
                    ui::Orientation::Horizontal
                },
            },
            false,
            ctrl.value,
            Some(if ctrl.integer {
                ui::Value::Integer(ctrl.value.round() as i32)
            } else {
                ui::Value::Real(ctrl.value)
            }),
        ),
        FaceKind::Button { states } if states.len() > 2 => {
            let items = states
                .iter()
                .enumerate()
                .map(|(i, st)| ui::MenuItem {
                    text: if st.name.is_empty() {
                        format!("State {}", i + 1)
                    } else {
                        st.name.clone()
                    },
                    value: i as i32,
                    visible: true,
                })
                .collect();
            let v = ctrl.value.round() as i32;
            (
                ui::Kind::Menu { items },
                true,
                f64::from(v),
                Some(ui::Value::Integer(v)),
            )
        }
        FaceKind::Button { .. } => {
            let on = i32::from(ctrl.value > 0.5);
            (
                ui::Kind::Button { momentary: false },
                false,
                f64::from(on),
                Some(ui::Value::Integer(on)),
            )
        }
        FaceKind::Menu { options } => {
            let items = options
                .iter()
                .enumerate()
                .map(|(i, name)| ui::MenuItem {
                    text: name.clone(),
                    value: i as i32,
                    visible: true,
                })
                .collect();
            let v = ctrl.value.round() as i32;
            (
                ui::Kind::Menu { items },
                false,
                f64::from(v),
                Some(ui::Value::Integer(v)),
            )
        }
        FaceKind::Label => (ui::Kind::Label, false, 0.0, None),
        FaceKind::Image => (ui::Kind::Image, false, 0.0, None),
    };

    let mut w = ui::Widget::new(ctrl.id.clone(), page, rect, kind);
    w.text.clone_from(&ctrl.label);
    w.menu_cycle = menu_cycle;
    w.initial_value = initial_value;
    w.value = value;
    if let Some(binding) = ctrl.binding {
        w.binding = ui::Binding::Param(binding);
    }

    // Text style
    let text_color = ctrl
        .text_color
        .as_deref()
        .and_then(parse_color)
        .unwrap_or(DEFAULT_TEXT);
    let style_idx = tree.styles.len();
    tree.styles.push(ui::TextStyle {
        font: ui::Font::Default,
        size: ctrl.text_size,
        weight: None,
        inset: None,
        color: text_color,
        align: parse_align(ctrl.h_align.as_deref()),
    });
    w.style = Some(ui::StyleRef(style_idx));

    // Accent / track colours
    w.colors.on = ctrl
        .track_fg
        .as_deref()
        .and_then(parse_color)
        .or(Some(DEFAULT_ACCENT));
    w.colors.background = ctrl.track_bg.as_deref().and_then(parse_color);

    // Artwork / custom skin filmstrip
    let primary_img = ctrl.image.as_deref().or_else(|| match &ctrl.kind {
        FaceKind::Button { states } => states.first().and_then(|s| s.main_image.as_deref()),
        _ => None,
    });
    if let Some(img_path) = primary_img {
        let is_strip = ctrl.skin_frames > 1
            && matches!(
                w.kind,
                ui::Kind::Knob { .. } | ui::Kind::Slider { .. } | ui::Kind::Button { .. }
            );
        let role = if is_strip {
            ui::Role::Strip
        } else {
            ui::Role::Background
        };
        if let Some(asset) = add_asset(
            tree,
            img_path,
            if is_strip { ctrl.skin_frames } else { 1 },
            ctrl.skin_horizontal,
            [true; 2],
        ) {
            let mut use_ = ui::ImageUse::new(asset, role);
            use_.strip_mode = if is_strip {
                ui::StripMode::Value
            } else {
                ui::StripMode::Fixed(0)
            };
            w.images.push(use_);
        }
    }

    let hover_img = ctrl.hover_image.as_deref().or_else(|| match &ctrl.kind {
        FaceKind::Button { states } => states.first().and_then(|s| s.hover_image.as_deref()),
        _ => None,
    });
    if let Some(p) = hover_img
        && let Some(asset) = add_asset(tree, p, 1, false, [true; 2])
    {
        w.images.push(ui::ImageUse::new(asset, ui::Role::Hover));
    }

    let click_img = ctrl.click_image.as_deref().or_else(|| match &ctrl.kind {
        FaceKind::Button { states } => states.first().and_then(|s| s.click_image.as_deref()),
        _ => None,
    });
    if let Some(p) = click_img
        && let Some(asset) = add_asset(tree, p, 1, false, [true; 2])
    {
        w.images.push(ui::ImageUse::new(asset, ui::Role::Pressed));
    }

    if matches!(ctrl.kind, FaceKind::Image | FaceKind::Label) {
        w.intercepts_mouse = false;
    }

    tree.widgets.push(w);
}

#[cfg(test)]
mod tests {
    use super::*;
    use kontra_ui_model::ir;

    #[test]
    fn builds_valid_decentsampler_face_with_strip_knobs_buttons_menus_and_keybed() {
        let spec = FaceSpec {
            width: 812.0,
            height: 375.0,
            bg_image: Some("Images/bg.png".into()),
            bg_color: Some("FF101820".into()),
            tabs: vec![FaceTab {
                name: "Main".into(),
                bg_image: None,
                bg_color: None,
                controls: vec![
                    FaceControl {
                        id: "cutoff".into(),
                        label: "Cutoff".into(),
                        kind: FaceKind::LabeledKnob,
                        rect: [40.0, 60.0, 80.0, 96.0],
                        min: 0.0,
                        max: 1.0,
                        value: 0.6,
                        integer: false,
                        unit: String::new(),
                        text_color: Some("FFFFFFFF".into()),
                        text_size: Some(13.0),
                        h_align: Some("center".into()),
                        track_fg: Some("FF4C9AFF".into()),
                        track_bg: None,
                        image: Some("Images/knob.png".into()),
                        hover_image: None,
                        click_image: None,
                        skin_frames: 64,
                        skin_horizontal: false,
                        binding: Some(ui::ParamBinding::with_map(
                            ir::Scope::Group(0),
                            ir::ParamAddr::FilterCutoff { insert: 0 },
                            ui::ParamMap::Exponential {
                                min: 60.0,
                                max: 18000.0,
                            },
                        )),
                    },
                    FaceControl {
                        id: "mode".into(),
                        label: "Mode".into(),
                        kind: FaceKind::Button {
                            states: vec![
                                FaceButtonState {
                                    name: "Dry".into(),
                                    ..Default::default()
                                },
                                FaceButtonState {
                                    name: "Hall".into(),
                                    ..Default::default()
                                },
                                FaceButtonState {
                                    name: "Plate".into(),
                                    ..Default::default()
                                },
                            ],
                        },
                        rect: [160.0, 60.0, 80.0, 32.0],
                        min: 0.0,
                        max: 2.0,
                        value: 1.0,
                        integer: true,
                        unit: String::new(),
                        text_color: None,
                        text_size: None,
                        h_align: None,
                        track_fg: None,
                        track_bg: None,
                        image: None,
                        hover_image: None,
                        click_image: None,
                        skin_frames: 1,
                        skin_horizontal: false,
                        binding: None,
                    },
                ],
            }],
            keyboard: vec![FaceKeyColor {
                lo_note: 48,
                hi_note: 60,
                color: "FF4C9AFF".into(),
            }],
        };

        let tree = build(&spec, &|p| {
            p.ends_with("knob.png").then(|| ui::ImageMeta {
                size: Some(ui::Size {
                    width: 64.0,
                    height: 64.0 * 64.0,
                }),
                ..Default::default()
            })
        });
        tree.validate().expect("DecentSampler face must validate");
        assert!(tree.performance);
        assert_eq!(tree.pages.len(), 1);
        assert_eq!(tree.widgets.len(), 2);
        // Cutoff knob gets Role::Strip with 64 frames and ParamBinding.
        let knob = &tree.widgets[0];
        assert!(matches!(knob.binding, ui::Binding::Param(_)));
        assert_eq!(knob.images[0].role, ui::Role::Strip);
        assert_eq!(knob.images[0].strip_mode, ui::StripMode::Value);
        let ui::AssetKind::Image(meta) = &tree.assets[knob.images[0].asset.0].kind else {
            panic!("expected image asset");
        };
        assert_eq!(meta.frames, 64);
        assert_eq!(
            meta.size,
            Some(ui::Size {
                width: 64.0,
                height: 64.0
            })
        );
        // 3-state button emits menu_cycle = true.
        assert!(tree.widgets[1].menu_cycle);
        assert!(matches!(tree.widgets[1].kind, ui::Kind::Menu { ref items } if items.len() == 3));
        // Keybed covers 48..=60.
        assert_eq!(tree.keybed.len(), 13);
    }
}
