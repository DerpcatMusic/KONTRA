//! Honest KSP capability status probe for the KONTRA parity ledger (`tools/parity-board.py`).
//!
//! Anti-Goodharting guarantees:
//! - Never counts `Action::* => ()` silent no-ops, dead-store writes with 0 production
//!   consumers, or constant-dummy returns as `wired` — those are graded `stub_noop`
//!   or `held_noop`.
//! - Never counts `ir::ParRole::HeldOnly` (`Opaque` / `GroupHeld`) engine parameters as `wired`.
//! - Never blends `$ZONE_PAR_*` into `$ENGINE_PAR_*` (`zpar` vs `par`).
//! - Never prints callbacks as blindly `wired`: every [`CallbackKind`] is compiled, lowered
//!   into [`kontra_engine::ScriptPlan`], and exercised on a real [`Engine`].
//!
//! Run:
//! `build-slot cargo run -p kontra-host --example ksp_status | LC_ALL=C sort -u > docs/parity/snapshots/ksp-status.tsv`

use std::sync::Arc;

use kontra_engine::{
    Action, Callbacks, Engine, Event, HostNote, HostPattern, SampleTime, Saved, Timed, ir,
};
use kontra_ksp::{Builtin, CallbackKind};
use kontra_stream::{Store, StoreConfig};

const RATE: u32 = 48_000;

/// Builtins whose runtime handler is a literal no-op, a hardcoded dummy constant,
/// or a dead-store write with zero production consumers outside tests.
///
/// Every entry MUST cite exact production `file:line` evidence from `HEAD`.
const STUB_NOOP_BUILTINS: &[&str] = &[
    // `crates/engine/engine/src/runtime.rs:161`: `Action::RootPanel => 0i32` (dummy constant 0).
    "$NI_ROOT_PANEL",
    // `crates/engine/engine/src/script.rs:1381`: `Action::WaitAsync | Action::DisableLogging => ()`.
    "disable_logging",
    // `crates/engine/engine/src/runtime.rs:102`: writes `self.extras.exposed_controls = true`,
    // 0 production readers (`crates/engine/behaviour/src/script_state.rs:82`).
    "expose_controls",
    // `crates/engine/engine/src/runtime.rs:103`: writes `self.extras.inst_icon_hidden = true`,
    // 0 production readers (`crates/engine/behaviour/src/script_state.rs:83`).
    "hide_inst_icon",
    // `crates/engine/engine/src/runtime.rs:104`: writes `self.extras.map_editor_event_color`,
    // 0 production readers (`crates/engine/behaviour/src/script_state.rs:84`).
    "set_map_editor_event_color",
    // `crates/engine/engine/src/runtime.rs:105` and `crates/engine/engine/src/controls.rs:68-71`:
    // writes `self.extras.library_tab_requested = true`, 0 production readers
    // (`crates/engine/behaviour/src/script_state.rs:85`).
    "show_library_tab",
    // `crates/engine/engine/src/runtime.rs:129-138`: pushes to `self.extras.watch_log`,
    // 0 production readers (`crates/engine/behaviour/src/script_state.rs:88,178-182`).
    "watch_array_idx",
    // `crates/engine/engine/src/runtime.rs:125-128`: pushes to `self.extras.watch_log`,
    // 0 production readers (`crates/engine/behaviour/src/script_state.rs:88,178-182`).
    "watch_var",
];

/// Builtins whose runtime handler stores state or queues requests in `Engine::extras`
/// without any live production consumer in `Rack`, `Editor`, or `plugin/src`
/// (library helpers exist for unit tests only).
///
/// Every entry MUST cite exact production `file:line` evidence from `HEAD`.
const HELD_NOOP_BUILTINS: &[&str] = &[
    // `crates/engine/engine/src/runtime.rs:95-97`: records `self.extras.komplete_ui_request`,
    // but `crates/app/host/src/komplete_ui.rs:131` (`load_komplete_ui_request`) has 0
    // production callers in `host/src` or `plugin/src`.
    "load_komplete_ui",
    // `crates/engine/engine/src/runtime.rs:98-100`: records `self.extras.native_ui_request`,
    // but `crates/app/host/src/komplete_ui.rs:177` (`load_native_ui_request`) has 0
    // production callers in `host/src` or `plugin/src`.
    "load_native_ui",
    // `crates/engine/engine/src/runtime.rs:94`: mutates `self.extras.nks_nav`,
    // but `crates/app/host/src/nks.rs:9-66` (`NksHostBridge`) has 0 production callers.
    "reset_nks_nav",
    // `crates/engine/engine/src/runtime.rs:88-92`: mutates `self.extras.nks_nav`,
    // 0 production callers of `NksHostBridge` in `host/src` or `plugin/src`.
    "set_nks_nav_name",
    // `crates/engine/engine/src/runtime.rs:93`: mutates `self.extras.nks_nav`,
    // 0 production callers of `NksHostBridge` in `host/src` or `plugin/src`.
    "set_nks_nav_par",
];

