//! One widget from one declared control: the KSP control parameters it
//! carries, by name (`Props`), onto the tree's widget.

use super::*;

/// One declared control and its state after init.
pub(super) struct Decl<'a> {
    pub(super) kind: ControlKind,
    /// Declaration parameters (the view's, for a view control).
    pub(super) params: &'a [i32],
    pub(super) view: Option<&'a ViewControl>,
    pub(super) name: &'a str,
    pub(super) cells: Cells,
    pub(super) id: i32,
    pub(super) look: ControlLook<'a>,
    /// A text variable's text, as the script or the player left it.
    pub(super) text: Option<&'a str>,
}

/// A text control's text, as the script or the player left it.
pub(super) fn text(engine: &dyn Looks, slot: u8, cells: Cells) -> Option<&str> {
    match cells {
        Cells::Text { base, .. } => engine.script_text_in(slot, base as usize),
        _ => None,
    }
}

/// The oracle's screen pixels per page point: the drag facts below were
/// measured at its 144 DPI. A drag sweeps the same page points at every
/// zoom (Kontakt 8, `tools/ksp-ui` widgets page driven at 100 % and 150 %:
/// a knob, a slider and a value edit land on the same values).
const MEASURED_AT: f64 = 1.5;
/// Points a knob's drag travels up to sweep its range (Kontakt 8: 350 px at
/// 150 %, scratch/laneJ/drag/FACTS.md).
const KNOB_SWEEP: f64 = 350. / MEASURED_AT;
/// Points a slider without `MOUSE_BEHAVIOUR` travels to sweep its range (172 px).
const SLIDER_SWEEP: f64 = 172. / MEASURED_AT;
/// The `MOUSE_BEHAVIOUR` that sweeps a slider in its picture's length:
/// 1000 sweeps it in twice that (Kontakt 8 oracle, tools/ksp-ui pictures
/// page: a 40-point picture at 1000 swept in 78 points, at -500 in 158).
const BEHAVIOUR_PER_LENGTH: f64 = 2000.;
/// Points a value edit's drag travels up to sweep its range: 4 units a
/// pixel on 0..1000 at 100 % (Kontakt 8.13, `tools/ksp-ui` behaviour page).
/// The earlier 150 % fact, 4 px a unit on 0..100, fits it too.
// ponytail: only 0..1000 dragged up is measured; the rig loses value-edit
// drags down, on other ranges and with Shift (behaviour page notes).
const VALUE_EDIT_SWEEP: f64 = 250.;

