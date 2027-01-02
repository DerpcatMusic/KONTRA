//! A UVI script's own page as a `kontra_ui_model` tree: the widgets it made
//! as it loaded ([`kontra_lua::Ui`]), then kept current with what the engine
//! reads of them ([`WidgetLook`]). A widget's index is its number to the
//! engine ([`ui::Widget::source_id`]).

use std::collections::HashMap;

use kontra_engine::{Engine, Key, Text, WidgetLook};
use kontra_lua::{Ui, Widget};
use kontra_ui_model as ui;

/// The keys a UVI script coloured (`setKeyColour`, which marks a key's
/// type 1 until `resetKeyColour`), each as its ARGB. A transparent one
/// draws nothing and only says whether the key plays, over the mapping:
/// UVI's #00FFFFFF a valid key, #00000000 one that is not.
#[must_use]
pub fn keybed(keys: &[Key]) -> Vec<(u8, ui::Rgba)> {
    (0u8..)
        .zip(keys)
        .filter(|(_, k)| k.kind != 0)
        .map(|(note, k)| {
            let [a, r, g, b] = k.color.to_be_bytes();
            (note, ui::Rgba { r, g, b, a })
        })
        .collect()
}

/// Resolves a script-authored asset path against `script_dir` (from `__dir.lua`).
/// Bank-rooted paths (`$/...`, `/...`) resolve from bank root; relative paths
/// (`../art/k.png`, `./k.png`, `art/k.png`) join onto `script_dir` when present.
/// Empty or whitespace-only paths resolve to `""` rather than `script_dir`.
#[must_use]
pub fn resolve_asset_path(script_dir: Option<&str>, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let cleaned = trimmed.replace('\\', "/");
    if let Some(rooted) = cleaned
        .strip_prefix("$/")
        .or_else(|| cleaned.strip_prefix('$'))
        .or_else(|| cleaned.strip_prefix('/'))
    {
        return normalize_path(rooted);
    }
    let Some(dir) = script_dir
        .map(str::trim)
        .filter(|d| !d.is_empty() && *d != ".")
    else {
        return cleaned;
    };
    normalize_path(&format!("{dir}/{cleaned}"))
}

fn normalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

/// Stretch flags for a widget's artwork: honors JUCE `RectanglePlacement` when
/// explicitly set, otherwise preserves UVI's default (panels keep native size;
/// controls stretch to their authored rect).
///
/// JUCE bitmask reference:
/// - `stretchToFit = 64` -> non-uniform stretch `[true, true]`
/// - `fillDestination = 128` -> aspect-preserving fill (not non-uniform stretch)
/// - `doNotResize = 768` (`onlyReduceInSize = 256 | onlyIncreaseInSize = 512`) -> `[false, false]`
fn stretch_from_placement(flags: u32) -> [bool; 2] {
    if (flags & 768) == 768 {
        return [false, false];
    }
    let stretch_to_fit = (flags & 64) != 0;
    [stretch_to_fit, stretch_to_fit]
}

fn stretch_for(w: &Widget) -> [bool; 2] {
    if let Some(flags) = prop(w, "rectanglePlacement").and_then(|s| s.parse::<u32>().ok()) {
        return stretch_from_placement(flags);
    }
    [w.kind != "Panel"; 2]
}

/// The tree of `page`; `picture` gives the layout of a script picture path.
#[must_use]
pub fn tree(page: &Ui, picture: &dyn Fn(&str) -> Option<ui::ImageMeta>) -> ui::Interface {
    let script_dir = page.script_dir.as_deref();
    let mut assets = HashMap::new();
    let mut fonts = HashMap::new();
    let mut tree = ui::Interface {
        source: ui::Source::FalconLua,
        performance: page.performance,
        z_order: ui::ZOrder::SiblingLocal,
        picture_sizing: ui::PictureSizing::PreserveAuthoredRect,
        // Native vector components compose with standard controls. Imported
        // pages without canvases keep their authored artwork and overlays.
        stock_skin: if page.widgets.iter().any(|w| !w.paints.is_empty()) {
            ui::StockSkin::Minimal
        } else {
            ui::StockSkin::None
        },
        text_policy: ui::TextPolicy::FALCON_LUA,
        table_style: ui::TableStyle::UVI,
        ..Default::default()
    };
    let mut asset = |tree: &mut ui::Interface,
                     raw_path: &str,
                     frames: u32,
                     horizontal: bool,
                     stretch: [bool; 2]|
     -> Option<(ui::AssetRef, Option<ui::Size>)> {
        let path = resolve_asset_path(script_dir, raw_path);
        if path.is_empty() {
            return None;
        }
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
                // Guard against double-dividing when a sidecar already divided the frame size.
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
        let size = match tree.assets.get(at).map(|a| &a.kind) {
            Some(ui::AssetKind::Image(m)) => m.size,
            _ => None,
        };
        Some((ui::AssetRef(at), size))
    };
    let background = page
        .background
        .as_deref()
        .and_then(|p| asset(&mut tree, p, 1, false, [true; 2]))
        .map(|(a, _)| a);
    tree.pages.push(ui::Page {
        name: "Performance".into(),
        size: ui::Size {
            width: page.width,
            height: page.height,
        },
        height_rows: None,
        background: ui::Background {
            color: page.colour.as_deref().and_then(colour),
            image: background,
            ..Default::default()
        },
    });
    let grid_zero_based = [
        page.widgets
            .iter()
            .any(|w| prop(w, "gridColumn").and_then(|s| s.parse::<u32>().ok()) == Some(0)),
        page.widgets
            .iter()
            .any(|w| prop(w, "gridRow").and_then(|s| s.parse::<u32>().ok()) == Some(0)),
    ];
    for (n, w) in page.widgets.iter().enumerate() {
        let mut out = widget(w, n, script_dir, grid_zero_based);
        // Pictures by role: the first is the one drawn (see `swap`).
        let roles = [
            (
                w.strip
                    .as_ref()
                    .map(|(p, f)| (p.as_str(), *f, w.strip_horizontal)),
                ui::Role::Strip,
            ),
            (
                w.image.as_deref().map(|p| (p, 1, false)),
                ui::Role::Background,
            ),
            (
                w.svg
                    .as_deref()
                    .or_else(|| prop(w, "svg"))
                    .or_else(|| {
                        matches!(w.kind.as_str(), "Image" | "SVG" | "Path")
                            .then(|| prop(w, "path"))
                            .flatten()
                    })
                    .filter(|p| !p.trim().is_empty())
                    .map(|p| (p, 1, false)),
                ui::Role::Background,
            ),
            (
                w.background.as_deref().map(|p| (p, 1, false)),
                ui::Role::Background,
            ),
            (
                w.normal.as_deref().map(|p| (p, 1, false)),
                ui::Role::Background,
            ),
            (
                w.pressed.as_deref().map(|p| (p, 1, false)),
                ui::Role::Pressed,
            ),
            (w.over.as_deref().map(|p| (p, 1, false)), ui::Role::Hover),
            (
                w.over_pressed.as_deref().map(|p| (p, 1, false)),
                ui::Role::HoverPressed,
            ),
            (w.handle.as_deref().map(|p| (p, 1, false)), ui::Role::Handle),
        ];
        let mut own = None;
        let stretch = stretch_for(w);
        for (path, role) in roles {
            if let Some((path, frames, horizontal)) = path
                && let Some((at, size)) = asset(&mut tree, path, frames, horizontal, stretch)
            {
                // A handle is smaller than the track it moves along.
                own = own.or(size.filter(|_| role != ui::Role::Handle));
                let mut img = ui::ImageUse::new(at, role);
                if role == ui::Role::Strip && matches!(out.kind, ui::Kind::Button { .. }) {
                    img.strip_mode = ui::StripMode::TwoStateToggle;
                }
                out.images.push(img);
            }
        }
        // An axis the script left open takes the picture's, else the kind's.
        match own {
            Some(size) => {
                if !w.sized[0] {
                    out.rect.width = size.width;
                }
                if !w.sized[1] {
                    out.rect.height = size.height;
                }
            }
            None if w.sized != [true; 2] => {
                out.auto_size = true;
                out.default_axes = [!w.sized[0], !w.sized[1]];
            }
            None => {}
        }
        // A widget falls back to `displayName` / its name only when it has no
        // picture (or explicitly requests `showLabel = true`); an imaged button
        // carrying only `displayName` keeps its artwork clean (e.g. Augmented
        // Orchestra's baked "Main"/"A"/"B"/"Arp"/"FX" tabs), while explicit
        // `text` still renders over the button skin.
        if let Some(caption) = resolved_caption(w, &out.kind, !out.images.is_empty()) {
            out.text = caption;
        }
        if w.font.is_some() || w.font_size.is_some() || w.align.is_some() || w.colours[1].is_some()
        {
            let font = w
                .font
                .as_deref()
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map_or(ui::Font::Default, |path| {
                    let lower = path.to_ascii_lowercase();
                    if lower.ends_with(".ttf") || lower.ends_with(".otf") {
                        let resolved = resolve_asset_path(script_dir, path);
                        if resolved.is_empty() {
                            ui::Font::Default
                        } else {
                            let at = *fonts.entry(resolved.clone()).or_insert_with(|| {
                                tree.assets.push(ui::Asset {
                                    path: resolved,
                                    kind: ui::AssetKind::TrueTypeFont,
                                });
                                tree.assets.len() - 1
                            });
                            ui::Font::File(ui::AssetRef(at))
                        }
                    } else {
                        ui::Font::Named(path.to_owned())
                    }
                });
            // A label's words start at its left edge unless it says otherwise
            // (UVI's labels are JUCE's: centred-left): V Winds sets "Max
            // length:" in the 64 points before its number box.
            let align = match w.align.as_deref().map(str::to_ascii_lowercase) {
                Some(a) if a.ends_with("left") => ui::Align::Left,
                Some(a) if a.ends_with("right") => ui::Align::Right,
                None if matches!(out.kind, ui::Kind::Label) => ui::Align::Left,
                _ => ui::Align::Center,
            };
            out.style = Some(ui::StyleRef(tree.styles.len()));
            tree.styles.push(ui::TextStyle {
                font,
                size: w.font_size.map(|n| n as f32),
                weight: None,
                inset: None,
                color: w.colours[1]
                    .as_deref()
                    .and_then(colour)
                    .unwrap_or(ui::Rgba::rgb(0xffffff)),
                align,
            });
        }
        // State-specific text colours (`[off, on, off_pressed, on_pressed, off_hover, on_hover]`).
        let state_colour_props: [(usize, &[&str]); 6] = [
            (0, &["textColourOff", "popupTextColour"]),
            (
                1,
                &[
                    "textColourOn",
                    "textColourWhenEditing",
                    "popupHighlightedTextColour",
                ],
            ),
            (2, &["textColourOffPressed"]),
            (3, &["textColourOnPressed", "textColourOverPressed"]),
            (4, &["textColourOver", "textColourOffHover"]),
            (5, &["textColourOnHover"]),
        ];
        for (slot, keys) in state_colour_props {
            if let Some(col) = keys.iter().find_map(|k| prop(w, k).and_then(colour)) {
                let base = out
                    .style
                    .and_then(|r| tree.styles.get(r.0))
                    .cloned()
                    .unwrap_or(ui::TextStyle {
                        font: ui::Font::Default,
                        size: w.font_size.map(|n| n as f32),
                        weight: None,
                        inset: None,
                        color: col,
                        align: ui::Align::Center,
                    });
                if let Some(entry) = out.state_styles.get_mut(slot) {
                    *entry = Some(ui::StyleRef(tree.styles.len()));
                    tree.styles.push(ui::TextStyle { color: col, ..base });
                }
            }
        }
        swap(&mut out);
        tree.widgets.push(out);
    }
    tree
}

