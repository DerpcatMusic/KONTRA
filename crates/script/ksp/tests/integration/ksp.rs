#![cfg(test)]
//! KSP source compiled and run on the VM with a recording host.

use kontra_ksp::{CallbackKind, Cells, FIRST_UI_ID, Persistence, Script, compile};
use kontra_vm::{Action, HostApi, HostCall, HostValue, Instance, Step};

#[derive(Default)]
struct Host {
    messages: Vec<String>,
    calls: Vec<(Action, Vec<i64>)>,
    draws: usize,
    note: i32,
    velocity: i32,
}

impl HostApi for Host {
    fn call(&mut self, call: HostCall<'_>) -> HostValue {
        let b = call.action;
        match b {
            Action::Message => {
                self.messages.push(call.texts[0].as_str().to_owned());
                HostValue::Nothing
            }
            Action::Random => {
                // Alternate the requested endpoints so a second draw changes the index.
                let draw = self.draws;
                self.draws += 1;
                self.calls.push((b, call.ints.to_vec()));
                HostValue::Int(call.ints[draw % 2] as i32)
            }
            Action::Cc => {
                self.calls.push((b, call.ints.to_vec()));
                HostValue::Int(64)
            }
            Action::EventNote => HostValue::Int(self.note),
            Action::EventVelocity => HostValue::Int(self.velocity),
            // A write to `$EVENT_VELOCITY` compiles to `change_velo($EVENT_ID, v)`,
            // and the manual's rule is that the written value *becomes* the new
            // `$EVENT_VELOCITY`: "Once the velocity of a particular note event is
            // changed, it becomes the new $EVENT_VELOCITY". A host that recorded
            // the call without moving the event would let a readback assertion
            // pass whatever the write did.
            Action::ChangeVelo => {
                self.calls.push((b, call.ints.to_vec()));
                if let Some(&v) = call.ints.get(1) {
                    self.velocity = i32::try_from(v).unwrap_or(self.velocity);
                }
                HostValue::Nothing
            }
            Action::EventId => HostValue::Int(1000),
            Action::PlayNote => {
                self.calls.push((b, call.ints.to_vec()));
                HostValue::Int(2000)
            }
            _ => {
                self.calls.push((b, call.ints.to_vec()));
                HostValue::Nothing
            }
        }
    }
}

struct Run {
    script: Script,
    vm: Instance,
    host: Host,
}

impl Run {
    fn new(source: &str) -> Self {
        let script = compile(source, &[]).unwrap_or_else(|e| {
            let (line, column) = e.line_column(source);
            panic!("{line}:{column}: {}", e.message)
        });
        let vm = Instance::new(&script.program, 4);
        let mut run = Self {
            script,
            vm,
            host: Host::default(),
        };
        if run.script.callback(CallbackKind::Init, None).is_some() {
            assert_eq!(run.callback(CallbackKind::Init, None), Step::Done);
        }
        run
    }

    fn callback(&mut self, kind: CallbackKind, control: Option<u32>) -> Step {
        let entry = self.script.callback(kind, control).unwrap();
        let co = self.vm.start(entry, 0).unwrap();
        self.vm.run(&self.script.program, co, &mut self.host)
    }

    fn cells(&self, name: &str) -> (u32, u32) {
        let v = self
            .script
            .variables
            .iter()
            .find(|v| &*v.name == name)
            .unwrap();
        match v.cells {
            Cells::Int { base, len } | Cells::Real { base, len } | Cells::Text { base, len } => {
                (base, len)
            }
            other => panic!("{name}: {other:?}"),
        }
    }

    fn int(&self, name: &str) -> i32 {
        self.vm.cell(self.cells(name).0 as usize).unwrap() as i32
    }

    fn ints(&self, name: &str) -> Vec<i32> {
        let (base, len) = self.cells(name);
        (base..base + len)
            .map(|n| self.vm.cell(n as usize).unwrap() as i32)
            .collect()
    }

    fn text(&self, name: &str) -> String {
        self.vm
            .text(self.cells(name).0 as usize)
            .unwrap()
            .as_str()
            .to_owned()
    }
}

#[test]
fn inc_and_dec_read_and_write_the_same_index() {
    for statement in [
        "declare ~r\ninc(~r)",
        "declare ?a[2]\ndec(?a[0])",
        "declare @s\ninc(@s)",
    ] {
        let source = format!("on init\n{statement}\nend on");
        assert_eq!(
            compile(&source, &[]).unwrap_err().message,
            "expected an integer variable"
        );
    }
    // Kontakt 8.13.1, 100 random updates from (200, 1000) gave (249, 1051)
    // for inc and (155, 945) for dec. The totals are independent of the RNG.
    for (op, expected) in [("inc", [250, 1050]), ("dec", [150, 950])] {
        let r = Run::new(&format!(
            "on init
                declare %a[2] := (200, 1000)
                declare $i
                while ($i < 100)
                    {op}(%a[random(0, 1)])
                    inc($i)
                end while
            end on"
        ));
        assert_eq!(r.ints("%a"), expected);
        assert_eq!(r.host.draws, 100);
    }

    let mut r = Run::new("on note dec(%CC[random(1, 2)]) inc($EVENT_VELOCITY) end on");
    r.host.velocity = 88;
    assert_eq!(r.callback(CallbackKind::Note, None), Step::Done);
    assert_eq!(
        r.host.calls,
        [
            (Action::Random, vec![1, 2]),
            (Action::Cc, vec![1]),
            (Action::SetController, vec![1, 63]),
            (Action::ChangeVelo, vec![1000, 89]),
        ]
    );
}

