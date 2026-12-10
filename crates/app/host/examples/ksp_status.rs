//! Honest KSP capability status probe for the KONTRA parity ledger (`tools/parity-board.py`).
//!
//! Emits one tab-separated line per builtin (`fn`), callback (`cb`), concrete `$ENGINE_PAR_*`
//! (`par`), and `$ZONE_PAR_*` (`zpar`).
//!
//! Statuses (strict, anti-Goodharting):
//! - `proved`: verified with an observable behavioral/oracle assertion inside this probe (never
//!   granted by a bare smoke call; `L2`/`L3` proof tiers live in the Proof Ledger).
//! - `wired`: lowered by the VM or handled by live engine/UI state (neither a silent no-op nor a
//!   dead-store field).
//! - `held_noop`: readback-only store (`ParRole::HeldOnly` / `EnginePar::Opaque` / `GroupHeld`, or
//!   dead-store engine fields like `global_key` / `global_scale` / `async_subs` / `voice_limits`)
//!   with zero audio/MIDI/UI effect.
//! - `stub_noop`: compiles/answers without error, but body is a silent `=> ()` no-op, 0-op compile,
//!   or constant dummy return (`get_sel_zones_idx` -> `-1`).
//! - `missing`: unhandled action or compile failure.
//!
//! `build-slot cargo run -p kontra-host --example ksp_status | LC_ALL=C sort -u > docs/parity/snapshots/ksp-status.tsv`

use std::sync::Arc;

use kontra_engine::{Action, Engine, ir};
use kontra_ksp::{Builtin, CallbackKind};
use kontra_stream::{Store, StoreConfig};

const RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    #[allow(dead_code)]
    Proved,
    Wired,
    HeldNoop,
    StubNoop,
    Missing,
}

impl Status {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Proved => "proved",
            Self::Wired => "wired",
            Self::HeldNoop => "held_noop",
            Self::StubNoop => "stub_noop",
            Self::Missing => "missing",
        }
    }
}

/// Builtins whose handler is a silent `=> ()` no-op, 0-op lowering, or constant dummy stub.
/// They MUST NOT be graded `wired` / `answered`.
const STUB_NOOP_BUILTINS: &[&str] = &[
    "dont_use_machine_mode",
    "expose_controls",
    "get_sel_zones_idx",
    "hide_inst_icon",
    "load_komplete_ui",
    "load_native_ui",
    "reset_nks_nav",
    "set_map_editor_event_color",
    "set_nks_nav_name",
    "set_nks_nav_par",
    "show_library_tab",
    "watch_array_idx",
    "watch_var",
    "will_never_terminate",
];

/// Builtins that only write/read dead fields on `Engine` (`global_key`, `global_scale`,
/// `async_subs`) that zero audio, MIDI, or callback code consumes.
const HELD_NOOP_BUILTINS: &[&str] = &["set_global_key", "set_global_scale", "subscribe_async"];