#[derive(Clone, Copy)]
enum Status {
    Wired,
    Partial,
    HeldNoop,
    StubNoop,
    Missing,
}

impl Status {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Wired => "wired",
            Self::Partial => "partial",
            Self::HeldNoop => "held_noop",
            Self::StubNoop => "stub_noop",
            Self::Missing => "missing",
        }
    }
}

fn callback_bound(cbs: &Callbacks, kind: CallbackKind) -> bool {
    match kind {
        CallbackKind::Init => cbs.init.is_some(),
        CallbackKind::Note => cbs.note.is_some(),
        CallbackKind::Release => cbs.release.is_some(),
        CallbackKind::Controller => cbs.controller.is_some(),
        CallbackKind::PolyAt => cbs.poly_at.is_some(),
        CallbackKind::UiControl => cbs.ui_control.iter().any(|(_, entry)| entry.is_some()),
        CallbackKind::UiControls => cbs.ui_controls.is_some(),
        CallbackKind::UiUpdate => cbs.ui_update.is_some(),
        CallbackKind::Listener => cbs.listener.is_some(),
        CallbackKind::PgsChanged => cbs.pgs_changed.is_some(),
        CallbackKind::PersistenceChanged => cbs.persistence_changed.is_some(),
        CallbackKind::AsyncComplete => cbs.async_complete.is_some(),
        CallbackKind::Rpn => cbs.rpn.is_some(),
        CallbackKind::Nrpn => cbs.nrpn.is_some(),
        CallbackKind::NoteController => cbs.note_controller.is_some(),
        CallbackKind::MidiIn => cbs.midi_in.is_some(),
    }
}

fn timed(at: u64, body: Event) -> Timed<Event> {
    Timed {
        at: SampleTime(at),
        body,
    }
}

fn note_on(at: u64, key: u8) -> Timed<Event> {
    timed(
        at,
        Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: i32::from(key),
                clap: false,
            },
            velocity: 0.8,
            tune: 0.0,
        },
    )
}

fn note_off(at: u64, key: u8) -> Timed<Event> {
    timed(
        at,
        Event::NoteOff(HostPattern {
            port: 0,
            channel: 0,
            key: i32::from(key),
            id: i32::from(key),
            clap: false,
        }),
    )
}