#[test]
fn arithmetic_loops_select_and_text() {
    let r = Run::new(
        "on init
            declare $i
            declare $sum
            declare $big := 2147483647
            declare $pick
            declare @s
            declare ~r := 1.5
            while ($i < 10)
                inc($i)
                if ($i mod 2 = 0)
                    continue
                end if
                $sum := $sum + $i
            end while
            $big := $big + 1
            select ($sum)
                case 0 to 10
                    $pick := 1
                case 25
                    $pick := 2
                case 26 to 100
                    $pick := 3
            end select
            @s := \"sum \" & $sum & \" r \" & ~r * 2.0
            $i := sh_left(1, 4) .or. 1
            message(@s)
        end on",
    );
    assert_eq!(r.int("$sum"), 25);
    assert_eq!(r.int("$big"), i32::MIN);
    assert_eq!(r.int("$pick"), 2);
    assert_eq!(r.int("$i"), 17);
    assert_eq!(r.text("@s"), "sum 25 r 3");
    assert_eq!(r.host.messages, ["sum 25 r 3"]);
}

/// Real-to-string conversion matches Kontakt 8.13's C `%.*g` (precision 15),
/// trimming trailing fractional zeros (e.g. `-346.8dB`, not `-346.800000dB`).
#[test]
fn real_to_string_trims_trailing_zeros_like_kontakt() {
    let r = Run::new(
        "on init
            declare @db
            declare @sci
            @db := -346.8 & \"dB\"
            @sci := 0.0001 & \" / \" & 0.00001
        end on",
    );
    assert_eq!(r.text("@db"), "-346.8dB");
    assert_eq!(r.text("@sci"), "0.0001 / 1e-05");
}

/// Division and `mod` by zero, as Kontakt 8.13 does (oracle probes,
/// 2026-11-12/14): an int `/` or `mod` gives 0, a real `/` gives inf, the
/// fault is only counted and the callback runs on.
#[test]
fn division_by_zero_answers_zero_and_runs_on() {
    let r = Run::new(
        "on init
            declare $z := 0
            declare $q := 5
            declare $m := 5
            declare $inf
            declare $after
            $q := 7 / $z
            $m := 7 mod $z
            $inf := real_to_int(1.0 / int_to_real($z))
            $after := 22
        end on",
    );
    assert_eq!(
        (r.int("$q"), r.int("$m"), r.int("$inf"), r.int("$after")),
        (0, 0, i32::MAX, 22)
    );
    assert_eq!(r.vm.faults().divide_by_zero, 2);
}

#[test]
fn a_runaway_loop_stops_even_around_an_inner_loop() {
    // Each outer turn exits an inner loop and moves $k, so only the turn
    // count across both loops can end it, wherever the limit lands.
    for inner in [1, 2] {
        let r = Run::new(&format!(
            "on init
                declare $j
                declare $k
                while (1 = 1)
                    $j := 0
                    while ($j < {inner})
                        inc($j)
                    end while
                    inc($k)
                end while
            end on"
        ));
        assert!(r.int("$k") > 0 && r.int("$k") < 10_000_001);
    }
}

#[test]
fn functions_called_before_definition_and_by_name() {
    // Kontakt compiles in one pass: `call` is rejected in on init, a function
    // must be defined before it is called and is called with `call` only
    // (conformance `call_init_*`, `order_fn_calls_later_fn`, `order_bare_name_call`).
    let mut r = Run::new(
        "on init
            declare $x := 3
        end on
        function bump
            inc($x)
        end function
        function double
            $x := $x * 2
            call bump
        end function
        on note
            call double
            call double
        end on",
    );
    assert_eq!(r.callback(CallbackKind::Note, None), Step::Done);
    assert_eq!(r.int("$x"), 15);
    for rejected in [
        "function f\n message(\"\")\nend function\non init\n call f\nend on",
        "on init\n declare $x\nend on\nfunction a\n call b\nend function\nfunction b\n inc($x)\nend function",
        "on init\n declare $x\nend on\nfunction b\n inc($x)\nend function\non note\n b\nend on",
        "function f\n inc($x)\nend function\non init\n declare $x\nend on",
    ] {
        assert!(compile(rejected, &[]).is_err(), "{rejected}");
    }
    assert_eq!(r.script.program.max_depth, 3);
    let err = compile("function a\n call a\nend function", &[]).unwrap_err();
    assert_eq!(err.message, "recursive function call");
}

