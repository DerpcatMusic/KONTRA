//! A compiled KSP script as the engine's [`ScriptPlan`].

use kontra_engine::{Callbacks, Controls, EnginePars, Executable, ScriptPlan, ir};
#[cfg(feature = "compat")]
use kontra_engine::{EnginePar, LookPars, ParLaw, ParRead, ParWrite, Text};
#[cfg(feature = "compat")]
use kontra_face::LOOK;
#[cfg(feature = "compat")]
use kontra_ksp::ControlKind;
#[cfg(feature = "compat")]
use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, SYMBOL_BASE, Script};

/// The log kinds `disable_logging` takes (KONTRA shows no script log); the
/// control parameters the engine only carries are [`crate::ui::mapped`].
#[cfg(feature = "compat")]
const CARRIED: [&str; 3] = ["$NI_LOG_MESSAGE", "$NI_LOG_WARNING", "$NI_LOG_WATCHING"];

/// Whether the engine or the UI tree understands catalog name `name`
/// (every other one is an opaque symbol nothing acts on), for coverage
/// reports.
#[cfg(feature = "compat")]
#[must_use]
pub fn understood(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper == CONTROL_VALUE
        || engine_par(&kontra_format_kontakt::engine_pars(), name).is_some()
        || crate::ui::mapped(&upper)
        || LOOK.contains(&upper.as_str())
        || CARRIED.contains(&upper.as_str())
}

/// What `name` drives, and its text law: a knob row is
/// [`EnginePar::Knob`] by its place among the table's knob rows.
#[cfg(feature = "compat")]
fn engine_par<'a>(
    pars: &'a [ir::ScriptPar],
    name: &str,
) -> Option<(EnginePar, Option<&'a ir::Readout>)> {
    let mut knobs = 0u16;
    for p in pars {
        let par = match &p.drives {
            ir::Drives::Engine(par) => *par,
            ir::Drives::Knob(..) => {
                knobs = knobs.checked_add(1)?;
                EnginePar::Knob(knobs - 1)
            }
        };
        if p.name.eq_ignore_ascii_case(name) {
            return Some((par, p.readout.as_ref()));
        }
    }
    kontra_format_kontakt::held(name).then(|| (EnginePar::Held(ir::held_key(name)), None))
}

#[cfg(feature = "compat")]
const CONTROL_VALUE: &str = "$CONTROL_PAR_VALUE";

/// Callbacks a script may have running or waiting at once.
const COROUTINES: usize = 256;

/// The script's arrays, by first cell, for the array files it names.
#[cfg(feature = "compat")]
fn arrays(script: &Script) -> Vec<(u32, bool, Box<str>)> {
    let array = |v: &kontra_ksp::Variable| match v.cells {
        Cells::Int { base, .. } | Cells::Real { base, .. } => Some((base, false)),
        Cells::Text { base, .. } => Some((base, true)),
        _ => None,
    };
    (script.variables.iter())
        .filter(|v| v.name.starts_with(['%', '?', '!']))
        .filter_map(|v| array(v).map(|(base, text)| (base, text, v.name.clone())))
        .collect()
}