pub(super) fn widget(
    bld: &mut Builder<'_>,
    slot: u8,
    d: &Decl<'_>,
    p: &Props<'_>,
    engine: &dyn Looks,
    post_init: bool,
) -> ui::Widget {
    let Decl {
        kind: control_kind,
        params,
        view,
        name,
        cells,
        id,
        look,
        ..
    } = d;
    let (kind, cells, id, name) = (*control_kind, *cells, *id, *name);
    let param = |n: usize| params.get(n).copied();
    let range = |lo: i32, hi: i32| {
        let lo = p.int("$CONTROL_PAR_MIN_VALUE").unwrap_or(lo);
        let hi = p.int("$CONTROL_PAR_MAX_VALUE").unwrap_or(hi);
        ui::Range {
            min: f64::from(lo),
            max: f64::from(hi),
            default: f64::from(p.int("$CONTROL_PAR_DEFAULT_VALUE").unwrap_or(lo)),
            step: Some(1.0),
        }
    };
    let declared = || range(param(0).unwrap_or(0), param(1).unwrap_or(1_000_000));
    let display = || ui::Display {
        ratio: f64::from(param(2).filter(|&r| r != 0).unwrap_or(1)),
        unit: unit(p.int("$CONTROL_PAR_UNIT").unwrap_or(0)).into(),
        format: ui::ValueFormat::FixedPrecision,
    };
    let array = match cells {
        Cells::Int { base, len } | Cells::Real { base, len } if len > 1 => Some((base, len)),
        _ => None,
    };
    let behaviour = p.int("$CONTROL_PAR_MOUSE_BEHAVIOUR");
    let vertical_hint = behaviour.is_some_and(|m| m < 0);
    let ui_kind = match kind {
        ControlKind::Panel => ui::Kind::Panel,
        ControlKind::Knob => ui::Kind::Knob {
            range: declared(),
            display: display(),
        },
        ControlKind::Slider => ui::Kind::Slider {
            range: declared(),
            orientation: if vertical_hint {
                ui::Orientation::Vertical
            } else {
                ui::Orientation::Horizontal
            },
        },
        ControlKind::Button => ui::Kind::Button { momentary: false },
        ControlKind::Switch => ui::Kind::Switch,
        ControlKind::Menu => ui::Kind::Menu {
            items: match (look.menu, view) {
                ([], Some(v)) => v
                    .menu
                    .iter()
                    .map(|(text, value, visible)| ui::MenuItem {
                        text: text.clone(),
                        value: *value,
                        visible: *visible,
                    })
                    .collect(),
                (menu, _) => menu
                    .iter()
                    .map(|m| ui::MenuItem {
                        text: m.text.as_str().into(),
                        value: m.value,
                        visible: m.visible,
                    })
                    .collect(),
            },
        },
        ControlKind::Label => ui::Kind::Label,
        ControlKind::ValueEdit => ui::Kind::ValueEdit {
            range: declared(),
            // Ratio 0 ($VALUE_EDIT_MODE_NOTE_NAMES) shows note names.
            display: ui::Display {
                ratio: f64::from(param(2).unwrap_or(1)),
                ..display()
            },
            // Off until the script sets it (Kontakt 8.13, measured).
            arrows: p.int("$CONTROL_PAR_SHOW_ARROWS").is_some_and(|on| on != 0),
        },
        ControlKind::Table => {
            // declare ui_table %t[columns](width, height, range); negative is bipolar.
            // Runtime `$CONTROL_PAR_MAX_VALUE` supplies non-constant declaration ranges
            // such as `$NUM_OUTPUT_CHANNELS`.
            let r = p
                .int("$CONTROL_PAR_MAX_VALUE")
                .or_else(|| param(2))
                .unwrap_or(100);
            let (base, len) = array.unwrap_or((0, 0));
            let cells = (base..base + len)
                .map(|c| engine.script_cell_in(slot, c as usize).unwrap_or(0) as f64)
                .collect();
            ui::Kind::Table {
                columns: len,
                range: ui::Range {
                    min: if r < 0 { f64::from(r) } else { 0.0 },
                    max: f64::from(r.unsigned_abs()),
                    default: 0.0,
                    step: Some(1.0),
                },
                bipolar: r < 0,
                cells,
                steps_shown: p
                    .int("table_steps_shown")
                    .and_then(|n| u32::try_from(n).ok()),
            }
        }
        ControlKind::Xy => ui::Kind::Xy {
            cursors: array.map_or(0, |(_, len)| len / 2),
            sensitivity: [
                "$CONTROL_PAR_MOUSE_BEHAVIOUR_X",
                "$CONTROL_PAR_MOUSE_BEHAVIOUR_Y",
            ]
            .map(|n| p.int(n).map(i32::unsigned_abs)),
            mouse_mode: p.int("$CONTROL_PAR_MOUSE_MODE"),
        },
        ControlKind::Waveform => ui::Kind::Waveform,
        ControlKind::Wavetable => ui::Kind::Wavetable {
            three_d: p
                .symbol("$CONTROL_PAR_WT_VIS_MODE")
                .is_some_and(|s| s.eq_ignore_ascii_case("$NI_WT_VIS_3D")),
            parallax: ["$CONTROL_PAR_PARALLAX_X", "$CONTROL_PAR_PARALLAX_Y"]
                .map(|n| p.int(n).unwrap_or(0)),
        },
        ControlKind::LevelMeter => ui::Kind::LevelMeter {
            orientation: if p.int("$CONTROL_PAR_VERTICAL") == Some(1) {
                ui::Orientation::Vertical
            } else {
                ui::Orientation::Horizontal
            },
            channel: p.int("level_meter").and_then(|c| u8::try_from(c).ok()),
            // attach_level_meter(id, group, slot, channel, generic): with no
            // group, a generic of 0..15 is Kontakt's instrument bus, which maps
            // to IR bus `generic + 1` (IR bus 0 is Main).
            bus: (p.int("level_meter_group") == Some(-1))
                .then(|| p.int("level_meter_generic"))
                .flatten()
                .filter(|&b| b >= 0)
                .and_then(|b| b.checked_add(1))
                .and_then(|b| u8::try_from(b).ok())
                .filter(|&b| usize::from(b) < kontra_protocol::BUSES),
        },
        ControlKind::FileSelector => ui::Kind::FileSelector {
            base_path: p.text("$CONTROL_PAR_BASEPATH").map(Into::into),
            files: ui::Files::of_type(p.int("$CONTROL_PAR_FILE_TYPE").unwrap_or(0)),
            column_width: p
                .int("$CONTROL_PAR_COLUMN_WIDTH")
                .and_then(|n| u32::try_from(n).ok()),
            tops: Vec::new(),
        },
        ControlKind::TextEdit => ui::Kind::TextEdit,
        // $NI_DND_ACCEPT_NONE 0, _ONE 1, _MULTIPLE 512 (Kontakt 8 oracle).
        ControlKind::MouseArea => ui::Kind::MouseArea {
            takes: [
                "$CONTROL_PAR_DND_ACCEPT_AUDIO",
                "$CONTROL_PAR_DND_ACCEPT_MIDI",
                "$CONTROL_PAR_DND_ACCEPT_ARRAY",
            ]
            .map(|par| p.int(par).and_then(|n| u16::try_from(n).ok()).unwrap_or(0)),
            drag: p
                .int("$CONTROL_PAR_RECEIVE_DRAG_EVENTS")
                .is_some_and(|n| n != 0),
        },
    };
    // Missing sizes stay 0: the renderer applies Kontakt's stock sizes.
    // GRID_WIDTH and GRID_HEIGHT size in the grid's 92 by 21 cells
    // (Kontakt 8 oracle, probe/grid.ksp: 3 by 2 cells read back 276 by 42).
    // Declaration grid sizes (e.g. `declare ui_label $l(6, 2)`,
    // `declare ui_table %t[16](4, 3, 100)`, `declare ui_waveform $w(5, 4)`)
    // fill default bounds without locking `default_axes` so non-stretched
    // pictures can still size a label cleanly.
    let in_grid = |par: &str, cell: i32| p.int(par).map(|n| n * cell);
    let explicit_w = p
        .int("$CONTROL_PAR_WIDTH")
        .or_else(|| in_grid("$CONTROL_PAR_GRID_WIDTH", 92));
    let explicit_h = p
        .int("$CONTROL_PAR_HEIGHT")
        .or_else(|| in_grid("$CONTROL_PAR_GRID_HEIGHT", 21));
    let grid_sized = matches!(
        kind,
        ControlKind::Label
            | ControlKind::Table
            | ControlKind::Waveform
            | ControlKind::Wavetable
            | ControlKind::Xy
    );
    let decl_grid = |idx: usize, cell: i32| {
        grid_sized
            .then(|| param(idx))
            .flatten()
            .filter(|&n| {
                n > 1 || (n == 1 && matches!(kind, ControlKind::Waveform | ControlKind::Wavetable))
            })
            .map(|n| n.saturating_mul(cell))
    };
    let width = explicit_w.or_else(|| decl_grid(0, 92));
    let height = explicit_h.or_else(|| decl_grid(1, 21));
    let rect = ui::Rect::new(
        p.int("$CONTROL_PAR_POS_X").unwrap_or(0),
        p.int("$CONTROL_PAR_POS_Y").unwrap_or(0),
        width.map_or(0, |v| v.max(0) as u32),
        height.map_or(0, |v| v.max(0) as u32),
    );
    // A slider's axis follows a nonzero MOUSE_BEHAVIOUR sign, but a script
    // that leaves it 0 (or unset) still lays vertical faders out as tall
    // rectangles; keep those draggable along their long side. An axis left to
    // layout's stock size (85x18) counts as horizontal rather than 0x18.
    let (axis_w, axis_h) = if matches!(kind, ControlKind::Slider) {
        (width.unwrap_or(85), height.unwrap_or(18))
    } else {
        (width.unwrap_or(0), height.unwrap_or(0))
    };
    let vertical = match behaviour {
        Some(m) if m < 0 => true,
        Some(m) if m > 0 => false,
        _ => axis_h > axis_w,
    };
    let mut ui_kind = ui_kind;
    if let ui::Kind::Slider { orientation, .. } = &mut ui_kind {
        *orientation = if vertical {
            ui::Orientation::Vertical
        } else {
            ui::Orientation::Horizontal
        };
    }
    let mut w = ui::Widget::new(name, ui::PageRef(0), rect, ui_kind);
    w.auto_size = explicit_w.is_none() || explicit_h.is_none();
    w.default_axes = [explicit_w.is_none(), explicit_h.is_none()];
    w.source_id = (id >= 0).then_some(id);
    w.active_index = if kind == ControlKind::Label && p.int("$CONTROL_PAR_DND_BEHAVIOUR") == Some(1)
    {
        Some(
            p.int("$CONTROL_PAR_MIDI_EXPORT_AREA_IDX")
                .unwrap_or(0)
                .clamp(0, 511),
        )
    } else {
        p.int("$CONTROL_PAR_ACTIVE_INDEX")
    };
    // A meter shows 0 to 1000000 unless the script narrows or inverts it.
    let range = ["$CONTROL_PAR_RANGE_MIN", "$CONTROL_PAR_RANGE_MAX"].map(|n| p.int(n));
    w.meter_range = (range != [None; 2]).then(|| {
        let [min, max] = range;
        [min.unwrap_or(0), max.unwrap_or(1_000_000)]
    });
    w.value = match &w.kind {
        ui::Kind::Table { cells, .. } => Some(ui::Value::Integers(
            cells.iter().map(|n| n.round() as i32).collect(),
        )),
        // A pad's cursors, x then y each, as the script's real array holds them.
        ui::Kind::Xy { .. } => array.map(|(base, len)| {
            ui::Value::Reals(
                (base..base + len)
                    .map(|c| {
                        f64::from_bits(engine.script_cell_in(slot, c as usize).unwrap_or(0) as u64)
                    })
                    .collect(),
            )
        }),
        _ => look.value.map(|v| ui::Value::Integer(v as i32)),
    };
    if matches!(kind, ControlKind::Waveform | ControlKind::Wavetable) {
        // The cursor starts at the sample's start (Kontakt 8 oracle); -1 hides it.
        w.waveform = p.int("$CONTROL_PAR_WT_ZONE").map(|zone| ui::Waveform {
            zone,
            flags: p.int("wf_flags").unwrap_or(0) as u32,
            cursor_us: p.int("wf_cursor").map_or(0, i64::from),
            table: vec![],
            // set_ui_wf_property: one highlighted slice (-1 none) and the
            // MIDI drag's first note, 60 until set (the wf_props probe).
            highlighted: p.int("wf_highlight").and_then(|v| u32::try_from(v).ok()),
            midi_start_note: p.int("wf_drag_note").map_or(60, |v| v.clamp(0, 127) as u8),
            peaks: vec![],
            length_us: 0,
            // Modes 2 (X-ray) and 3 (X-ray filled) draw alike (probe/wave.ksp).
            xray: p.symbol("$CONTROL_PAR_WF_VIS_MODE").is_some_and(|s| {
                ["$NI_WF_VIS_MODE_2", "$NI_WF_VIS_MODE_3"]
                    .iter()
                    .any(|m| s.eq_ignore_ascii_case(m))
            }),
            density: vec![],
            frames: vec![],
            frame: 0,
            alpha: [
                "$CONTROL_PAR_BG_ALPHA",
                "$CONTROL_PAR_WAVE_ALPHA",
                "$CONTROL_PAR_WAVE_END_ALPHA",
                "$CONTROL_PAR_WAVETABLE_ALPHA",
                "$CONTROL_PAR_WAVETABLE_END_ALPHA",
            ]
            .map(|n| p.int(n).map(|a| a.clamp(0, 255) as u8)),
        });
    }
    w.z = p.int("$CONTROL_PAR_Z_LAYER").unwrap_or(0);
    let hide = p.int("$CONTROL_PAR_HIDE").unwrap_or(0);
    w.hidden = hide & HIDE_WHOLE_CONTROL != 0;
    // move_control(x, y) places on Kontakt's grid; (0, 0) hides. A subsequent
    // pixel move (`move_control_px` / `$CONTROL_PAR_POS_X`/`_Y`) keeps the grid
    // cells for readback but positions the widget at the pixel coordinates,
    // tracked explicitly via `pos_x_px` / `pos_y_px` so moving to `(0, 0)`
    // never snaps back to grid cell `(1, 1)` (`+66, +2`).
    let explicit_px_x = p.int("pos_x_px").is_some_and(|f| f != 0);
    let explicit_px_y = p.int("pos_y_px").is_some_and(|f| f != 0);
    if let (Some(column), Some(row)) = (p.int("$CONTROL_PAR_GRID_X"), p.int("$CONTROL_PAR_GRID_Y"))
    {
        match (u32::try_from(column), u32::try_from(row)) {
            (Ok(column @ 1..), Ok(row @ 1..)) => {
                let grid_x = (column as i32 - 1).saturating_mul(92);
                let grid_y = (row as i32 - 1).saturating_mul(21);
                let moved_x = p.int("pos_x_px").map_or_else(
                    || p.int("$CONTROL_PAR_POS_X").is_some_and(|x| x != grid_x),
                    |f| f != 0,
                );
                let moved_y = p.int("pos_y_px").map_or_else(
                    || p.int("$CONTROL_PAR_POS_Y").is_some_and(|y| y != grid_y),
                    |f| f != 0,
                );
                if !moved_x && !moved_y {
                    w.placement = ui::Placement::Grid { column, row };
                }
            }
            _ if !explicit_px_x && !explicit_px_y => w.hidden = true,
            _ => {}
        }
    }
    w.hide = ui::Parts {
        background: hide & HIDE_PART_BG != 0,
        value: hide & HIDE_PART_VALUE != 0,
        title: hide & HIDE_PART_TITLE != 0,
        // `unit` carries `HIDE_PART_MOD_LIGHT` (8) for knobs/controls, and
        // post-init `HIDE_PART_CURSOR` (32) for `ui_xy` (init-time `HIDE_PART_CURSOR`
        // leaves XY cursors drawn per Kontakt oracle `probe/xy3.ksp`).
        unit: match kind {
            ControlKind::Xy => post_init && (hide & HIDE_PART_CURSOR != 0),
            _ => hide & HIDE_PART_MOD_LIGHT != 0,
        },
    };
    w.text_y = p.int("$CONTROL_PAR_TEXTPOS_Y");
    w.text_shift_on_press = p.int("$CONTROL_PAR_DISABLE_TEXT_SHIFTING") != Some(1);
    // A switch fires on mouse down, a button on mouse up (KSP manual, ui_switch).
    w.activate_on_press = matches!(kind, ControlKind::Switch);
    w.value_y = p.int("$CONTROL_PAR_VALUEPOS_Y");
    w.value_text = p.text("$CONTROL_PAR_LABEL").map(Into::into);
    // Kontakt 8's drags, measured in 150 % screen pixels and held in page
    // points (the constants above): a knob sweeps in 350 px up, ignoring
    // MOUSE_BEHAVIOUR; a slider in 172 px, or 2000 / |MOUSE_BEHAVIOUR| lengths of its
    // picture along the sign's axis; a value edit in 250 points (100 %), up. Each runs
    // its callback again on release.
    // ponytail: 172 measured on the stock skin only; a picture may scale it.
    // An explicit 0 behaves like unset and keeps the stock slider sweep
    // (`a_zero_mouse_behaviour_tall_slider_is_a_vertical_slider_with_default_drag`).
    let sweep = match kind {
        ControlKind::Knob => Some(ui::Sweep::Points(KNOB_SWEEP)),
        ControlKind::Slider => Some(match behaviour {
            None | Some(0) => ui::Sweep::Points(SLIDER_SWEEP),
            Some(m) => ui::Sweep::Lengths(BEHAVIOUR_PER_LENGTH / f64::from(m.unsigned_abs())),
        }),
        ControlKind::ValueEdit => Some(ui::Sweep::Points(VALUE_EDIT_SWEEP)),
        _ => None,
    };
    w.drag = sweep.map(|sweep| ui::Drag {
        axis: if vertical || kind != ControlKind::Slider {
            ui::Orientation::Vertical
        } else {
            ui::Orientation::Horizontal
        },
        sweep,
    });
    w.reports_release = true;
    for (par, slot) in COLORS {
        if let Some(c) = p.int(par) {
            *slot(&mut w.colors) = Some(color(c));
        }
    }
    w.binding = match kind {
        ControlKind::Label | ControlKind::Panel | ControlKind::LevelMeter => ui::Binding::None,
        _ => ui::Binding::Variable {
            script: slot,
            name: name.into(),
        },
    };
    // Kontakt captions a control with its variable name until TEXT is set.
    w.text = p.text("$CONTROL_PAR_TEXT").map_or_else(
        || match kind {
            ControlKind::Knob
            | ControlKind::Slider
            | ControlKind::Button
            | ControlKind::Switch
            | ControlKind::ValueEdit => name.get(1..).unwrap_or_default().into(),
            _ => String::new(),
        },
        Into::into,
    );
    // Kontakt's label tabs advance without drawing a missing-glyph box: one
    // space in the 9 px pixel font's family, about two in the others (the
    // reference 8.13, tools/ksp-ui tables page: 3 px in font 0, 5 px in 13).
    if kind == ControlKind::Label && w.text.contains('\t') {
        let pixel = matches!(
            p.int("$CONTROL_PAR_FONT_TYPE"),
            None | Some(0 | 2 | 3 | 4 | 6 | 8 | 9 | 10 | 11 | 15 | 26)
        );
        w.text = w.text.replace('\t', if pixel { " " } else { "  " });
    }
    // A text edit shows its variable once the script or the user wrote it.
    if let Cells::Text { base, .. } = cells
        && let Some(text) = engine
            .script_text_in(slot, base as usize)
            .filter(|t| !t.is_empty())
    {
        w.text = text.into();
    }
    // A file selector shows the file `FILEPATH` names, or the last picked.
    if kind == ControlKind::FileSelector {
        w.text = p.text("$CONTROL_PAR_FILEPATH").unwrap_or_default().into();
    }
    w.tooltip = p.text("$CONTROL_PAR_HELP").unwrap_or_default().into();
    w.automation = ui::Automation {
        name: p.text("$CONTROL_PAR_AUTOMATION_NAME").map(Into::into),
        short_name: p.text("$CONTROL_PAR_SHORT_NAME").map(Into::into),
        allowed: kind != ControlKind::Button && p.int("$CONTROL_PAR_ALLOW_AUTOMATION") != Some(0),
        id: p
            .int("$CONTROL_PAR_AUTOMATION_ID")
            .and_then(|n| u32::try_from(n).ok()),
    };
    let font = p.int("$CONTROL_PAR_FONT_TYPE").filter(|&f| f >= 0);
    let font_name = p.text("$CONTROL_PAR_FONT_TYPE").filter(|s| !s.is_empty());
    // Kontakt sets a label's, a menu's, a button's and a switch's words from
    // the left unless TEXT_ALIGNMENT says otherwise (the reference 8.13,
    // tools/ksp-ui widgets and fields pages), and centres the rest.
    let align = p.int("$CONTROL_PAR_TEXT_ALIGNMENT");
    let set = align.is_some();
    // A text edit too, in font 0's glyphs but #181818 ink when unset
    // (Kontakt 8 oracle, probe/wave.ksp).
    let left = matches!(
        kind,
        ControlKind::Label
            | ControlKind::TextEdit
            | ControlKind::Menu
            | ControlKind::Button
            | ControlKind::Switch
    );
    let align = align.unwrap_or(i32::from(!left));
    if font.is_some() || font_name.is_some() || set || kind == ControlKind::TextEdit {
        let bitmap = font
            .and_then(|f| engine.font(slot, f))
            .or_else(|| font.is_none().then_some(font_name).flatten())
            .or_else(|| font.is_none().then(|| engine.font(slot, 0)).flatten());
        let style = bld.style(font.unwrap_or(0), align, bitmap);
        w.style = Some(match (kind, font, font_name) {
            (ControlKind::TextEdit, None, None) => {
                let mut ink = bld.ui.styles.get(style.0).cloned();
                if let Some(s) = ink.as_mut() {
                    s.color = ui::Rgba::rgb(0x18_1818);
                }
                ink.map_or(style, |s| {
                    let styles = &mut bld.ui.styles;
                    let at = styles.iter().position(|t| *t == s).unwrap_or_else(|| {
                        styles.push(s);
                        styles.len() - 1
                    });
                    ui::StyleRef(at)
                })
            }
            _ => style,
        });
    }
    for (style, par) in w.state_styles.iter_mut().zip(STATE_FONTS) {
        *style = if let Some(f) = p.int(par).filter(|&f| f >= 0) {
            Some(bld.style(f, align, engine.font(slot, f)))
        } else {
            p.text(par)
                .filter(|s| !s.is_empty())
                .map(|name| bld.style(0, align, Some(name)))
        };
    }
    if let Some(asset) = p.text("$CONTROL_PAR_PICTURE").and_then(|n| bld.asset(n)) {
        let role = match kind {
            ControlKind::Knob
            | ControlKind::Slider
            | ControlKind::Button
            | ControlKind::Switch
            | ControlKind::Menu
            | ControlKind::ValueEdit
            | ControlKind::LevelMeter => ui::Role::Strip,
            _ => ui::Role::Background,
        };
        let mut image = ui::ImageUse::new(asset, role);
        // A button or switch picture, of any frame count, sits one pixel
        // right and down inside its face (probed in Kontakt 8 at 100 % and 150 %)
        // and uses Kontakt's 6-state interactive strip layout; pictured menus also
        // use Kontakt's 6-state strip layout (without the button/switch inset).
        if matches!(kind, ControlKind::Button | ControlKind::Switch) {
            image.inset = [1.0, 1.0];
            image.strip_mode = ui::StripMode::SixStateKontakt;
        } else if kind == ControlKind::Menu {
            image.strip_mode = ui::StripMode::SixStateKontakt;
        }
        // KSP: PICTURE_STATE picks the frame of a label, table, value edit,
        // XY pad, or menu (when explicitly set). Any other control's value picks
        // its frame; read for all, an unset 0 pinned every knob and switch to its
        // first frame.
        let fixed = matches!(
            kind,
            ControlKind::Label
                | ControlKind::Table
                | ControlKind::ValueEdit
                | ControlKind::Xy
                | ControlKind::Menu
        );
        image.frame = p
            .int("$CONTROL_PAR_PICTURE_STATE")
            .filter(|_| fixed)
            .and_then(|f| u32::try_from(f).ok());
        if let Some(f) = image.frame {
            image.strip_mode = ui::StripMode::Fixed(f);
        }
        w.images.push(image);
    }
    // Cursor pictures: an XY pad gets one per cursor (`set_control_par_str_arr`,
    // or a plain `set_control_par_str` for cursor 0); buttons and switches can
    // also carry a hover/cursor picture (`$CONTROL_PAR_CURSOR_PICTURE`).
    match w.kind {
        ui::Kind::Xy { cursors, .. } => {
            for i in 0..cursors {
                let own = p.entry("$CONTROL_PAR_CURSOR_PICTURE", i as i32);
                let name = own.or_else(|| p.text("$CONTROL_PAR_CURSOR_PICTURE").filter(|_| i == 0));
                if let Some(asset) = name.and_then(|n| bld.asset(n)) {
                    let mut cursor = ui::ImageUse::new(asset, ui::Role::Handle);
                    cursor.part = i;
                    w.images.push(cursor);
                }
            }
        }
        ui::Kind::Button { .. } | ui::Kind::Switch => {
            if let Some(asset) = p
                .text("$CONTROL_PAR_CURSOR_PICTURE")
                .and_then(|n| bld.asset(n))
            {
                w.images.push(ui::ImageUse::new(asset, ui::Role::Handle));
            }
        }
        _ => {}
    }
    w
}