#[test]
fn arrays_fill_search_sort_and_size() {
    let r = Run::new(
        "on init
            declare const $N := 4 * 5
            declare %a[$N] := (5, 3, 9)
            declare %b[4] := (1, 0)
            declare %c[3]
            declare $where
            declare $count
            $count := num_elements(%a)
            $where := search(%a, 9)
            %c[0] := 7
            %c[2] := 2
            sort(%c, 0)
        end on",
    );
    let a = r.ints("%a");
    assert_eq!(&a[..4], [5, 3, 9, 9]);
    assert!(a[3..].iter().all(|&v| v == 9));
    assert_eq!(r.ints("%b"), [1, 0, 0, 0]);
    assert_eq!(r.int("$count"), 20);
    assert_eq!(r.int("$where"), 2);
    assert_eq!(r.ints("%c"), [0, 2, 7]);
}

#[test]
fn controls_ids_callbacks_and_persistence() {
    let mut r = Run::new(
        "on init
            declare ui_knob $volume(0, 1000, 1)
            declare ui_button $mute
            declare ui_table %steps[8](2, 2, 100)
            declare $last
            make_persistent($volume)
            set_control_par(get_ui_id($mute), $CONTROL_PAR_HIDE, 1)
        end on
        on ui_control($mute)
            $last := get_ui_id($mute) - get_ui_id($volume)
        end on",
    );
    assert_eq!(r.script.controls.len(), 3);
    assert_eq!(r.script.controls[0].params, [0, 1000, 1]);
    let volume = r
        .script
        .variables
        .iter()
        .find(|v| &*v.name == "$volume")
        .unwrap();
    assert_eq!(volume.persistence, Persistence::Snapshot);
    // `on init` first sets the knob's declared range, then runs.
    let range = |i: usize| r.script.symbol(r.host.calls[i].1[1] as i32);
    assert_eq!(range(0), Some("$CONTROL_PAR_MIN_VALUE"));
    assert_eq!(r.host.calls[1].1[2], 1000);
    let (b, ints) = &r.host.calls[2];
    assert_eq!(*b, Action::SetControlPar);
    assert_eq!(ints[0], i64::from(FIRST_UI_ID + 1));
    assert_eq!(r.script.symbol(ints[1] as i32), Some("$CONTROL_PAR_HIDE"));
    assert_eq!(r.callback(CallbackKind::UiControl, Some(1)), Step::Done);
    assert_eq!(r.int("$last"), 1);
}

/// Hypha's portamento script spells it `on _pgs_changed`. Kontakt 8 reads that as
/// `on pgs_changed`, and `on _note` as a syntax error.
#[test]
fn pgs_changed_may_have_an_underscore() {
    for name in ["pgs_changed", "_pgs_changed"] {
        let source = format!("on init\n declare $x\nend on\non {name}\n $x := 5\nend on");
        let mut r = Run::new(&source);
        assert_eq!(r.callback(CallbackKind::PgsChanged, None), Step::Done);
        assert_eq!(r.int("$x"), 5, "{name}");
    }
    let error = compile("on _note\nend on", &[]).unwrap_err();
    assert_eq!(error.message, "unknown callback _note");
}

#[test]
fn note_callback_plays_waits_and_reads_event() {
    let mut r = Run::new(
        "on init
            declare polyphonic $id
        end on
        on note
            ignore_event($EVENT_ID)
            $id := play_note($EVENT_NOTE + 12, 100, 0, -1)
            wait(5000)
            change_tune($id, 100, 0)
            note_off($id)
        end on",
    );
    r.host.note = 60;
    let entry = r.script.callback(CallbackKind::Note, None).unwrap();
    let co = r.vm.start(entry, 0).unwrap();
    assert_eq!(
        r.vm.run(&r.script.program, co, &mut r.host),
        Step::Wait(5000)
    );
    let names: Vec<_> = r.host.calls.iter().map(|c| c.0).collect();
    assert_eq!(names, [Action::IgnoreEvent, Action::PlayNote]);
    assert_eq!(r.host.calls[0].1, [1000]);
    assert_eq!(r.host.calls[1].1, [72, 100, 0, -1]);
    assert_eq!(r.vm.run(&r.script.program, co, &mut r.host), Step::Done);
    assert_eq!(r.host.calls[2], (Action::ChangeTune, vec![2000, 100, 0]));
    // Left-out optional arguments pass zero.
    assert_eq!(r.host.calls[3], (Action::NoteOff, vec![2000, 0]));
}