/// The engine's view of `script` with `saved` persistent values restored and
/// the library `data` files it loads. UI metadata stays with the caller.
#[must_use]
#[cfg(feature = "compat")]
pub fn plan(script: &Script, saved: &[String], data: &[(String, Vec<u8>)]) -> ScriptPlan {
    let entry = |kind| script.callback(kind, None);
    let restore = script.restore(saved);
    let pars = kontra_format_kontakt::engine_pars();
    let found: Vec<_> = script
        .symbols
        .iter()
        .map(|n| engine_par(&pars, n))
        .collect();
    ScriptPlan {
        executable: Executable::bytecode(script.program.clone()),
        callbacks: Callbacks {
            init: entry(CallbackKind::Init),
            note: entry(CallbackKind::Note),
            release: entry(CallbackKind::Release),
            controller: entry(CallbackKind::Controller),
            rpn: entry(CallbackKind::Rpn),
            nrpn: entry(CallbackKind::Nrpn),
            poly_at: entry(CallbackKind::PolyAt),
            note_controller: entry(CallbackKind::NoteController),
            midi_in: entry(CallbackKind::MidiIn),
            persistence_changed: entry(CallbackKind::PersistenceChanged),
            listener: entry(CallbackKind::Listener),
            pgs_changed: entry(CallbackKind::PgsChanged),
            ui_controls: entry(CallbackKind::UiControls),
            ui_update: entry(CallbackKind::UiUpdate),
            async_complete: entry(CallbackKind::AsyncComplete),
            ui_control: (0u32..)
                .zip(&script.controls)
                .map(|(n, c)| {
                    let id = FIRST_UI_ID + c.variable as i32;
                    (id, script.callback(CallbackKind::UiControl, Some(n)))
                })
                .collect(),
            widget: None,
        },
        coroutines: COROUTINES,
        files: None,
        arrays: arrays(script),
        hears_own_releases: true,
        held_release_ends_children: true,
        links: Vec::new(),
        controls: controls(script),
        module_pars: EnginePars {
            first: SYMBOL_BASE,
            by_id: found.iter().map(|f| f.map(|(par, _)| par)).collect(),
            readouts: found
                .iter()
                .map(|f| f.and_then(|(_, r)| r.cloned()))
                .collect(),
            owners: (script.symbols.iter())
                .map(|n| kontra_format_kontakt::owner(n).and_then(kontra_ksp::constant))
                .collect(),
            accepts: (script.symbols.iter())
                .map(|n| kontra_format_kontakt::accepts(n))
                .collect(),
        },
        view: crate::perf_view::find(data).map(|(name, _)| name.into()),
        reverb_laws: kontra_format_kontakt::reverb_laws(),
        reverb_networks: kontra_format_kontakt::reverb_networks().into(),
        lfo_units: kontra_format_kontakt::lfo_units(),
        warp_modes: (kontra_format_kontakt::warp_modes().into_iter())
            .map(|m| {
                m.map(|(shape, shaper)| {
                    let w = kontra_prepare::warp(ir::Warp {
                        shape,
                        shaper,
                        amount: 0.0,
                    });
                    (w.shape, w.shaper)
                })
            })
            .collect(),
        mod_kinds: (kontra_format_kontakt::mod_kinds().into_iter())
            .map(|k| k.map(kontra_prepare::mod_kind))
            .collect(),
        knobs: pars
            .iter()
            .filter_map(|p| match &p.drives {
                ir::Drives::Knob(target, law) => Some((*target, law.clone())),
                ir::Drives::Engine(_) => None,
            })
            .collect(),
        data: data
            .iter()
            .filter_map(|(name, bytes)| data_array(script, name, bytes))
            .collect(),
        source_folder: None,
        library_folder: None,
        rc_folder: None,
        factory_folder: None,
        text_data: data
            .iter()
            .filter_map(|(name, bytes)| text_data_array(script, name, bytes))
            .collect(),
        restore: restore.ints,
        restore_texts: restore
            .texts
            .iter()
            .map(|(cell, text)| (*cell, Text::from_str_cut(text).0))
            .collect(),
        midi_channel: None,
    }
}

/// The folder of a source file, prepared for script access.
#[cfg(feature = "compat")]
pub(crate) fn source_folder(path: Option<&std::path::Path>) -> Option<Text> {
    let path = std::path::absolute(path?).ok()?;
    folder(path.parent())
}

/// A folder with a trailing slash, when it fits a text cell.
#[cfg(feature = "compat")]
pub(crate) fn folder(path: Option<&std::path::Path>) -> Option<Text> {
    let path = std::path::absolute(path?).ok()?;
    let folder = path.to_str()?;
    let folder = if std::path::MAIN_SEPARATOR == '\\' {
        folder.replace('\\', "/")
    } else {
        folder.to_owned()
    };
    let path = if folder.ends_with('/') {
        folder
    } else {
        format!("{folder}/")
    };
    let (text, cut) = Text::from_str_cut(&path);
    (!cut).then_some(text)
}

/// The control a saved MIDI link names: the `n`th knob, slider or switch
/// the script declares, if it declares that many.
#[cfg(feature = "compat")]
mod ksp_support {
    use super::*;