/// The model widget for `w`, number `n`, without its pictures.
fn widget(
    w: &Widget,
    n: usize,
    script_dir: Option<&str>,
    grid_zero_based: [bool; 2],
) -> ui::Widget {
    let range = ui::Range {
        min: w.min,
        max: w.max,
        default: w.default.unwrap_or(w.value),
        step: w.integer.then_some(1.),
    };
    let kind = match w.kind.as_str() {
        "Knob" | "ParamKnob" => ui::Kind::Knob {
            range,
            display: ui::Display {
                unit: w.unit.clone(),
                format: ui::ValueFormat::CompactTrimmed,
                ..Default::default()
            },
        },
        "Slider" | "ParamSlider" => ui::Kind::Slider {
            range,
            // `Slider{name, value, min, max, integer, vertical}` sets it by
            // place, which the prelude does not keep: a tall slider is vertical.
            orientation: if w.vertical || w.rect[3] > w.rect[2] {
                ui::Orientation::Vertical
            } else {
                ui::Orientation::Horizontal
            },
        },
        "NumBox" | "ParamNumBox" => ui::Kind::ValueEdit {
            range,
            display: ui::Display {
                unit: w.unit.clone(),
                format: ui::ValueFormat::CompactTrimmed,
                ..Default::default()
            },
            arrows: false,
        },
        "Button" => ui::Kind::Button { momentary: true },
        "OnOffButton" | "ParamOnOffButton" => ui::Kind::Button { momentary: false },
        "Menu" | "MultiStateButton" | "ParamMenu" => ui::Kind::Menu {
            items: (1..)
                .zip(&w.items)
                .map(|(value, text)| ui::MenuItem {
                    text: text.clone(),
                    value,
                    visible: true,
                })
                .collect(),
        },
        "Table" | "MultiSlider" | "ModulationEditor" | "StepModulation" => {
            let steps_shown = prop(w, "numSteps")
                .or_else(|| prop(w, "steps"))
                .and_then(|s| s.parse::<u32>().ok());
            let columns = w
                .cells
                .len()
                .max(steps_shown.unwrap_or(0) as usize)
                .max(usize::from(matches!(
                    w.kind.as_str(),
                    "MultiSlider" | "StepModulation"
                ))) as u32;
            ui::Kind::Table {
                columns,
                range,
                bipolar: w.min < 0. && w.max > 0.,
                cells: w.cells.clone(),
                steps_shown,
            }
        }
        "Label" if prop(w, "editable") == Some("true") => ui::Kind::TextEdit,
        "TextEditor" => ui::Kind::TextEdit,
        "Label" => ui::Kind::Label,
        "Canvas" => ui::Kind::Canvas(w.paints.clone()),
        "Image" | "SVG" | "Path" => ui::Kind::Image,
        "XY" => ui::Kind::Xy {
            cursors: 1,
            sensitivity: [
                prop(w, "sensitivityX").and_then(|s| s.parse().ok()),
                prop(w, "sensitivityY").and_then(|s| s.parse().ok()),
            ],
            mouse_mode: prop(w, "mouseMode")
                .and_then(|s| s.parse().ok())
                .or_else(|| match prop(w, "canOnlyDragHandle") {
                    Some("true") => Some(0),
                    Some("false") => Some(1),
                    _ => None,
                }),
        },
        "WaveView" | "Waveform" => ui::Kind::Waveform,
        "DnDArea" => {
            let takes = dnd_takes(w);
            ui::Kind::MouseArea { takes, drag: true }
        }
        "Template" | "Group" => ui::Kind::Panel,
        "FileSelector" => {
            let raw_base = prop(w, "basepath").or_else(|| prop(w, "basePath"));
            let base_path = raw_base.map(|p| {
                if p.starts_with('/') || script_dir.is_none() {
                    p.to_owned()
                } else {
                    resolve_asset_path(script_dir, p)
                }
            });
            ui::Kind::FileSelector {
                base_path,
                files: file_selector_kind(w),
                column_width: prop(w, "columnWidth").and_then(|s| s.parse().ok()),
                tops: Vec::new(),
            }
        }
        "AudioMeter" => ui::Kind::LevelMeter {
            orientation: if prop(w, "isVertical") == Some("false") {
                ui::Orientation::Horizontal
            } else {
                ui::Orientation::Vertical
            },
            channel: Some(0),
            bus: prop(w, "busId")
                .and_then(|b| b.parse::<u8>().ok())
                .filter(|b| *b > 0),
        },
        _ => ui::Kind::Panel,
    };
    let [x, y, width, height] = w.rect;
    let mut out = ui::Widget::new(
        w.name.clone(),
        ui::PageRef(0),
        ui::Rect {
            x,
            y,
            width,
            height,
        },
        kind,
    );
    out.source_id = i32::try_from(n).ok();
    out.parent = w.parent.map(ui::WidgetRef);
    out.z = w.z;
    out.tooltip.clone_from(&w.tooltip);
    if matches!(w.kind.as_str(), "Menu" | "ParamMenu")
        && !w.sized[1]
        && let Some(mh) = prop(w, "menuHeight")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|h| h.is_finite() && *h > 0.0)
    {
        out.rect.height = mh;
    }
    out.opacity = w.alpha.clamp(0., 1.) as f32;
    out.text_min_scale = parse_min_horizontal_scale(w);
    out.menu_cycle = w.kind == "MultiStateButton";
    out.menu_arrow = prop(w, "displayArrow") != Some("false");
    out.intercepts_mouse = prop(w, "interceptsMouseClicks") != Some("false");
    out.activate_on_press = prop(w, "triggeredOnMouseDown") == Some("true");
    let is_numbox = matches!(w.kind.as_str(), "NumBox" | "ParamNumBox");
    out.hide = ui::Parts {
        background: false,
        // `NumBox`/`ParamNumBox` IS a value readout; UVI's `showValue = false`
        // suppresses secondary readouts on knobs/sliders, never a NumBox's own value.
        value: !is_numbox && prop(w, "showValue") == Some("false"),
        title: prop(w, "showLabel") == Some("false"),
        unit: false,
    };
    out.popup_display = prop(w, "showPopupDisplay").and_then(|v| match v {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    });
    if let (Some(col), Some(row)) = (
        prop(w, "gridColumn").and_then(|s| s.parse::<u32>().ok()),
        prop(w, "gridRow").and_then(|s| s.parse::<u32>().ok()),
    ) {
        // Resolve UVI grid coordinates directly to non-negative pixel coordinates,
        // detecting whether this page uses 0-based `gridColumn`/`gridRow` or
        // 1-based `moveControl(w, col, row)` so column/row 0 and 1 never collide.
        const UVI_GRID_COL_PITCH: f64 = 120.0;
        const UVI_GRID_ROW_PITCH: f64 = 52.0;
        let gx = if grid_zero_based[0] {
            col
        } else {
            col.saturating_sub(1)
        };
        let gy = if grid_zero_based[1] {
            row
        } else {
            row.saturating_sub(1)
        };
        out.rect.x = f64::from(gx) * UVI_GRID_COL_PITCH;
        out.rect.y = f64::from(gy) * UVI_GRID_ROW_PITCH;
        out.placement = ui::Placement::Pixels;
    }
    let exported = prop(w, "exported") == Some("true");
    out.automation = ui::Automation {
        name: exported.then(|| {
            prop(w, "displayName")
                .filter(|s| !s.is_empty())
                .or_else(|| (!w.text.is_empty()).then_some(w.text.as_str()))
                .unwrap_or(w.name.as_str())
                .to_owned()
        }),
        short_name: exported.then(|| w.name.clone()),
        allowed: true,
        id: exported
            .then(|| prop(w, "paramId").and_then(|s| s.parse::<u32>().ok()))
            .flatten(),
    };
    if let Some(dt) = prop(w, "displayText").filter(|s| !s.is_empty()) {
        out.value_text = Some(dt.to_owned());
    }
    out.mapper = mapper(w);
    if matches!(w.kind.as_str(), "Menu" | "ParamMenu")
        && prop(w, "hierarchical") == Some("true")
        && let ui::Kind::Menu { items } = &out.kind
    {
        out.menu_hierarchy = ui::menu_hierarchy(items).ok();
    }
    out.viewport = w
        .viewport
        .or_else(|| (w.kind == "Viewport").then_some([0, 0]));
    out.colors.background = w.colours[0]
        .as_deref()
        .or_else(|| prop(w, "trackColour"))
        .or_else(|| prop(w, "scrollBarBackgroundColour"))
        .and_then(colour);
    out.colors.on = prop(w, "backgroundColourOn")
        .or_else(|| prop(w, "droppingColour"))
        .or_else(|| prop(w, "highlightColour"))
        .or_else(|| prop(w, "backgroundColourWhenEditing"))
        .or_else(|| prop(w, "popupHighlightedBackgroundColour"))
        .and_then(colour);
    out.colors.off = prop(w, "backgroundColourOff")
        .or_else(|| prop(w, "popupBackgroundColour"))
        .or_else(|| prop(w, "scrollBarTrackColour"))
        .and_then(colour);
    out.colors.outline = prop(w, "outlineColour").and_then(colour);
    out.colors.arrow = prop(w, "arrowColour").and_then(colour);
    out.colors.peak = prop(w, "0dBColour")
        .or_else(|| prop(w, "peakColour"))
        .and_then(colour);
    out.colors.overload = prop(w, "10dBColour")
        .or_else(|| prop(w, "overloadColour"))
        .or_else(|| prop(w, "overColour"))
        .and_then(colour);
    out.colors.bar = prop(w, "foregroundColour")
        .or_else(|| prop(w, "handleColour"))
        .or_else(|| prop(w, "thumbColour"))
        .or_else(|| prop(w, "scrollBarThumbColour"))
        .or(w.slider_colour.as_deref())
        .or(w.colours[2].as_deref())
        .and_then(colour);
    if w.inner_edge.is_some() || prop(w, "innerEdgeColour").is_some() {
        out.table_inner_edge = Some(ui::TableInnerEdge {
            visible: w.inner_edge.unwrap_or(true),
            color: prop(w, "innerEdgeColour").and_then(colour),
        });
    }
    out.table_fill = (w.fill_style.as_deref() == Some("solid")).then_some(ui::TableFill::Solid);
    if w.kind == "AudioMeter" {
        let ordinal = prop(w, "meterOrdinal")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        let scope = match prop(w, "meterScope") {
            Some("layer") => ui::UviMeterScope::Layer { ordinal },
            Some("keygroup") => ui::UviMeterScope::Keygroup,
            Some("oscillator") => ui::UviMeterScope::Oscillator,
            _ => ui::UviMeterScope::Program,
        };
        let bus_id = prop(w, "busId")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0);
        out.meter_request = Some(ui::MeterRequest {
            element_id: ordinal,
            element_node: ordinal,
            scope,
            bus_id,
            use_output: prop(w, "useOutput") == Some("true"),
            display_as_mono: prop(w, "displayAsMono") == Some("true"),
        });
    }
    if matches!(w.kind.as_str(), "WaveView" | "Waveform") {
        let binding = prop(w, "oscSlot")
            .and_then(|s| s.parse::<u32>().ok())
            .map_or(ui::UviWaveViewBinding::Unspecified, |slot| {
                ui::UviWaveViewBinding::Oscillator {
                    element_id: slot,
                    element_node: slot,
                }
            });
        let sample = match prop(w, "sample") {
            Some("") => ui::UviWaveViewSample::Cleared,
            Some(s) => ui::UviWaveViewSample::Manual(s.to_owned()),
            None => ui::UviWaveViewSample::Unspecified,
        };
        let show_peak = prop(w, "showPeak") != Some("false");
        let show_rms = prop(w, "showRms") == Some("true");
        let colors = ui::UviWaveViewColors {
            playback_cursor: prop(w, "playbackCursorColour").and_then(colour),
            high_wave: show_peak
                .then(|| prop(w, "hiWaveColour").and_then(colour))
                .flatten(),
            low_wave: show_rms
                .then(|| prop(w, "lowWaveColour").and_then(colour))
                .flatten(),
            axis: prop(w, "axisColour").and_then(colour),
            channel_separator: prop(w, "channelSeparatorColour").and_then(colour),
            sample_name: prop(w, "sampleNameColour").and_then(colour),
            sample_name_background: prop(w, "sampleNameBackgroundColour").and_then(colour),
        };
        if show_peak {
            out.colors.wave = out.colors.wave.or(colors.high_wave).or(colors.low_wave);
        } else if show_rms {
            out.colors.wave = out.colors.wave.or(colors.low_wave);
        } else {
            out.colors.wave = Some(ui::Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            });
        }
        out.colors.wave_end = if show_rms {
            out.colors.wave_end.or(colors.low_wave)
        } else {
            None
        };
        out.colors.wave_cursor = out.colors.wave_cursor.or(colors.playback_cursor);
        out.colors.zero_line = out.colors.zero_line.or(colors.axis);
        out.colors.slice_markers = out.colors.slice_markers.or(colors.channel_separator);
        out.colors.background = out.colors.background.or(colors.sample_name_background);
        out.wave_view_request = Some(ui::WaveViewRequest {
            sample,
            script_directory: script_dir.map(str::to_owned),
            binding,
            colors,
        });
    }
    if matches!(
        out.kind,
        ui::Kind::Label
            | ui::Kind::TextEdit
            | ui::Kind::Button { .. }
            | ui::Kind::FileSelector { .. }
    ) || matches!(w.kind.as_str(), "Group" | "Template")
    {
        if !w.text.is_empty() {
            out.text.clone_from(&w.text);
        } else if let Some(sel) = prop(w, "selectedFile").filter(|s| !s.is_empty()) {
            out.text = sel.to_owned();
        } else if let Some(first) = w.items.first().filter(|s| !s.is_empty())
            && matches!(out.kind, ui::Kind::FileSelector { .. })
        {
            out.text.clone_from(first);
        }
    }
    out.value = match out.kind {
        ui::Kind::Table { .. } => Some(ui::Value::Reals(w.cells.clone())),
        ui::Kind::Xy { .. } => {
            let x = w.cells.first().copied().unwrap_or(0.5);
            let y = w.cells.get(1).copied().unwrap_or(0.5);
            Some(ui::Value::Reals(vec![x, y]))
        }
        _ => value_of(&out.kind, w.value),
    };
    out.initial_value = w.value;
    out.hidden = !w.visible;
    out.enabled = w.enabled;
    out
}