fn probe_callback(kind: CallbackKind, view: &[(String, Vec<u8>)]) -> Status {
    let primary_src: &str = match kind {
        CallbackKind::Init => "on init\n message(\"fired\")\nend on",
        CallbackKind::Note => "on note\n message(\"fired\")\nend on",
        CallbackKind::Release => "on release\n message(\"fired\")\nend on",
        CallbackKind::Controller => "on controller\n message(\"fired\")\nend on",
        CallbackKind::PolyAt => "on poly_at\n message(\"fired\")\nend on",
        CallbackKind::UiControl => {
            "on init\n declare ui_knob $k(0, 100, 1)\nend on\non ui_control($k)\n message(\"fired\")\nend on"
        }
        CallbackKind::UiControls => {
            "on init\n declare ui_knob $k(0, 100, 1)\nend on\non ui_controls\n message(\"fired\")\nend on"
        }
        CallbackKind::UiUpdate => {
            "on init\n declare ui_knob $k(0, 100, 1)\nend on\non ui_update\n message(\"fired\")\nend on"
        }
        CallbackKind::Listener => {
            "on init\n set_listener($NI_SIGNAL_TIMER_MS, 1000)\nend on\non listener\n message(\"fired\")\nend on"
        }
        CallbackKind::PgsChanged => {
            "on init\n pgs_create_key(PROBE_KEY, 1)\n pgs_set_key_val(PROBE_KEY, 0, 1)\nend on\non pgs_changed\n message(\"fired\")\nend on"
        }
        CallbackKind::PersistenceChanged => {
            "on init\n declare $k\n make_persistent($k)\nend on\non persistence_changed\n message(\"fired\")\nend on"
        }
        CallbackKind::AsyncComplete => {
            "on init\n set_voice_limit($NI_VL_TMPRO_STANDARD, 8)\nend on\non async_complete\n message(\"fired\")\nend on"
        }
        CallbackKind::Rpn => "on rpn\n message(\"fired\")\nend on",
        CallbackKind::Nrpn => "on nrpn\n message(\"fired\")\nend on",
        CallbackKind::NoteController => "on note_controller\n message(\"fired\")\nend on",
        CallbackKind::MidiIn => "on midi_in\n message(\"fired\")\nend on",
    };

    let Ok(script) = kontra_ksp::compile(primary_src, &[]) else {
        return Status::Missing;
    };
    let script_plan = kontra_host::script::plan(&script, &[], view);
    if !callback_bound(&script_plan.callbacks, kind) {
        return Status::Missing;
    }

    let first_control_id = script_plan.callbacks.ui_control.first().map(|&(id, _)| id);

    let Ok(mut store) = Store::new(StoreConfig::DEFAULT) else {
        return Status::Partial;
    };
    let mut plan = kontra_host::instrument::build(ir::Instrument::DEFAULT, RATE, &mut store).plan;
    if kind == CallbackKind::NoteController {
        let sender_src = "on note\n set_note_controller(1, 60, 64)\nend on";
        let Ok(sender) = kontra_ksp::compile(sender_src, &[]) else {
            return Status::Partial;
        };
        plan.scripts = vec![kontra_host::script::plan(&sender, &[], view), script_plan];
    } else {
        plan.scripts = vec![script_plan];
    }

    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut buf = [[0.0f32; 2]; 128];

    match kind {
        CallbackKind::Init => {}
        CallbackKind::Note | CallbackKind::NoteController => {
            engine.process(&mut buf, &[note_on(0, 60)]);
        }
        CallbackKind::Release => {
            engine.process(&mut buf, &[note_on(0, 60), note_off(32, 60)]);
        }
        CallbackKind::Controller => {
            engine.process(&mut buf, &[timed(0, Event::midi1(0xB0, 1, 64))]);
        }
        CallbackKind::PolyAt => {
            engine.process(&mut buf, &[timed(0, Event::midi1(0xA0, 60, 80))]);
        }
        CallbackKind::UiControl | CallbackKind::UiControls | CallbackKind::UiUpdate => {
            if let Some(id) = first_control_id {
                engine.set_control(0, id, 42);
            }
        }
        CallbackKind::Listener | CallbackKind::PgsChanged | CallbackKind::AsyncComplete => {
            engine.process(&mut buf, &[]);
        }
        CallbackKind::PersistenceChanged => {
            let _ = engine.recall(vec![Saved::default()].into_boxed_slice());
        }
        CallbackKind::Rpn => {
            engine.process(
                &mut buf,
                &[
                    timed(0, Event::midi1(0xB0, 101, 0)),
                    timed(1, Event::midi1(0xB0, 100, 0)),
                    timed(2, Event::midi1(0xB0, 6, 64)),
                    timed(3, Event::midi1(0xB0, 38, 0)),
                ],
            );
        }
        CallbackKind::Nrpn => {
            engine.process(
                &mut buf,
                &[
                    timed(0, Event::midi1(0xB0, 99, 0)),
                    timed(1, Event::midi1(0xB0, 98, 1)),
                    timed(2, Event::midi1(0xB0, 6, 64)),
                    timed(3, Event::midi1(0xB0, 38, 0)),
                ],
            );
        }
        CallbackKind::MidiIn => {
            engine.midi_in(Event::midi1(0xB0, 1, 64), &mut |_| {});
        }
    }

    if engine.last_message() == "fired" && engine.unhandled_actions().is_empty() {
        Status::Wired
    } else {
        Status::Partial
    }
}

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
        let status = probe_callback(c, &view);
        println!("cb\t{c:?}\t{}", status.as_str());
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