    pub fn linked<'a>(
        script: &'a Script,
        l: &kontra_engine::ir::CcLink,
    ) -> Option<&'a kontra_ksp::Control> {
        use kontra_engine::ir::Linked;
        let (kind, n) = match l.control {
            Linked::Knob(n) => (ControlKind::Knob, n),
            Linked::Slider(n) => (ControlKind::Slider, n),
            Linked::Switch(n) => (ControlKind::Switch, n),
        };
        script
            .controls
            .iter()
            .filter(|c| c.kind == kind)
            .nth(usize::from(n))
    }

    /// `links` as the engine applies them: each on its control's UI id and
    /// declared range (a switch's is 0..=1); a link to a control the script
    /// lacks is dropped.
    #[must_use]
    pub fn links(
        script: &Script,
        links: &[kontra_engine::ir::CcLink],
    ) -> Vec<kontra_engine::CcLink> {
        links
            .iter()
            .filter_map(|l| {
                let c = linked(script, l)?;
                let kind = c.kind;
                let (lo, hi) = match (kind, c.params.as_slice()) {
                    (ControlKind::Switch, _) => (0, 1),
                    (_, [lo, hi, ..]) => (i64::from(*lo), i64::from(*hi)),
                    _ => return None,
                };
                Some(kontra_engine::CcLink {
                    cc: l.cc,
                    id: FIRST_UI_ID + i32::try_from(c.variable).ok()?,
                    lo,
                    hi,
                    from: l.from,
                    to: l.to,
                })
            })
            .collect()
    }

    /// A data file (`.nka`: a name line, then one value per line) as the cells of
    /// the number array it names. A short file fills a prefix; extra lines are
    /// ignored, as in Kontakt.
    pub(super) fn data_array(script: &Script, name: &str, bytes: &[u8]) -> Option<(u32, Vec<i64>)> {
        let var = script.variables.iter().find(|v| {
            v.name
                .get(1..)
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })?;
        let (base, len, real) = match var.cells {
            Cells::Int { base, len } => (base, len, false),
            Cells::Real { base, len } => (base, len, true),
            _ => return None,
        };
        let text = String::from_utf8_lossy(bytes);
        let values = text
            .lines()
            .skip(1)
            .take(len as usize)
            .map_while(|line| {
                let line = line.trim();
                if real {
                    line.parse::<f64>().ok().map(|v| v.to_bits() as i64)
                } else {
                    line.parse::<i32>().ok().map(i64::from)
                }
            })
            .collect();
        Some((base, values))
    }

    /// A resource NKA's string values, prepared before script execution.
    pub(super) fn text_data_array(
        script: &Script,
        name: &str,
        bytes: &[u8],
    ) -> Option<(u32, Vec<Text>)> {
        let var = script.variables.iter().find(|v| {
            v.name
                .get(1..)
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        })?;
        let Cells::Text { base, len } = var.cells else {
            return None;
        };
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.lines();
        if lines.next()?.trim() != &*var.name {
            return None;
        }
        let values = lines
            .take(len as usize)
            .map(|line| Text::from_str_cut(line).0)
            .collect();
        Some((base, values))
    }

    /// Control ids, the value parameter's symbol and, by variable (a UI id
    /// counts every variable), each control's value cell.
    pub(super) fn controls(script: &Script) -> Controls {
        let value_par = symbol(script, CONTROL_VALUE);
        let mut cells = vec![None; script.variables.len()];
        let mut steps = vec![0; script.variables.len()];
        let mut entries = vec![0; script.variables.len()];
        for c in &script.controls {
            // A pad's cursors are x/y pairs of its real array.
            if let (ControlKind::Xy, Some(Cells::Real { len, .. }), Some(e)) = (
                c.kind,
                script.variables.get(c.variable as usize).map(|v| v.cells),
                entries.get_mut(c.variable as usize),
            ) {
                *e = len / 2;
            }
            let (value, len) = match script.variables.get(c.variable as usize).map(|v| v.cells) {
                Some(Cells::Int { base, len }) => (Some(base), len),
                Some(Cells::Real { base, len }) => (Some(base), len),
                _ => (None, 0),
            };
            if let Some(cell) = cells.get_mut(c.variable as usize) {
                *cell = value;
            }
            if let Some(n) = steps.get_mut(c.variable as usize) {
                *n = len;
            }
        }
        let mut by_cell: Vec<(u32, u32)> = (cells.iter().zip(0u32..))
            .filter_map(|(c, n)| Some(((*c)?, n)))
            .collect();
        // The first control on a cell wins, as the scan it replaces found it.
        by_cell.sort_unstable();
        by_cell.dedup_by_key(|&mut (c, _)| c);
        let mut menus: Vec<u32> = (script.controls.iter())
            .filter(|c| c.kind == ControlKind::Menu)
            .map(|c| c.variable)
            .collect();
        menus.sort_unstable();
        let mut kinds = vec![0; script.variables.len()];
        let mut declared_grid = vec![[0; 2]; script.variables.len()];
        for c in &script.controls {
            if let Some(k) = kinds.get_mut(c.variable as usize) {
                *k = c.kind as u8;
            }
            if matches!(
                c.kind,
                ControlKind::Label | ControlKind::Table | ControlKind::Wavetable | ControlKind::Xy
            ) && let (Some(&w), Some(&h), Some(slot)) = (
                c.params.first(),
                c.params.get(1),
                declared_grid.get_mut(c.variable as usize),
            ) && w > 0
                && h > 0
            {
                *slot = [w, h];
            }
        }
        let names = (script.variables.iter().zip(&kinds))
            .map(|(v, &k)| {
                if k == 0 {
                    "".into()
                } else {
                    v.name.get(1..).unwrap_or("").into()
                }
            })
            .collect();
        Controls {
            first: FIRST_UI_ID,
            by_cell,
            menus,
            value_par,
            num_items_par: symbol(script, "$CONTROL_PAR_NUM_ITEMS"),
            selected_item_par: symbol(script, "$CONTROL_PAR_SELECTED_ITEM_IDX"),
            cells,
            steps,
            entries,
            look: look(script),
            key_pars: [
                "$CONTROL_PAR_KEY_SHIFT",
                "$CONTROL_PAR_KEY_ALT",
                "$CONTROL_PAR_KEY_CONTROL",
            ]
            .map(|name| symbol(script, name)),
            kinds,
            declared_grid,
            shape_pars: [
                symbol(script, "$CONTROL_PAR_TYPE"),
                look_par(script, "$CONTROL_PAR_WIDTH"),
                look_par(script, "$CONTROL_PAR_HEIGHT"),
            ],
            laws: laws(script),
            names,
            named: NAMED
                .iter()
                .map(|&(name, kind)| (symbol(script, name), kind.map_or(0, |k| k as u8)))
                .collect(),
        }
    }

    /// Control parameters that read something other than 0 before a script sets