/// Caption a UVI widget draws: explicit `text` always wins; otherwise an
/// imageless Label/Button (or an imaged button with explicit `showLabel=true`)
/// falls back to `displayName` and then widget `name`. Imaged buttons with only
/// `displayName` keep an empty caption so `displayName` never stamps over baked
/// button artwork (e.g. Augmented Orchestra's tabs).
fn resolved_caption(w: &Widget, kind: &ui::Kind, has_images: bool) -> Option<String> {
    if !matches!(
        kind,
        ui::Kind::Label
            | ui::Kind::TextEdit
            | ui::Kind::Button { .. }
            | ui::Kind::FileSelector { .. }
    ) && !matches!(w.kind.as_str(), "Group" | "Template")
    {
        return None;
    }
    if !w.text.is_empty() {
        return Some(w.text.clone());
    }
    if let Some(sel) = prop(w, "selectedFile").filter(|s| !s.is_empty()) {
        return Some(sel.to_owned());
    }
    if let Some(first) = w.items.first().filter(|s| !s.is_empty())
        && matches!(kind, ui::Kind::FileSelector { .. })
    {
        return Some(first.clone());
    }
    let show_label = prop(w, "showLabel") == Some("true");
    if (!has_images || show_label) && matches!(kind, ui::Kind::Label | ui::Kind::Button { .. }) {
        if let Some(dn) = prop(w, "displayName").filter(|s| !s.is_empty()) {
            return Some(dn.to_owned());
        }
        if !has_images {
            return Some(w.name.clone());
        }
    }
    Some(String::new())
}

/// A field the script set that the host keeps by name.
fn prop<'a>(w: &'a Widget, key: &str) -> Option<&'a str> {
    w.props
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn parse_min_horizontal_scale(w: &Widget) -> Option<f32> {
    prop(w, "minimumHorizontalScale")
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v.clamp(0.05, 1.0))
}

/// The `Mapper` enumerator a widget carries, by its reference name.
fn mapper(w: &Widget) -> Option<String> {
    const NAMES: [&str; 10] = [
        "Linear",
        "Exponential",
        "QuinticRoot",
        "QuarticRoot",
        "CubeRoot",
        "SquareRoot",
        "Quadratic",
        "Cubic",
        "Quartic",
        "Quintic",
    ];
    let n = prop(w, "mapper")?.parse::<usize>().ok()?;
    NAMES.get(n).map(|s| (*s).to_owned())
}

/// A control's value as the editor keeps it: a menu's or button's whole.
fn value_of(kind: &ui::Kind, v: f64) -> Option<ui::Value> {
    match kind {
        ui::Kind::Knob { .. } | ui::Kind::Slider { .. } | ui::Kind::ValueEdit { .. } => {
            Some(ui::Value::Real(v))
        }
        ui::Kind::Menu { .. } | ui::Kind::Button { .. } => Some(ui::Value::Integer(v as i32)),
        _ => None,
    }
}

/// A button draws its pressed picture while on, its normal one while off.
fn swap(w: &mut ui::Widget) {
    let on = matches!(w.value, Some(ui::Value::Integer(v)) if v != 0);
    let hover = |r: ui::Role| matches!(r, ui::Role::Hover | ui::Role::HoverPressed);
    if let Some(at) =
        (w.images.iter()).position(|i| !hover(i.role) && (i.role == ui::Role::Pressed) == on)
    {
        w.images.swap(0, at);
    }
}

/// Widget `n` shows the picture at `path` now (a script swapped its
/// `image` at run time): updates its first background picture (or appends one
/// when the widget had none at load), adding an asset if needed.
pub fn picture(tree: &mut ui::Interface, n: usize, path: &str) -> bool {
    picture_in(tree, n, None, path)
}

/// Like [`picture`], resolving `path` relative to `script_dir` when present.
/// An empty path clears any existing background picture on widget `n`.
pub fn picture_in(
    tree: &mut ui::Interface,
    n: usize,
    script_dir: Option<&str>,
    path: &str,
) -> bool {
    let resolved = resolve_asset_path(script_dir, path);
    if resolved.is_empty() {
        let Some(w) = tree.widgets.get_mut(n) else {
            return false;
        };
        let before = w.images.len();
        w.images.retain(|i| i.role != ui::Role::Background);
        return w.images.len() != before;
    }
    let Some(w) = tree.widgets.get(n) else {
        return false;
    };
    let existing_slot = w.images.iter().position(|i| i.role == ui::Role::Background);
    let old = existing_slot
        .and_then(|at| w.images.get(at))
        .and_then(|i| tree.assets.get(i.asset.0));
    if old.is_some_and(|a| a.path == resolved) {
        return false;
    }
    // Drawn as the picture it replaces was: stretched over the widget or not.
    let stretch = match old.map(|a| &a.kind) {
        Some(ui::AssetKind::Image(m)) => m.stretch,
        _ => [!matches!(w.kind, ui::Kind::Panel); 2],
    };
    let asset = match (tree.assets.iter()).position(|a| {
        a.path == resolved
            && matches!(&a.kind, ui::AssetKind::Image(m) if m.frames == 1 && m.stretch == stretch)
    }) {
        Some(found) => found,
        None => {
            tree.assets.push(ui::Asset {
                path: resolved,
                kind: ui::AssetKind::Image(ui::ImageMeta {
                    frames: 1,
                    axis: ui::Orientation::Vertical,
                    stretch,
                    ..Default::default()
                }),
            });
            tree.assets.len() - 1
        }
    };
    if let Some(w) = tree.widgets.get_mut(n) {
        if let Some(at) = existing_slot
            && let Some(i) = w.images.get_mut(at)
        {
            i.asset = ui::AssetRef(asset);
        } else {
            w.images
                .push(ui::ImageUse::new(ui::AssetRef(asset), ui::Role::Background));
        }
    }
    true
}

/// Brings widget `n` to `look` and `text`; whether it changed.
pub fn apply(tree: &mut ui::Interface, n: usize, look: WidgetLook, text: Option<&str>) -> bool {
    let Some(w) = tree.widgets.get_mut(n) else {
        return false;
    };
    let before = (
        w.value.clone(),
        w.hidden,
        w.enabled,
        w.images.first().copied(),
        w.opacity,
    );
    w.value = value_of(&w.kind, look.value).or(w.value.take());
    w.hidden = !look.visible;
    w.enabled = look.enabled;
    w.opacity = look.alpha;
    swap(w);
    let mut changed = before
        != (
            w.value.clone(),
            w.hidden,
            w.enabled,
            w.images.first().copied(),
            w.opacity,
        );
    // A value's `displayText` shows in place of its formatted value; clearing it
    // (`None` or `Some("")`) restores the formatted numeric readout.
    if matches!(
        w.kind,
        ui::Kind::ValueEdit { .. } | ui::Kind::Knob { .. } | ui::Kind::Slider { .. }
    ) {
        let now = text.filter(|t| !t.is_empty()).map(str::to_owned);
        if w.value_text != now {
            w.value_text = now;
            changed = true;
        }
        return changed;
    }
    // A menu's text is its selected item's, which the script may rename.
    let shown = match (&mut w.kind, &w.value) {
        (ui::Kind::Menu { items }, Some(ui::Value::Integer(at))) => items
            .iter_mut()
            .find(|i| i.value == *at)
            .map(|i| &mut i.text),
        _ => Some(&mut w.text),
    };
    if let Some((shown, text)) = shown.zip(text).filter(|(s, t)| s.as_str() != *t) {
        *shown = text.to_owned();
        changed = true;
    }
    changed
}