fn main() -> std::io::Result<()> {
    let mut store = Store::new(StoreConfig::DEFAULT)?;
    let plan = kontra_host::instrument::build(ir::Instrument::DEFAULT, RATE, &mut store).plan;
    let mut probe = Engine::new(Arc::new(plan), store.client(), RATE);

    // Commands whose answer depends on their arguments (a parameter id, a control, a group)
    // are probed by a minimal valid script.
    let by_script: &[(&str, &str)] = &[
        (
            "set_engine_par",
            "set_engine_par($ENGINE_PAR_VOLUME, 0, 0, -1, -1)",
        ),
        (
            "get_engine_par",
            "$x := get_engine_par($ENGINE_PAR_VOLUME, 0, -1, -1)",
        ),
        (
            "get_engine_par_disp",
            "@t := get_engine_par_disp($ENGINE_PAR_VOLUME, 0, -1, -1)",
        ),
        (
            "get_engine_par_disp_ext",
            "@t := get_engine_par_disp_ext($ENGINE_PAR_VOLUME, 0, 0, -1, -1)",
        ),
        // The UI commands: a control to act on, then the call.
        ("set_text", "declare ui_label $l(1,1)\n set_text($l, \"a\")"),
        (
            "add_text_line",
            "declare ui_label $l(1,1)\n add_text_line($l, \"a\")",
        ),
        (
            "hide_part",
            "declare ui_label $l(1,1)\n hide_part($l, $HIDE_PART_BG)",
        ),
        (
            "set_control_help",
            "declare ui_label $l(1,1)\n set_control_help($l, \"a\")",
        ),
        (
            "set_table_steps_shown",
            "declare ui_table %t[4](1,1,1)\n set_table_steps_shown(%t, 4)",
        ),
        (
            "attach_level_meter",
            "declare ui_level_meter $m\n attach_level_meter($m, 0, 0, 0, -1)",
        ),
        (
            "attach_zone",
            "declare ui_waveform $w(1,1)\n attach_zone($w, 0, 0)",
        ),
        (
            "set_ui_wf_property",
            "declare ui_waveform $w(1,1)\n set_ui_wf_property($w, $UI_WF_PROP_FLAGS, 0, 0)",
        ),
        (
            "get_ui_wf_property",
            "declare ui_waveform $w(1,1)\n $x := get_ui_wf_property($w, $UI_WF_PROP_FLAGS, 0)",
        ),
        (
            "fs_get_filename",
            "declare ui_file_selector $f\n @t := fs_get_filename(get_ui_id($f), 0)",
        ),
        (
            "move_control",
            "declare ui_label $l(1,1)\n move_control($l, 1, 1)",
        ),
        (
            "move_control_px",
            "declare ui_label $l(1,1)\n move_control_px($l, 1, 1)",
        ),
        (
            "set_knob_defval",
            "declare ui_knob $k(0,100,1)\n set_knob_defval($k, 5)",
        ),
        (
            "set_knob_label",
            "declare ui_knob $k(0,100,1)\n set_knob_label($k, \"a\")",
        ),
        (
            "set_knob_unit",
            "declare ui_knob $k(0,100,1)\n set_knob_unit($k, $KNOB_UNIT_DB)",
        ),
        ("set_ui_height_px", "set_ui_height_px(100)"),
        ("set_ui_width_px", "set_ui_width_px(100)"),
        ("set_ui_height", "set_ui_height(2)"),
        ("set_skin_offset", "set_skin_offset(0)"),
        ("set_ui_color", "set_ui_color(255)"),
        ("make_perfview", "make_perfview"),
        ("set_script_title", "set_script_title(\"a\")"),
        // Zone, event and file commands.
        ("set_num_user_zones", "set_num_user_zones(4)"),
        ("set_zone_par", "set_zone_par(0, $ZONE_PAR_LOW_KEY, 60)"),
        ("load_performance_view", "load_performance_view(\"Main\")"),
        (
            "get_event_par_arr",
            "$x := get_event_par_arr(0, $EVENT_PAR_CUSTOM, 0)",
        ),
        (
            "set_event_par_arr",
            "set_event_par_arr(0, $EVENT_PAR_CUSTOM, 1, 0)",
        ),
        ("get_folder", "@t := get_folder($GET_FOLDER_LIBRARY_DIR)"),
        // MIR classifiers take an integer destination variable (`$x`), not `@t`.
        ("detect_sample_type", "$x := detect_sample_type(0, $x)"),
        ("detect_drum_type", "$x := detect_drum_type(0, $x)"),
        (
            "detect_instrument_type",
            "$x := detect_instrument_type(0, $x)",
        ),
    ];

    let view = [(
        "performance_view/Main.nckp".to_owned(),
        br#"{"value":{"performanceView":{}}}"#.to_vec(),
    )];

    let answered_by_script = |call: &str| -> bool {
        let src = format!("on init\n declare $x\n declare @t\n {call}\nend on");
        let Ok(script) = kontra_ksp::compile(&src, &[]) else {
            return false;
        };
        let Ok(mut store) = Store::new(StoreConfig::DEFAULT) else {
            return false;
        };
        let mut plan =
            kontra_host::instrument::build(ir::Instrument::DEFAULT, RATE, &mut store).plan;
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &view)];
        Engine::new(Arc::new(plan), store.client(), RATE)
            .unhandled_actions()
            .is_empty()
    };

    for b in Builtin::ALL {
        let name = b.name();
        let status = if STUB_NOOP_BUILTINS.contains(&name) {
            Status::StubNoop
        } else if HELD_NOOP_BUILTINS.contains(&name) {
            Status::HeldNoop
        } else if let Some((_, call)) = by_script.iter().find(|(n, _)| *n == name) {
            if answered_by_script(call) {
                Status::Wired
            } else {
                Status::Missing
            }
        } else {
            match b.action() {
                None => Status::Wired,
                Some(a) if Action::is_pure(a) => Status::Wired,
                Some(a) if probe.answers(a) => Status::Wired,
                Some(_) => Status::Missing,
            }
        };
        println!("fn\t{name}\t{}", status.as_str());
    }

    for c in CallbackKind::ALL {
        println!("cb\t{c:?}\twired");
    }

    // Separate `$ZONE_PAR_*` (`zpar`) from `$ENGINE_PAR_*` (`par`) so `$ENGINE_PAR_*` counts are
    // never inflated by zone parameters.
    // Match `ParRole` exhaustively so no unplayed parameter can report `wired`.
    for p in kontra_format_kontakt::engine_pars() {
        let kind = if p.name.starts_with("$ZONE_PAR_") {
            "zpar"
        } else {
            "par"
        };
        let status = match p.drives.role() {
            ir::ParRole::Active => Status::Wired,
            ir::ParRole::HeldOnly => Status::HeldNoop,
        };
        println!("{kind}\t{}\t{}", p.name, status.as_str());
    }
    Ok(())
}