/// them, do not keep every write, or read other than as kept, by control type
/// (`None`: every type; the first row that fits wins), as Kontakt 8.13
/// answers `get_control_par` (oracle,
/// `tools/kontakt-oracle/probes/ksp/control_pars_*.kspp`).
#[rustfmt::skip]
const LAWS: &[(&str, Option<ControlKind>, i32, ParWrite, Read)] = {
    use ControlKind::{Knob, LevelMeter, Slider, Switch, Table, ValueEdit, Waveform, Wavetable, Xy};
    use ParWrite::{AtLeast, Byte, Flag, Keep, Once, Within};
    use Read::{Cell, Inherit, Opaque, Stored, Unset};
    &[
        // Measured on a knob, a switch, a label, a slider and a wavetable.
        ("$CONTROL_PAR_POS_X", None, -1, Keep, Stored),
        ("$CONTROL_PAR_POS_Y", None, -1, Keep, Stored),
        ("$CONTROL_PAR_GRID_X", None, -1, Keep, Cell),
        ("$CONTROL_PAR_GRID_Y", None, -1, Keep, Cell),
        // A knob reads 87 by 18 px and one cell whatever its script sets
        // (control_pars_4, a knob without a picture); a label or a button
        // takes both. Kept as set: how a knob with a picture draws a size is
        // not measured.
        ("$CONTROL_PAR_WIDTH", Some(Knob), 0, Keep, Unset),
        ("$CONTROL_PAR_HEIGHT", Some(Knob), 0, Keep, Unset),
        ("$CONTROL_PAR_GRID_WIDTH", Some(Knob), 1, Keep, Unset),
        ("$CONTROL_PAR_GRID_HEIGHT", Some(Knob), 1, Keep, Unset),
        ("$CONTROL_PAR_GRID_WIDTH", None, 1, Keep, Stored),
        ("$CONTROL_PAR_GRID_HEIGHT", None, 1, Keep, Stored),
        ("$CONTROL_PAR_ALLOW_AUTOMATION", Some(Knob), 1, Flag, Stored),
        ("$CONTROL_PAR_ALLOW_AUTOMATION", Some(Slider), 1, Flag, Stored),
        ("$CONTROL_PAR_ALLOW_AUTOMATION", Some(Switch), 1, Flag, Stored),
        ("$CONTROL_PAR_ALLOW_AUTOMATION", None, 0, Flag, Stored),
        // Kept, but these getters read what they read unset (control_pars_12, _13).
        ("$CONTROL_PAR_AUTOMATION_ID", Some(Xy), 0, Keep, Unset),
        ("$CONTROL_PAR_WAVETABLE_END_ALPHA", Some(Xy), 0, Keep, Unset),
        ("$CONTROL_PAR_RECEIVE_DRAG_EVENTS", Some(Slider), 0, Keep, Unset),
        ("$CONTROL_PAR_MOUSE_BEHAVIOUR", Some(Table), 0, Keep, Unset),
        ("$CONTROL_PAR_ZERO_LINE_COLOR", Some(ValueEdit), 0, Keep, Unset),
        ("$CONTROL_PAR_VALUEPOS_Y", Some(Waveform), 0, Keep, Unset),
        ("$CONTROL_PAR_PICTURE_STATE", Some(Slider), 0, Keep, Unset),
        ("$CONTROL_PAR_AUTOMATION_ID", None, 0, Within(0, 2047), Stored),
        // control_pars_14: a table's colours read white until set, a value
        // edit shows its arrows, a switch's value is on or off.
        ("$CONTROL_PAR_ZERO_LINE_COLOR", Some(Table), -1, Keep, Stored),
        ("$CONTROL_PAR_BAR_COLOR", Some(Table), -1, Keep, Stored),
        ("$CONTROL_PAR_SHOW_ARROWS", Some(ValueEdit), 1, Keep, Stored),
        ("$CONTROL_PAR_VALUE", Some(Switch), 0, Flag, Stored),
        // A knob, slider or value edit keeps its declared range; a later write
        // leaves it, and the default reads the minimum until set (control_pars_12).
        ("$CONTROL_PAR_MIN_VALUE", None, 0, Once, Stored),
        ("$CONTROL_PAR_MAX_VALUE", None, 0, Once, Stored),
        (
            "$CONTROL_PAR_DEFAULT_VALUE",
            None,
            0,
            Keep,
            Inherit("$CONTROL_PAR_DEFAULT_VALUE", "$CONTROL_PAR_MIN_VALUE", false),
        ),
        ("$CONTROL_PAR_DISABLE_TEXT_SHIFTING", None, 0, Flag, Stored),
        ("$CONTROL_PAR_CUSTOM_ID", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_UNIT", None, 0, Within(0, 6), Stored),
        ("$CONTROL_PAR_VALUEPOS_Y", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_FONT_TYPE", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_FONT_TYPE_ON", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_FONT_TYPE_OFF_PRESSED", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_FONT_TYPE_ON_PRESSED", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_FONT_TYPE_OFF_HOVER", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_FONT_TYPE_ON_HOVER", None, 0, AtLeast(0), Stored),
        ("$CONTROL_PAR_RANGE_MAX", Some(LevelMeter), 1_000_000, Keep, Stored),
        ("$CONTROL_PAR_PEAK_COLOR", Some(LevelMeter), -1, Keep, Stored),
        ("$CONTROL_PAR_ON_COLOR", Some(LevelMeter), -1, Keep, Stored),
        ("$CONTROL_PAR_OFF_COLOR", Some(LevelMeter), -9_934_744, Keep, Stored),
        ("$CONTROL_PAR_OVERLOAD_COLOR", Some(LevelMeter), -65_536, Keep, Stored),
        ("$CONTROL_PAR_BG_COLOR", Some(LevelMeter), -10_592_674, Keep, Stored),
        ("$CONTROL_PAR_BG_ALPHA", Some(Waveform), 255, Byte, Stored),
        ("$CONTROL_PAR_BG_COLOR", Some(Waveform), -14_935_012, Keep, Stored),
        ("$CONTROL_PAR_WAVE_COLOR", Some(Waveform), 0xff_ffff, Keep, Stored),
        ("$CONTROL_PAR_WAVE_CURSOR_COLOR", Some(Waveform), 0xff_ffff, Keep, Stored),
        ("$CONTROL_PAR_SLICEMARKERS_COLOR", Some(Waveform), 0xff_ffff, Keep, Stored),
        // A wavetable's getters read crossed (control_pars_3: each set to its
        // own value, then all read); what is kept, and drawn, is as set.
        ("$CONTROL_PAR_WT_ZONE", Some(Wavetable), -1, Keep, Stored),
        ("$CONTROL_PAR_WT_VIS_MODE", Some(Wavetable), 1, Keep, Stored),
        ("$CONTROL_PAR_BG_ALPHA", Some(Wavetable), 255, Byte, Stored),
        ("$CONTROL_PAR_BG_COLOR", Some(Wavetable), -14_935_012, Keep, Opaque),
        ("$CONTROL_PAR_WAVE_COLOR", Some(Wavetable), 0, Keep, Unset),
        ("$CONTROL_PAR_WAVE_ALPHA", Some(Wavetable), 0, Keep, Unset),
        ("$CONTROL_PAR_WAVETABLE_COLOR", Some(Wavetable), -1, Keep, Opaque),
        ("$CONTROL_PAR_WAVETABLE_ALPHA", Some(Wavetable), 80, Byte, Stored),
        (
            "$CONTROL_PAR_WAVE_END_COLOR",
            Some(Wavetable),
            -1,
            Keep,
            Inherit("$CONTROL_PAR_WAVETABLE_END_COLOR", "$CONTROL_PAR_WAVETABLE_COLOR", true, )),
        (
            "$CONTROL_PAR_WAVE_END_ALPHA",
            Some(Wavetable),
            80,
            Keep,
            Inherit("$CONTROL_PAR_WAVETABLE_END_ALPHA", "$CONTROL_PAR_WAVETABLE_ALPHA", false, )),
        ("$CONTROL_PAR_WAVETABLE_END_COLOR", Some(Wavetable), 0, Keep, Unset),
        ("$CONTROL_PAR_WAVETABLE_END_ALPHA", Some(Wavetable), 0, Keep, Unset),
        ("$CONTROL_PAR_MOUSE_BEHAVIOUR_X", Some(Xy), 1000, Keep, Stored),
        ("$CONTROL_PAR_MOUSE_BEHAVIOUR_Y", Some(Xy), 1000, Keep, Stored),
        // A label keeps any value; a knob ignores both (control_pars_8).
        ("$CONTROL_PAR_DND_BEHAVIOUR", Some(Knob), 0, Keep, Unset),
        ("$CONTROL_PAR_MIDI_EXPORT_AREA_IDX", Some(Knob), 0, Keep, Unset),
        ("$CONTROL_PAR_NONE", None, 0, Keep, Unset),
    ]
};

    /// Text parameters that read the control's declared name until set, by
    /// control type (`None`: every type), as Kontakt 8.13 answers
    /// `get_control_par_str` (control_pars_7); a text edit's text reads empty.
    const NAMED: &[(&str, Option<ControlKind>)] = {
        use ControlKind::{Button, Knob, Label, Switch, ValueEdit};
        &[
            ("$CONTROL_PAR_IDENTIFIER", None),
            ("$CONTROL_PAR_TEXT", Some(Knob)),
            ("$CONTROL_PAR_TEXT", Some(Button)),
            ("$CONTROL_PAR_TEXT", Some(Switch)),
            ("$CONTROL_PAR_TEXT", Some(Label)),
            ("$CONTROL_PAR_TEXT", Some(ValueEdit)),
            ("$CONTROL_PAR_AUTOMATION_NAME", Some(Knob)),
        ]
    };

    /// [`LAWS`] keyed by the ids `script` uses. A name neither the script nor
    /// the look uses takes an id of its own past both, which no call can pass.
    fn laws(script: &Script) -> Vec<ParLaw> {
        let names: Vec<&str> = LAWS.iter().map(|l| l.0).collect();
        let id = |name: &str| match symbol(script, name) {
            i32::MIN if !LOOK.contains(&name) => {
                let k = names.iter().position(|n| *n == name).unwrap_or(0);
                SYMBOL_BASE + (script.symbols.len() + LOOK.len() + 1 + k) as i32
            }
            _ => look_par(script, name),
        };
        (LAWS.iter())
            .map(|&(name, kind, unset, write, read)| ParLaw {
                par: id(name),
                kind: kind.map_or(0, |k| k as u8),
                unset,
                write,
                read: match read {
                    Read::Stored => ParRead::Stored,
                    Read::Unset => ParRead::Unset,
                    Read::Opaque => ParRead::Opaque,
                    Read::Cell => ParRead::Cell,
                    Read::Inherit(from, or, opaque) => ParRead::Inherit {
                        from: id(from),
                        or: id(or),
                        opaque,
                    },
                },
            })
            .collect()
    }

    /// [`ParRead`] by parameter name.
    #[derive(Clone, Copy)]
    enum Read {
        Stored,
        Unset,
        Opaque,
        Cell,
        Inherit(&'static str, &'static str, bool),
    }

    /// The id the look parameter `name` is stored under.
    pub(crate) fn look_par(script: &Script, name: &str) -> i32 {
        match symbol(script, name) {
            i32::MIN => {
                let k = LOOK.iter().position(|l| *l == name).unwrap_or_else(|| {
                    debug_assert!(false, "LookPars entry missing from LOOK table: {name}");
                    LOOK.len()
                });
                SYMBOL_BASE + (script.symbols.len() + k) as i32
            }
            id => id,
        }
    }

    fn look(script: &Script) -> LookPars {
        let par = |name| look_par(script, name);
        let id = |name| kontra_ksp::constant(name).unwrap_or(i32::MIN);
        LookPars {
            text: par("$CONTROL_PAR_TEXT"),
            label: par("$CONTROL_PAR_LABEL"),
            help: par("$CONTROL_PAR_HELP"),
            unit: par("$CONTROL_PAR_UNIT"),
            default: par("$CONTROL_PAR_DEFAULT_VALUE"),
            pos_x: par("$CONTROL_PAR_POS_X"),
            pos_y: par("$CONTROL_PAR_POS_Y"),
            pos_x_px: par("pos_x_px"),
            pos_y_px: par("pos_y_px"),
            hide: par("$CONTROL_PAR_HIDE"),
            grid_x: par("$CONTROL_PAR_GRID_X"),
            grid_y: par("$CONTROL_PAR_GRID_Y"),
            grid_width: par("$CONTROL_PAR_GRID_WIDTH"),
            grid_height: par("$CONTROL_PAR_GRID_HEIGHT"),
            steps_shown: par("table_steps_shown"),
            meter: par("level_meter"),
            meter_group: par("level_meter_group"),
            meter_generic: par("level_meter_generic"),
            picture: par("$CONTROL_PAR_PICTURE"),
            picture_state: par("$CONTROL_PAR_PICTURE_STATE"),
            textline: symbol(script, "$CONTROL_PAR_TEXTLINE"),
            wf_zone: par("$CONTROL_PAR_WT_ZONE"),
            wf_flags: par("wf_flags"),
            wf_cursor: par("wf_cursor"),
            wf_prop_cursor: par("$UI_WF_PROP_PLAY_CURSOR"),
            wf_prop_flags: par("$UI_WF_PROP_FLAGS"),
            wf_highlight: par("wf_highlight"),
            wf_drag_note: par("wf_drag_note"),
            wf_prop_table: par("$UI_WF_PROP_TABLE_VAL"),
            wf_prop_highlight: par("$UI_WF_PROP_TABLE_IDX_HIGHLIGHT"),
            wf_prop_drag_note: par("$UI_WF_PROP_MIDI_DRAG_START_NOTE"),
            filepath: par("$CONTROL_PAR_FILEPATH"),
            file_type: par("$CONTROL_PAR_FILE_TYPE"),
            basepath: par("$CONTROL_PAR_BASEPATH"),
            wallpaper: id("$INST_WALLPAPER_ID"),
            icon: id("$INST_ICON_ID"),
        }
    }

    /// The value a catalog constant has in `script`; `i32::MIN` (matches nothing)
    /// when the script never names it.
    fn symbol(script: &Script, name: &str) -> i32 {
        // A measured constant is its number in every script; only an opaque name is an id.
        if let Some(value) = kontra_ksp::constant(name) {
            return value;
        }
        script
            .symbols
            .iter()
            .position(|s| s.eq_ignore_ascii_case(name))
            .and_then(|n| i32::try_from(n).ok())
            .map_or(i32::MIN, |n| SYMBOL_BASE + n)
    }
}