/// Applies a full live [`Widget`] snapshot to widget `n`, propagating runtime
/// geometry (`x`/`y`/`width`/`height`), menu items, table cells, value ranges,
/// colours, and cleared `displayText`; returns whether anything changed.
pub fn apply_widget(tree: &mut ui::Interface, n: usize, src: &Widget) -> bool {
    let Some(w) = tree.widgets.get_mut(n) else {
        return false;
    };
    let mut changed = false;

    let new_rect = ui::Rect {
        x: src.rect[0],
        y: src.rect[1],
        width: if src.sized[0] {
            src.rect[2]
        } else {
            w.rect.width
        },
        height: if src.sized[1] {
            src.rect[3]
        } else {
            w.rect.height
        },
    };
    if w.rect != new_rect {
        w.rect = new_rect;
        changed = true;
    }
    if w.z != src.z {
        w.z = src.z;
        changed = true;
    }
    let new_intercepts = prop(src, "interceptsMouseClicks") != Some("false");
    if w.intercepts_mouse != new_intercepts {
        w.intercepts_mouse = new_intercepts;
        changed = true;
    }
    if let Some(vp) = src.viewport
        && w.viewport != Some(vp)
    {
        w.viewport = Some(vp);
        changed = true;
    }

    let new_hidden = !src.visible;
    let new_alpha = src.alpha.clamp(0., 1.) as f32;
    if w.hidden != new_hidden {
        w.hidden = new_hidden;
        changed = true;
    }
    if w.enabled != src.enabled {
        w.enabled = src.enabled;
        changed = true;
    }
    if w.opacity != new_alpha && (w.opacity - new_alpha).abs() > 1e-6 {
        w.opacity = new_alpha;
        changed = true;
    }
    let is_numbox = matches!(src.kind.as_str(), "NumBox" | "ParamNumBox");
    let new_hide_value = !is_numbox && prop(src, "showValue") == Some("false");
    let new_hide_title = prop(src, "showLabel") == Some("false");
    if w.hide.value != new_hide_value {
        w.hide.value = new_hide_value;
        changed = true;
    }
    if w.hide.title != new_hide_title {
        w.hide.title = new_hide_title;
        changed = true;
    }
    let new_menu_arrow = prop(src, "displayArrow") != Some("false");
    if w.menu_arrow != new_menu_arrow {
        w.menu_arrow = new_menu_arrow;
        changed = true;
    }
    let new_min_scale = parse_min_horizontal_scale(src);
    if w.text_min_scale != new_min_scale {
        w.text_min_scale = new_min_scale;
        changed = true;
    }

    match &mut w.kind {
        ui::Kind::Menu { items } => {
            let now: Vec<ui::MenuItem> = (1..)
                .zip(&src.items)
                .map(|(value, text)| ui::MenuItem {
                    text: text.clone(),
                    value,
                    visible: true,
                })
                .collect();
            if *items != now {
                *items = now;
                w.menu_hierarchy = if prop(src, "hierarchical") == Some("true") {
                    ui::menu_hierarchy(items).ok()
                } else {
                    None
                };
                changed = true;
            }
        }
        ui::Kind::Table {
            columns,
            range,
            bipolar,
            cells,
            ..
        } => {
            let new_cols = src.cells.len() as u32;
            let new_range = ui::Range {
                min: src.min,
                max: src.max,
                default: src.default.unwrap_or(src.value),
                step: src.integer.then_some(1.),
            };
            let new_bipolar = src.min < 0. && src.max > 0.;
            if *columns != new_cols
                || *range != new_range
                || *bipolar != new_bipolar
                || *cells != src.cells
            {
                *columns = new_cols;
                *range = new_range;
                *bipolar = new_bipolar;
                cells.clone_from(&src.cells);
                changed = true;
            }
            let new_val = Some(ui::Value::Reals(src.cells.clone()));
            if w.value != new_val {
                w.value = new_val;
                changed = true;
            }
        }
        ui::Kind::Xy { mouse_mode, .. } => {
            let new_mode =
                prop(src, "mouseMode")
                    .and_then(|s| s.parse().ok())
                    .or_else(|| match prop(src, "canOnlyDragHandle") {
                        Some("true") => Some(0),
                        Some("false") => Some(1),
                        _ => None,
                    });
            if *mouse_mode != new_mode {
                *mouse_mode = new_mode;
                changed = true;
            }
            let x = src.cells.first().copied().unwrap_or(0.5);
            let y = src.cells.get(1).copied().unwrap_or(0.5);
            let new_val = Some(ui::Value::Reals(vec![x, y]));
            if w.value != new_val {
                w.value = new_val;
                changed = true;
            }
        }
        ui::Kind::Knob { range, .. }
        | ui::Kind::Slider { range, .. }
        | ui::Kind::ValueEdit { range, .. } => {
            let new_range = ui::Range {
                min: src.min,
                max: src.max,
                default: src.default.unwrap_or(src.value),
                step: src.integer.then_some(1.),
            };
            if *range != new_range {
                *range = new_range;
                changed = true;
            }
        }
        _ => {}
    }

    if !matches!(w.kind, ui::Kind::Table { .. }) {
        let new_val = value_of(&w.kind, src.value);
        if new_val.is_some() && w.value != new_val {
            w.value = new_val;
            changed = true;
        }
    }

    let first_before = w.images.first().copied();
    swap(w);
    if w.images.first().copied() != first_before {
        changed = true;
    }

    let new_press = prop(src, "triggeredOnMouseDown") == Some("true");
    if w.activate_on_press != new_press {
        w.activate_on_press = new_press;
        changed = true;
    }

    let new_bg = src.colours[0]
        .as_deref()
        .or_else(|| prop(src, "trackColour"))
        .or_else(|| prop(src, "scrollBarBackgroundColour"))
        .and_then(colour);
    if w.colors.background != new_bg {
        w.colors.background = new_bg;
        changed = true;
    }
    let new_bar = prop(src, "foregroundColour")
        .or_else(|| prop(src, "handleColour"))
        .or_else(|| prop(src, "thumbColour"))
        .or_else(|| prop(src, "scrollBarThumbColour"))
        .or(src.slider_colour.as_deref())
        .or(src.colours[2].as_deref())
        .and_then(colour);
    if w.colors.bar != new_bar {
        w.colors.bar = new_bar;
        changed = true;
    }
    let new_on = prop(src, "backgroundColourOn")
        .or_else(|| prop(src, "droppingColour"))
        .or_else(|| prop(src, "highlightColour"))
        .or_else(|| prop(src, "backgroundColourWhenEditing"))
        .or_else(|| prop(src, "popupHighlightedBackgroundColour"))
        .and_then(colour);
    if w.colors.on != new_on {
        w.colors.on = new_on;
        changed = true;
    }
    let new_off = prop(src, "backgroundColourOff")
        .or_else(|| prop(src, "popupBackgroundColour"))
        .or_else(|| prop(src, "scrollBarTrackColour"))
        .and_then(colour);
    if w.colors.off != new_off {
        w.colors.off = new_off;
        changed = true;
    }
    let new_outline = prop(src, "outlineColour").and_then(colour);
    if w.colors.outline != new_outline {
        w.colors.outline = new_outline;
        changed = true;
    }
    let new_arrow = prop(src, "arrowColour").and_then(colour);
    if w.colors.arrow != new_arrow {
        w.colors.arrow = new_arrow;
        changed = true;
    }
    let new_overload = prop(src, "10dBColour")
        .or_else(|| prop(src, "overloadColour"))
        .or_else(|| prop(src, "overColour"))
        .and_then(colour);
    if w.colors.overload != new_overload {
        w.colors.overload = new_overload;
        changed = true;
    }
    if src.inner_edge.is_some() || prop(src, "innerEdgeColour").is_some() {
        let next_edge = Some(ui::TableInnerEdge {
            visible: src.inner_edge.unwrap_or(true),
            color: prop(src, "innerEdgeColour").and_then(colour),
        });
        if w.table_inner_edge != next_edge {
            w.table_inner_edge = next_edge;
            changed = true;
        }
    }

    if matches!(src.kind.as_str(), "Menu" | "ParamMenu")
        && !src.sized[1]
        && let Some(mh) = prop(src, "menuHeight")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|h| h.is_finite() && *h > 0.0)
        && (w.rect.height - mh).abs() > 1e-6
    {
        w.rect.height = mh;
        changed = true;
    }
    if src.kind == "WaveView" {
        let show_peak = prop(src, "showPeak") != Some("false");
        let show_rms = prop(src, "showRms") == Some("true");
        let colors = ui::UviWaveViewColors {
            playback_cursor: prop(src, "playbackCursorColour").and_then(colour),
            high_wave: show_peak
                .then(|| prop(src, "hiWaveColour").and_then(colour))
                .flatten(),
            low_wave: show_rms
                .then(|| prop(src, "lowWaveColour").and_then(colour))
                .flatten(),
            axis: prop(src, "axisColour").and_then(colour),
            channel_separator: prop(src, "channelSeparatorColour").and_then(colour),
            sample_name: prop(src, "sampleNameColour").and_then(colour),
            sample_name_background: prop(src, "sampleNameBackgroundColour").and_then(colour),
        };
        let next_wave = if show_peak {
            colors.high_wave.or(colors.low_wave)
        } else if show_rms {
            colors.low_wave
        } else {
            Some(ui::Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            })
        };
        if w.colors.wave != next_wave {
            w.colors.wave = next_wave;
            changed = true;
        }
        let next_end = show_rms.then_some(colors.low_wave).flatten();
        if w.colors.wave_end != next_end {
            w.colors.wave_end = next_end;
            changed = true;
        }
        if w.colors.wave_cursor != colors.playback_cursor {
            w.colors.wave_cursor = colors.playback_cursor;
            changed = true;
        }
        if w.colors.zero_line != colors.axis {
            w.colors.zero_line = colors.axis;
            changed = true;
        }
        if w.colors.slice_markers != colors.channel_separator {
            w.colors.slice_markers = colors.channel_separator;
            changed = true;
        }
        if let Some(req) = w.wave_view_request.as_mut()
            && req.colors != colors
        {
            req.colors = colors;
            changed = true;
        }
    }
    let new_value_text = prop(src, "displayText")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if w.value_text != new_value_text {
        w.value_text = new_value_text;
        changed = true;
    }
    if let Some(caption) = resolved_caption(src, &w.kind, !w.images.is_empty())
        && w.text != caption
    {
        w.text = caption;
        changed = true;
    }

    if let Some(col) = src.colours[1].as_deref().and_then(colour) {
        if let Some(style_ref) = w.style
            && let Some(style) = tree.styles.get_mut(style_ref.0)
            && style.color != col
        {
            style.color = col;
            changed = true;
        } else if w.style.is_none() {
            w.style = Some(ui::StyleRef(tree.styles.len()));
            tree.styles.push(ui::TextStyle {
                font: ui::Font::Default,
                size: src.font_size.map(|s| s as f32),
                weight: None,
                inset: None,
                color: col,
                align: ui::Align::Center,
            });
            changed = true;
        }
    }

    changed
}

/// Applies a full live [`Ui`] snapshot onto `tree`, syncing page size,
/// background colour/image, and every widget's geometry, z-order, viewport,
/// images, ranges, colours, and menu hierarchy. Returns `(changed_widgets, page_changed)`.
pub fn apply_page(
    tree: &mut ui::Interface,
    page: &Ui,
    picture_meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
) -> (Vec<usize>, bool) {
    let mut page_changed = false;
    let script_dir = page.script_dir.as_deref();
    let new_bg_asset = page.background.as_deref().and_then(|raw| {
        let resolved = resolve_asset_path(script_dir, raw);
        if resolved.is_empty() {
            return None;
        }
        let at = tree
            .assets
            .iter()
            .position(|a| {
                a.path == resolved
                    && matches!(&a.kind, ui::AssetKind::Image(m) if m.frames == 1 && m.stretch == [true; 2])
            })
            .unwrap_or_else(|| {
                let mut meta = picture_meta(&resolved).unwrap_or_default();
                meta.frames = 1;
                meta.axis = ui::Orientation::Vertical;
                meta.stretch = [true; 2];
                tree.assets.push(ui::Asset {
                    path: resolved,
                    kind: ui::AssetKind::Image(meta),
                });
                tree.assets.len() - 1
            });
        Some(ui::AssetRef(at))
    });
    if let Some(p) = tree.pages.first_mut() {
        let new_size = ui::Size {
            width: page.width,
            height: page.height,
        };
        if p.size != new_size {
            p.size = new_size;
            page_changed = true;
        }
        let new_col = page.colour.as_deref().and_then(colour);
        if p.background.color != new_col {
            p.background.color = new_col;
            page_changed = true;
        }
        if p.background.image != new_bg_asset {
            p.background.image = new_bg_asset;
            page_changed = true;
        }
    }
    let mut changed = Vec::new();
    let shared = tree.widgets.len().min(page.widgets.len());
    for (n, src) in page.widgets.iter().enumerate().take(shared) {
        let mut dirty = apply_widget(tree, n, src);
        if let Some(img) = src.image.as_deref() {
            dirty |= picture_in(tree, n, script_dir, img);
        }
        if dirty {
            changed.push(n);
        }
    }
    (changed, page_changed)
}