#[test]
fn constants_symbols_and_conditions() {
    let source = "on init
        declare $a := $EVENT_PAR_TUNE
        declare $b := $ENGINE_PAR_VOLUME
        declare $c
        USE_CODE_IF(LEGACY)
        $c := 1
        END_USE_CODE
        USE_CODE_IF_NOT(LEGACY)
        $c := 2
        END_USE_CODE
    end on";
    let r = Run::new(source);
    assert_eq!(r.int("$a"), 6);
    assert_eq!(r.script.symbol(r.int("$b")), Some("$ENGINE_PAR_VOLUME"));
    assert_eq!(r.int("$c"), 2);
    let script = compile(source, &["LEGACY"]).unwrap();
    assert_eq!(script.conditions, ["LEGACY"]);
}

#[test]
fn type_and_name_errors() {
    let error = |source: &str| compile(source, &[]).unwrap_err().message;
    assert_eq!(
        error("on init declare $x if ($x) end if end on"),
        "expected a condition, found an integer"
    );
    assert_eq!(
        error("on init declare ~r := 1 end on"),
        "expected a real, found an integer"
    );
    assert_eq!(error("on init $nope := 1 end on"), "$nope is not declared");
    assert_eq!(
        error("on init $EVENT_ID := 1 end on"),
        "$EVENT_ID is read-only"
    );
    assert_eq!(
        error("on init declare $x declare $X end on"),
        "$X is declared twice"
    );
    assert_eq!(error("on wibble end on"), "unknown callback wibble");
    let source = "on init\n  declare $x := 1 +\nend on";
    let e = compile(source, &[]).unwrap_err();
    assert_eq!(e.line_column(source), (3, 1));
}