#[cfg(feature = "compat")]
use ksp_support::{controls, data_array, text_data_array};
#[cfg(feature = "compat")]
pub use ksp_support::{linked, links};

/// The engine's view of a UVI (Lua) script backed directly by its compiled
/// foreign executable (no dummy bytecode program).
#[must_use]
pub fn lua_plan(compiled: kontra_lua::Compiled) -> ScriptPlan {
    let defined = compiled.callbacks;
    let entry = |on: bool, n: u32| on.then_some(n);
    ScriptPlan {
        executable: Executable::Foreign(std::sync::Arc::new(compiled)),
        callbacks: Callbacks {
            init: entry(defined.init, kontra_lua::Callbacks::INIT),
            note: entry(defined.note, kontra_lua::Callbacks::NOTE),
            release: entry(defined.release, kontra_lua::Callbacks::RELEASE),
            controller: entry(defined.controller, kontra_lua::Callbacks::CONTROLLER),
            rpn: None,
            nrpn: None,
            poly_at: entry(defined.poly_at, kontra_lua::Callbacks::POLY_AT),
            note_controller: None,
            midi_in: entry(defined.midi_in, kontra_lua::Callbacks::MIDI_IN),
            persistence_changed: None,
            listener: entry(defined.transport, kontra_lua::Callbacks::TRANSPORT),
            pgs_changed: None,
            ui_controls: None,
            ui_update: None,
            async_complete: None,
            ui_control: Vec::new(),
            widget: Some(kontra_lua::Callbacks::WIDGET),
        },
        coroutines: COROUTINES,
        controls: Controls::default(),
        module_pars: EnginePars::default(),
        view: None,
        // No reverb parameter ids are bound, so these are never read.
        reverb_laws: ir::ReverbControls::from_fn(|_| kontra_engine::ir::Law::Linear {
            lo: 0.0,
            hi: 1.0,
        }),
        reverb_networks: Vec::new(),
        lfo_units: Vec::new(),
        warp_modes: Vec::new(),
        mod_kinds: Vec::new(),
        knobs: Vec::new(),
        data: Vec::new(),
        text_data: Vec::new(),
        source_folder: None,
        library_folder: None,
        rc_folder: None,
        factory_folder: None,
        restore: Vec::new(),
        restore_texts: Vec::new(),
        files: None,
        arrays: Vec::new(),
        // A UVI script never sees the notes it plays. In UVIWorkstation's
        // built-in Lua `releaseVoice` and a `playNote` duration
        // post a NoteOff with `postEvent`, which only appends to the
        // manager's outgoing events ([ref] → [ref]), and a
        // script without `onRelease` forwards each NoteOff by `postEvent`
        // (`_onRelease`): fed back, every pass-through script would loop. A
        // host note-off still reaches it. (Augmented Orchestra's arpeggiator
        // releases the held key's notes from `onRelease`.)
        hears_own_releases: false,
        // A held-back NoteOff keeps the posted note (`_onRelease` posts it).
        held_release_ends_children: false,
        links: Vec::new(),
        midi_channel: None,
    }
}