/// Infers filmstrip `(frames, horizontal)` for a Falcon XML macro-page control:
/// prefers explicit XML `Frames`, then sidecar `ImageMeta::frames`, then integer
/// strip aspect ratio for interactive controls (e.g. `64x2048` -> 32 vertical frames).
#[cfg(feature = "compat")]
fn infer_macro_strip(
    ctrl: &kontra_format_uvi::MacroControl,
    probe: Option<ui::ImageMeta>,
    interactive: bool,
) -> (u32, bool) {
    if ctrl.frames > 1 {
        return (ctrl.frames, ctrl.horizontal);
    }
    if let Some(meta) = probe {
        if meta.frames > 1 {
            return (
                meta.frames,
                ctrl.horizontal || meta.axis == ui::Orientation::Horizontal,
            );
        }
        if interactive && let Some(sz) = meta.size {
            let (w, h) = (sz.width.round() as u32, sz.height.round() as u32);
            if w > 0 && h > 0 {
                if !ctrl.horizontal && h >= w.saturating_mul(2) && h % w == 0 {
                    return (h / w, false);
                }
                if w >= h.saturating_mul(2) && w % h == 0 {
                    return (w / h, true);
                }
            }
        }
    }
    (1, ctrl.horizontal)
}

/// Infers [`ui::Files`] category for a Falcon `FileSelector` from its authored
/// `fileType` / `extension` / `filter` / `wildcard` properties.
fn file_selector_kind(w: &Widget) -> ui::Files {
    if let Some(code) = prop(w, "fileType").and_then(|s| s.parse::<i32>().ok()) {
        return ui::Files::of_type(code);
    }
    let raw = prop(w, "fileType")
        .or_else(|| prop(w, "extension"))
        .or_else(|| prop(w, "filter"))
        .or_else(|| prop(w, "wildcard"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if raw.contains("wav")
        || raw.contains("aif")
        || raw.contains("flac")
        || raw.contains("ogg")
        || raw.contains("audio")
        || raw.contains("sample")
    {
        ui::Files::Audio
    } else if raw.contains("mid") {
        ui::Files::Midi
    } else if raw.contains("nka") || raw.contains("data") || raw.contains("preset") {
        ui::Files::Data
    } else {
        ui::Files::Any
    }
}

/// Computes `Kind::MouseArea::takes` (`[audio, midi, data/preset]`) for a Falcon
/// `DnDArea`. Defaults to accepting audio, MIDI, and preset/data drops (single or
/// multiple files) unless the widget explicitly restricts accepted file types.
fn dnd_takes(w: &Widget) -> [u16; 3] {
    let raw = prop(w, "acceptedTypes")
        .or_else(|| prop(w, "fileTypes"))
        .or_else(|| prop(w, "dropType"))
        .or_else(|| prop(w, "accept"));
    let Some(spec) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return [2, 2, 2];
    };
    let lower = spec.to_ascii_lowercase();
    let audio = lower.contains("audio")
        || lower.contains("wav")
        || lower.contains("aif")
        || lower.contains("flac")
        || lower.contains("sample");
    let midi = lower.contains("midi") || lower.contains("mid");
    let data = lower.contains("preset")
        || lower.contains("uvip")
        || lower.contains("m5p")
        || lower.contains("nka")
        || lower.contains("data")
        || lower.contains("xml");
    if !audio && !midi && !data {
        return [2, 2, 2];
    }
    [
        if audio { 2 } else { 0 },
        if midi { 2 } else { 0 },
        if data { 2 } else { 0 },
    ]
}

/// Builds a [`ui::Interface`] for a Falcon XML Info/Macro page (programs without
/// a Lua `<ScriptProcessor>` performance view).
#[must_use]
#[cfg(feature = "compat")]
pub fn macro_page(
    page: &kontra_format_uvi::MacroPage,
    picture_meta: &dyn Fn(&str) -> Option<ui::ImageMeta>,
) -> ui::Interface {
    use kontra_format_uvi::MacroStyle;

    let mut assets = HashMap::new();
    let mut tree = ui::Interface {
        source: ui::Source::FalconLua,
        performance: true,
        z_order: ui::ZOrder::SiblingLocal,
        picture_sizing: ui::PictureSizing::PreserveAuthoredRect,
        stock_skin: ui::StockSkin::None,
        text_policy: ui::TextPolicy::FALCON_LUA,
        table_style: ui::TableStyle::UVI,
        ..Default::default()
    };
    let mut asset = |tree: &mut ui::Interface,
                     raw_path: &str,
                     frames: u32,
                     horizontal: bool,
                     stretch: [bool; 2]|
     -> Option<(ui::AssetRef, Option<ui::Size>)> {
        let path = resolve_asset_path(None, raw_path);
        if path.is_empty() {
            return None;
        }
        let frames = frames.max(1);
        let at = *assets
            .entry((path.clone(), frames, horizontal, stretch))
            .or_insert_with(|| {
                let mut meta = picture_meta(&path).unwrap_or_default();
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
        let size = match tree.assets.get(at).map(|a| &a.kind) {
            Some(ui::AssetKind::Image(m)) => m.size,
            _ => None,
        };
        Some((ui::AssetRef(at), size))
    };
    let background = page
        .background
        .as_deref()
        .and_then(|p| asset(&mut tree, p, 1, false, [true; 2]))
        .map(|(a, _)| a);
    tree.pages.push(ui::Page {
        name: page.name.clone(),
        size: ui::Size {
            width: page.width,
            height: page.height,
        },
        height_rows: None,
        background: ui::Background {
            color: page.colour.as_deref().and_then(colour),
            image: background,
            ..Default::default()
        },
    });
    for ctrl in &page.controls {
        let range = ui::Range {
            min: ctrl.min,
            max: ctrl.max,
            default: ctrl.value,
            step: None,
        };
        let kind = match ctrl.style {
            MacroStyle::Knob => ui::Kind::Knob {
                range,
                display: ui::Display {
                    unit: ctrl.unit.clone(),
                    format: ui::ValueFormat::CompactTrimmed,
                    ..Default::default()
                },
            },
            MacroStyle::Slider => ui::Kind::Slider {
                range,
                orientation: if ctrl.rect[3] > ctrl.rect[2] {
                    ui::Orientation::Vertical
                } else {
                    ui::Orientation::Horizontal
                },
            },
            MacroStyle::Button => ui::Kind::Button { momentary: true },
            MacroStyle::OnOffButton => ui::Kind::Button { momentary: false },
            MacroStyle::Menu => ui::Kind::Menu {
                items: (1..)
                    .zip(&ctrl.items)
                    .map(|(value, text)| ui::MenuItem {
                        text: text.clone(),
                        value,
                        visible: true,
                    })
                    .collect(),
            },
            MacroStyle::Label => ui::Kind::Label,
            MacroStyle::Image => ui::Kind::Image,
        };
        let mut w = ui::Widget::new(
            ctrl.name.clone(),
            ui::PageRef(0),
            ui::Rect {
                x: ctrl.rect[0],
                y: ctrl.rect[1],
                width: ctrl.rect[2],
                height: ctrl.rect[3],
            },
            kind,
        );
        if ctrl.index != usize::MAX {
            w.source_id = i32::try_from(ctrl.index).ok();
        }
        w.text.clone_from(&ctrl.display_name);
        w.hidden = !ctrl.visible;
        w.colors.background = ctrl.colour.as_deref().and_then(colour);
        w.initial_value = ctrl.value;
        w.value = value_of(&w.kind, ctrl.value);
        if let Some(img_path) = ctrl.image.as_deref() {
            let resolved = resolve_asset_path(None, img_path);
            if !resolved.is_empty() {
                let probe = picture_meta(&resolved);
                let interactive_strip = matches!(
                    ctrl.style,
                    MacroStyle::Knob
                        | MacroStyle::Slider
                        | MacroStyle::Button
                        | MacroStyle::OnOffButton
                );
                let (frames, horizontal) = infer_macro_strip(ctrl, probe, interactive_strip);
                let stretch = ctrl
                    .placement
                    .map(stretch_from_placement)
                    .unwrap_or([!interactive_strip; 2]);
                if let Some((at, size)) = asset(&mut tree, img_path, frames, horizontal, stretch) {
                    if let Some(size) = size {
                        if !ctrl.sized[0] {
                            w.rect.width = size.width;
                        }
                        if !ctrl.sized[1] {
                            w.rect.height = size.height;
                        }
                    } else {
                        if !ctrl.sized[0] && w.rect.width <= 0.0 {
                            w.rect.width = 72.0;
                        }
                        if !ctrl.sized[1] && w.rect.height <= 0.0 {
                            w.rect.height = 72.0;
                        }
                    }
                    if interactive_strip && frames > 1 {
                        let mut use_ = ui::ImageUse::new(at, ui::Role::Strip);
                        use_.strip_mode = match ctrl.style {
                            MacroStyle::Button | MacroStyle::OnOffButton if frames == 2 => {
                                ui::StripMode::TwoStateToggle
                            }
                            _ => ui::StripMode::Value,
                        };
                        w.images.push(use_);
                    } else {
                        w.images.push(ui::ImageUse::new(at, ui::Role::Background));
                    }
                }
            }
        }
        tree.widgets.push(w);
    }
    tree
}

/// Parses a UVI/Falcon colour: CSS/JUCE name (`"black"`, `"white"`, `"grey"`,
/// `"transparent"`, ...), `RRGGBB`/`AARRGGBB` (with optional `#` or `0x`), or
/// a 32-bit decimal ARGB integer stringified from Lua (e.g. `0xFF1A1F24`).
fn colour(raw: &str) -> Option<ui::Rgba> {
    crate::color::parse_color_with_decimal(raw)
}

/// What the editor and a project save read of a script's own page (a Lua
/// one) through its engine.
pub trait Page {
    /// Widget `n` of script `slot`'s page, as it stands.
    fn widget(&self, slot: u8, n: u32) -> Option<WidgetLook>;
    /// Widget `n`'s text into `out`; false when it has none.
    fn widget_text(&self, slot: u8, n: u32, out: &mut Text) -> bool;
    /// Widget `n`'s picture path into `out`; false when it has none.
    fn widget_image(&self, slot: u8, n: u32, out: &mut Text) -> bool;
    /// The state script `slot` saves for a project, into `out` (a Lua
    /// script's `onSave`); its length.
    fn save_state(&mut self, slot: u8, out: &mut [u8]) -> Option<usize>;
    /// The oldest file script `slot` saved for the host to write, into
    /// `out` (its path, a newline, its contents); its length.
    fn take_file(&mut self, slot: u8, out: &mut [u8]) -> Option<usize>;
}

impl Page for Engine {
    fn widget(&self, slot: u8, n: u32) -> Option<WidgetLook> {
        self.vm(slot)?.widget(n)
    }

    fn widget_text(&self, slot: u8, n: u32, out: &mut Text) -> bool {
        self.vm(slot).is_some_and(|vm| vm.widget_text(n, out))
    }

    fn widget_image(&self, slot: u8, n: u32, out: &mut Text) -> bool {
        self.vm(slot).is_some_and(|vm| vm.widget_image(n, out))
    }

    fn save_state(&mut self, slot: u8, out: &mut [u8]) -> Option<usize> {
        self.vm_mut(slot)?.save_state(out)
    }

    fn take_file(&mut self, slot: u8, out: &mut [u8]) -> Option<usize> {
        self.vm_mut(slot)?.take_file(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn velocity_component_builds_two_independent_vector_controls() {
        let script = include_str!("../../../../assets/scripts/velocity.luau");
        let page = kontra_lua::compile(script, &[], &[]).unwrap().ui;
        let tree = tree(&page, &|_| None);
        assert_eq!(tree.widgets.len(), 6);
        assert_eq!(tree.stock_skin, ui::StockSkin::Minimal);
        for offset in [0, 3] {
            assert!(matches!(tree.widgets[offset].kind, ui::Kind::Knob { .. }));
            for (i, count) in [(offset + 1, 6), (offset + 2, 1)] {
                let layer = &tree.widgets[i];
                assert!(matches!(&layer.kind, ui::Kind::Canvas(paints) if paints.len() == count));
                assert!(!layer.intercepts_mouse);
            }
        }
        assert!(tree.assets.is_empty());
    }

    #[test]
    fn table_range_cells_and_authored_colours_reach_the_page() {
        let page = kontra_lua::compile(r#"Table{"pan", 2, -0.5, -1, 1, false, sliderColour="deb25d", backgroundColour="474747", drawInnerEdge=false, fillStyle="solid"}"#, &[], &[]).unwrap().ui;
        let tree = tree(&page, &|_| None);
        let w = &tree.widgets[0];
        let ui::Kind::Table {
            columns,
            range,
            bipolar,
            ..
        } = &w.kind
        else {
            panic!("not a table")
        };
        assert_eq!(
            (*columns, range.min, range.max, *bipolar),
            (2, -1., 1., true)
        );
        assert_eq!(w.value, Some(ui::Value::Reals(vec![-0.5, -0.5])));
        assert_eq!(w.colors.bar, Some(ui::Rgba::rgb(0xdeb25d)));
        assert_eq!(w.colors.background, Some(ui::Rgba::rgb(0x474747)));
        assert_eq!(w.table_inner_edge.map(|e| e.visible), Some(false));
    }

    #[test]
    fn a_label_that_names_no_alignment_starts_at_its_left_edge() {
        let page = kontra_lua::compile(
            r##"Label{"Thresh:", pos={159,330}, font="../art/C.ttf", fontSize=13}
                Label{"Low", bounds={0,0,80,20}, font="../art/C.ttf", align="topLeft"}
                Label{"Mid", bounds={0,0,80,20}, font="../art/C.ttf", align="centred"}"##,
            &[],
            &[],
        )
        .unwrap()
        .ui;
        let tree = tree(&page, &|_| None);
        let aligns: Vec<_> = (tree.widgets.iter())
            .map(|w| w.style.map(|s| tree.styles[s.0].align))
            .collect();
        let [left, center] = [ui::Align::Left, ui::Align::Center].map(Some);
        assert_eq!(aligns, [left, left, center]);
    }

    #[test]
    fn script_font_properties_survive_to_the_page() {
        let page = kontra_lua::compile(
            r##"Label{"caption", bounds={0,0,100,20}, font="../art/DIN.ttf", fontSize=13, align="right", textColour="#c8c9ca"}"##,
            &[], &[],
        ).unwrap().ui;
        let tree = tree(&page, &|_| None);
        let widget = &tree.widgets[0];
        let style = &tree.styles[widget.style.unwrap().0];
        assert_eq!(style.size, Some(13.));
        assert_eq!(style.align, ui::Align::Right);
        assert_eq!(style.color, ui::Rgba::rgb(0xc8c9ca));
        let ui::Font::File(font) = style.font else {
            panic!("font file was lost")
        };
        assert_eq!(tree.assets[font.0].path, "../art/DIN.ttf");
        assert!(matches!(
            tree.assets[font.0].kind,
            ui::AssetKind::TrueTypeFont
        ));
    }

    #[test]
    fn a_page_takes_its_pictures_and_a_button_shows_pressed_while_on() {
        let page = kontra_lua::compile(
            r#"setBackgroundColour("1a1f24")
               local p = Panel{"P", bounds={10, 10, 200, 100}}
               local k = p:Knob{"K", 0.5, 0, 1, pos={4, 4}}
               k:setStripImage("../art/k.png", 10)
               OnOffButton{"B", false, normalImage="off.png", pressedImage="on.png", size={20, 10}}"#,
            &[],
            &[],
        )
        .unwrap()
        .ui;
        let png = |_: &str| {
            Some(ui::ImageMeta {
                size: Some(ui::Size {
                    width: 40.,
                    height: 400.,
                }),
                ..Default::default()
            })
        };
        let mut tree = tree(&page, &png);
        let bg = tree.pages[0].background.color;
        assert_eq!(bg, Some(ui::Rgba::rgb(0x1a1f24)));
        let knob = &tree.widgets[1];
        assert_eq!(
            (knob.parent, knob.rect.width, knob.rect.height),
            (Some(ui::WidgetRef(0)), 40., 40.)
        );
        assert_eq!(tree.page_rect(ui::WidgetRef(1)).x, 14.);
        let shown = |t: &ui::Interface| t.widgets[2].images[0].role;
        assert_eq!(shown(&tree), ui::Role::Background);
        let on = WidgetLook {
            value: 1.,
            visible: true,
            enabled: true,
            items: 0,
            alpha: 1.,
        };
        assert!(apply(&mut tree, 2, on, None));
        assert_eq!(shown(&tree), ui::Role::Pressed);
        assert!(!apply(&mut tree, 2, on, None));
    }

    #[test]
    fn a_pictured_button_shows_no_caption_and_position_places_a_widget() {
        let page = kontra_lua::compile(
            r#"local b = OnOffButton{"MainTab", false, displayName="Main", position={180, 16}}
               b.normalImage = "off.png"; b.pressedImage = "on.png"
               local labeled = OnOffButton{"ShownTab", false, displayName="Shown", showLabel=true, position={10, 16}}
               labeled.normalImage = "off.png"; labeled.pressedImage = "on.png"
               local explicit = OnOffButton{"TextTab", false, text="Explicit", position={20, 16}}
               explicit.normalImage = "off.png"; explicit.pressedImage = "on.png"
               Button{"Plain", displayName="Go", position={4, 5}, size={20, 10}}"#,
            &[],
            &[],
        )
        .unwrap()
        .ui;
        let mut tree = tree(&page, &|_| None);
        let (pictured, labeled, explicit, plain) = (
            &tree.widgets[0],
            &tree.widgets[1],
            &tree.widgets[2],
            &tree.widgets[3],
        );
        assert_eq!((pictured.rect.x, pictured.rect.y), (180., 16.));
        assert_eq!(pictured.text, "");
        assert_eq!(labeled.text, "Shown");
        assert_eq!(explicit.text, "Explicit");
        assert_eq!(
            (plain.text.as_str(), plain.rect.x, plain.rect.y),
            ("Go", 4., 5.)
        );
        // `apply_widget` must preserve the same caption resolution rules.
        assert!(!apply_widget(&mut tree, 0, &page.widgets[0]));
        assert_eq!(tree.widgets[0].text, "");
        assert!(!apply_widget(&mut tree, 3, &page.widgets[3]));
        assert_eq!(tree.widgets[3].text, "Go");
        let look = WidgetLook {
            value: 0.,
            visible: true,
            enabled: true,
            items: 0,
            alpha: 1.,
        };
        assert!(apply(&mut tree, 0, look, Some("Edit")));
        assert_eq!(tree.widgets[0].text, "Edit");
    }

    #[test]
    fn a_tall_slider_with_a_handle_is_vertical_and_draws_its_handle() {
        // W Strings' crossfader: `Slider{name, 0.5, 0, 1, false, true, ...}`.
        let page = kontra_lua::compile(
            r#"Slider{"XFade", 0.5, 0, 1, false, true, bounds={0, 87, 58, 265}, handleImage="h.png", backgroundImage="t.png"}"#,
            &[],
            &[],
        )
        .unwrap()
        .ui;
        let tree = tree(&page, &|_| None);
        let w = &tree.widgets[0];
        assert!(matches!(
            w.kind,
            ui::Kind::Slider {
                orientation: ui::Orientation::Vertical,
                ..
            }
        ));
        // Its track picture stays; the handle is drawn over it.
        let roles: Vec<_> = w.images.iter().map(|i| i.role).collect();
        assert_eq!(roles, [ui::Role::Background, ui::Role::Handle]);
        assert_eq!((w.rect.width, w.rect.height), (58., 265.));
    }

    #[test]
    fn uvi_widget_properties_automation_meters_waveview_xy_and_param_widgets_wire_cleanly() {
        let script = r##"
            local k = Knob{"Cutoff", 0.5, 0, 1, exported=true, displayName="Filter Cutoff",
                displayText="500 Hz", outlineColour="#112233", showLabel=false, showValue=false,
                showPopupDisplay=true, interceptsMouseClicks=false}
            moveControl(k, 2, 3)

            local s = Slider{"Level", 0.25, 0, 1, thumbColour="#aa0000", trackColour="#222222"}
            local b = OnOffButton{"Mute", false, backgroundColourOff="#101010", backgroundColourOn="#202020",
                textColourOff="#808080", textColourOn="#ffffff", triggeredOnMouseDown=true}
            local m = Menu{"Mode", {"A", "B/C"}, 1, hierarchical=true, displayArrow=false, arrowColour="#00ff00"}
            local t = Table{"Env", 2, 0.0, -1, 1, false, innerEdgeColour="#abcdef"}
            local ed = Label{"Title", editable=true}
            local xy = XY{"Pan", "Vol", sensitivityX=2, sensitivityY=3, mouseMode=1}
            local fs = FileSelector{"Files", basepath="/audio", columnWidth=140}
            local p = ParamMenu("BindMute")
            p:bind(Program, "Mute")
            local osc = Program.layers[1].keygroups[1].oscillators[1]
            local meter = AudioMeter("OscMeter", osc, true, 2, true)
            meter.displayAsMono = true
            local wv = WaveView{"Wave", hiWaveColour="#334455", lowWaveColour="#112233", playbackCursorColour="#ff0000"}
            wv:bind(osc)
        "##;
        let tree_mod = r#"return {params={Mute='false'},db=0,pan=0,layers={{params={Name='L1'},keygroups={{params={Name='K1'},oscillators={{params={SamplePath='a.wav'}}}}}}}}"#;
        let compiled =
            kontra_lua::compile(script, &[("__program.lua".into(), tree_mod.into())], &[]).unwrap();
        let tree = tree(&compiled.ui, &|_| None);

        // Knob properties, grid placement, and host automation export.
        let k = &tree.widgets[0];
        assert_eq!(k.placement, ui::Placement::Pixels);
        assert!(k.rect.x >= 0.0 && k.rect.y >= 0.0);
        assert_eq!((k.rect.x, k.rect.y), (120.0, 104.0));
        assert!(k.automation.allowed);
        assert_eq!(k.automation.name.as_deref(), Some("Filter Cutoff"));
        assert_eq!(k.value_text.as_deref(), Some("500 Hz"));
        assert_eq!(k.colors.outline, Some(ui::Rgba::rgb(0x112233)));
        assert!(k.hide.title && k.hide.value);
        assert_eq!(k.popup_display, Some(true));
        assert!(!k.intercepts_mouse);

        // Slider thumb/track colours (`exported` omitted: touch-learnable, not auto-exported).
        let s = &tree.widgets[1];
        assert!(s.automation.allowed && s.automation.name.is_none() && s.automation.id.is_none());
        assert_eq!(s.colors.bar, Some(ui::Rgba::rgb(0xaa0000)));
        assert_eq!(s.colors.background, Some(ui::Rgba::rgb(0x222222)));

        // OnOffButton on/off colours, state styles, triggeredOnMouseDown.
        let b = &tree.widgets[2];
        assert!(b.activate_on_press);
        assert_eq!(b.colors.off, Some(ui::Rgba::rgb(0x101010)));
        assert_eq!(b.colors.on, Some(ui::Rgba::rgb(0x202020)));
        assert_eq!(
            b.state_styles[0].map(|r| tree.styles[r.0].color),
            Some(ui::Rgba::rgb(0x808080))
        );
        assert_eq!(
            b.state_styles[1].map(|r| tree.styles[r.0].color),
            Some(ui::Rgba::rgb(0xffffff))
        );

        // Menu displayArrow=false, arrowColour, hierarchical.
        let m = &tree.widgets[3];
        assert!(!m.menu_arrow);
        assert_eq!(m.colors.arrow, Some(ui::Rgba::rgb(0x00ff00)));
        assert!(m.menu_hierarchy.is_some());

        // Table innerEdgeColour.
        let tbl = &tree.widgets[4];
        assert_eq!(
            tbl.table_inner_edge,
            Some(ui::TableInnerEdge {
                visible: true,
                color: Some(ui::Rgba::rgb(0xabcdef))
            })
        );

        // Editable Label -> TextEdit; XY, FileSelector, ParamMenu items, AudioMeter tap, WaveView binding.
        assert_eq!(tree.widgets[5].kind, ui::Kind::TextEdit);
        assert!(matches!(
            tree.widgets[6].kind,
            ui::Kind::Xy {
                cursors: 1,
                sensitivity: [Some(2), Some(3)],
                mouse_mode: Some(1)
            }
        ));
        assert!(matches!(
            &tree.widgets[7].kind,
            ui::Kind::FileSelector {
                base_path: Some(p),
                column_width: Some(140),
                ..
            } if p == "/audio"
        ));
        assert!(matches!(
            &tree.widgets[8].kind,
            ui::Kind::Menu { items } if items.len() == 2 && items[0].text == "Off" && items[1].text == "On"
        ));
        let meter = &tree.widgets[9];
        assert_eq!(
            meter.meter_request,
            Some(ui::MeterRequest {
                element_id: 0,
                element_node: 0,
                scope: ui::MeterScope::Oscillator,
                bus_id: 2,
                use_output: true,
                display_as_mono: true,
            })
        );
        let wv = &tree.widgets[10];
        assert_eq!(wv.kind, ui::Kind::Waveform);
        let req = wv.wave_view_request.as_ref().expect("wave view request");
        assert_eq!(
            req.binding,
            ui::WaveViewBinding::Oscillator {
                element_id: 1,
                element_node: 1
            }
        );
        assert_eq!(req.colors.high_wave, Some(ui::Rgba::rgb(0x334455)));
        assert_eq!(req.colors.playback_cursor, Some(ui::Rgba::rgb(0xff0000)));
    }

    #[test]
    fn script_relative_paths_horizontal_strips_and_rectangle_placement() {
        let compiled = kontra_lua::compile(
            r#"
            setBackground("$/Images/bg.png")
            local k = Knob{"K", 0.5, 0, 1, pos = {10, 10}}
            k:setStripImage("../Art/hstrip.png", 10, true)
            local img = Image{"../Art/logo.png", pos = {100, 10}, rectanglePlacement = RectanglePlacement.DoNotResize}
            local lbl = Label{"L", bounds = {0, 0, 80, 20}, font = "../Fonts/Main.ttf", fontSize = 12}
        "#,
            &[(
                "__dir.lua".into(),
                r#"return "Presets/Strings/Scripts""#.into(),
            )],
            &[],
        )
        .unwrap();
        let meta = |path: &str| match path {
            "Presets/Strings/Art/hstrip.png" => Some(ui::ImageMeta {
                size: Some(ui::Size {
                    width: 400.,
                    height: 40.,
                }),
                ..Default::default()
            }),
            "Presets/Strings/Art/logo.png" => Some(ui::ImageMeta {
                size: Some(ui::Size {
                    width: 60.,
                    height: 30.,
                }),
                ..Default::default()
            }),
            _ => None,
        };
        let tree = tree(&compiled.ui, &meta);
        tree.validate().unwrap();
        let bg = tree.pages[0].background.image.unwrap();
        assert_eq!(tree.assets[bg.0].path, "Images/bg.png");
        let k = &tree.widgets[0];
        assert_eq!((k.rect.width, k.rect.height), (40., 40.));
        let ui::AssetKind::Image(k_meta) = tree.assets[k.images[0].asset.0].kind else {
            panic!("knob strip asset");
        };
        assert_eq!(k_meta.axis, ui::Orientation::Horizontal);
        assert_eq!(k_meta.frames, 10);
        let logo = &tree.widgets[1];
        let ui::AssetKind::Image(l_meta) = tree.assets[logo.images[0].asset.0].kind else {
            panic!("logo asset");
        };
        assert_eq!(l_meta.stretch, [false, false]);
        let style = &tree.styles[tree.widgets[2].style.unwrap().0];
        let ui::Font::File(fref) = style.font else {
            panic!("font asset");
        };
        assert_eq!(tree.assets[fref.0].path, "Presets/Strings/Fonts/Main.ttf");
    }

    #[test]
    fn colour_parses_named_0x_hex_and_lua_numeric_decimal() {
        assert_eq!(colour("black"), Some(ui::Rgba::rgb(0x000000)));
        assert_eq!(colour("white"), Some(ui::Rgba::rgb(0xffffff)));
        assert_eq!(colour("red"), Some(ui::Rgba::rgb(0xff0000)));
        assert_eq!(colour("grey"), Some(ui::Rgba::rgb(0x808080)));
        assert_eq!(
            colour("transparent"),
            Some(ui::Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0
            })
        );
        assert_eq!(
            colour("0x80FF00AA"),
            Some(ui::Rgba {
                r: 0xff,
                g: 0x00,
                b: 0xaa,
                a: 0x80
            })
        );
        assert_eq!(colour("474747"), Some(ui::Rgba::rgb(0x474747)));
        assert_eq!(colour("#474747"), Some(ui::Rgba::rgb(0x474747)));
        // 0xFF1A1F24 in decimal (how Lua numbers stringify in ui.rs)
        assert_eq!(
            colour(&0xFF1A_1F24u32.to_string()),
            Some(ui::Rgba::rgb(0x1a1f24))
        );
    }

    #[test]
    fn apply_page_syncs_page_size_background_z_viewport_hierarchy_and_empty_image() {
        let page0 = kontra_lua::compile(
            r#"
            setSize(720, 480)
            setBackgroundColour("black")
            local img = Image{"Empty", bounds = {10, 10, 50, 50}}
            local vp = Viewport{"VP", bounds = {0, 0, 200, 100}}
            local m = Menu{"M", {"A/1", "A/2"}, hierarchical = true, bounds = {10, 70, 100, 20}}
        "#,
            &[],
            &[],
        )
        .unwrap()
        .ui;
        let mut t = tree(&page0, &|_| None);
        // Strip initial image from widget 0 to simulate empty-at-load image swap.
        t.widgets[0].images.clear();

        let page1 = kontra_lua::compile(
            r#"
            setSize(900, 540)
            setBackground("new_bg.png")
            setBackgroundColour("0xFF203040")
            local img = Image{"Empty", bounds = {25, 35, 80, 90}}
            img:setImage("swapped.png")
            img:toFront()
            local vp = Viewport{"VP", bounds = {0, 0, 200, 100}}
            vp:setViewPosition(12, 34)
            local m = Menu{"M", {"B/1", "B/2", "C/1"}, hierarchical = true, bounds = {10, 70, 100, 20}}
        "#,
            &[],
            &[],
        )
        .unwrap()
        .ui;
        let (changed, page_changed) = apply_page(&mut t, &page1, &|_| None);
        assert!(page_changed);
        assert_eq!(
            t.pages[0].size,
            ui::Size {
                width: 900.,
                height: 540.
            }
        );
        assert_eq!(t.pages[0].background.color, Some(ui::Rgba::rgb(0x203040)));
        assert!(t.pages[0].background.image.is_some());
        assert!(changed.contains(&0) && changed.contains(&1) && changed.contains(&2));
        assert_eq!(t.widgets[0].rect, ui::Rect::new(25, 35, 80, 90));
        assert!(t.widgets[0].z > 0);
        assert_eq!(t.widgets[0].images.len(), 1);
        assert_eq!(t.widgets[1].viewport, Some([12, 34]));
        assert_eq!(
            t.widgets[2].menu_hierarchy.as_ref().map(Vec::len),
            Some(2),
            "rebuilt menu hierarchy for B/* and C/*"
        );
        t.validate().unwrap();
    }

    #[cfg(feature = "compat")]
    #[test]
    fn macro_page_builds_validated_ui_interface() {
        let xml = r#"<UVI4>
            <Program Name="Lead">
                <Properties CustomImage="$/bg.png" BackgroundColour="black" PanelWidth="720" PanelHeight="480"/>
                <ControlSignalSources>
                    <ConstantModulation Name="Macro 1" DisplayName="Cutoff" Public="1" Value="0.5" X="20" Y="30" Width="64" Height="64" Style="Knob"/>
                    <ConstantModulation Name="Macro 2" DisplayName="Bypass" Public="1" Value="0" Style="OnOffButton"/>
                </ControlSignalSources>
            </Program>
        </UVI4>"#;
        let parsed = kontra_format_uvi::parse_macro_page(xml).unwrap();
        let ui_tree = macro_page(&parsed, &|_| None);
        ui_tree.validate().unwrap();
        assert_eq!(ui_tree.source, ui::Source::FalconLua);
        assert_eq!(ui_tree.widgets.len(), 2);
        assert_eq!(ui_tree.widgets[0].source_id, Some(0));
        assert_eq!(ui_tree.widgets[0].rect, ui::Rect::new(20, 30, 64, 64));
        assert!(matches!(
            ui_tree.widgets[1].kind,
            ui::Kind::Button { momentary: false }
        ));
    }

    #[cfg(feature = "compat")]
    #[test]
    fn macro_page_slices_filmstrips_maps_juce_placement_and_preserves_infopage_ids() {
        let xml = r#"<UVI4>
            <Program Name="Lead">
                <ControlSignalSources>
                    <ConstantModulation Name="Macro 1" DisplayName="Cutoff" Public="1" Value="0.5"/>
                </ControlSignalSources>
                <InfoPage Width="640" Height="360">
                    <Knob Name="CutoffKnob" Connection="Macro 1" X="20" Y="30" Width="64" Height="64"
                        CustomImage="$/strip.png" NumFrames="32" RectanglePlacement="128"/>
                    <Image Name="Logo" X="100" Y="30" Width="80" Height="40"
                        CustomImage="$/logo.png" RectanglePlacement="64"/>
                </InfoPage>
            </Program>
        </UVI4>"#;
        let parsed = kontra_format_uvi::parse_macro_page(xml).unwrap();
        let ui_tree = macro_page(&parsed, &|p| {
            if p.ends_with("strip.png") {
                Some(ui::ImageMeta {
                    size: Some(ui::Size {
                        width: 64.0,
                        height: 64.0 * 32.0,
                    }),
                    ..Default::default()
                })
            } else {
                None
            }
        });
        ui_tree.validate().unwrap();
        let knob = &ui_tree.widgets[0];
        assert_eq!(knob.source_id, Some(0));
        assert_eq!(knob.images[0].role, ui::Role::Strip);
        assert_eq!(knob.images[0].strip_mode, ui::StripMode::Value);
        let ui::AssetKind::Image(strip_meta) = &ui_tree.assets[knob.images[0].asset.0].kind else {
            panic!("strip image asset");
        };
        assert_eq!(strip_meta.frames, 32);
        assert_eq!(
            strip_meta.stretch,
            [false, false],
            "FillDestination (128) must not non-uniformly stretch"
        );
        assert_eq!(
            strip_meta.size,
            Some(ui::Size {
                width: 64.0,
                height: 64.0
            })
        );

        let logo = &ui_tree.widgets[1];
        let ui::AssetKind::Image(logo_meta) = &ui_tree.assets[logo.images[0].asset.0].kind else {
            panic!("logo image asset");
        };
        assert_eq!(
            logo_meta.stretch,
            [true, true],
            "StretchToFit (64) stretches"
        );
    }

    #[test]
    fn falcon_lua_dnd_takes_xy_reals_step_mod_and_zero_based_grid_do_not_collide() {
        let mut page = Ui {
            width: 600.0,
            height: 400.0,
            ..Default::default()
        };
        page.widgets.push(Widget {
            kind: "DnDArea".into(),
            name: "drop".into(),
            rect: [0.0, 0.0, 100.0, 100.0],
            visible: true,
            enabled: true,
            alpha: 1.0,
            ..Default::default()
        });
        page.widgets.push(Widget {
            kind: "XY".into(),
            name: "pad".into(),
            rect: [10.0, 10.0, 80.0, 80.0],
            cells: vec![0.25, 0.75],
            visible: true,
            enabled: true,
            alpha: 1.0,
            ..Default::default()
        });
        page.widgets.push(Widget {
            kind: "StepModulation".into(),
            name: "steps".into(),
            rect: [100.0, 10.0, 160.0, 60.0],
            cells: vec![0.1, 0.5, 0.9, 0.3],
            min: 0.0,
            max: 1.0,
            visible: true,
            enabled: true,
            alpha: 1.0,
            ..Default::default()
        });
        page.widgets.push(Widget {
            kind: "Knob".into(),
            name: "g0".into(),
            rect: [0.0, 0.0, 60.0, 40.0],
            props: vec![
                ("gridColumn".into(), "0".into()),
                ("gridRow".into(), "0".into()),
            ],
            visible: true,
            enabled: true,
            alpha: 1.0,
            ..Default::default()
        });
        page.widgets.push(Widget {
            kind: "Knob".into(),
            name: "g1".into(),
            rect: [0.0, 0.0, 60.0, 40.0],
            props: vec![
                ("gridColumn".into(), "1".into()),
                ("gridRow".into(), "0".into()),
            ],
            visible: true,
            enabled: true,
            alpha: 1.0,
            ..Default::default()
        });
        page.widgets.push(Widget {
            kind: "FileSelector".into(),
            name: "fs".into(),
            rect: [0.0, 120.0, 180.0, 28.0],
            props: vec![("filter".into(), "*.wav".into())],
            items: vec!["kick.wav".into()],
            visible: true,
            enabled: true,
            alpha: 1.0,
            ..Default::default()
        });

        let ui_tree = tree(&page, &|_| None);
        assert!(matches!(
            ui_tree.widgets[0].kind,
            ui::Kind::MouseArea {
                takes: [2, 2, 2],
                drag: true
            }
        ));
        assert_eq!(
            ui_tree.widgets[1].value,
            Some(ui::Value::Reals(vec![0.25, 0.75]))
        );
        assert!(matches!(
            ui_tree.widgets[2].kind,
            ui::Kind::Table { columns: 4, .. }
        ));
        // 0-based gridColumn 0 -> x=0, gridColumn 1 -> x=120 (no collision!).
        assert_eq!(ui_tree.widgets[3].rect.x, 0.0);
        assert_eq!(ui_tree.widgets[4].rect.x, 120.0);
        assert!(matches!(
            ui_tree.widgets[5].kind,
            ui::Kind::FileSelector {
                files: ui::Files::Audio,
                ..
            }
        ));
        assert_eq!(ui_tree.widgets[5].text, "kick.wav");
    }

    #[test]
    fn empty_image_and_background_paths_never_emit_script_dir_assets() {
        // Mirrors VWinds `hornScript3.lua:1960` (`virtualSpacePanel:Image{""}`)
        // under `__dir.lua` returning `"Script"`.
        assert_eq!(resolve_asset_path(Some("Script"), ""), "");
        assert_eq!(resolve_asset_path(Some("Script"), "   "), "");
        assert_eq!(resolve_asset_path(Some("Script"), "$/"), "");
        assert_eq!(resolve_asset_path(Some("Script"), "."), "Script");

        let compiled = kontra_lua::compile(
            r#"
            setBackground("")
            local p = Panel{"P", bounds = {0, 0, 720, 480}}
            local empty_img = p:Image{""}
            local valid_img = p:Image{"../artwork/header.png", size = {720, 33}, pos = {0, 0}}
            local btn = p:OnOffButton{"B", false, normalImage = "", pressedImage = "   ", font = ""}
            local non_img_with_path = p:Panel{"Holder", path = "Script"}
        "#,
            &[("__dir.lua".into(), r#"return "Script""#.into())],
            &[],
        )
        .unwrap();

        let mut ui_tree = tree(&compiled.ui, &|_| None);
        ui_tree.validate().unwrap();
        assert!(ui_tree.pages[0].background.image.is_none());
        let asset_paths: Vec<&str> = ui_tree.assets.iter().map(|a| a.path.as_str()).collect();
        assert_eq!(asset_paths, ["artwork/header.png"]);
        assert!(
            ui_tree.widgets[1].images.is_empty(),
            "Image{{\"\"}}, must emit no background asset"
        );
        assert!(
            ui_tree.widgets[3].images.is_empty(),
            "empty button image fields must emit no assets"
        );
        assert!(
            ui_tree.widgets[4].images.is_empty(),
            "non-image widget `path` prop must not emit an Image asset"
        );

        // Runtime `apply_page` / `picture_in` with an empty path must not recreate
        // a phantom `"Script"` asset, and clearing an existing image removes it.
        assert!(!picture_in(&mut ui_tree, 1, Some("Script"), ""));
        assert_eq!(ui_tree.assets.len(), 1);
        assert!(picture_in(&mut ui_tree, 2, Some("Script"), ""));
        assert!(ui_tree.widgets[2].images.is_empty());
        assert_eq!(ui_tree.assets.len(), 1);
        let (changed, page_changed) = apply_page(&mut ui_tree, &compiled.ui, &|_| None);
        assert!(!page_changed);
        assert!(
            !changed.contains(&1),
            "empty Image widget must stay clean on apply_page"
        );
        let after_paths: Vec<&str> = ui_tree.assets.iter().map(|a| a.path.as_str()).collect();
        assert_eq!(after_paths, ["artwork/header.png"]);
    }

    #[test]
    fn augmented_orchestra_relative_truetype_font_paths_resolve_to_artwork_dir() {
        // Mirrors Augmented Orchestra `Scripts/Main.lua` (`local artworks = "./../Artwork/"`)
        // under `__dir.lua` returning `"Scripts"`.
        let compiled = kontra_lua::compile(
            r#"
            local artworks = "./../Artwork/"
            OnOffButton{"MainPanelSwitch", false, bounds = {0, 0, 60, 20}, displayName = "Main", font = artworks .. "Assistant-Regular.ttf", fontSize = 18}
            Label{"LayerLabel", bounds = {0, 24, 120, 16}, font = artworks .. "DIN-Medium.ttf", fontSize = 11}
        "#,
            &[("__dir.lua".into(), r#"return "Scripts""#.into())],
            &[],
        )
        .unwrap();

        let ui_tree = tree(&compiled.ui, &|_| None);
        ui_tree.validate().unwrap();
        let font_assets: Vec<(&str, bool)> = ui_tree
            .assets
            .iter()
            .map(|a| {
                (
                    a.path.as_str(),
                    matches!(a.kind, ui::AssetKind::TrueTypeFont),
                )
            })
            .collect();
        assert_eq!(
            font_assets,
            [
                ("Artwork/Assistant-Regular.ttf", true),
                ("Artwork/DIN-Medium.ttf", true),
            ]
        );
    }

    #[test]
    fn numbox_ignores_show_value_false_and_apply_widget_syncs_hide_and_arrow() {
        // Mirrors Augmented Orchestra / VWinds: `NumBox` with `showValue = false`
        // must keep `hide.value == false` so its readout stays visible, while
        // `Knob`/`Slider` still honor `showValue = false`.
        let compiled = kontra_lua::compile(
            r#"
            local voices = NumBox{"MasterPolyphony", 16, 1, 64, true, showValue = false, showLabel = false, bounds = {0, 0, 30, 12}}
            local mix = Knob{"Mix", 0.5, 0, 1, showValue = false, showLabel = false, bounds = {40, 0, 32, 32}}
            local scale = Menu{"HarmonizerScaleMenu", {"Chromatic", "Major"}, 1, showLabel = false, displayArrow = false, bounds = {80, 0, 74, 12}}
        "#,
            &[],
            &[],
        )
        .unwrap();

        let mut ui_tree = tree(&compiled.ui, &|_| None);
        ui_tree.validate().unwrap();
        assert!(!ui_tree.widgets[0].hide.value);
        assert!(ui_tree.widgets[0].hide.title);
        assert!(ui_tree.widgets[1].hide.value);
        assert!(ui_tree.widgets[1].hide.title);
        assert!(ui_tree.widgets[2].hide.title);
        assert!(!ui_tree.widgets[2].menu_arrow);

        // Runtime mutations via `apply_widget` sync `hide` and `menu_arrow`
        // while keeping `NumBox` values visible.
        let mut updated = compiled.ui.clone();
        updated.widgets[1]
            .props
            .retain(|(k, _)| k != "showValue" && k != "showLabel");
        updated.widgets[2]
            .props
            .retain(|(k, _)| k != "displayArrow");
        assert!(!apply_widget(&mut ui_tree, 0, &updated.widgets[0]));
        assert!(apply_widget(&mut ui_tree, 1, &updated.widgets[1]));
        assert!(!ui_tree.widgets[1].hide.value);
        assert!(!ui_tree.widgets[1].hide.title);
        assert!(apply_widget(&mut ui_tree, 2, &updated.widgets[2]));
        assert!(ui_tree.widgets[2].menu_arrow);
    }

    #[test]
    fn propagates_minimum_horizontal_scale_on_build_and_runtime_apply() {
        let compiled = kontra_lua::compile(
            r#"
            local m = Menu{"AutoVib", {"Auto Time", "Manual"}, 1, minimumHorizontalScale = 0.65, bounds = {10, 10, 75, 21}}
            local l = Label{"Caption", text = "Vibrato", minimumHorizontalScale = 0.5, bounds = {10, 40, 60, 16}}
            local n = NumBox{"Depth", 0, 0, 100, minimumHorizontalScale = 0.8, bounds = {10, 64, 50, 16}}
            "#,
            &[],
            &[],
        )
        .unwrap();

        let mut ui_tree = tree(&compiled.ui, &|_| None);
        ui_tree.validate().unwrap();
        assert_eq!(ui_tree.widgets[0].text_min_scale, Some(0.65));
        assert_eq!(ui_tree.widgets[1].text_min_scale, Some(0.5));
        assert_eq!(ui_tree.widgets[2].text_min_scale, Some(0.8));

        let mut updated = compiled.ui.clone();
        updated.widgets[0]
            .props
            .retain(|(k, _)| k != "minimumHorizontalScale");
        updated.widgets[0]
            .props
            .push(("minimumHorizontalScale".into(), "0.55".into()));
        assert!(apply_widget(&mut ui_tree, 0, &updated.widgets[0]));
        assert_eq!(ui_tree.widgets[0].text_min_scale, Some(0.55));
    }
}