/// Areia's 275k-line script, from `KONTRA_AREIA_KSP` (a library dump; run
/// with `--ignored`).
fn areia() -> String {
    let path = std::env::var("KONTRA_AREIA_KSP").expect("KONTRA_AREIA_KSP names the script");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// The Areia script compiles.
#[test]
#[ignore = "needs the Areia library dump in KONTRA_AREIA_KSP"]
fn areia_compiles() {
    let source = areia();
    let script = compile(&source, &[]).unwrap_or_else(|e| {
        let (line, column) = e.line_column(&source);
        let text = source.lines().nth(line - 1).unwrap_or_default();
        panic!("{line}:{column}: {}\n{text}", e.message)
    });
    assert!(script.callback(CallbackKind::Note, None).is_some());
    assert!(script.controls.len() > 100);
}

/// Areia's `on init` runs to the end on the VM without faults beyond the
/// host builtins this recording host leaves unanswered.
#[test]
#[ignore = "needs the Areia library dump in KONTRA_AREIA_KSP"]
fn areia_init_runs() {
    let source = areia();
    let started = std::time::Instant::now();
    let script = compile(&source, &[]).unwrap();
    let compiled = started.elapsed();
    let mut vm = Instance::new(&script.program, 4);
    let mut host = Host::default();
    let co = vm
        .start(script.callback(CallbackKind::Init, None).unwrap(), 0)
        .unwrap();
    let started = std::time::Instant::now();
    assert_eq!(vm.run(&script.program, co, &mut host), Step::Done);
    eprintln!(
        "compile {compiled:?}, {} ops, {} cells, {} controls; init {:?}, {} host calls, faults {:?}",
        script.program.code.len(),
        script.program.cells,
        script.controls.len(),
        started.elapsed(),
        host.calls.len(),
        vm.faults(),
    );
    assert_eq!(vm.faults().bad_code, 0);
    assert_eq!(vm.faults().stack_overflow, 0);
}

#[test]
fn escaped_quotes_compile_and_reach_the_shared_vm() {
    let r = Run::new(
        r#"on init
            { Kontakt rejects a string declared with a value (conformance str_decl_init). }
            declare @help
            declare @path
            @help := "talk about \"manuals\" here"
            @path := "C:\new\thing\q.wav"
            message(@help)
            message(@path)
            message("π \"音\" " & "end")
            message("plain")
            message("plain")
        end on"#,
    );
    assert_eq!(r.text("@help"), r#"talk about "manuals" here"#);
    assert_eq!(r.text("@path"), r"C:\new\thing\q.wav");
    assert_eq!(
        r.host.messages,
        [
            r#"talk about "manuals" here"#,
            r"C:\new\thing\q.wav",
            "π \"音\" end",
            "plain",
            "plain"
        ]
    );
}

// ---- Additional KSP compatibility bindings ----

/// `hide_inst_icon` is Kontakt's command for hiding the icon in its own
/// instrument header; the KSP reference has no entry for it (checked in the
/// 7.10 and 8.0 manuals) and KONTRA's page draws no instrument header, so the
/// binding is a no-op that still reaches the host, and the host answers it
/// (`Action::HideInstIcon`). 188 corpus instruments call it, 187 of them
/// (every VSTBuzz Power Move patch) with it as their only compile error.
#[test]
fn hide_inst_icon_is_a_no_op_command() {
    let r = Run::new(
        "on init
            declare $x := 1
            hide_inst_icon
        end on",
    );
    assert_eq!(r.host.calls, [(Action::HideInstIcon, vec![])]);
    assert_eq!(r.int("$x"), 1, "the declaration after it still ran");
    // It takes no arguments, as in the corpus's 188 call sites.
    assert!(
        compile("on init hide_inst_icon(1) end on", &[]).is_err(),
        "hide_inst_icon takes no arguments"
    );
}

/// `dont_use_machine_mode(<zone-id>)` is a Zone Command the manual documents
/// for `on note`; Kontakt's machine mode is a property of the zone the note
/// came from and the plan has none to leave, so the binding is a no-op that
/// still reaches the host, and the host answers it
/// (`Action::DontUseMachineMode`). 25 corpus slots call it.
#[test]
fn dont_use_machine_mode_is_a_no_op_command() {
    let mut r = Run::new(
        "on note
            dont_use_machine_mode($EVENT_ID)
            declare $after := 2
        end on",
    );
    assert_eq!(r.callback(CallbackKind::Note, None), Step::Done);
    assert_eq!(
        r.host.calls,
        [(Action::DontUseMachineMode, vec![1000])],
        "the zone the note came from, and nothing else"
    );
}

/// `%NOTE_DURATION[key]` is the manual's time-and-transport array: microseconds
/// since the newest live note on that key started. A script that reads it did
/// not compile at all without the name, so its `on init` never ran — XPERIMENTA
/// Harpsichord's whole script failed on it and its swell route stayed at 0.
#[test]
fn note_duration_is_a_system_array() {
    let r = Run::new(
        "on init
            declare $size := num_elements(%NOTE_DURATION)
            declare $len
            $len := %NOTE_DURATION[60]
        end on",
    );
    assert_eq!(r.int("$size"), 128, "one entry per key");
    assert_eq!(r.int("$len"), 0, "no note has been played yet");
}

/// `$EVENT_VELOCITY` is writable. The manual's `change_velo()` entry is what a
/// write means: "Once the velocity of a particular note event is changed, it
/// becomes the new $EVENT_VELOCITY" — the variable is the running event's
/// velocity, so a write is `change_velo($EVENT_ID, v)`. 22 corpus instruments
/// (Snare 1 Off and its siblings) clamp it and read it back.
#[test]
fn event_velocity_can_be_written() {
    let mut r = Run::new(
        "on init
            declare $h
        end on
        on note
            if ($EVENT_VELOCITY > 127)
                $EVENT_VELOCITY := 127
            end if
            $h := $EVENT_VELOCITY
        end on",
    );
    r.host.velocity = 200;
    assert_eq!(r.callback(CallbackKind::Note, None), Step::Done);
    assert_eq!(
        r.host.calls,
        [(Action::ChangeVelo, vec![1000, 127])],
        "the write is change_velo($EVENT_ID, 127)"
    );
    assert_eq!(r.int("$h"), 127, "the write is the new $EVENT_VELOCITY");
    // Kontakt's other system variables stay read-only.
    let error = |source: &str| compile(source, &[]).unwrap_err().message;
    assert_eq!(
        error("on init $EVENT_ID := 1 end on"),
        "$EVENT_ID is read-only"
    );
    assert_eq!(
        error("on init $EVENT_NOTE := 1 end on"),
        "$EVENT_NOTE is read-only"
    );
}

/// `$NUM_PRESETS` is a script's own constant, not a Kontakt builtin: the
/// manual's example for `declare const $` is exactly
/// `declare const $NUM_PRESETS := 10` followed by an array sized from it, and
/// six corpus instruments use that example verbatim.
#[test]
fn num_presets_is_a_script_constant() {
    let r = Run::new(
        "on init
            declare const $NUM_PRESETS := 10
            declare const $NUM_PARAMETERS := 5
            declare %preset_data[$NUM_PRESETS * $NUM_PARAMETERS]
            declare $count
            $count := num_elements(%preset_data)
        end on",
    );
    assert_eq!(r.int("$count"), 50);
    // A name Kontakt defines is still refused.
    let error = |source: &str| compile(source, &[]).unwrap_err().message;
    assert_eq!(
        error("on init declare $EVENT_ID end on"),
        "$EVENT_ID is a reserved name"
    );
}

/// A declared name wins over the catalog inside `fold`. `$NUM_PRESETS` is a
/// name a script may declare *and* a name the harvested catalog holds (the
/// catalog records what the corpus uses, not what Kontakt owns), so a fold that
/// asks the catalog first turns the declared number into an opaque symbol id —
/// a wrong constant, silently. The declared value is the one that counts.
#[test]
fn a_declared_name_wins_over_the_catalog_when_folding() {
    let r = Run::new(
        "on init
            declare const $NUM_PRESETS := 5
            declare const $N := $NUM_PRESETS * 2
            declare %slots[$NUM_PRESETS] := (1, 2, 3, 4, 5)
            declare $size
            declare $doubled
            $size := num_elements(%slots)
            $doubled := $N
        end on",
    );
    assert_eq!(r.int("$size"), 5, "the declared size, not a symbol id");
    assert_eq!(r.int("$doubled"), 10);
    let error = |source: &str| compile(source, &[]).unwrap_err().message;
    // A declared name that holds no constant is not a constant either: the
    // catalog must not answer for it (`$EVENT_PAR_TOY` is declared by 16 corpus
    // scripts and is a catalog name).
    assert_eq!(
        error("on init declare $EVENT_PAR_TOY declare %a[$EVENT_PAR_TOY] end on"),
        "expected a constant"
    );
    // Nor is a variable's initialiser: the script may assign it before it is
    // read, and the manual says variables cannot size an array.
    assert_eq!(
        error("on init declare $m := 5 declare %a[$m] end on"),
        "expected a constant"
    );
    // A system variable is still not declarable.
    assert_eq!(
        error("on init declare $EVENT_VELOCITY := 1 end on"),
        "$EVENT_VELOCITY is a reserved name"
    );
}

/// `redirect_output(<event-id>, <output-type>, <index>)`: the manual documents
/// three arguments and says `<index>` "has no effect" for
/// `$OUTPUT_TYPE_DEFAULT`, so a two-argument call routes to index 0. Eleven
/// corpus instruments call it with two.
#[test]
fn redirect_output_takes_two_or_three_arguments() {
    let mut r = Run::new(
        "on note
            redirect_output($EVENT_ID, $OUTPUT_TYPE_DEFAULT)
            redirect_output($EVENT_ID, $OUTPUT_TYPE_BUS_OUT, 3)
        end on",
    );
    assert_eq!(r.callback(CallbackKind::Note, None), Step::Done);
    assert_eq!(r.host.calls.len(), 2);
    assert_eq!(r.host.calls[0].0, Action::RedirectOutput);
    assert_eq!(r.host.calls[0].1[0], 1000);
    assert_eq!(r.host.calls[0].1[1], 0, "$OUTPUT_TYPE_DEFAULT");
    assert_eq!(r.host.calls[0].1[2], 0, "the left-out index routes to 0");
    assert_eq!(r.host.calls[1].0, Action::RedirectOutput);
    assert_eq!(r.host.calls[1].1[0], 1000);
    assert_eq!(r.host.calls[1].1[1], 3, "$OUTPUT_TYPE_BUS_OUT");
    assert_eq!(r.host.calls[1].1[2], 3);
}

/// `hide_part(<variable>, <hide-mask>)`'s first argument is a variable name,
/// not necessarily a control: the manual gives every declaration a UI id
/// ("Even regular variables and constants ... get a UI ID assigned"), and ten
/// corpus instruments hide the background of a plain `declare $x` variable.
#[test]
fn hide_part_takes_a_variable_that_is_not_a_control() {
    let r = Run::new(
        "on init
            declare $plain
            declare ui_knob $knob(0, 100, 1)
            hide_part($plain, $HIDE_PART_BG)
            hide_part($knob, $HIDE_PART_BG)
        end on",
    );
    // After the knob's declared range.
    let hides: Vec<_> = (r.host.calls.iter())
        .filter(|c| c.0 == Action::HidePart)
        .collect();
    assert_eq!(hides.len(), 2);
    assert_eq!(
        hides[0].1,
        [i64::from(FIRST_UI_ID), 1],
        "the plain variable's UI id and $HIDE_PART_BG"
    );
    assert_eq!(hides[1].1, [i64::from(FIRST_UI_ID + 1), 1]);
    // The argument still has to be a variable, as the manual says.
    assert!(compile("on init hide_part(3, 1) end on", &[]).is_err());
    // `on ui_control` still needs a real control.
    assert_eq!(
        compile("on init declare $x end on on ui_control($x) end on", &[])
            .unwrap_err()
            .message,
        "not a UI control"
    );
}

/// A constant initialiser may be a pure number function of constants: the
/// arithmetic functions are the manual's own list and have one value, and 24
/// corpus instruments (Heavyocity's FORZO and NOVO, e-instruments' Session
/// Keys, NI's Scene) declare `const ~LOG10 := log(10.0)`.
#[test]
fn constants_fold_number_functions() {
    let r = Run::new(
        "on init
            declare const ~LOG10 := log(10.0)
            declare const $N := int(sqrt(16.0)) + sgn(-3)
            declare $scaled
            declare $plus
            $scaled := int(~LOG10 * 1000000.0)
            $plus := $N + 1
        end on",
    );
    assert_eq!(r.int("$scaled"), 2_302_585, "ln 10 to six places");
    assert_eq!(r.int("$plus"), 4, "int(sqrt(16.0)) + sgn(-3)");
    // A constant that is not a constant is still refused.
    let error = |source: &str| compile(source, &[]).unwrap_err().message;
    assert_eq!(
        error("on init declare $x declare const $Y := $x end on"),
        "expected a constant"
    );
    assert_eq!(
        error("on init declare $x declare const $Y := random(0, 1) end on"),
        "expected a constant"
    );
}

/// `num_elements(%a)` is a constant when `%a` is: an array's size is fixed
/// where it is declared, so the manual's "number of elements must be defined
/// with a constant value" admits it. Heavyocity sizes
/// `%cycle_copy_buffer[num_elements(%cycle_data) + 5]`, NI's Scene - Lotus
/// `%original_events[num_elements(%artificial_events)]`, and e-instruments a
/// `const` from `num_elements()` of four arrays.
#[test]
fn num_elements_folds_in_a_declaration() {
    let r = Run::new(
        "on init
            declare %data[6] := (1, 2, 3, 4, 5, 6)
            declare %copy[num_elements(%data) + 5] := (-1)
            declare const $TOTAL := num_elements(%copy) * 2
            declare $n
            declare $doubled
            $n := num_elements(%copy)
            $doubled := $TOTAL
        end on",
    );
    assert_eq!(r.ints("%copy"), [-1; 11]);
    assert_eq!(r.int("$n"), 11);
    assert_eq!(r.int("$doubled"), 22);
    // A size read from a variable is still not a constant.
    assert_eq!(
        compile("on init declare $n declare %a[$n] end on", &[])
            .unwrap_err()
            .message,
        "expected a constant"
    );
}

/// A performance view's controls take UI ids in the view's order, not the
/// order the script first names them: Conflux reaches macro `k` as
/// `get_ui_id($Footer__Macro__1) + k`.
#[test]
fn view_controls_follow_one_another_in_the_views_order() {
    let source = "on init
        load_performance_view(\"view\")
        declare $b_id
        $b_id := get_ui_id($m2)
        $b_id := get_ui_id($m1)
    end on";
    let script = kontra_ksp::compile_with_view(
        source,
        &[],
        &[
            ("$m1", kontra_ksp::ControlKind::Knob, &[]),
            ("$m2", kontra_ksp::ControlKind::Knob, &[]),
        ],
    )
    .unwrap();
    let index = |name: &str| {
        script
            .variables
            .iter()
            .position(|v| &*v.name == name)
            .unwrap()
    };
    assert_eq!(index("$m2"), index("$m1") + 1);
}

#[test]
fn view_controls_compile_nckp_xy_and_custom_length_table() {
    let source = "on init
        load_performance_view(\"view\")
        declare ~x
        declare ~y
        declare $step
        ?my_xy[0] := 0.25
        ?my_xy[1] := 0.75
        ~x := ?my_xy[0]
        ~y := ?my_xy[1]
        ?implicit_xy[0] := 0.5
        %my_tbl[24] := 42
        $step := %my_tbl[24]
    end on";
    let script = kontra_ksp::compile_with_view(
        source,
        &[],
        &[
            ("?my_xy", kontra_ksp::ControlKind::Xy, &[4]),
            (
                "%my_tbl",
                kontra_ksp::ControlKind::Table,
                &[160, 40, 100, 32],
            ),
        ],
    )
    .expect(".nckp ui_xy and custom-length ui_table must compile");

    let xy = script
        .variables
        .iter()
        .find(|v| &*v.name == "?my_xy")
        .expect("?my_xy variable");
    assert!(
        matches!(xy.cells, Cells::Real { len: 8, .. }),
        "expected Real array of length 8, got {:?}",
        xy.cells
    );

    let implicit_xy = script
        .variables
        .iter()
        .find(|v| &*v.name == "?implicit_xy")
        .expect("?implicit_xy scanned from view script");
    assert!(
        matches!(implicit_xy.cells, Cells::Real { len: 32, .. }),
        "expected default Real array of length 32, got {:?}",
        implicit_xy.cells
    );

    let tbl = script
        .variables
        .iter()
        .find(|v| &*v.name == "%my_tbl")
        .expect("%my_tbl variable");
    assert!(
        matches!(tbl.cells, Cells::Int { len: 32, .. }),
        "expected Int array of length 32, got {:?}",
        tbl.cells
    );

    // Execute `on init` in the VM to prove reads and writes succeed at runtime.
    let mut vm = Instance::new(&script.program, 4);
    let init = script
        .callback(CallbackKind::Init, None)
        .expect("init callback");
    let mut host = Host::default();
    let co = vm.start(init, 0).expect("start init");
    assert_eq!(vm.run(&script.program, co, &mut host), Step::Done);

    let base_of = |name: &str| match script
        .variables
        .iter()
        .find(|v| &*v.name == name)
        .unwrap()
        .cells
    {
        Cells::Int { base, .. } | Cells::Real { base, .. } => base as usize,
        other => panic!("{name}: {other:?}"),
    };
    let x = f64::from_bits(vm.cell(base_of("~x")).unwrap() as u64);
    let y = f64::from_bits(vm.cell(base_of("~y")).unwrap() as u64);
    assert!((x - 0.25).abs() < 1e-9, "got x={x}");
    assert!((y - 0.75).abs() < 1e-9, "got y={y}");
    assert_eq!(vm.cell(base_of("$step")).unwrap(), 42);
}

/// `load_array` in `on init` makes its array persistent, whatever the array's
/// type; a later load does not, and `load_array_str` never does (KSP manual,
/// remarks of both commands). An explicit `make_persistent` or
/// `make_instr_persistent` holds on either side of the load.
#[test]
fn only_load_array_in_init_makes_its_array_persistent() {
    let script = compile(
        "on init
            declare %ints[4]
            declare ?reals[4]
            declare !texts[4]
            declare %later[4]
            declare %by_path[4]
            declare !names[4]
            declare !kept[4]
            declare !instrument[4]
            declare $id
            $id := load_array(%ints, 1)
            $id := load_array(?reals, 2)
            $id := load_array(!texts, 2)
            $id := load_array_str(%by_path, \"by_path.nka\")
            $id := load_array_str(!names, \"names.nka\")
            make_persistent(!kept)
            $id := load_array_str(!kept, \"kept.nka\")
            $id := load_array_str(!instrument, \"instrument.nka\")
            make_instr_persistent(!instrument)
        end on
        on persistence_changed
            $id := load_array(%later, 1)
        end on",
        &[],
    )
    .unwrap();
    let persistence = |name: &str| {
        script
            .variables
            .iter()
            .find(|v| &*v.name == name)
            .unwrap()
            .persistence
    };
    for (name, want) in [
        ("%ints", Persistence::Snapshot),
        ("?reals", Persistence::Snapshot),
        ("!texts", Persistence::Snapshot),
        ("%later", Persistence::None),
        ("%by_path", Persistence::None),
        ("!names", Persistence::None),
        ("!kept", Persistence::Snapshot),
        ("!instrument", Persistence::Instrument),
    ] {
        assert_eq!(persistence(name), want, "{name}");
    }
}

/// Every oracle probe (`tools/kontakt-oracle/probes/ksp/*.kspp`) compiles with
/// our compiler first, so a typo costs no oracle run (`ksp_probe.py` runs them in Kontakt);
/// one Kontakt rejected fails.
#[test]
fn every_oracle_probe_compiles() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tools/kontakt-oracle/probes/ksp");
    // anti-slop:allow-silent-return optional local oracle probe fixtures (absent in public mirror)
    if !dir.is_dir() {
        return;
    }
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "kspp") {
            continue;
        }
        let mut src = String::from("on init\n declare $v\n declare @t\n");
        let mut extra = String::new();
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let line = line.trim();
            match line.split_once(' ') {
                Some(("S", rest)) => src += &format!(" {rest}\n"),
                Some(("R", rest)) => {
                    src += &format!(" $v := ({})\n", rest.split_once(' ').unwrap().1)
                }
                Some(("T", rest)) => {
                    src += &format!(" @t := {}\n", rest.split_once(' ').unwrap().1)
                }
                Some(("X", rest)) => extra += &format!("{rest}\n"),
                _ => {}
            }
        }
        src += "end on\n";
        src += &extra;
        // A probe Kontakt rejected (every value measured reads -1000000) must
        // fail here too.
        let measured = std::fs::read_to_string(path.with_extension("measured")).unwrap_or_default();
        let rejected = !measured.is_empty() && measured.lines().all(|l| l.ends_with("\t-1000000"));
        match kontra_ksp::compile(&src, &[]) {
            Err(e) if !rejected => panic!("{}: {e:?}", path.display()),
            Ok(_) if rejected => panic!("{}: Kontakt rejects it", path.display()),
            _ => {}
        }
        seen += 1;
    }
    assert!(seen >= 2);
}

#[test]
fn ui_table_accepts_runtime_range_builtin_expression() {
    let r = Run::new(
        "on init
            make_perfview
            declare ui_table %out_routing[5](1, 1, $NUM_OUTPUT_CHANNELS)
        end on",
    );
    assert_eq!(r.script.controls.len(), 1);
    let set_max = r.host.calls.iter().find(|(action, ints)| {
        *action == Action::SetControlPar
            && ints.get(1).and_then(|&id| r.script.symbol(id as i32))
                == Some("$CONTROL_PAR_MAX_VALUE")
    });
    assert!(
        set_max.is_some(),
        "runtime ui_table range must emit SetControlPar($CONTROL_PAR_MAX_VALUE), calls: {:?}",
        r.host.calls
    );
}