#[cfg(test)]
#[cfg(feature = "compat")]
mod folder_tests {
    use std::path::Path;

    #[test]
    fn folder_handles_relative_paths_and_native_separators() {
        let actual = super::source_folder(Some(Path::new("Test.nki"))).unwrap();
        let expected = format!("{}/", std::env::current_dir().unwrap().display());
        assert_eq!(actual.as_str(), expected.replace('\\', "/"));
        #[cfg(unix)]
        assert_eq!(
            super::source_folder(Some(Path::new(r"/library/foo\bar/Test.nki")))
                .unwrap()
                .as_str(),
            r"/library/foo\bar/"
        );
    }

    #[cfg(feature = "compat")]
    #[test]
    fn look_pars_have_distinct_ids_even_when_unreferenced_in_script() {
        let script = kontra_ksp::compile("on init\n  declare ui_label $l(6, 2)\nend on", &[])
            .expect("valid ksp");
        let c = super::controls(&script);
        let l = c.look;
        let ids = [
            l.text,
            l.label,
            l.help,
            l.unit,
            l.default,
            l.pos_x,
            l.pos_y,
            l.pos_x_px,
            l.pos_y_px,
            l.hide,
            l.grid_x,
            l.grid_y,
            l.grid_width,
            l.grid_height,
            l.steps_shown,
            l.meter,
            l.meter_group,
            l.meter_generic,
            l.picture,
            l.picture_state,
            l.wf_zone,
            l.wf_flags,
            l.wf_cursor,
            l.wf_prop_cursor,
            l.wf_prop_flags,
            l.wf_highlight,
            l.wf_drag_note,
            l.wf_prop_table,
            l.wf_prop_highlight,
            l.wf_prop_drag_note,
            l.filepath,
            l.basepath,
            l.file_type,
            c.shape_pars[1],
            c.shape_pars[2],
        ];
        assert!(
            ids.iter().all(|&id| id != i32::MIN),
            "no LookPars or shape_pars width/height id may be i32::MIN"
        );
        let unique: std::collections::HashSet<i32> = ids.iter().copied().collect();
        assert_eq!(
            unique.len(),
            ids.len(),
            "all synthetic LookPars ids must be unique (no LOOK.len() collisions)"
        );
        assert_eq!(c.declared_grid[0], [6, 2]);
    }

    #[test]
    fn script_plan_allows_256_concurrent_coroutines() {
        let compiled = kontra_ksp::compile(
            "on note
                wait(10000)
            end on",
            &[],
        )
        .unwrap();
        let sp = super::plan(&compiled, &[], &[]);
        assert_eq!(sp.coroutines, 256);
    }
}
