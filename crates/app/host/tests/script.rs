//! KSP scripts driving the fresh engine, judged by what it plays.
#![cfg(test)]

use std::sync::Arc;

use kontra_engine::{
    Atom, Engine, Event, HostNote, HostPattern, Plan, Region, SampleTime, Timed, Zone,
};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
const FMT: SampleFmt = SampleFmt {
    encoding: Encoding::F32,
    channels: 1,
};

/// A zone on `keys` whose constant level says which zone sounds.
fn zone(store: &mut Store, level: f32, group: u32) -> Zone {
    let frames = 96_000;
    let bytes = (0..frames).flat_map(|_| level.to_le_bytes()).collect();
    let key = BlobKey {
        file: format!("dc{level}").into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: frames,
        loops: Default::default(),
        reverse: false,
    };
    let mut z = Zone::new(region, 60, RATE);
    z.group = group;
    z
}

fn engine(store: &Store, zones: Vec<Zone>, source: &str) -> Engine {
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

/// Reads array files from disk, as the host does.
#[derive(Debug)]
struct Disk;

impl kontra_engine::files::Files for Disk {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }
}

/// [`engine`], its script reading array files from disk.
fn engine_with_files(store: &Store, zones: Vec<Zone>, source: &str) -> Engine {
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let mut plan = Plan::new(zones, 16);
    let mut planned = kontra_host::script::plan(&script, &[], &[]);
    planned.files = Some(Arc::new(Disk));
    plan.scripts = vec![planned];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

fn host(key: u8) -> HostNote {
    HostNote {
        port: 0,
        channel: 0,
        key,
        id: -1,
        clap: true,
    }
}

fn on(key: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: host(key),
            velocity: 1.0,
            tune: 0.0,
        },
    }
}

fn off(key: u8) -> Timed<Event> {
    let pattern = HostPattern {
        port: 0,
        channel: 0,
        key: i32::from(key),
        id: -1,
        clap: true,
    };
    Timed {
        at: SampleTime(0),
        body: Event::NoteOff(pattern),
    }
}

fn cc(controller: u8, value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, controller, value),
    }
}

/// Left level at the end of a 4096-frame block.
fn level(e: &mut Engine, input: &[Timed<Event>]) -> f32 {
    let mut out = vec![[0.0; 2]; 4096];
    e.process(&mut out, input);
    out.last().unwrap()[0]
}

/// `and` / `or` skip their right side once the left decides (Kontakt 8.13,
/// tools/kontakt-oracle/probes/ksp/short_circuit.kspp): the guards here never
/// read `%a[-1]`, and the right side runs when the left leaves it open.
#[test]
fn and_or_skip_their_right_side_once_the_left_decides() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare %a[2] := (0, 1)
            declare $i := -1
        end on
        on note
            disallow_group($ALL_GROUPS)
            if ($i # -1 and %a[$i] = 1)
                allow_group(0)
            end if
            if ($i = -1 or %a[$i] = 0)
                $i := 1
            end if
            if ($i # -1 and %a[$i] = 1)
                allow_group(1)
            end if
        end on",
    );
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    assert_eq!(e.script_faults().first().map(|f| f.out_of_range), Some(0));
}

/// Kontakt's `real_to_int` of a NaN is 42 (measured; `kontra_ksp`'s
/// `NAN_INT`): Dolce's start offset hangs on it.
#[test]
fn a_real_zero_over_zero_converts_as_kontakt_does() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $z := 0
        end on
        on note
            disallow_group($ALL_GROUPS)
            allow_group(real_to_int(int_to_real(127) * int_to_real($z) / int_to_real($z)) - 41)
        end on",
    );
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
}

#[test]
fn the_script_chooses_the_groups_that_play() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
    let mut e = engine(
        &store,
        zones,
        "on note
            disallow_group($ALL_GROUPS)
            allow_group(1)
        end on",
    );
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
}

#[test]
fn an_ignored_note_plays_its_child_until_released() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 72..=72;
    let mut e = engine(
        &store,
        vec![z],
        "on init
            declare $child
        end on
        on note
            ignore_event($EVENT_ID)
            $child := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on
        on release
            message(\"released \" & $EVENT_NOTE)
        end on",
    );
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    assert_eq!(level(&mut e, &[off(60)]), 0.0);
    // The child's own note-off runs the release callback too, after its parent's.
    assert_eq!(e.last_message(), "released 72");
    assert_eq!(e.active_voices(), 0);
}

/// A multi's MIDI player slot runs in front of the sounding slot's own
/// script: the note it makes reaches that script as the slot's own note and
/// plays the zone, while the key it ignored never does.
#[test]
fn a_players_note_plays_through_the_script_after_it() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 72..=72;
    let player = kontra_ksp::compile(
        "on note
            ignore_event($EVENT_ID)
            play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on",
        &[],
    )
    .unwrap();
    let synth = kontra_ksp::compile(
        "on note
            message(\"heard \" & $EVENT_NOTE)
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![z], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.scripts = [player, synth]
        .iter()
        .map(|s| kontra_host::script::plan(s, &[], &[]))
        .collect();
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    assert_eq!(e.last_message(), "heard 72");
    assert_eq!(level(&mut e, &[off(60)]), 0.0);
    assert_eq!(e.active_voices(), 0);
}

/// Una Corda: the script ignores the key's note and plays a child for its
/// length, then ignores the key's release too (it only tracks its own ids).
/// The key is up all the same: the child ends (play_note -1). It held at
/// full level for good before.
#[test]
fn a_child_ends_with_its_key_even_when_the_keys_release_is_ignored() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 72..=72;
    let mut e = engine(
        &store,
        vec![z],
        "on init
            declare $child
        end on
        on note
            ignore_event($EVENT_ID)
            $child := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on
        on release
            if ($EVENT_ID # $child)
                ignore_event($EVENT_ID)
            else
                message(\"released \" & $EVENT_NOTE)
            end if
        end on",
    );
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    assert_eq!(level(&mut e, &[off(60)]), 0.0);
    assert_eq!(e.last_message(), "released 72");
    assert_eq!(e.active_voices(), 0);
}

/// Una Corda's pedal: the child's own release, sent by its key's, is ignored
/// while the pedal is down and the child rings on (native rings 3 s past the
/// key-up); the pedal-up `note_off` ends it.
#[test]
fn a_child_whose_own_release_is_ignored_rings_until_its_note_off() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 72..=72;
    let mut e = engine(
        &store,
        vec![z],
        "on init
            declare $child
        end on
        on note
            ignore_event($EVENT_ID)
            $child := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, -1)
        end on
        on release
            ignore_event($EVENT_ID)
        end on
        on controller
            note_off($child)
        end on",
    );
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3, "held");
    assert_eq!(level(&mut e, &[cc(64, 0)]), 0.0);
    assert_eq!(e.active_voices(), 0);
}

/// CHORUS and Dolce: `on release` waits a millisecond, then plays its
/// release sample on `$EVENT_NOTE` and takes the key out of its legato
/// buffer. Once the ignored key's note left the ledger (a block boundary
/// within the wait) `$EVENT_NOTE` read 0: the key stayed in the buffer,
/// and every release after it played a looped sustain held for good.
#[test]
fn a_callback_knows_its_event_after_a_wait() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let mut e = engine(
        &store,
        vec![z],
        "on note
            ignore_event($EVENT_ID)
        end on
        on release
            wait(100000)
            message($EVENT_NOTE & \",\" & $EVENT_VELOCITY)
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[off(60)]);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "60,127");
}

/// KSP manual: `$EVENT_PAR_ZONE_ID` is the highest zone ID when several
/// zones sound for one event, not the first voice's.
#[test]
fn zone_id_reads_the_highest_sounding_zone() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut high, mut low) = (zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 0));
    (high.id, low.id) = (7, 3);
    let mut e = engine(
        &store,
        vec![low, high],
        "on note
            wait(1000)
            message(get_event_par($EVENT_ID, $EVENT_PAR_ZONE_ID))
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "7");
}

/// KSP manual: `change_vol` mode 2 is absolute (keeping zone volume), so
/// calling it twice sets the level once rather than adding it up.
#[test]
fn change_vol_mode_two_is_absolute() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let mut e = engine(
        &store,
        vec![z],
        "on note
            change_vol($EVENT_ID, -6000, 2)
            change_vol($EVENT_ID, -6000, 2)
            change_pan($EVENT_ID, 300, 2)
            change_pan($EVENT_ID, 300, 2)
            message(get_event_par($EVENT_ID, $EVENT_PAR_VOLUME) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_PAN))
        end on",
    );
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "-6000,300");
}

/// Areia: under the sustain pedal the script keeps its own note playing,
/// and at pedal-up ends each one whose key is up (`%KEY_DOWN` 0: the key,
/// not its sound, KSP manual). A pedalled key read as still down, and the
/// note held for good.
#[test]
fn at_pedal_up_a_script_sees_the_keys_it_held_as_up() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let mut e = engine(
        &store,
        vec![z],
        "on init
            declare $id
            declare $pedal
        end on
        on note
            ignore_event($EVENT_ID)
            $id := play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, 0)
        end on
        on release
            if ($pedal = 0)
                note_off($id)
            end if
        end on
        on controller
            if ($CC_NUM = 64)
                $pedal := %CC[64] / 64
                if ($pedal = 0 and %KEY_DOWN[60] = 0)
                    note_off($id)
                end if
            end if
        end on",
    );
    let pedal = |value| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 64, value),
    };
    assert!((level(&mut e, &[on(60), pedal(127)]) - 0.5).abs() < 1e-3);
    // Key up under the pedal: still sounding.
    assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3);
    assert_eq!(level(&mut e, &[pedal(0)]), 0.0);
    level(&mut e, &[]);
    assert_eq!(e.active_voices(), 0);
}

/// Kontakt runs `on release` at the key-up and again at pedal-up for each
/// note the pedal held, after `on controller` (oracle, sine probe, Kontakt 8:
/// "release,60,cc64=127" at the key-up, "release,60,cc64=0" at pedal-up).
#[test]
fn pedal_up_runs_on_release_again_for_the_notes_it_held() {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine(
        &store,
        Vec::new(),
        "on init
            declare $n
        end on
        on release
            inc($n)
            message($n & \",\" & %CC[64])
        end on",
    );
    level(&mut e, &[cc(64, 127), on(60)]);
    level(&mut e, &[off(60)]);
    assert_eq!(e.last_message(), "1,127");
    level(&mut e, &[cc(64, 0)]);
    assert_eq!(e.last_message(), "2,0");
}

/// `%CC_TOUCHED` marks the controller that changed: Pacific releases its
/// pedalled notes only when CC 64 is the one (it read 0 before, unanswered).
#[test]
fn a_controller_callback_sees_which_controller_was_touched() {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine(
        &store,
        Vec::new(),
        "on controller
            message(%CC_TOUCHED[64] & \",\" & %CC_TOUCHED[1])
        end on",
    );
    let cc = |n, value| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, n, value),
    };
    level(&mut e, &[cc(64, 0)]);
    assert_eq!(e.last_message(), "1,0");
    level(&mut e, &[cc(1, 90)]);
    assert_eq!(e.last_message(), "0,1");
}

#[test]
fn wait_starts_a_note_on_its_exact_sample_at_any_block_size() {
    let source = "on note
        ignore_event($EVENT_ID)
        wait(10000)
        play_note($EVENT_NOTE, 127, 0, -1)
    end on";
    for block in [64, 100, 480, 1024] {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store, 0.5, 0);
        let mut e = engine(&store, vec![z], source);
        let mut rendered = Vec::new();
        let mut input = vec![on(60)];
        while rendered.len() < 2048 {
            let mut out = vec![[0.0; 2]; block];
            e.process(&mut out, &input);
            input.clear();
            rendered.extend(out.iter().map(|f| f[0]));
        }
        let onset = rendered.iter().position(|&v| v != 0.0);
        assert_eq!(onset, Some(480), "block {block}");
    }
}

#[test]
fn the_controller_callback_sees_and_can_swallow_a_controller() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut low = zone(&mut store, 0.25, 0);
    low.start = vec![(kontra_engine::ir::Join::And, Atom::Cc(1, 0..=63))];
    let mut high = zone(&mut store, 0.5, 0);
    high.start = vec![(kontra_engine::ir::Join::And, Atom::Cc(1, 64..=127))];
    let mut e = engine(
        &store,
        vec![low, high],
        "on controller
            message(%CC[$CC_NUM])
            if ($CC_NUM = 1)
                ignore_controller
            end if
        end on",
    );
    let cc = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 1, 100),
    };
    let got = level(&mut e, &[cc, on(60)]);
    assert!((got - 0.25).abs() < 1e-3);
    assert_eq!(e.last_message(), "100");
}

#[test]
fn a_script_bypass_takes_a_playing_voices_filter_out() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    // A high pass a route moves runs per voice; it blocks the zone's DC.
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::High,
            hz: 1000.0,
            stages: 1,
            ladder: None,
            damping: [1.4, 1.4, 1.4],
            gain: 1.0,
            octaves: 1.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].mods = vec![ir::Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::Controller(74),
            ir::ParamAddr::FilterCutoff { insert: 0 },
            0.0,
        ),
    }];
    let script = kontra_ksp::compile(
        "on controller
            set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 1, 0, 0, -1)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!(level(&mut e, &[on(60)]).abs() < 1e-3, "filtered");
    let cc = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 1, 100),
    };
    let open = level(&mut e, &[cc]);
    assert!((open - 0.5).abs() < 1e-3, "bypassed: {open}");
}

/// A bypass write is a flag, not a normalized parameter: `abs(0) - 1 = -1`
/// must bypass a playing voice's filter. Clamping to 0..1_000_000 turned -1
/// into 0, which `EffectPar::Bypass` reads as active.
#[test]
fn a_script_bypass_flag_accepts_minus_one_from_abs_zero() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::High,
            hz: 1000.0,
            stages: 1,
            ladder: None,
            damping: [1.4, 1.4, 1.4],
            gain: 1.0,
            octaves: 1.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.groups[0].mods = vec![ir::Mod {
        name: String::new(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::Controller(74),
            ir::ParamAddr::FilterCutoff { insert: 0 },
            0.0,
        ),
    }];
    let script = kontra_ksp::compile(
        "on controller
            set_engine_par($ENGINE_PAR_EFFECT_BYPASS, abs(0) - 1, 0, 0, -1)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!(level(&mut e, &[on(60)]).abs() < 1e-3, "filtered");
    let cc = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 1, 100),
    };
    let open = level(&mut e, &[cc]);
    assert!((open - 0.5).abs() < 1e-3, "bypassed: {open}");
}

/// A group waveshaper bypassed at load clips each voice once a script
/// switches it on.
#[test]
fn a_script_switches_on_a_waveshaper_bypassed_at_load() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Shaper(ir::Shaper {
            pre_lowpass_hz: None,
            curve: ir::DriveCurve::Soft(1.0),
            lowpass_hz: None,
            highpass_hz: None,
            sections: ir::Sections::NONE,
        }),
        bypass: true,
        output: 1.0,
        dry: 0.0,
    })];
    let script = kontra_ksp::compile(
        "on controller
            set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 0, 0, 0, -1)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let dry = level(&mut e, &[on(60)]);
    assert!((dry - 0.5).abs() < 1e-3, "bypassed: {dry}");
    let cc = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 1, 100),
    };
    level(&mut e, &[cc]);
    // 0.5 at four times the gain, then `2|x| − x²`: full scale.
    let on = level(&mut e, &[]);
    assert!((on - 1.0).abs() < 1e-2, "switched on: {on}");
}

/// Areia's script runs its init and note callbacks on the engine without faults.
#[test]
fn areia_runs_on_the_engine() {
    let path = "/data/dev/workspace/PluginArtifacts/layer-onset-20261024/areia-scripts/778d5bb709976a72.ksp";
    let Ok(source) = std::fs::read_to_string(path) else {
        return;
    };
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine(&store, Vec::new(), &source);
    for key in [48, 60, 72] {
        level(&mut e, &[on(key)]);
        level(&mut e, &[off(key)]);
    }
    let faults = e.script_faults()[0];
    eprintln!("areia: {faults:?}, stats {:?}", e.stats());
    eprintln!("areia unhandled: {:?}", e.unhandled_actions());
    assert_eq!(faults.bad_code, 0);
    assert_eq!(faults.stack_overflow, 0);
}

/// Saved control values are restored after init and read back through the control store.
#[test]
fn a_script_reads_its_restored_controls() {
    let source = "on init
            declare ui_switch $on
            declare %ids[1]
            %ids[0] := get_ui_id($on)
            make_persistent($on)
        end on
        on note
            message(get_control_par(%ids[0], $CONTROL_PAR_VALUE))
            set_control_par(%ids[0], $CONTROL_PAR_VALUE, 0)
            message(get_control_par(%ids[0], $CONTROL_PAR_VALUE) & \" \" & $on)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &["$on 1".into()], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "0 0");
    assert_eq!(e.stats().messages, 2);
}

/// A menu saves the index of its entry, not its value: Afflatus' wallpaper
/// menu (entries valued 1..=7) saves 5 for its sixth entry, Hunter.
#[test]
fn a_saved_menu_restores_the_entry_at_its_index() {
    let source = "on init
            declare ui_menu $look
            add_menu_item($look, \"Default\", 1)
            add_menu_item($look, \"Hunter\", 6)
            make_persistent($look)
            declare ui_menu $read
            add_menu_item($read, \"Off\", -1)
            add_menu_item($read, \"Group 0\", 0)
            make_persistent($read)
            read_persistent_var($read)
            declare $at_init
            $at_init := $read
        end on
        on note
            message($look & \" \" & $at_init & \" \" & $read)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    let saved = ["$look 1".into(), "$read 0".into()];
    plan.scripts = vec![kontra_host::script::plan(&script, &saved, &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "6 -1 -1");
}

/// `read_persistent_var` reloads a saved text array at once, mid-init
/// ("instantly reloads", KSP manual: Areia sets its articulation labels
/// from one); `get_font_id` numbers pictures past the built-in fonts and
/// `show_library_tab` does nothing.
#[test]
fn a_saved_text_array_reads_back_mid_init_and_fonts_get_ids() {
    let source = "on init
            declare !names[2]
            make_persistent(!names)
            read_persistent_var(!names)
            declare @at_init
            @at_init := !names[1]
            declare $f
            declare $g
            declare $h
            declare $n
            $f := get_font_id(\"font_a\")
            $g := get_font_id(\"font_b\")
            $h := get_font_id(\"font_a\")
            $n := get_font_id(\"7\")
            show_library_tab()
        end on
        on note
            message(@at_init & \" \" & $f & \" \" & $g & \" \" & $h & \" \" & $n)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    let saved = ["!names Spiccato\nSustained".into()];
    plan.scripts = vec![kontra_host::script::plan(&script, &saved, &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "Sustained 6789 6790 6789 7");
    assert_eq!(e.font(0, 6790), Some("font_b"));
}

/// `set_control_par_arr` writes a table's step and `get_control_par_arr`
/// reads it back (Shreddage draws its velocity curve so); a step past the
/// table writes nothing.
#[test]
fn a_script_draws_a_table_step_by_step() {
    let source = "on init
            declare ui_table %t[4] (2, 2, 100)
            set_control_par_arr(get_ui_id(%t), $CONTROL_PAR_VALUE, 42, 2)
            set_control_par_arr(get_ui_id(%t), $CONTROL_PAR_VALUE, 9, 4)
            declare $back
            $back := get_control_par_arr(get_ui_id(%t), $CONTROL_PAR_VALUE, 2)
        end on
        on note
            message(%t[2] & \" \" & $back & \" \" & %t[3])
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "42 42 0");
}

/// An output menu lists the engine's outputs by Kontakt's names.
#[test]
fn output_channels_have_kontakts_names() {
    let source = "on init
            declare @names
            @names := output_channel_name(0) & \"|\" & output_channel_name(1) & \"|\" & output_channel_name(-1)
        end on
        on note
            message(@names)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "Out 1|Out 2|");
}

/// A new menu holds its first entry's value (Kontakt 8.13 oracle: entries
/// 10, 20, 30 read 10; Mono & Glide's "Off" -1 reads -1).
#[test]
fn a_new_menu_holds_its_first_entrys_value() {
    let source = "on init
            declare ui_menu $m
            add_menu_item($m, \"a\", 10)
            add_menu_item($m, \"b\", 20)
            declare $at_init
            $at_init := $m
        end on
        on note
            message($at_init & \" \" & $m)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "10 10");
}

#[test]
fn a_script_finds_a_modulation_by_name_and_drives_it() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].mods = vec![ir::Mod {
        name: "Dyn".into(),
        slot: 3,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Controller(110), ir::ParamAddr::Volume, 0.0)
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
    }];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_MOD_TARGET_INTENSITY, 1000000, 0, find_mod(0, \"Dyn\"), -1)
            set_controller(110, 64)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Full intensity: the level follows the controller linearly.
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.5 * 64.0 / 127.0).abs() < 1e-3, "{l}");
}

#[test]
fn a_script_finds_a_modulator_that_carries_no_route() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].routes = vec![ir::Routes {
        slot: 33,
        name: "Phase_P1".into(),
        names: vec![String::new()],
        depths: vec![0.0],
    }];
    let script = kontra_ksp::compile(
        "on init
            message(find_mod(0, \"Phase_P1\") & \" \" & get_mod_idx(0, \"Phase_P1\") ...
                & \" \" & find_mod(0, \"none\") & \" \" & get_mod_idx(0, \"none\") ...
                & \" \" & $NI_NOT_FOUND)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Real Kontakt 8: a miss is 0 for find_mod, $NI_NOT_FOUND (-100) for get_mod_idx.
    assert_eq!(e.last_message(), "33 33 0 -100 -100");
}

/// Kontakt 8.13.1 (probes/find_mod_index.lua, ni_not_found.lua): `get_target_idx`
/// is the target's slot among its modulator's targets, `$NI_NOT_FOUND` for a
/// miss: ANALOG STRINGS' LFO_P1 (slot 3) answers 3 for LFO_RES_F1_P1, its
/// fourth target (the other three names stand in), and -100 for "nope".
#[test]
fn get_target_idx_is_the_targets_slot_of_its_modulator() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].routes = vec![ir::Routes {
        slot: 3,
        name: "LFO_P1".into(),
        names: ["LFO_PITCH", "LFO_VOL", "LFO_PAN", "LFO_RES_F1_P1"]
            .map(String::from)
            .to_vec(),
        depths: vec![0.0; 4],
    }];
    let script = kontra_ksp::compile(
        "on init
            message(get_target_idx(0, get_mod_idx(0, \"LFO_P1\"), \"LFO_RES_F1_P1\") ...
                & \" \" & get_target_idx(0, 3, \"nope\") & \" \" & get_target_idx(0, 9, \"LFO_VOL\"))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "3 -100 -100");
}

#[test]
fn route_intensities_follow_kontakts_laws() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let route = |target| ir::Mod {
        name: "LFO".into(),
        slot: 3,
        target,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Controller(110), ir::ParamAddr::Volume, 0.5)
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
    };
    plan.groups[0].mods = vec![route(1), route(0)];
    let script = kontra_ksp::compile(
        "on init
            declare $a
            declare $b
            set_engine_par($ENGINE_PAR_MOD_TARGET_INTENSITY, 500000, 0, 3, 1)
            $a := get_engine_par($ENGINE_PAR_MOD_TARGET_INTENSITY, 0, 3, 1)
            set_engine_par($ENGINE_PAR_INTMOD_INTENSITY, 250000, 0, 3, -1)
            $b := get_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 3, 0)
            message($a & \" \" & $b & \" \" & get_engine_par($ENGINE_PAR_RELEASE_TRIGGER, 0, 0, -1))
            set_controller(110, 0)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Real Kontakt 8 (probes/mod_par_laws.lua): the knob's depth is x², the
    // bipolar writers' (2x − 1)³; generic -1 is route 0.
    assert_eq!(e.last_message(), "500000 250000 0");
    // Route 1 at depth 0.25 and route 0 at -0.125 (inverted):
    // at CC=0, route 1 attenuates to 0.75 and inverted route 0 stays at 1.0 (never boosts).
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.5 * 0.75 * 1.0).abs() < 1e-3, "{l}");
    // At CC=127, route 1 is 1.0 and inverted route 0 attenuates to 1 - 0.125 = 0.875.
    level(&mut e, &[cc(110, 127)]);
    for _ in 0..10 {
        level(&mut e, &[]);
    }
    let hi = level(&mut e, &[]);
    assert!((hi - 0.5 * 1.0 * 0.875).abs() < 1e-3, "{hi}");
}

/// The reference 8.13 (disp_sweep.py GET/AT, 2026-11-25): a start criterion
/// reads what the group holds and drops a set; the voice group keeps a set;
/// `POST_FX_SLOT` reads 0; an index or group the instrument lacks reads 0;
/// none shows a text.
#[test]
fn a_script_reads_a_groups_start_criteria_and_keeps_only_its_voice_group() {
    use kontra_engine::ir::held_key;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].held = vec![
        (0, held_key("$ENGINE_PAR_START_CRITERIA_MODE"), 3),
        (-1, held_key("$ENGINE_PAR_VOICE_GROUP"), 1),
    ];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 1, 0, 0, -1)
            set_engine_par($ENGINE_PAR_VOICE_GROUP, 2, 0, -1, -1)
            message(get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, 0, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_START_CRITERIA_MODE, 0, -1, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_VOICE_GROUP, 0, -1, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_POST_FX_SLOT, 0, -1, -1) & \" \" ...
                & get_engine_par($ENGINE_PAR_VOICE_GROUP, 9, -1, -1) & \"|\" ...
                & get_engine_par_disp($ENGINE_PAR_VOICE_GROUP, 0, -1, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "3 0 2 0 0|");
}

/// Every group row of the reference 8.13's set → read table
/// (docs/re/kontakt-bindings/engine_par_clamp.tsv, `Group`: par, value set,
/// index, value held before, value read after): a start criterion drops
/// every set, the voice group keeps any value unclamped, `POST_FX_SLOT`
/// stays 0.
#[test]
fn a_groups_controls_take_sets_as_kontakt_takes_them() {
    use kontra_engine::ir::held_key;
    let table = include_str!("../../../../docs/re/kontakt-bindings/engine_par_clamp.tsv");
    let rows: Vec<Vec<&str>> = table
        .lines()
        .map(|l| l.split('\t').collect())
        .filter(|r: &Vec<&str>| r.first() == Some(&"Group"))
        .collect();
    assert!(rows.len() >= 13 * 9, "{}", rows.len());
    let int = |s: &str| s.parse::<i32>().unwrap();
    for r in &rows {
        let (par, value, index, before, after) = (r[3], int(r[4]), int(r[6]), int(r[8]), int(r[9]));
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let at = i8::try_from(index).unwrap();
        if par == "$ENGINE_PAR_TRACKING" {
            plan.groups[0].keytrack = f64::from(before);
        } else {
            plan.groups[0].held = vec![(at, held_key(par), before)];
        }
        let source = format!(
            "on init\n set_engine_par({par}, {value}, 0, {index}, -1)\n \
             message(get_engine_par({par}, 0, {index}, -1))\nend on"
        );
        let script = kontra_ksp::compile(&source, &[]).unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(e.last_message(), after.to_string(), "{par} set {value}");
    }
}

#[test]
fn a_script_sets_the_stages_of_a_routed_ahdsr() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let point = |ms, level| ir::Breakpoint {
        ms,
        level,
        curve: 0.0,
    };
    let g = &mut plan.groups[0];
    g.envelopes = vec![ir::Breakpoints {
        start: 0.0,
        points: vec![
            point(500.0, 1.0),
            point(0.0, 1.0),
            point(500.0, 1.0),
            point(10.0, 0.0),
        ],
        sustain: Some(2),
        loop_from: None,
        stages: true,
    }];
    // A flex envelope of the same shape at slot 1: no stages to set.
    let flex = ir::Breakpoints {
        stages: false,
        ..g.envelopes[0].clone()
    };
    g.envelopes.push(flex);
    g.mods = vec![ir::Mod {
        name: "ENV_AHDSR".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::Volume, 1.0)
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
    }];
    g.mods.push(ir::Mod {
        name: "ENV_FLEX".into(),
        slot: 1,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Envelope(1), ir::ParamAddr::Pan, 0.0),
    });
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_ATTACK, 600000, 0, 1, -1)
            set_engine_par($ENGINE_PAR_ATTACK, 0, 0, 0, -1)
            set_engine_par($ENGINE_PAR_DECAY, 0, 0, 0, -1)
            set_engine_par($ENGINE_PAR_SUSTAIN, 500000, 0, 0, -1)
            set_engine_par($ENGINE_PAR_RELEASE, 250000, 0, 0, -1)
            message(get_engine_par($ENGINE_PAR_SUSTAIN, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_RELEASE, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_ATTACK, 0, 1, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // Real Kontakt (probes/flex_stage_writes.lua): a flex reads 0.
    assert_eq!(e.last_message(), "500000 250000 0");
    // No attack or decay: the note sits at the sustain level, 0.5³.
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.5 * 0.125).abs() < 1e-3, "{l}");
}

#[test]
fn script_knobs_set_effect_and_lfo_controls_through_their_laws() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let g = &mut plan.groups[0];
    g.lfos = vec![ir::Lfo {
        wave: ir::Wave::Multi {
            weights: [0.0; 6],
            width: 0.5,
            normalize: true,
        },
        rate: ir::Rate::Hz(1.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: ir::Clock::Voice,
    }];
    g.mods = vec![ir::Mod {
        name: "LFO".into(),
        slot: 3,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
    }];
    g.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Crush(ir::Crush {
            rate: 1.0,
            bits: 16.0,
            noise: 0.0,
            noise_tone: 1.0,
            converter: None,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_LFO_SINE, 865000, 0, 3, -1)
            set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 390018, 0, 3, -1)
            set_engine_par($ENGINE_PAR_BITS, 500000, 0, 0, -1)
            set_engine_par($ENGINE_PAR_INTMOD_PULSEWIDTH, 193000, 0, 3, -1)
            message(get_engine_par($ENGINE_PAR_LFO_SINE, 0, 3, -1) & \" \" & get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1) & \" \" & get_engine_par($ENGINE_PAR_BITS, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_INTMOD_PULSEWIDTH, 0, 3, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "865000 390018 500000 193000");
}

#[test]
fn num_groups_counts_zoneless_groups_and_a_bus_volume_reads_its_gain() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let g = plan.groups[0].clone();
    plan.groups.extend([g.clone(), g]);
    let mut bus = plan.buses[0].clone();
    // ANALOG STRINGS' bus 2 in Kontakt: knob 593624, saved gain 0.8367.
    bus.gain = (593_624.0f64 / 629_960.524_947_436_1).powi(3) as f32;
    plan.buses.push(bus);
    let script = kontra_ksp::compile(
        "on init
            declare $before
            $before := get_engine_par($ENGINE_PAR_VOLUME, -1, -1, 1024)
            set_engine_par($ENGINE_PAR_VOLUME, 525135, -1, -1, 1024)
            message($NUM_GROUPS & \" \" & $before & \" \" & get_engine_par($ENGINE_PAR_VOLUME, -1, -1, 1024))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "3 593624 525135");
}

#[test]
fn a_stepped_lfos_rate_knob_sets_a_whole_count() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let g = &mut plan.groups[0];
    g.lfos = vec![ir::Lfo {
        wave: ir::Wave::Sine,
        rate: ir::Rate::Steps {
            beats: 1.0 / 6.0,
            count: 24.0,
        },
        phase: 0.0,
        fade_ms: 0.0,
        clock: ir::Clock::Voice,
    }];
    g.mods = vec![ir::Mod {
        name: "LFO".into(),
        slot: 3,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
    }];
    // 48 / (0.010415 · 20465^0.5) Hz = 32.2: count 32, read back as 500679.
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
            message(get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "500679");
}

#[test]
fn slot_knobs_move_a_filters_fields_through_the_slots_own_laws() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let filter = Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 300.0,
            stages: 1,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    });
    plan.groups[0].inserts = vec![filter.clone()];
    plan.inserts = vec![None, filter.clone()];
    let mut bus = plan.buses[0].clone();
    bus.inserts = vec![filter];
    plan.buses.push(bus);
    let law = |at, slot, knob, field, law| ir::SlotLaw {
        at,
        slot,
        knob,
        field,
        law,
    };
    let (group, inserts) = (ir::RackAt::Group(0), ir::RackAt::Inserts);
    let (cutoff, resonance) = (ir::SlotKnob::Cutoff, ir::SlotKnob::Resonance);
    plan.slot_laws = vec![
        law(
            group,
            0,
            cutoff,
            ir::EffectParam::FilterHz,
            ir::Law::Exp {
                lo: 100.0,
                hi: 10_000.0,
            },
        ),
        law(
            group,
            0,
            resonance,
            ir::EffectParam::FilterDamping(0),
            ir::Law::Linear { lo: 2.0, hi: 0.1 },
        ),
        law(
            group,
            0,
            resonance,
            ir::EffectParam::FilterGain,
            ir::Law::Linear { lo: 1.0, hi: 0.5 },
        ),
        law(
            ir::RackAt::Bus(0),
            0,
            cutoff,
            ir::EffectParam::FilterHz,
            ir::Law::Linear {
                lo: 20.0,
                hi: 20_000.0,
            },
        ),
        law(
            inserts,
            1,
            cutoff,
            ir::EffectParam::FilterHz,
            ir::Law::Linear {
                lo: 20.0,
                hi: 20_000.0,
            },
        ),
    ];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_CUTOFF, 500000, 0, 0, -1)
            set_engine_par($ENGINE_PAR_RESONANCE, 250000, 0, 0, -1)
            set_engine_par($ENGINE_PAR_CUTOFF, 750000, -1, 1, 1)
            set_engine_par($ENGINE_PAR_CUTOFF, 250000, -1, 0, 1024)
            message(get_engine_par($ENGINE_PAR_CUTOFF, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_RESONANCE, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_CUTOFF, -1, 1, 1) & \" \" & get_engine_par($ENGINE_PAR_CUTOFF, -1, 0, 1024))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "500000 250000 750000 250000");
}

/// `EFFECT_SUBTYPE` switches a filter to a shape its slot offers: the
/// resonance moves to the new last stage, the first goes critically damped.
#[test]
fn effect_subtype_switches_a_filter_to_its_slots_shape() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(ir::Filter {
            pass: ir::Pass::Low,
            hz: 300.0,
            stages: 1,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let law = |knob, field, law| ir::SlotLaw {
        at: ir::RackAt::Group(0),
        slot: 0,
        knob,
        field,
        law,
    };
    plan.slot_laws = vec![
        law(
            ir::SlotKnob::Resonance,
            ir::EffectParam::FilterLastDamping,
            ir::Law::Linear { lo: 2.0, hi: 0.1 },
        ),
        // Read the first stage and the gain back.
        law(
            ir::SlotKnob::Attack,
            ir::EffectParam::FilterDamping(0),
            ir::Law::Linear { lo: 2.0, hi: 0.0 },
        ),
        law(
            ir::SlotKnob::Release,
            ir::EffectParam::FilterGain,
            ir::Law::Linear { lo: 0.0, hi: 1.0 },
        ),
    ];
    plan.slot_shapes.slots = vec![(ir::RackAt::Group(0), 0)];
    plan.slot_shapes.shapes = vec![ir::SlotShape {
        id: 103,
        filter: ir::Filter {
            pass: ir::Pass::Low,
            hz: 300.0,
            stages: 2,
            ladder: None,
            damping: [2.0; 3],
            gain: 1.0,
            octaves: 0.0,
            q_octaves: 0.0,
            band_2v1: false,
        },
        laws: Vec::new().into(),
    }];
    // A shape with its own resonance law: the gain falls as it rises.
    let mut own = plan.slot_shapes.shapes[0].clone();
    own.id = 58;
    own.laws = vec![(
        ir::SlotKnob::Resonance,
        ir::EffectParam::FilterGain,
        ir::Law::Linear { lo: 1.0, hi: 0.0 },
    )]
    .into();
    plan.slot_shapes.shapes.push(own);
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_RESONANCE, 250000, 0, 0, -1)
            declare @s
            @s := get_engine_par($ENGINE_PAR_COMP_ATTACK, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 999, 0, 0, -1)
            @s := @s & get_engine_par($ENGINE_PAR_COMP_ATTACK, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 103, 0, 0, -1)
            @s := @s & get_engine_par($ENGINE_PAR_COMP_ATTACK, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_RESONANCE, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 58, 0, 0, -1)
            message(@s & get_engine_par($ENGINE_PAR_RESONANCE, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_COMP_DECAY, 0, 0, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "237500 237500 0 250000 250000 750000");
}

/// A switch to a shape with its own cutoff law (AR → Daft, say) keeps the
/// cutoff setting and moves the Hz to the new law.
#[test]
fn effect_subtype_keeps_the_cutoff_setting_through_the_new_law() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let filter = ir::Filter {
        pass: ir::Pass::Low,
        hz: 300.0,
        stages: 1,
        ladder: None,
        damping: [2.0; 3],
        gain: 1.0,
        octaves: 0.0,
        q_octaves: 0.0,
        band_2v1: false,
    };
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Filter(filter),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let hz = |knob, lo, hi| ir::SlotLaw {
        at: ir::RackAt::Group(0),
        slot: 0,
        knob,
        field: ir::EffectParam::FilterHz,
        law: ir::Law::Linear { lo, hi },
    };
    // The delay-time knob reads the Hz back.
    plan.slot_laws = vec![
        hz(ir::SlotKnob::Cutoff, 100.0, 1100.0),
        hz(ir::SlotKnob::DelayTime, 0.0, 10_000.0),
    ];
    let own = (
        ir::SlotKnob::Cutoff,
        ir::EffectParam::FilterHz,
        ir::Law::Linear {
            lo: 1000.0,
            hi: 2000.0,
        },
    );
    plan.slot_shapes.slots = vec![(ir::RackAt::Group(0), 0)];
    plan.slot_shapes.shapes = vec![ir::SlotShape {
        id: 70,
        filter,
        laws: vec![own].into(),
    }];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_CUTOFF, 500000, 0, 0, -1)
            declare @s
            @s := get_engine_par($ENGINE_PAR_DL_TIME, 0, 0, -1) & \" \"
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 70, 0, 0, -1)
            message(@s & get_engine_par($ENGINE_PAR_CUTOFF, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_DL_TIME, 0, 0, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "60000 500000 150000");
}

#[test]
fn a_script_sends_a_note_its_modulation_value() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].mods = vec![ir::Mod {
        name: "From script".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Script(1), ir::ParamAddr::Volume, 1.0)
            .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
    }];
    let script = kontra_ksp::compile(
        "on note
            set_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_ID, 250000, 1)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.5 * 0.25).abs() < 1e-3, "{l}");
}

#[test]
fn a_note_played_in_one_slot_passes_the_slots_after_it() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    let slot = |source: &str| {
        kontra_host::script::plan(&kontra_ksp::compile(source, &[]).unwrap(), &[], &[])
    };
    plan.scripts = vec![
        slot(
            "on note
                ignore_event($EVENT_ID)
                play_note($EVENT_NOTE, $EVENT_VELOCITY, 0, -1)
            end on",
        ),
        slot(
            "on note
                if (get_event_par($EVENT_ID, $EVENT_PAR_SOURCE) = $CURRENT_SCRIPT_SLOT - 1)
                    disallow_group($ALL_GROUPS)
                    allow_group(1)
                end if
            end on",
        ),
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // One note sounds, the played one, in the group the second slot chose.
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
}

#[test]
fn a_listener_timer_runs_its_callback() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $played
            set_listener($NI_SIGNAL_TIMER_MS, 20000)
        end on
        on listener
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_MS and $played = 0)
                $played := 1
                play_note(60, 127, 0, 0)
            end if
        end on",
    );
    // 4096 frames is 85 ms: the 20 ms timer has fired and its note sounds.
    assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
}

#[test]
fn millisecond_and_beat_timers_run_side_by_side_and_keep_their_signal() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $ms
            declare $beat
            set_listener($NI_SIGNAL_TIMER_MS, 10000)
            set_listener($NI_SIGNAL_TIMER_BEAT, 24)
            { Changed before the first firing: one schedule, not two. }
            change_listener_par($NI_SIGNAL_TIMER_MS, 10000)
        end on
        on listener
            wait(1)
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_MS)
                inc($ms)
            end if
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TIMER_BEAT)
                inc($beat)
            end if
            message($ms & \" \" & $beat)
        end on",
    );
    // 4096 frames is 85 ms: 8 millisecond firings and, at 120 bpm (20.8 ms
    // per 24th of a quarter), 4 beat firings, each signal surviving the wait.
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "8 4");
}

/// The callback-type and signal numbers scripts compare against are the
/// measured ones (probes/callback_constants.lua).
#[test]
fn callback_types_and_signals_carry_the_measured_numbers() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            message($NI_CALLBACK_TYPE & \" \" & $NI_SIGNAL_TIMER_MS & \" \" & $NI_SIGNAL_TRANSP_START & \" \" & $NI_BUS_OFFSET)
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "5 3 1 1024");
}

#[test]
fn the_transport_starts_the_listener_and_answers_its_queries() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            set_listener($NI_SIGNAL_TRANSP_START, 1)
        end on
        on listener
            if ($NI_SIGNAL_TYPE = $NI_SIGNAL_TRANSP_START)
                message($NI_TRANSPORT_RUNNING & \" \" & $NI_SONG_POSITION & \" \" ...
                    & ms_to_ticks(500000) & \" \" & ticks_to_ms(480) & \" \" ...
                    & $SIGNATURE_NUM & \"/\" & $SIGNATURE_DENOM & \" \" & $DURATION_BAR)
            end if
        end on
        on note
            message($NI_SONG_POSITION)
        end on",
    );
    // 120 bpm: a quarter is 500 ms and 960 ticks; a 3/4 bar is 1.5 s.
    e.set_transport(kontra_engine::Play::Running, 2.0, (3, 4));
    assert_eq!(e.last_message(), "1 1920 960 250000 3/4 1500000");
    // 4096 frames at 120 bpm move the song on 163.84 ticks.
    level(&mut e, &[]);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "2083");
}

#[test]
fn a_pgs_key_carries_a_value_between_slots() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    let slot = |source: &str| {
        kontra_host::script::plan(&kontra_ksp::compile(source, &[]).unwrap(), &[], &[])
    };
    plan.scripts = vec![
        slot(
            "on init
                pgs_create_key(GROUP, 1)
                pgs_set_key_val(GROUP, 0, 1)
            end on",
        ),
        slot(
            "on init
                declare $group
            end on
            on pgs_changed
                $group := pgs_get_key_val(GROUP, 0)
            end on
            on note
                disallow_group($ALL_GROUPS)
                allow_group($group)
            end on",
        ),
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // `on pgs_changed` runs a sample after the write.
    level(&mut e, &[]);
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
}

#[test]
fn a_script_sets_a_send_effects_wet_and_dry_levels() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Gain(2.0),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    // Wet off, dry at unity (396851): only the dry path passes.
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_SEND_EFFECT_OUTPUT_GAIN, 0, -1, 0, $NI_INSERT_BUS)
            set_engine_par($ENGINE_PAR_SEND_EFFECT_DRY_LEVEL, 396851, -1, 0, $NI_INSERT_BUS)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.5).abs() < 1e-3, "{l}");
}

/// `$NI_BUS_OFFSET + n` puts a group on bus n; −1 puts it back on the main bus.
#[test]
fn a_script_moves_a_group_onto_a_bus() {
    use kontra_engine::Bus;
    let play = |set: &str| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        plan.buses.push(Bus {
            name: "Room".into(),
            gain: 0.5,
            pan: 0.0,
            inserts: Vec::new(),
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            enabled: true,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        });
        let script = kontra_ksp::compile(
            &format!(
                "on init
                    set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET, 0, -1, -1)
                    {set}
                    message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, -1, -1))
                end on"
            ),
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        (level(&mut e, &[on(60)]), e.last_message().to_owned())
    };
    let (l, read) = play("");
    assert!(
        (l - 0.25).abs() < 1e-3 && read == "1024",
        "on the bus: {l} {read}"
    );
    let (l, read) = play("set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -1, 0, -1, -1)");
    assert!(
        (l - 0.5).abs() < 1e-3 && read == "-1",
        "on the main bus: {l} {read}"
    );
}

/// `set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, n, -1, -1, $NI_BUS_OFFSET + b)`
/// in `on init` routes bus b to stem n: the engine grows that stem, the bus
/// plays only there, and the script reads both back.
#[test]
fn a_script_routes_a_bus_to_another_output() {
    use kontra_engine::Bus;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.buses.push(Bus {
        name: "Room".into(),
        ..plan.buses[0].clone()
    });
    let stem = 2;
    let script = kontra_ksp::compile(
        &format!(
            "on init
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, $NI_BUS_OFFSET, 0, -1, -1)
                set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, {stem}, -1, -1, $NI_BUS_OFFSET)
                message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, -1, -1, $NI_BUS_OFFSET))
            end on"
        ),
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), stem.to_string());
    assert_eq!(e.output_count(), stem + 1);
    let mut bufs = vec![vec![[0.0_f32; 2]; 4096]; stem + 1];
    let mut outs: Vec<&mut [[f32; 2]]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
    e.process_multi(&mut outs, &[on(60)]);
    let last: Vec<f32> = bufs.iter().map(|b| b.last().unwrap()[0]).collect();
    for (n, &l) in last.iter().enumerate() {
        if n == stem {
            assert!((l - 0.5).abs() < 1e-3, "stem {n}: {last:?}");
        } else {
            assert!(l.abs() < 1e-6, "stem {n} silent: {last:?}");
        }
    }
}

/// A group's output channel (`$ENGINE_PAR_OUTPUT_CHANNEL` 1..15) routes its
/// voices directly to that stereo output stem, and -1 back to the main bus;
/// Modern & Massive's per-mic output selectors use this.
#[test]
fn a_script_routes_a_group_to_an_output_stem() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 1, 0, -1, -1)
            message(get_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 0, -1, -1))
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![z], 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "1");
    assert_eq!(e.output_count(), 16);
    let mut bufs = vec![vec![[0.0_f32; 2]; 4096]; 2];
    let mut outs: Vec<&mut [[f32; 2]]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
    e.process_multi(&mut outs, &[on(60)]);
    let last: Vec<f32> = bufs.iter().map(|b| b.last().unwrap()[0]).collect();
    assert!(last[0].abs() < 1e-6, "main silent: {last:?}");
    assert!((last[1] - 0.5).abs() < 1e-3, "stem 1: {last:?}");
}

/// Moving a group's output after init (`on ui_control` on GGD's output
/// menus) reaches the same direct output stem at once.
#[test]
fn a_script_moves_a_group_to_an_output_stem_after_init() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let script = kontra_ksp::compile(
        "on note
            set_engine_par($ENGINE_PAR_OUTPUT_CHANNEL, 1, 0, -1, -1)
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![z], 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut bufs = vec![vec![[0.0_f32; 2]; 4096]; 2];
    let mut outs: Vec<&mut [[f32; 2]]> = bufs.iter_mut().map(Vec::as_mut_slice).collect();
    e.process_multi(&mut outs, &[on(60)]);
    let last: Vec<f32> = bufs.iter().map(|b| b.last().unwrap()[0]).collect();
    assert!(last[0].abs() < 1e-6, "main silent: {last:?}");
    assert!((last[1] - 0.5).abs() < 1e-3, "stem 1: {last:?}");
}

/// What a script reads back from its menus, texts and keys (probes/menu_readback.lua).
#[test]
fn a_script_reads_back_its_menus_texts_and_keys() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let e = engine(
        &store,
        zones,
        "on init
            declare ui_menu $m
            declare ui_label $l(1, 1)
            declare $id
            add_menu_item($m, \"a\", 10)
            add_menu_item($m, \"bb\", 20)
            add_menu_item($m, \"ccc\", 30)
            $id := get_ui_id($m)
            $m := 20
            set_menu_item_visibility($id, 0, 0)
            set_menu_item_str($id, 2, \"z\")
            set_control_par_str(get_ui_id($l), $CONTROL_PAR_TEXT, \"hello\")
            set_key_color(60, $KEY_COLOR_RED)
            set_key_name(60, \"C\")
            message(get_control_par($id, $CONTROL_PAR_NUM_ITEMS) & \" \" ...
                & get_control_par($id, $CONTROL_PAR_SELECTED_ITEM_IDX) & \" \" ...
                & get_menu_item_visibility($id, 0) & \" \" & get_menu_item_value($id, 2) & \" \" ...
                & get_menu_item_str($id, 2) & \" \" ...
                & get_control_par_str(get_ui_id($l), $CONTROL_PAR_TEXT) & \" \" ...
                & get_key_color(60) & \" \" & get_key_name(60) & \" \" & get_key_color(61))
        end on",
    );
    assert_eq!(e.last_message(), "3 1 0 30 z hello 4 C 0");
    assert_eq!(e.keys()[60].color, 4);
}

/// A menu's `$CONTROL_PAR_VALUE` is its selected index, read and written:
/// what Kontakt 8.13 answers for this script (oracle probe, 2026-10-29).
#[test]
fn a_menu_value_is_its_selected_index() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let e = engine(
        &store,
        zones,
        "on init
            declare ui_menu $m
            declare @s
            add_menu_item($m, \"a\", 10)
            add_menu_item($m, \"b\", 20)
            add_menu_item($m, \"c\", 30)
            add_menu_item($m, \"d\", 20)
            @s := $m & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
            set_control_par(get_ui_id($m), $CONTROL_PAR_VALUE, 2)
            @s := @s & \" \" & $m & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
            $m := 20
            @s := @s & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
            $m := 99
            @s := @s & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_VALUE)
            @s := @s & \" \" & get_control_par(get_ui_id($m), $CONTROL_PAR_SELECTED_ITEM_IDX)
            set_control_par(get_ui_id($m), $CONTROL_PAR_VALUE, 7)
            message(@s & \" \" & $m)
        end on",
    );
    // `$m := 99`, which no entry holds, keeps the selection (1), as Kontakt does.
    assert_eq!(e.last_message(), "10 0 30 2 1 1 1 0");
}

#[test]
fn a_script_sets_a_send_level_by_the_volume_law() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Sends([0.0; 8]),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.sends = vec![Some(ir::Effect {
        kind: ir::EffectKind::Gain(1.0),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    // Chorus's reverb mix at 80 of 127; its saved level is 0.24994.
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_SENDLEVEL_0, 396821, -1, 0, $NI_INSERT_BUS)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let l = level(&mut e, &[on(60)]);
    // Dry 0.5 plus the send's return 0.5 × 0.25.
    assert!((l - 0.5 * 1.24997).abs() < 1e-3, "{l}");
}

#[test]
fn an_ignored_release_still_lifts_the_key() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on note
            message(\"down \" & %KEY_DOWN[60])
        end on
        on release
            ignore_event($EVENT_ID)
        end on",
    );
    level(&mut e, &[on(60)]);
    // The voice plays on past its ignored key-up.
    assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3);
    level(&mut e, &[on(61)]);
    assert_eq!(e.last_message(), "down 0");
}

/// A key's `on release` sees the key up (Pacific clears its held-key list
/// when `%KEY_DOWN` reads 0 there).
#[test]
fn a_release_sees_its_key_up() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on release
            message(\"down \" & %KEY_DOWN[60])
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[off(60)]);
    assert_eq!(e.last_message(), "down 0");
}

/// A script hears the end of every note it plays, `note_off` included, but
/// not one it ends from its own `on release`: there only the slots after
/// it hear it (Kontakt 8.13, probes/release_callbacks.lua; Pacific's layers
/// play their release once).
#[test]
fn a_script_hears_its_notes_end_except_its_note_offs_from_on_release() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $id := 0
            declare $held := 0
            declare $timed := 0
            declare $off := 0
            declare $inner := 0
        end on
        on note
            if ($EVENT_NOTE = 60)
                play_note(61, 100, 0, 1)
                $id := play_note(62, 100, 0, 0)
                note_off($id)
                $held := play_note(63, 100, 0, 0)
            end if
        end on
        on release
            if ($EVENT_NOTE = 60)
                note_off($held)
            end if
            if ($EVENT_NOTE = 61)
                inc($timed)
            end if
            if ($EVENT_NOTE = 62)
                inc($off)
            end if
            if ($EVENT_NOTE = 63)
                inc($inner)
            end if
            message($timed & \" \" & $off & \" \" & $inner)
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "1 1 0");
    level(&mut e, &[off(60)]);
    level(&mut e, &[]);
    assert_eq!(
        e.last_message(),
        "1 1 0",
        "63, ended from on release, is not heard"
    );
}

/// An `on release` that waits before its `note_off` is still a release: the
/// player does not hear that note end (a resumed callback keeps its type).
#[test]
fn a_note_off_after_a_wait_in_on_release_is_not_heard_by_its_player() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $held := 0
            declare $inner := 0
        end on
        on note
            if ($EVENT_NOTE = 60)
                $held := play_note(63, 100, 0, 0)
            end if
        end on
        on release
            if ($EVENT_NOTE = 60)
                wait(1000)
                note_off($held)
            end if
            if ($EVENT_NOTE = 63)
                inc($inner)
            end if
            message($inner)
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[off(60)]);
    level(&mut e, &[]);
    level(&mut e, &[]);
    assert_eq!(
        e.last_message(),
        "0",
        "63, ended after a wait in on release, is not heard"
    );
}

/// A timed note an `on release` plays is that release's own sound: the key's
/// release sounds the release zones once, and the note neither starts them
/// nor sounds them again when its time ends (Afflatus's release notes;
/// native Kontakt plays one release sample, at key-up).
#[test]
fn a_timed_note_played_on_release_sounds_no_second_release() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut tail = zone(&mut store, 0.25, 1);
    tail.trigger = kontra_engine::Trigger::Release;
    let zones = vec![zone(&mut store, 0.5, 0), tail];
    let mut e = engine(
        &store,
        zones,
        "on release
            disallow_group($ALL_GROUPS)
            allow_group(1)
            play_note(60, 100, 0, 50000)
        end on",
    );
    level(&mut e, &[on(60)]);
    // 100 ms from key-up, past the timed note's 50 ms end: one release
    // sample throughout, once the held zone's short release has passed.
    let mut out = vec![[0.0; 2]; 4800];
    e.process(&mut out, &[off(60)]);
    for (frame, [left, _]) in out.iter().enumerate().skip(128) {
        assert!((left - 0.25).abs() < 1e-3, "{left} at frame {frame}");
    }
}

/// With release triggering left to the script, a release zone is an ordinary
/// zone of the note the script plays into its group: it starts with that
/// note and ends with it, and no release sounds it again.
#[test]
fn a_release_zone_the_script_plays_ends_with_its_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut tail = zone(&mut store, 0.25, 1);
    tail.trigger = kontra_engine::Trigger::Release;
    let script = kontra_ksp::compile(
        "on init
            declare $played := 0
        end on
        on note
            disallow_group($ALL_GROUPS)
            allow_group(0)
        end on
        on release
            if ($played = 0)
                $played := 1
                disallow_group($ALL_GROUPS)
                allow_group(1)
                play_note(60, 100, 0, 50000)
            end if
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0), tail], 16);
    plan.release_zones = kontra_engine::ReleaseZones::WithNote;
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!(
        (level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3,
        "only the held zone"
    );
    let mut out = vec![[0.0; 2]; 4800];
    e.process(&mut out, &[off(60)]);
    // The held zone's short release, then the release zone alone until the
    // played note's 50 ms (2400 frames) end and its own short release.
    for (frame, [left, _]) in out.iter().enumerate().take(2400).skip(128) {
        assert!((left - 0.25).abs() < 1e-3, "{left} at frame {frame}");
    }
    assert_eq!(out[4799][0], 0.0, "it ends with its note");
}

#[test]
fn a_release_the_script_plays_reads_how_long_the_key_was_held() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut tail = zone(&mut store, 0.25, 1);
    tail.trigger = kontra_engine::Trigger::Release;
    // The script plays the release itself, as a note of its own.
    let script = kontra_ksp::compile(
        "on note
            disallow_group($ALL_GROUPS)
            allow_group(0)
        end on
        on release
            disallow_group($ALL_GROUPS)
            allow_group(1)
            play_note($EVENT_NOTE, 100, 0, 50000)
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0), tail], 16);
    plan.release_zones = kontra_engine::ReleaseZones::WithNote;
    for g in &mut plan.groups {
        g.mods.clear();
    }
    // The release group's level falls with the time the key was held: half
    // after 0.5 s of a 1 s span.
    plan.groups[1].mods = vec![ir::Mod {
        name: "held".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(
            ir::Source::HeldTime { span_ms: 1000 },
            ir::ParamAddr::Volume,
            1.0,
        )
        .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
    }];
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut held = vec![[0.0; 2]; 24_000];
    e.process(&mut held, &[on(60)]);
    let mut out = vec![[0.0; 2]; 2000];
    e.process(&mut out, &[off(60)]);
    let release = out[1999][0];
    assert!((release - 0.125).abs() < 0.01, "{release}");
}

/// Level of the reverb tail 0.25 s after a 2 s note, through a reverb in the
/// instrument insert whose time is 0.5 s unless `script` moves it.
fn reverb_tail(script: &str) -> f32 {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Reverb(ir::Reverb {
            seconds: 0.5,
            size: 1.0,
            network: None,
            damping: 0.0,
            diffusion: 1.0,
            predelay_ms: 0.0,
            high_cut_hz: 20_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.0,
            modulation_hz: 0.0,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let script = kontra_ksp::compile(script, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 4096];
    e.process(&mut out, &[on(60)]);
    // 26 blocks of 4096 frames: the note ends at 96000 frames, the last block starts 0.22 s later.
    for _ in 0..26 {
        e.process(&mut out, &[]);
    }
    let energy: f32 = out.iter().map(|f| f[0] * f[0]).sum();
    10.0 * (energy / 4096.0).max(1e-30).log10()
}

#[test]
fn a_script_moves_a_playing_reverbs_time() {
    let short = reverb_tail("on init\nend on");
    // RV2_TIME 500000 is x = 0.5: 0.5·e^(3.7·0.5) ≈ 3.2 s, set on the note as it plays.
    let long = reverb_tail(
        "on note
            set_engine_par($ENGINE_PAR_RV2_TIME, 500000, -1, 0, $NI_INSERT_BUS)
        end on",
    );
    assert!(long > short + 10.0, "short {short} dB, long {long} dB");
}

/// One 0.5-level zone under a Lua script.
fn lua_engine(store: &mut Store, source: &str) -> Engine {
    let zones = vec![zone(store, 0.5, 0)];
    let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
    let mut plan = Plan::new(zones, 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

#[test]
fn a_uvi_note_on_an_oscillator_starts_only_that_zone_slot() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut second = zone(&mut store, 0.25, 0);
    second.slot = 1;
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0), second], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    let source = "function onNote(e) playNote{note=e.note, velocity=e.velocity, oscIndex=1} end";
    let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let measured = level(&mut e, &[on(60)]);
    assert!((measured - 0.25).abs() < 1e-3, "{measured}");
}

#[test]
fn a_script_modulation_sent_at_init_scales_notes_that_start_later() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    for g in &mut plan.groups {
        g.mods = vec![kontra_engine::ir::Mod {
            name: "Script Event Modulation 1".into(),
            slot: 1,
            target: 0,
            bypass: false,
            route: kontra_engine::ir::ModRoute::new(
                kontra_engine::ir::Source::Script(1),
                kontra_engine::ir::ParamAddr::Volume,
                1.0,
            )
            .law(kontra_engine::ir::RouteLaw::Gain(
                kontra_engine::ir::Curve::Depth { power: 1 },
            )),
        }];
    }
    let source = "function onInit() sendScriptModulation(1, 0.5) end
        function onNote(e) postEvent(e) end";
    let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let measured = level(&mut e, &[on(60)]);
    assert!((measured - 0.25).abs() < 1e-3, "{measured}");
}

#[test]
fn a_script_modulation_index_keeps_its_value_after_many_others() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    for g in &mut plan.groups {
        g.mods = vec![kontra_engine::ir::Mod {
            name: "Script Event Modulation 20".into(),
            slot: 1,
            target: 0,
            bypass: false,
            route: kontra_engine::ir::ModRoute::new(
                kontra_engine::ir::Source::Script(20),
                kontra_engine::ir::ParamAddr::Volume,
                1.0,
            )
            .law(kontra_engine::ir::RouteLaw::Gain(
                kontra_engine::ir::Curve::Depth { power: 1 },
            )),
        }];
    }
    // Twelve indices no route reads go first; the one a route reads still lands.
    let source = "function onInit()
            for i = 1, 12 do sendScriptModulation(i, 1) end
            sendScriptModulation(20, 0.5)
        end
        function onNote(e) postEvent(e) end";
    let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let measured = level(&mut e, &[on(60)]);
    assert!((measured - 0.25).abs() < 1e-3, "{measured}");
}

#[test]
fn a_modulation_value_no_route_reads_is_still_read_back() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            set_event_par_arr($ALL_EVENTS, $EVENT_PAR_MOD_VALUE_ID, 300000, 7)
        end on
        on note
            message(get_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_ID, 7))
        end on",
    );
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "300000");
}

#[test]
fn a_script_modulation_ramps_to_its_value() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    for g in &mut plan.groups {
        g.mods = vec![kontra_engine::ir::Mod {
            name: "Script Event Modulation 1".into(),
            slot: 1,
            target: 0,
            bypass: false,
            route: kontra_engine::ir::ModRoute::new(
                kontra_engine::ir::Source::Script(1),
                kontra_engine::ir::ParamAddr::Volume,
                1.0,
            )
            .law(kontra_engine::ir::RouteLaw::Gain(
                kontra_engine::ir::Curve::Depth { power: 1 },
            )),
        }];
    }
    // Silent at the note, then up to full over 200 ms.
    let source = "function onNote(e) postEvent(e) sendScriptModulation2(1, 0, 1, 200) end";
    let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let early = level(&mut e, &[on(60)]);
    for _ in 0..4 {
        level(&mut e, &[]);
    }
    let late = level(&mut e, &[]);
    // At frame 4,095 of a 200 ms (9,600-frame) ramp on a 0.5 DC sample, the
    // exact level is 0.5 * 4095 / 9600 ≈ 0.2133 (minus ~1 ms gain smoothing).
    let expected_early = 0.5 * 4095.0 / 9600.0;
    assert!(
        (early - expected_early).abs() < 0.02,
        "early {early} vs expected {expected_early}"
    );
    assert!((late - 0.5).abs() < 1e-3, "late {late}");
}

/// C5 on a UVI script: waits, spawned notes and a ramp render the same
/// audio whatever the host's block size.
#[test]
fn a_uvi_script_renders_the_same_at_any_block_size() {
    let source = "function onNote(e)
            postEvent(e)
            sendScriptModulation2(1, 0, 1, 50)
            spawn(function() wait(30) playNote(e.note + 12, 100, 40) end)
        end";
    let render = |block: usize| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        for g in &mut plan.groups {
            g.mods = vec![kontra_engine::ir::Mod {
                name: "Script Event Modulation 1".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: kontra_engine::ir::ModRoute::new(
                    kontra_engine::ir::Source::Script(1),
                    kontra_engine::ir::ParamAddr::Volume,
                    1.0,
                )
                .law(kontra_engine::ir::RouteLaw::Gain(
                    kontra_engine::ir::Curve::Depth { power: 1 },
                )),
            }];
        }
        let compiled = kontra_lua::compile(source, &[], &[]).unwrap();
        plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut rendered = Vec::new();
        let mut input = vec![on(60)];
        while rendered.len() < 9600 {
            let mut out = vec![[0.0; 2]; block];
            e.process(&mut out, &input);
            input.clear();
            rendered.extend(out.iter().map(|f| f[0]));
        }
        rendered.truncate(9600);
        rendered
    };
    let reference = render(64);
    assert!(reference.iter().any(|&v| v != 0.0));
    for block in [100, 480, 1024] {
        assert_eq!(render(block), reference, "block {block}");
    }
}

#[test]
fn a_uvi_note_sounds_only_when_the_script_posts_it() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let held = "function onNote(e) end";
    let mut e = lua_engine(&mut store, held);
    assert_eq!(level(&mut e, &[on(60)]), 0.0);
    let posted = "function onNote(e) postEvent(e) end
        function onRelease(e) end";
    let mut e = lua_engine(&mut store, posted);
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    // The script keeps the release to itself: the note plays on.
    assert!((level(&mut e, &[off(60)]) - 0.5).abs() < 1e-3);
}

/// A UVI release reports the key-up velocity, not the key-down one.
#[test]
fn a_uvi_release_reports_its_own_velocity() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "function onNote(e) postEvent(e) end
        function onRelease(e) print(e.velocity) end";
    let mut e = lua_engine(&mut store, source);
    level(&mut e, &[on(60)]);
    for released in [1u8, 40, 127] {
        let pattern = HostPattern {
            port: 0,
            channel: 0,
            key: 60,
            id: -1,
            clap: true,
        };
        let up = Timed {
            at: SampleTime(0),
            body: Event::NoteOffVelocity(pattern, f64::from(released) / 127.0),
        };
        level(&mut e, &[up]);
        assert_eq!(e.last_message(), released.to_string());
        level(&mut e, &[on(60)]);
    }
}

/// A UVI script's own gated note ends without reaching its `onRelease`
/// (Augmented Orchestra's arpeggiator: a step's gate on the held key once
/// released every layer's held note and stopped the arpeggio).
#[test]
fn a_uvi_scripts_own_note_ending_does_not_run_its_release() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "local held
        function onNote(e) held = playNote(e.note, 100) playNote(e.note, 100, 10) end
        function onRelease(e) releaseVoice(held) end";
    let mut e = lua_engine(&mut store, source);
    level(&mut e, &[on(60)]);
    let after_gate = level(&mut e, &[]);
    assert!((after_gate - 0.5).abs() < 1e-3, "{after_gate}");
    // The key-up still reaches it.
    level(&mut e, &[off(60)]);
    assert_eq!(level(&mut e, &[]), 0.0);
}

#[test]
fn uvi_waits_and_spawned_coroutines_land_on_time() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // 100 ms is 4800 frames: past the first 4096-frame block.
    let waited = "function onNote(e) wait(100) postEvent(e) end";
    let mut e = lua_engine(&mut store, waited);
    assert_eq!(level(&mut e, &[on(60)]), 0.0);
    assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
    let spawned = "function onNote(e)
            spawn(function() wait(100) playNote(60, 100) end)
            print('spawned')
        end";
    let mut e = lua_engine(&mut store, spawned);
    assert_eq!(level(&mut e, &[on(60)]), 0.0);
    assert_eq!(e.last_message(), "spawned");
    assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
}

/// UVI's `spawn` queues its task, which starts after the caller at the same
/// instant; `run` starts it at once and goes back to the caller when it
/// first waits (UVI's embedded `uvi.thread`).
#[test]
fn a_spawned_task_starts_after_its_caller_and_a_run_one_at_once() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let spawned = "function onNote(e)
            spawn(function() print('task') end)
            print('caller')
        end";
    let mut e = lua_engine(&mut store, spawned);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "task");
    let ran = "local order = ''
        function onNote(e)
            run(function() order = order .. 'a' wait(10) print(order .. 'c') end)
            order = order .. 'b'
        end";
    let mut e = lua_engine(&mut store, ran);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "abc");
}

/// Antartide's arpeggiator and step modulators stop their loop and spawn a
/// new one on every control move; the old one stays parked in its wait
/// until it wakes and sees it was stopped. UVI parks them all: 300 moves,
/// a block apart, leave 300 loops parked, the newest running, and a note
/// still gets its callback (tasks never take the callbacks' slots).
#[test]
fn restarted_loops_park_until_they_wake_and_the_newest_plays() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let restarts = "local runid = 0
        local function loop(id)
            while id == runid do wait(60000) end
        end
        function onController(e)
            runid = runid + 1
            spawn(loop, runid)
        end
        function onNote(e)
            playNote(60, 100)
        end";
    let mut e = lua_engine(&mut store, restarts);
    for n in 0..300u16 {
        level(&mut e, &[cc(1, u8::try_from(n % 128).unwrap())]);
    }
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    assert_eq!(e.script_faults().first().map(|f| f.no_coroutine), Some(0));
}

/// A task that waits 10 µs, then spawns its replacement, moves time on by
/// the summed waits: 10000 links are 100 ms (4800 frames), never a spin.
#[test]
fn a_wait_then_spawn_chain_advances_by_its_summed_waits() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let chain = "function link(n)
            wait(0.01)
            if n < 10000 then spawn(function() link(n + 1) end) else playNote(60, 100) end
        end
        function onNote(e) link(1) end";
    let mut e = lua_engine(&mut store, chain);
    assert_eq!(level(&mut e, &[on(60)]), 0.0);
    assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
}

/// A UVI `getTime()` is `1000 * samples / rate` (UVI's own prelude): two
/// notes a fraction of a millisecond apart read different times. VWinds'
/// legato skips a glide whose time equals the previous one; whole
/// milliseconds made a rolled chord lose its last note.
#[test]
fn notes_under_a_millisecond_apart_read_different_times() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let script = "local last = -1
        function onNote(e)
            if getTime() ~= last then playNote(60, 100) end
            last = getTime()
        end";
    let mut e = lua_engine(&mut store, script);
    let later = Timed {
        at: SampleTime(10),
        ..on(64)
    };
    assert!((level(&mut e, &[on(60), later]) - 1.0).abs() < 1e-3);
}

#[test]
fn a_uvi_script_that_fails_counts_a_fault_and_the_engine_plays_on() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let broken = "function onNote(e) error('no') end";
    let mut e = lua_engine(&mut store, broken);
    assert_eq!(level(&mut e, &[on(60)]), 0.0);
    assert_eq!(e.script_faults().first().map(|f| f.bad_code), Some(1));
    let runaway = "function onNote(e) while true do end end";
    let mut e = lua_engine(&mut store, runaway);
    assert_eq!(level(&mut e, &[on(60)]), 0.0);
    assert_eq!(e.script_faults().first().map(|f| f.bad_code), Some(1));
}

/// Kontakt's MIDI automation (Dolce Legato ties CC 1 to its second slider,
/// `pts_script_slider_2_40` style): the controller moves the control as an
/// edit would, over the assignment's range, and its callback runs.
#[test]
fn a_controller_tied_to_a_slider_moves_it_and_runs_its_callback() {
    use kontra_engine::ir::{CcLink, Linked};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "on init
            declare ui_slider $a (0, 10)
            declare ui_knob $k (0, 5, 1)
            declare ui_slider $dynamics (0, 1000)
        end on
        on ui_control ($dynamics)
            message($dynamics)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let mut planned = kontra_host::script::plan(&script, &[], &[]);
    let link = CcLink {
        cc: 1,
        control: Linked::Slider(1),
        from: 0.0,
        to: 0.5,
    };
    planned.links = kontra_host::script::links(&script, &[link]);
    plan.scripts = vec![planned];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let cc = |v| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 1, v),
    };
    level(&mut e, &[cc(127)]);
    assert_eq!(e.last_message(), "500");
    level(&mut e, &[cc(0)]);
    assert_eq!(e.last_message(), "0");
}

/// Conflux picks its sample layer by sending CC 122 from its own script;
/// its MIDI automation ties that controller to the performance view's
/// first switch, `$Purge`, whose callback unpurges the layer.
#[test]
fn a_scripts_own_controller_moves_a_view_switch_linked_to_it() {
    use kontra_engine::ir::{CcLink, Linked};
    use kontra_ksp::ControlKind;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "on init
            load_performance_view(\"v\")
        end on
        on note
            set_controller(122, 100)
        end on
        on ui_control ($Purge)
            message(\"purge \" & $Purge)
        end on";
    let view: &[(&str, ControlKind, &[i32])] = &[
        ("$Knob", ControlKind::Knob, &[]),
        ("$Purge", ControlKind::Switch, &[]),
    ];
    let script = kontra_ksp::compile_with_view(source, &[], view).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let mut planned = kontra_host::script::plan(&script, &[], &[]);
    let link = CcLink {
        cc: 122,
        control: Linked::Switch(0),
        from: 0.0,
        to: 1.0,
    };
    planned.links = kontra_host::script::links(&script, &[link]);
    plan.scripts = vec![planned];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "purge 1");
}

#[test]
fn moving_a_control_runs_ui_controls_then_its_ui_control() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare ui_knob $k (0, 100, 1)
            declare ui_switch $s
            declare @log
            message(get_ui_id($k) & \" \" & get_ui_id($s))
        end on
        on ui_controls
            @log := @log & \"all \" & $NI_UI_ID & \" \"
            message(@log & $s)
        end on
        on ui_control ($k)
            @log := @log & \"k \" & $k & \" \" & $NI_CALLBACK_TYPE
            message(@log)
        end on",
    );
    let ids = e.last_message();
    let (id, s) = ids.split_once(' ').unwrap();
    let (id, s): (i32, i32) = (id.parse().unwrap(), s.parse().unwrap());
    e.set_control(0, id, 42);
    assert_eq!(e.last_message(), format!("all {id} k 42 6"));
    // Not a control of this script: nothing runs.
    e.set_control(0, id + 100, 1);
    assert_eq!(e.last_message(), format!("all {id} k 42 6"));
    // Without its own callback the switch still stores, and `on ui_controls`
    // runs (KSP manual: on any widget).
    e.set_control(0, s, 1);
    assert_eq!(e.last_message(), format!("all {id} k 42 6all {s} 1"));
}

/// KSP manual (`on ui_update`): runs with every GUI change, after the
/// control's own callbacks.
#[test]
fn a_control_change_runs_ui_update_last() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare ui_knob $k (0, 100, 1)
            declare @log
            message(get_ui_id($k))
        end on
        on ui_control ($k)
            @log := @log & \"k \"
        end on
        on ui_update
            @log := @log & \"update \" & $k
            message(@log)
        end on",
    );
    let id: i32 = e.last_message().parse().unwrap();
    e.set_control(0, id, 7);
    assert_eq!(e.last_message(), "k update 7");
}

/// Kontakt 8.13 (tools/kontakt-oracle/probes/rpn_audio.py): on rpn / on nrpn
/// run as the data entry LSB (CC 38) arrives, before its on controller, with
/// the 14-bit address of the last RPN or NRPN pair and the data entry; a data
/// entry MSB alone or an increment runs only on controller.
#[test]
fn rpn_and_nrpn_run_on_the_data_entry_lsb() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare @log
        end on
        on rpn
            @log := @log & \"rpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \" \" & $NI_CALLBACK_TYPE & \"|\"
        end on
        on nrpn
            @log := @log & \"nrpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \" \" & $NI_CALLBACK_TYPE & \"|\"
        end on
        on controller
            @log := @log & $CC_NUM & \"|\"
            message(@log)
        end on",
    );
    let steps = [
        (101, 0),
        (100, 1),
        (6, 64),
        (38, 10),
        (99, 1),
        (98, 5),
        (6, 3),
        (38, 7),
        (6, 9),
        (96, 0),
    ];
    level(&mut e, &steps.map(|(c, v)| cc(c, v)));
    assert_eq!(
        e.last_message(),
        "101|100|6|rpn 1 8202 10|38|99|98|6|nrpn 133 391 11|38|6|96|"
    );
}

/// KSP manual: `group_name` returns a group's name (zero-based index, empty
/// past the last group); `get_sel_zones_idx` ends its list with -1, and with
/// no Mapping Editor nothing is selected; `%EVENT_PAR[$EVENT_PAR_n]` reads
/// `$EVENT_PAR_0..3` and then the custom parameters 4..15.
#[test]
fn group_names_selected_zones_and_the_event_par_array() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0), zone(&mut store, 0.5, 1)];
    let script = kontra_ksp::compile(
        "on init
            declare %sel[4] := (5, 5, 5, 5)
            get_sel_zones_idx(%sel)
            message(group_name(0) & \"|\" & group_name(1) & \"|\" & group_name(99) & \"|\" & %sel[0] & \" \" & %sel[1])
        end on
        on note
            set_event_par($EVENT_ID, $EVENT_PAR_2, 42)
            set_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, 7, 9)
            message(%EVENT_PAR[$EVENT_PAR_2] & \" \" & %EVENT_PAR[9] & \" \" & %EVENT_PAR[15])
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(zones, 16);
    plan.groups[0].name = "Sustain".into();
    plan.groups[1].name = "Release".into();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "Sustain|Release||-1 5");
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "42 7 0");
}

/// KSP manual (`reset_ksp_timer`, `$KSP_TIMER`): microseconds since the
/// reset; a waiting callback sees the time it waited.
#[test]
fn the_ksp_timer_counts_microseconds_since_its_reset() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on note
            reset_ksp_timer
            wait(10000)
            message($KSP_TIMER)
        end on",
    );
    level(&mut e, &[on(60)]);
    for _ in 0..8 {
        level(&mut e, &[]);
    }
    assert_eq!(e.last_message(), "10000");
}

#[test]
fn a_purge_reports_its_id_in_async_complete() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $id
            $id := purge_group(0, 0)
        end on
        on async_complete
            message($NI_ASYNC_ID & \" \" & $id & \" \" & $NI_ASYNC_EXIT_STATUS & \" \" & $NI_CALLBACK_TYPE)
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "1 1 1 13");
}

/// KSP manual (`load_array_str`): in `on init` a file named by path loads
/// at once; `on async_complete` reports 1, or 0 for a file that is missing.
#[test]
fn an_array_file_named_by_path_loads_in_init() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(dir.join("names.nka"), "!names\nfirst\nsecond\n").unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = format!(
        "on init
            declare !names[2]
            declare %ok[2]
            declare $n
            $n := load_array_str(!names, \"{0}/names.nka\")
            $n := load_array_str(%ok, \"{0}/missing.nka\")
        end on
        on async_complete
            %ok[$NI_ASYNC_ID - 1] := $NI_ASYNC_EXIT_STATUS
            message(!names[0] & \" \" & !names[1] & \" \" & %ok[0] & %ok[1])
        end on",
        dir.display()
    );
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine_with_files(&store, zones, &source);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "first second 10");
}

/// KSP manual (`load_array`, `on async_complete`): a mode-1 load from the
/// user's Data folder that finds no file leaves the array as it was,
/// answers an async id, and `on async_complete` reports exit status 0.
#[test]
fn a_missing_data_folder_array_leaves_it_and_completes_with_failure() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $id
            declare %preset[2] := (7, 8)
            $id := load_array(%preset, 1)
        end on
        on async_complete
            message($NI_ASYNC_ID & \" \" & $id & \" \" & $NI_ASYNC_EXIT_STATUS & \" \" & %preset[0] & %preset[1])
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "1 1 0 78");
    assert!(
        e.unhandled_actions().is_empty(),
        "{:?}",
        e.unhandled_actions()
    );
}

/// `set_engine_par` as measured in Kontakt (probes/async_engine_par.ksp):
/// −1, also for an effect type set in `on init`; outside it, an effect type
/// change answers its async id and `on async_complete` follows.
#[test]
fn an_effect_type_change_outside_init_completes_asynchronously() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            declare $i
            declare $b
            $a := set_engine_par($ENGINE_PAR_EFFECT_BYPASS, 1, -1, 0, 1)
            $i := set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_NONE, -1, 0, 1)
        end on
        on note
            $b := set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_NONE, -1, 0, 1)
        end on
        on async_complete
            message($a & \" \" & $i & \" \" & $b & \" \" & $NI_ASYNC_ID)
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "-1 -1 1 1");
}

/// An effect type loads into an empty slot: at once in `on init`; later the
/// host builds it off the audio thread, and `on async_complete` follows its
/// install.
#[test]
fn a_script_loads_an_effect_type_into_a_slot() {
    use kontra_engine::{Prepared, ir};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].mods.clear();
    plan.inserts = vec![None];
    let high = ir::Filter {
        pass: ir::Pass::High,
        hz: 10_000.0,
        stages: 1,
        ladder: None,
        damping: [2.0; 3],
        gain: 1.0,
        octaves: 0.0,
        q_octaves: 0.0,
        band_2v1: false,
    };
    let ty = |id, effect| ir::SlotType {
        id,
        subtype: false,
        reads: id * 10,
        kind: id,
        effect,
        laws: Vec::new().into(),
        model: None,
    };
    let effect = ir::Effect {
        kind: ir::EffectKind::Filter(high),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    plan.slot_shapes.types = vec![ty(0, None), ty(7, Some(effect))];
    plan.inserts.push(None);
    plan.slot_shapes.subtypes = vec![(ir::RackAt::Inserts, 1, 90)];
    let script = kontra_ksp::compile(
        "on init
            declare $a
            declare $b
            $a := set_engine_par($ENGINE_PAR_EFFECT_TYPE, 7, -1, 0, 1)
            message(get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 0, 1) & \" \" & get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 1, 1))
        end on
        on note
            $b := set_engine_par($ENGINE_PAR_EFFECT_TYPE, 0, -1, 0, 1)
        end on
        on async_complete
            message($a & \" \" & $b & \" \" & $NI_ASYNC_ID)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    // The loaded type's subtype, and slot 1's saved one.
    assert_eq!(e.last_message(), "70 90");
    // The high-pass loaded in init holds the DC back.
    assert!(level(&mut e, &[on(60)]).abs() < 1e-3);
    let mut requests = Vec::new();
    e.drain_requests(|r| requests.push(r));
    assert_eq!(requests.len(), 1);
    assert!(level(&mut e, &[]).abs() < 1e-3, "nothing until installed");
    assert_eq!(e.last_message(), "70 90");
    let old = e.install(Prepared::new(requests[0].clone(), None, RATE));
    assert!(old.request().effect.is_some(), "the high-pass comes back");
    assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3);
    assert_eq!(e.last_message(), "-1 1 1");
}

/// `wait_async` holds its callback until the effect type it waits on is
/// installed, so the knob writes after it reach the new unit (Conflux's FX
/// menu: subtype, wait, cutoff).
#[test]
fn wait_async_holds_until_the_effect_type_is_installed() {
    use kontra_engine::{Prepared, ir};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].mods.clear();
    plan.inserts = vec![None];
    let ty = |id| ir::SlotType {
        id,
        subtype: false,
        reads: id * 10,
        kind: id,
        effect: None,
        laws: Vec::new().into(),
        model: None,
    };
    plan.slot_shapes.types = vec![ty(0), ty(7)];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_EFFECT_TYPE, 7, -1, 0, 1)
            message(\"init \" & get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 0, 1))
        end on
        on note
            wait_async(set_engine_par($ENGINE_PAR_EFFECT_TYPE, 0, -1, 0, 1))
            message(\"after \" & get_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, -1, 0, 1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "init 70");
    level(&mut e, &[on(60)]);
    let mut requests = Vec::new();
    e.drain_requests(|r| requests.push(r));
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "init 70", "still waiting");
    e.install(Prepared::new(requests[0].clone(), None, RATE));
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "after 0");
}

/// `$ENGINE_PAR_RV2_TYPE` after `on init` builds the reverb again with the
/// other network (Hall is 1, measured), its controls as the script left them;
/// it saves no effect type, and the network it already plays asks nothing.
#[test]
fn a_reverb_type_change_rebuilds_the_reverb_with_its_network() {
    use kontra_engine::{Prepared, ir};
    let [room, hall] = kontra_format_kontakt::reverb_networks();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Reverb(kontra_format_kontakt::reverb(0, [0.5; 9])),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let script = kontra_ksp::compile(
        "on note
            set_engine_par($ENGINE_PAR_RV2_TIME, 0, -1, 0, $NI_INSERT_BUS)
            set_engine_par($ENGINE_PAR_RV2_TYPE, $NI_REVERB2_TYPE_HALL, -1, 0, $NI_INSERT_BUS)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    let mut requests = Vec::new();
    e.drain_requests(|r| requests.push(r));
    let [r] = &requests[..] else {
        panic!("{requests:?}");
    };
    let Some(ir::EffectKind::Reverb(reverb)) = r.effect.as_ref().map(|e| e.kind.clone()) else {
        panic!("{r:?}");
    };
    assert_ne!(room, hall);
    assert_eq!(
        (reverb.network, reverb.seconds, r.ty),
        (Some(hall), 0.5, None)
    );
    e.install(Prepared::new(r.clone(), None, RATE));
    level(&mut e, &[on(62)]);
    e.drain_requests(|r| panic!("{r:?}"));
}

/// `stop_wait` as measured in Kontakt (ANALOG, two `wait(10 s)` then
/// `play_note`, stopped from `on release`): 0 ends only the current wait,
/// 1 also lets every later wait pass. The first wait's own resume, still
/// queued, must not end the second wait early.
#[test]
fn stop_wait_ends_the_current_wait_or_every_wait() {
    for (rest, sounds_at_release) in [(0, false), (1, true)] {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let z = zone(&mut store, 0.5, 0);
        let source = format!(
            "on init
                declare $waiting
            end on
            on note
                ignore_event($EVENT_ID)
                $waiting := $NI_CALLBACK_ID
                wait(100000)
                wait(100000)
                play_note(60, 127, 0, 0)
            end on
            on release
                stop_wait($waiting, {rest})
            end on"
        );
        let mut e = engine(&store, vec![z], &source);
        assert_eq!(level(&mut e, &[on(60)]), 0.0);
        // Key up at 4096; the second wait (4800 frames) runs to 8896.
        let at_release = level(&mut e, &[off(60)]);
        assert_eq!(at_release != 0.0, sounds_at_release, "rest {rest}");
        assert!((level(&mut e, &[]) - 0.5).abs() < 1e-3, "rest {rest}");
    }
}

/// A wait keeps its wake time to the microsecond: one shorter than a frame
/// goes on in the same frame, so 10000 × `wait(1)` take 10 ms, not 10000
/// frames (oracle, Kontakt 8.13.1: 10 / 100 / 200 / 210 ms for 10000 ×
/// `wait(1 | 10 | 20 | 21)`, `$ENGINE_UPTIME`).
#[test]
fn a_wait_shorter_than_a_frame_goes_on_in_the_same_frame() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let source = "on init
            declare $i
        end on
        on note
            ignore_event($EVENT_ID)
            while ($i < 10000)
                wait(1)
                inc($i)
            end while
            play_note(60, 127, 0, 0)
        end on";
    let mut e = engine(&store, vec![z], source);
    // 10 ms = 480 frames: inside the first 4096-frame block.
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
}

/// Waits that end in the same frame go on in time order: B (1 + 20 µs)
/// before A (41 µs), though A started waiting first.
#[test]
fn waits_ending_in_one_frame_go_on_in_time_order() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let source = "on note
            ignore_event($EVENT_ID)
            if ($EVENT_NOTE = 60)
                wait(41)
                message(\"A\")
            else
                wait(1)
                wait(20)
                message(\"B\")
            end if
        end on";
    let mut e = engine(&store, vec![z], source);
    level(&mut e, &[on(60), on(62)]);
    assert_eq!(e.last_message(), "A");
}

/// Kontakt keeps one release-trigger counter per key; its system script
/// restarts it on every attack, and a script that ignores the attack
/// restarts it with `reset_rls_trig_counter` (string and system script in
/// Kontakt8.exe at [ref]). A release trigger decays by
/// the time since that restart, not since the key went down.
#[test]
fn reset_rls_trig_counter_restarts_the_release_triggers_decay() {
    for (reset, expected) in [(false, 0.2), (true, 0.4)] {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let attack = zone(&mut store, 0.5, 0);
        let mut tail = zone(&mut store, 0.4, 1);
        tail.trigger = kontra_engine::Trigger::Release;
        tail.release_decay_db = 6.0; // per second held
        let script = kontra_ksp::compile(
            "on controller
                reset_rls_trig_counter(60)
                reset_rls_trig_counter(128)
            end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![attack, tail], 16);
        for g in &mut plan.groups {
            g.mods.clear();
            g.envelope.release = 16;
        }
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        for _ in 0..(RATE as usize / 4096) {
            level(&mut e, &[]);
        }
        let mut up = vec![off(60)];
        if reset {
            up.insert(
                0,
                Timed {
                    at: SampleTime(0),
                    body: Event::midi1(0xB0, 1, 1),
                },
            );
        }
        // ~1 s held: 0.4 at −6 dB ≈ 0.2, unless the counter restarted at key-up.
        let got = level(&mut e, &up);
        assert!((got - expected).abs() < 0.02, "reset {reset}: {got}");
    }
}

/// Output menus see the engine's one stereo pair; `disable_logging` is
/// answered, not counted as unhandled.
#[test]
fn output_channels_and_disable_logging_are_answered() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let e = engine(
        &store,
        vec![z],
        "on init
            disable_logging($NI_LOG_MESSAGE)
            message($NUM_OUTPUT_CHANNELS)
        end on",
    );
    assert_eq!(e.last_message(), "16");
    assert_eq!(e.stats().actions_unhandled, 0);
}

/// `load_ir_sample` swaps an insert convolution's response for the library
/// one it names (any extension), prepared as the one it replaces: in init at
/// once, later through the host and an async id.
#[test]
fn a_script_loads_a_library_response_into_a_convolution() {
    use kontra_engine::{Prepared, Response, ir};
    // One frame at half scale, 16-bit stereo at 48 kHz.
    let half = 16_384i16.to_le_bytes();
    let mut wav = b"RIFF".to_vec();
    wav.extend(40u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 2, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 4).to_le_bytes());
    wav.extend([4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(4u32.to_le_bytes());
    wav.extend(half.iter().chain(&half));
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half.wav");
    std::fs::write(&file, wav).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution { impulse: 0 },
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.impulses = vec![Some(Response {
        left: vec![1.0],
        right: vec![1.0],
    })];
    plan.impulse_laws = vec![(
        "room".into(),
        ir::Impulse {
            sample: 0,
            reverse: false,
            normalize: None,
            predelay_ms: 0.0,
            cuts: None,
            envelope: None,
            mix: None,
            size: [1.0, 1.0],
            length: 1.0,
            window_whole: false,
            rate_divisor: 1.0,
            er_lr_boundary: None,
        },
    )];
    plan.responses = vec![(
        "half".into(),
        ir::Sample {
            name: "Half.wav".into(),
            file,
            offset: 0,
            len: None,
            channels: 0,
            frames: 0,
            rate: 0,
            keystream: None,
            raw: None,
        },
    )];
    let script = kontra_ksp::compile(
        "on init
            declare $id
            load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let later = kontra_ksp::compile(
        "on init
            declare $id
        end on
        on note
            $id := load_ir_sample(\"Half.ncw\", 0, $NI_INSERT_BUS)
        end on
        on async_complete
            message($id & \" \" & $NI_ASYNC_ID)
        end on",
        &[],
    )
    .unwrap();
    let mut resumed = plan.clone();
    resumed.scripts = vec![kontra_host::script::plan(&later, &[], &[])];
    // A convolution with no response yet (one a script made) loads it plain.
    let mut fresh = plan.clone();
    fresh.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution {
            impulse: ir::Impulse::NONE,
        },
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    // The plan's other law mutes: borrowing it in place of the fresh law
    // would be heard.
    fresh.impulse_laws[0].1.mix = Some([[0.0; 2]; 2]);
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.25).abs() < 1e-3, "{l}");
    assert_eq!(e.stats().actions_unhandled, 0);
    let mut e = Engine::new(Arc::new(fresh), store.client(), RATE);
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.25).abs() < 1e-3, "a script-made convolution: {l}");
    assert_eq!(e.stats().actions_unhandled, 0);

    // After init the host decodes it off the audio thread, and the id
    // completes once it plays.
    let resumed = Arc::new(resumed);
    let mut e = Engine::new(Arc::clone(&resumed), store.client(), RATE);
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    let mut requests = Vec::new();
    e.drain_requests(|r| requests.push(r));
    assert_eq!(requests.len(), 1);
    assert!(
        (level(&mut e, &[]) - 0.5).abs() < 1e-3,
        "nothing until installed"
    );
    let old = e.install(Prepared::new(requests[0].clone(), Some(&resumed), RATE));
    assert!(old.request().effect.is_some(), "the room comes back");
    let l = level(&mut e, &[]);
    assert!((l - 0.25).abs() < 1e-3, "{l}");
    assert_eq!(e.last_message(), "1 1");
    assert_eq!(e.stats().actions_unhandled, 0);

    // The manual's first form: an absolute path, read in init.
    let copy = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half_copy.wav");
    std::fs::copy(
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half.wav"),
        &copy,
    )
    .unwrap();
    let by_path = kontra_ksp::compile(
        &format!(
            "on init
                load_ir_sample(\"{}\", 0, $NI_INSERT_BUS)
            end on",
            copy.to_string_lossy().replace('\\', "/")
        ),
        &[],
    )
    .unwrap();
    let mut direct = Plan::clone(&resumed);
    direct.scripts = vec![kontra_host::script::plan(&by_path, &[], &[])];
    let mut e = Engine::new(Arc::new(direct), store.client(), RATE);
    let l = level(&mut e, &[on(60)]);
    assert!((l - 0.25).abs() < 1e-3, "{l}");
    assert_eq!(e.stats().actions_unhandled, 0);
}

/// A seat change: `loadImpulse` then `Time` in one callback. Neither is
/// installed when the next runs, so the knob builds on the requested file,
/// not on the one still playing, and keeps the new file.
#[test]
fn a_time_after_a_load_in_one_callback_keeps_the_new_response() {
    use kontra_engine::{Response, ir};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution { impulse: 0 },
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.impulses = vec![Some(Response {
        left: vec![1.0],
        right: vec![1.0],
    })];
    let law = ir::Impulse {
        sample: 0,
        reverse: false,
        normalize: None,
        predelay_ms: 0.0,
        cuts: None,
        envelope: None,
        mix: None,
        size: [1.0, 1.0],
        length: 1.0,
        window_whole: false,
        rate_divisor: 1.0,
        er_lr_boundary: None,
    };
    plan.impulse_laws = vec![("room".into(), law)];
    let sample = |name: &str| ir::Sample {
        name: name.into(),
        file: std::path::PathBuf::from(name),
        offset: 0,
        len: None,
        channels: 0,
        frames: 0,
        rate: 0,
        keystream: None,
        raw: None,
    };
    plan.responses = vec![
        ("room".into(), sample("Room.wav")),
        ("seat_30".into(), sample("Seat_30.wav")),
    ];
    let tree = "return {params={},db=0,pan=0,layers={},auxs={},
        inserts={{params={Name='Room',Time='1'},fx={2,1,0},impulse={Time=1,PreDelay=2}}}}";
    let source = "function onNote(e)
            loadImpulse(Program.inserts[1], '../IRs/Seat_30.flac')
            Program.inserts[1]:setParameter('Time', 0.5)
            Program.inserts[1]:setParameter('PreDelay', 20)
            postEvent(e)
        end";
    let modules = [("__program.lua".to_string(), tree.to_string())];
    let compiled = kontra_lua::compile(source, &modules, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 480];
    e.process(&mut out, &[on(60)]);
    let mut requests = Vec::new();
    e.drain_requests(|r| requests.push(r.response));
    let last = requests.last().copied().flatten();
    let want = ir::Impulse {
        length: 0.5,
        predelay_ms: 20.0,
        ..law
    };
    assert_eq!(last, Some((1, want)), "{requests:?}");
    assert_eq!(e.stats().actions_unhandled, 0);
}

/// A script's `IRC_*` knobs prepare the slot's own response again: at
/// x 0.5 the predelay is `2·(151^0.5 − 1)` = 22.6 ms, and the knob reads
/// back what it was set to.
#[test]
fn a_scripts_convolution_predelay_prepares_its_response_again() {
    use kontra_engine::{Response, ir};
    let half = 16_384i16.to_le_bytes();
    let mut wav = b"RIFF".to_vec();
    wav.extend(40u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 2, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 4).to_le_bytes());
    wav.extend([4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(4u32.to_le_bytes());
    wav.extend(half.iter().chain(&half));
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("half-predelay.wav");
    std::fs::write(&file, wav).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution { impulse: 0 },
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.impulses = vec![Some(Response {
        left: vec![0.5],
        right: vec![0.5],
    })];
    let law = ir::Impulse {
        sample: 0,
        reverse: false,
        normalize: None,
        predelay_ms: 0.0,
        cuts: None,
        envelope: None,
        mix: None,
        size: [1.0, 1.0],
        length: 1.0,
        window_whole: false,
        rate_divisor: 1.0,
        er_lr_boundary: None,
    };
    plan.impulse_laws = vec![("half".into(), law)];
    plan.responses = vec![(
        "half".into(),
        ir::Sample {
            name: "Half.wav".into(),
            file,
            offset: 0,
            len: None,
            channels: 0,
            frames: 0,
            rate: 0,
            keystream: None,
            raw: None,
        },
    )];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_IRC_PREDELAY, 500000, -1, 0, $NI_INSERT_BUS)
            message(get_engine_par($ENGINE_PAR_IRC_PREDELAY, -1, 0, $NI_INSERT_BUS))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let read: i32 = e.last_message().parse().unwrap();
    assert!((read - 500_000).abs() <= 1, "{read}");
    let mut out = vec![[0.0f32; 2]; 4_800];
    e.process(&mut out, &[on(60)]);
    let onset = out.iter().position(|f| f[0].abs() > 1e-3).unwrap();
    // 22.56 ms is 1083 whole frames.
    assert!((1_080..=1_086).contains(&onset), "{onset}");
    assert!((out[2_000][0] - 0.25).abs() < 1e-3, "{:?}", out[2_000]);
    assert_eq!(e.stats().actions_unhandled, 0);
}

#[test]
fn a_bus_pan_glides_in_a_line_over_50_ms() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    for g in &mut plan.groups {
        g.mods.clear();
        g.bus = 1;
    }
    let bus = plan.buses[0].clone();
    plan.buses.push(bus);
    let script = kontra_ksp::compile(
        "on controller
            set_engine_par($ENGINE_PAR_PAN, 0, -1, -1, 1024)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0; 2]; 480];
    e.process(&mut out, &[on(60)]);
    let [l, r] = out[479];
    // Hard left in Kontakt 8: R falls 0.2 every 10 ms, L holds.
    let cc = Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, 1, 100),
    };
    e.process(&mut out, &[cc]);
    assert!(
        (out[479][0] - l).abs() < 1e-4 && (out[479][1] - 0.8 * r).abs() < 1e-3,
        "{:?} from {l} {r}",
        out[479]
    );
    let mut rest = vec![[0.0; 2]; 1920];
    e.process(&mut rest, &[]);
    assert!(
        rest[1918][1] > 0.0 && rest[1919][1].abs() < 1e-6,
        "{:?}",
        &rest[1916..]
    );
}

#[test]
fn a_scripts_group_pan_glides_as_a_one_pole() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    let source = "on controller\n  set_engine_par($ENGINE_PAR_PAN, 1000000, 0, -1, -1)\nend on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; 48_000];
    e.process(&mut out, &[on(60)]);
    let centre = out[47_999][0];
    e.process(
        &mut out,
        &[Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, 20, 1),
        }],
    );
    // Hard right: the left side falls as a one-pole of 37.5 ms.
    let left = |ms: f32| out[(ms * 48.0) as usize][0] / centre;
    assert!(left(1.0) > 0.9, "{}", left(1.0));
    assert!(
        (left(37.5) - (-1.0f32).exp()).abs() < 0.05,
        "{}",
        left(37.5)
    );
    assert!(left(150.0) < 0.03, "{}", left(150.0));
}

#[test]
fn a_linear_volume_controller_and_an_expression_controller_scale_the_output() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.output.controllers = Some(ir::OutputControllers {
        volume: 7,
        pan: 10,
        top_db: 6.0,
        power: 1,
        expression: Some(11),
    });
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let cc = |n: u8, v: u8| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0, n, v),
    };
    let mut out = vec![[0.0f32; 2]; 48_000];
    e.process(&mut out, &[on(60)]);
    assert!((out[47_999][0] - 0.5).abs() < 1e-4, "{:?}", out[47_999]);
    e.process(&mut out, &[cc(7, 64), cc(11, 32)]);
    let gain = 10f32.powf(6.0 / 20.0) * 64.0 / 127.0 * 32.0 / 127.0;
    assert!(
        (out[47_999][0] - 0.5 * gain).abs() < 1e-4,
        "{:?}",
        out[47_999]
    );
}

#[test]
fn volume_and_pan_controllers_set_the_output_unless_a_script_ignores_them() {
    use kontra_engine::ir;
    let run = |source: &str| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        for g in &mut plan.groups {
            g.mods.clear();
        }
        // Saved at -6 dB; CC 7 replaces it, CC 10 pans.
        plan.output = ir::Output {
            volume_db: -6.0,
            controllers: Some(ir::OutputControllers {
                volume: 7,
                pan: 10,
                top_db: 0.0,
                power: 3,
                expression: None,
            }),
            ..ir::Output::UNITY
        };
        let script = kontra_ksp::compile(source, &[]).unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let cc = |n: u8, v: u8| Timed {
            at: SampleTime(0),
            body: Event::midi1(0xB0, n, v),
        };
        let mut out = vec![[0.0f32; 2]; 48_000];
        e.process(&mut out, &[on(60)]);
        let saved = out[47_999];
        e.process(&mut out, &[cc(7, 64), cc(10, 32)]);
        (saved, out[47_999])
    };
    let (saved, moved) = run("on init\nend on");
    let half = 10f32.powf(-6.0 / 20.0);
    assert!((saved[0] - 0.5 * half).abs() < 1e-4, "{saved:?}");
    let cubed = (64.0f32 / 127.0).powi(3);
    assert!((moved[0] - 0.5 * cubed).abs() < 1e-4, "{moved:?}");
    assert!(
        (moved[1] - 0.5 * cubed * 32.0 / 63.5).abs() < 1e-4,
        "{moved:?}"
    );
    let (saved, ignored) = run("on controller\n  ignore_controller\nend on");
    assert_eq!(saved, ignored);
}

/// A filter a script loads after `on init` follows the shape a later
/// subtype write switches it to: the loaded low pass passes the zone's DC,
/// the high pass it becomes blocks it.
#[test]
fn a_loaded_filter_follows_its_subtype() {
    use kontra_engine::{Prepared, ir};
    let filter = |pass| ir::Filter {
        pass,
        hz: 2000.0,
        stages: 1,
        ladder: None,
        damping: [1.4; 3],
        gain: 1.0,
        octaves: 10.0,
        q_octaves: 0.0,
        band_2v1: false,
    };
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].mods.clear();
    plan.inserts = vec![None];
    let effect = Some(ir::Effect {
        kind: ir::EffectKind::Filter(filter(ir::Pass::Low)),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    });
    plan.slot_shapes.types = vec![ir::SlotType {
        id: 7,
        subtype: false,
        reads: 0,
        kind: 7,
        effect,
        laws: Vec::new().into(),
        model: None,
    }];
    plan.slot_shapes.slots = vec![(ir::RackAt::Inserts, 0)];
    plan.slot_shapes.shapes = vec![ir::SlotShape {
        id: 54,
        filter: filter(ir::Pass::High),
        laws: Vec::new().into(),
    }];
    let script = kontra_ksp::compile(
        "on note
            wait_async(set_engine_par($ENGINE_PAR_EFFECT_TYPE, 7, -1, 0, 1))
            set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, 54, -1, 0, 1)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    let mut requests = Vec::new();
    e.drain_requests(|r| requests.push(r));
    e.install(Prepared::new(requests[0].clone(), None, RATE));
    level(&mut e, &[]);
    let after = level(&mut e, &[]);
    assert!(after.abs() < 1e-3, "{after}");
}

/// A polyphonic variable keeps its note's value in that note's release
/// callback, whatever other notes did meanwhile (KSP manual), as CHORUS
/// keeps the articulation and the id of the note it plays.
#[test]
fn a_release_callback_reads_its_notes_polyphonic_variables() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut a = zone(&mut store, 0.5, 0);
    a.keys = 72..=72;
    let mut b = zone(&mut store, 0.25, 0);
    b.keys = 74..=74;
    let mut e = engine(
        &store,
        vec![a, b],
        "on init
            declare polyphonic $id
        end on
        on note
            ignore_event($EVENT_ID)
            $id := play_note($EVENT_NOTE + 12, $EVENT_VELOCITY, 0, 0)
        end on
        on release
            note_off($id)
        end on",
    );
    assert!((level(&mut e, &[on(60), on(62)]) - 0.75).abs() < 1e-3);
    let after = level(&mut e, &[off(60)]);
    assert!(
        (after - 0.25).abs() < 1e-3,
        "the first note's child still plays: {after}"
    );
    assert_eq!(level(&mut e, &[off(62)]), 0.0);
}

/// What Kontakt 8.13.1 showed for ANALOG STRINGS' parameters at settings
/// 0, .1, .25, .5, .75 and 1 (oracle probe 2026-10-29, scratch/laneB/disp).
#[test]
fn parameter_texts_read_as_kontakt_shows_them() {
    let cases = [
        ("CUTOFF", "  8.2| 18.9| 66.4|538.6|  4.4k| 35.5k"),
        ("RESONANCE", "0.0|10.0|25.0|50.0|75.0|100.0"),
        ("ATK_CURVE", "-100|-80|-50|0|50|100"),
        ("BITS", "  1.0|  1.6|  4.0|  8.0| 12.0|Off"),
        ("FREQUENCY", " 50.0|  4.8k| 12.0k| 24.0k| 36.0k|Off"),
        ("CH_PHASE", "  0.0|  9.0| 22.5| 45.0| 67.5| 90.0"),
        ("CH_SPEED", " 0.05| 0.08| 0.18| 0.63|  2.2|  8.0"),
        ("COMP_ATTACK", "  1.0|  3.4| 10.8| 52.8|232.4|  1.0k"),
        ("COMP_DECAY", " 50.0| 74.6|135.0|358.7|948.0|  2.5k"),
        ("FREQ2", " 20.0| 39.9|112.5|632.5|  3.6k| 20.0k"),
        ("GAIN1", "-18.0|-14.4| -9.0| 0.00|  9.0| 18.0"),
        ("LFO_DELAY", " 0.00|  2.7| 14.8|139.4|  1.2k| 10.0k"),
        ("LIM_IN_GAIN", "-24.0|-19.2|-12.0| 0.00| 12.0| 24.0"),
        ("LIM_RELEASE", " 10.0| 16.7| 34.3|107.7|329.5|  1.0k"),
        ("RATIO", "1: 1.0|1: 1.4|1: 2.2|1: 5.0|1:11.2|1:25.0"),
        ("RV_PREDELAY", " 0.00|  1.1|  4.2| 17.1| 56.9|180.0"),
        ("SHAPE", "-100.0|-80.0|-50.0|0.0|50.0|100.0"),
        ("STEREO", "mono|-80.0|-50.0|0.0|50.0|100.0"),
        ("STEREO_PAN", "100 L|80 L|50 L|Center|50 R|100 R"),
        ("THRESHOLD", "-68.0|-61.5|-51.8|-35.5|-19.2| -3.0"),
    ];
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (name, want) in cases {
        let shown: Vec<_> = [0, 100_000, 250_000, 500_000, 750_000, 1_000_000]
            .map(|v| format!("get_engine_par_disp_ext($ENGINE_PAR_{name}, {v}, -1, -1, -1)"))
            .into();
        let source = format!(
            "on init\n declare @t\n @t := {}\nend on\non note\n message(@t)\nend on",
            shown.join(" & \"|\" & ")
        );
        let mut e = engine(&store, Vec::new(), &source);
        level(&mut e, &[on(60)]);
        assert_eq!(e.last_message(), want, "{name}");
    }
}

/// Every `get_engine_par_disp` text Kontakt 8.13.1 printed for a module's
/// knobs (`tools/kontakt-oracle/disp_sweep.py`, rows: name, value, text),
/// shown again by KONTRA at the same values.
#[test]
fn every_measured_engine_par_text_reads_as_kontakt_shows_it() {
    let table = include_str!("../../../../docs/re/kontakt-bindings/engine-par-disp.tsv");
    let mut by_name: Vec<(&str, Vec<&str>, Vec<&str>)> = Vec::new();
    for line in table.lines().filter(|l| !l.starts_with('#')) {
        let mut cells = line.splitn(3, '\t');
        let (Some(name), Some(x), Some(text)) = (cells.next(), cells.next(), cells.next()) else {
            panic!("bad row {line:?}");
        };
        match by_name.last_mut() {
            Some((n, xs, texts)) if *n == name => {
                xs.push(x);
                texts.push(text);
            }
            _ => by_name.push((name, vec![x], vec![text])),
        }
    }
    // Names measured but not shown yet: the table's `# pending` line.
    let pending: Vec<&str> = (table.lines())
        .find_map(|l| l.strip_prefix("# pending:"))
        .map_or(Vec::new(), |l| l.split_whitespace().collect());
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut wrong = Vec::new();
    let mut now_right = Vec::new();
    for (name, xs, want) in &by_name {
        // Twenty points a script: a KSP string holds only so many texts.
        let shown: String = (xs.chunks(20))
            .map(|xs| {
                let reads: String = (xs.iter())
                    .map(|x| {
                        format!(
                            " @t := @t & get_engine_par_disp_ext({name}, {x}, -1, -1, -1) & \"|\"\n"
                        )
                    })
                    .collect();
                let source =
                    format!("on init\n declare @t\n{reads}end on\non note\n message(@t)\nend on");
                let mut e = engine(&store, Vec::new(), &source);
                level(&mut e, &[on(60)]);
                e.last_message().to_owned()
            })
            .collect();
        let want = want.iter().map(|t| format!("{t}|")).collect::<String>();
        let right = shown == want;
        if pending.contains(name) {
            if right {
                now_right.push(*name);
            }
        } else if !right {
            wrong.push(format!("{name}\n  kontakt {want}\n  kontra  {shown}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        by_name.len(),
        wrong.join("\n")
    );
    assert!(
        now_right.is_empty(),
        "shown right now, drop from `# pending`: {now_right:?}"
    );
}

/// Every filter family's `$ENGINE_PAR_CUTOFF` display dispatches on the slot's
/// active subtype (saved or switched) and matches Kontakt 8.13.1 (`disp_sweep.py`,
/// 2026-11-26) at all 10 sweep points (KT-10).
#[test]
fn cutoff_display_dispatches_by_filter_subtype() {
    let pts = [
        0, 50_000, 100_000, 250_000, 333_333, 500_000, 666_667, 750_000, 900_000, 1_000_000,
    ];
    let cases: &[(i32, [&str; 10])] = &[
        (
            100,
            [
                "  8.2", " 12.4", " 18.9", " 66.4", "133.4", "538.6", "  2.2k", "  4.4k", " 15.4k",
                " 35.5k",
            ],
        ),
        (
            52,
            [
                " 26.0", " 36.2", " 50.4", "136.6", "237.6", "718.9", "  2.2k", "  3.8k", " 10.2k",
                " 19.9k",
            ],
        ),
        (
            31,
            [
                " 26.0", " 36.2", " 50.4", "136.6", "237.6", "718.9", "  2.2k", "  3.8k", " 10.2k",
                " 19.9k",
            ],
        ),
        (
            70,
            [
                " 26.0", " 37.2", " 53.4", "157.8", "288.1", "959.7", "  3.2k", "  5.8k", " 17.2k",
                " 35.5k",
            ],
        ),
        (
            16,
            [
                " 26.0", " 34.6", " 46.2", "110.0", "178.0", "466.2", "  1.2k", "  2.0k", "  4.7k",
                "  8.4k",
            ],
        ),
        (
            17,
            [
                " 26.0", " 34.6", " 46.2", "110.0", "178.0", "466.2", "  1.2k", "  2.0k", "  4.7k",
                "  8.4k",
            ],
        ),
        (
            19,
            [
                " 26.0", " 35.8", " 49.3", "128.9", "220.0", "640.5", "  1.9k", "  3.2k", "  8.3k",
                " 15.8k",
            ],
        ),
        (
            8,
            [
                " 43.6", " 63.8", " 91.2", "248.3", "422.8", "  1.2k", "  3.3k", "  5.4k",
                " 12.6k", " 21.8k",
            ],
        ),
        (
            2,
            [
                " 43.6", " 63.8", " 91.2", "248.3", "422.8", "  1.2k", "  3.3k", "  5.4k",
                " 12.6k", " 21.8k",
            ],
        ),
        (
            3,
            [
                " 36.1", " 52.8", " 75.5", "205.7", "350.2", "990.3", "  2.7k", "  4.5k", " 10.5k",
                " 18.1k",
            ],
        ),
        (
            13,
            [
                " 0.00", "  5.0", " 10.0", " 25.0", " 33.3", " 50.0", " 66.7", " 75.0", " 90.0",
                "100.0",
            ],
        ),
        (
            14,
            [
                " 0.00", "  5.0", " 10.0", " 25.0", " 33.3", " 50.0", " 66.7", " 75.0", " 90.0",
                "100.0",
            ],
        ),
        (
            15,
            [
                " 0.00", "  5.0", " 10.0", " 25.0", " 33.3", " 50.0", " 66.7", " 75.0", " 90.0",
                "100.0",
            ],
        ),
        (
            63,
            [
                "  2.6", "  4.3", "  7.3", " 34.6", " 82.4", "466.2", "  2.6k", "  6.3k", " 29.8k",
                " 84.4k",
            ],
        ),
    ];
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (i, &(sub, want)) in cases.iter().enumerate() {
        let mut lines = String::from("on init\n  declare @out\n");
        for raw in pts {
            lines.push_str(&format!(
                "  @out := @out & get_engine_par_disp_ext($ENGINE_PAR_CUTOFF, {raw}, -1, {i}, 1) & \"|\"\n"
            ));
        }
        lines.push_str("  message(@out)\nend on\n");
        let script = kontra_ksp::compile(&lines, &[]).unwrap();
        let mut plan = Plan::new(Vec::new(), 16);
        plan.slot_shapes.subtypes = vec![(kontra_engine::ir::RackAt::Inserts, i as u8, sub)];
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        let expected: String = want.iter().map(|t| format!("{t}|")).collect();
        assert_eq!(e.last_message(), expected, "subtype {sub}");
    }
    // Generic/empty slot (-1, -1, -1) still uses AR LP2 default (538.6 at 500000).
    let script = kontra_ksp::compile(
        "on init\n  message(get_engine_par_disp_ext($ENGINE_PAR_CUTOFF, 500000, -1, -1, -1))\nend on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "538.6");
}

/// A fresh knob, slider or value edit holds its minimum, as Kontakt 8.13.1
/// read it back in on init (oracle 2026-10-29, scratch/laneB/vedit). CHORUS's
/// legato velocity split divided by its (2, 4) value edit, 0 before.
#[test]
fn a_new_ranged_control_starts_at_its_minimum() {
    let source = "on init
            declare ui_value_edit $ve(2, 4, 1)
            declare ui_value_edit $vn(-9, -3, 1)
            declare ui_knob $kn(5, 9, 1)
            declare ui_slider $sl(3, 7)
            declare @t
            @t := $ve & \";\" & $vn & \";\" & $kn & \";\" & $sl & \";\" & 100 / $ve
        end on
        on note
            message(@t)
        end on";
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine(&store, Vec::new(), source);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "2;-9;5;3;50");
}

/// Text typed into a text edit lands in its variable before its callback
/// runs, as `Rack::control_text` sends it.
#[test]
fn a_text_edit_callback_reads_the_typed_text() {
    let source = "on init
            declare ui_text_edit @name
            message(get_ui_id(@name))
        end on
        on ui_control(@name)
            message(@name)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let cell = kontra_host::ui::Face::of(&script, &[])
        .text_cell("@name")
        .unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[]);
    let id: i32 = e.last_message().parse().unwrap();
    let typed = kontra_engine::Text::from_str_cut("Hi").0;
    e.vm_mut(0).unwrap().set_text(cell as usize, typed);
    e.set_control(0, id, 0);
    assert_eq!(e.last_message(), "Hi");
}

/// A click on a table's cell writes that cell, and its callback reads which
/// one as `$NI_CONTROL_PAR_IDX` (KSP manual, ui_table).
#[test]
fn a_table_click_sets_its_cell_and_names_it() {
    let source = "on init
            declare ui_table %t[4](2, 2, 100)
            message(get_ui_id(%t))
        end on
        on ui_control(%t)
            message($NI_CONTROL_PAR_IDX & \",\" & %t[2] & %t[0])
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[]);
    let id: i32 = e.last_message().parse().unwrap();
    e.set_click(0, id, [false; 3], 2);
    e.set_control(0, id, 70);
    assert_eq!(e.last_message(), "2,700");
    // A write with no click of its own (MIDI learn) sets the first cell.
    e.set_control(0, id, 30);
    assert_eq!(e.last_message(), "2,7030");
}

/// A click's modifier keys read back as `$CONTROL_PAR_KEY_SHIFT/ALT/CONTROL`
/// in the control's callback, and a plain click clears them (KSP manual).
#[test]
fn a_switch_callback_reads_the_keys_held_at_the_click() {
    let source = "on init
            declare ui_switch $s
            message(get_ui_id($s))
        end on
        on ui_control($s)
            declare $id
            $id := get_ui_id($s)
            message(get_control_par($id, $CONTROL_PAR_KEY_SHIFT) & get_control_par($id, $CONTROL_PAR_KEY_ALT) & get_control_par($id, $CONTROL_PAR_KEY_CONTROL))
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[]);
    let id: i32 = e.last_message().parse().unwrap();
    e.set_click(0, id, [false, false, true], 0);
    e.set_control(0, id, 1);
    assert_eq!(e.last_message(), "001");
    e.set_click(0, id, [true, true, false], 0);
    e.set_control(0, id, 0);
    assert_eq!(e.last_message(), "110");
    e.set_click(0, id, [false; 3], 0);
    e.set_control(0, id, 1);
    assert_eq!(e.last_message(), "000");
}

#[test]
fn load_array_mode_two_restores_text_from_library_data() {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "on init\n declare !names[3]\n load_array(!names, 2)\n message(!names[0] & \":\" & !names[1])\nend on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let data = vec![("names".into(), b"!names\nfirst\nsecond\n".to_vec())];
    let mut plan = Plan::new(vec![], 4);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &data)];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "first:second");
    assert_eq!(e.stats().actions_unhandled, 0);

    let wrong_name = vec![("names".into(), b"!other\nfirst\n".to_vec())];
    let mut plan = Plan::new(vec![], 4);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &wrong_name)];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.stats().actions_unhandled, 1);
}

#[test]
fn get_folder_patch_returns_prepared_directory() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "on init\n message(get_folder($GET_FOLDER_LIBRARY_DIR) & get_folder($GET_FOLDER_PATCH_DIR))\nend on";
    let instrument = ir::Instrument {
        source_path: Some("/library/Instruments/Test.nki".into()),
        library_path: Some("/library".into()),
        scripts: vec![ir::Script {
            name: "test".into(),
            slot: 0,
            dialect: ir::Dialect::Ksp,
            source: source.into(),
            saved: vec![],
            data: vec![],
            links: vec![],
            container: None,
            player: false,
            midi_channel: None,
        }],
        ..ir::Instrument::DEFAULT
    };
    let loaded = kontra_host::instrument::build(instrument, RATE, &mut store);
    let e = Engine::new(Arc::new(loaded.plan), store.client(), RATE);
    assert_eq!(e.last_message(), "/library//library/Instruments/");
    assert_eq!(e.stats().actions_unhandled, 0);
}

/// A script's shorter `fade_out` on a voice already fading from a steal ends
/// it sooner, and the steal still counts once.
#[test]
fn a_shorter_fade_out_ends_a_stolen_voice_sooner() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let script = kontra_ksp::compile(
        "on init
            declare $first := 0
        end on
        on note
            if ($EVENT_NOTE = 60)
                $first := $EVENT_ID
            else
                wait(100)
                fade_out($first, 100, 1)
            end if
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(zones, 1);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    // The steal alone fades over 10 ms (480 frames); the 100 µs fade ends it
    // within the first 64 frames, leaving the new note's 0.5.
    let mut out = vec![[0.0; 2]; 64];
    e.process(&mut out, &[on(61)]);
    assert!((out[63][0] - 0.5).abs() < 1e-3, "{}", out[63][0]);
    assert_eq!(e.stats().voices_stolen, 1);
}

#[test]
fn get_folder_factory_returns_prepared_path_or_empty() {
    let script = kontra_ksp::compile(
        "on init\n message(get_folder($GET_FOLDER_FACTORY_DIR))\nend on",
        &[],
    )
    .unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (folder, expected) in [(Some("/factory/"), "/factory/"), (None, "")] {
        let mut plan = Plan::new(vec![], 4);
        let mut script_plan = kontra_host::script::plan(&script, &[], &[]);
        script_plan.factory_folder = folder.map(|f| kontra_engine::Text::from_str_cut(f).0);
        plan.scripts.push(script_plan);
        let engine = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(engine.last_message(), expected);
        assert_eq!(engine.stats().actions_unhandled, 0);
    }
}

/// `$GET_FOLDER_RC_DIR` is the folder of the library's resource container, and
/// empty without one (the manual).
#[test]
fn get_folder_rc_returns_the_container_folder_or_empty() {
    let script = kontra_ksp::compile(
        "on init\n message(get_folder($GET_FOLDER_RC_DIR))\nend on",
        &[],
    )
    .unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    for (folder, expected) in [(Some("/lib/"), "/lib/"), (None, "")] {
        let mut plan = Plan::new(vec![], 4);
        let mut script_plan = kontra_host::script::plan(&script, &[], &[]);
        script_plan.rc_folder = folder.map(|f| kontra_engine::Text::from_str_cut(f).0);
        plan.scripts.push(script_plan);
        let engine = Engine::new(Arc::new(plan), store.client(), RATE);
        assert_eq!(engine.last_message(), expected);
        assert_eq!(engine.stats().actions_unhandled, 0);
    }
}

/// `fade_out` without stopping leaves the voice playing silent until
/// `fade_in` brings it back (the manual's stutter), and `fade_in` on a new
/// note starts its voices from silence.
#[test]
fn a_fade_out_without_stop_comes_back_with_a_fade_in() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $id := 0
        end on
        on note
            select ($EVENT_NOTE)
                case 60
                    $id := $EVENT_ID
                case 61
                    ignore_event($EVENT_ID)
                    fade_out($id, 1000, 0)
                case 62
                    ignore_event($EVENT_ID)
                    fade_in($id, 1000)
            end select
        end on",
    );
    let full = level(&mut e, &[on(60)]);
    assert!(full > 0.1, "{full}");
    assert_eq!(level(&mut e, &[on(61)]), 0.0);
    assert!((level(&mut e, &[on(62)]) - full).abs() < 1e-4);
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on note\n fade_in($EVENT_ID, 1000000)\nend on",
    );
    let rising = level(&mut e, &[on(63)]);
    assert!(rising > 0.0 && rising < full / 4.0, "{rising} of {full}");
    // A fade out asked before the note's voices start still happens, holding
    // or stopping.
    for stop in [0, 1] {
        let zones = vec![zone(&mut store, 0.5, 0)];
        let script = format!("on note\n fade_out($EVENT_ID, 1000, {stop})\nend on");
        let mut e = engine(&store, zones, &script);
        let mut out = vec![[0.0; 2]; 48];
        e.process(&mut out, &[on(64)]);
        assert!(out[0][0] > 0.0, "the attack sounds, then fades ({stop})");
        assert_eq!(out[47][0], 0.0, "silent at the fade's end ({stop})");
    }
    // A pending stopping fade stays: a later fade in does not bring it back.
    let zones = vec![zone(&mut store, 0.5, 0)];
    let script = "on note\n fade_out($EVENT_ID, 1000, 1)\n fade_in($EVENT_ID, 1000)\nend on";
    let mut e = engine(&store, zones, script);
    assert_eq!(level(&mut e, &[on(64)]), 0.0);
}

/// A stopping fade ends the note, and with it the notes played for its length.
#[test]
fn a_stopping_fade_ends_the_notes_played_for_its_length() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on note
            if ($EVENT_NOTE = 60)
                play_note(72, 100, 0, -1)
                fade_out($EVENT_ID, 1000, 1)
            end if
        end on",
    );
    assert_eq!(level(&mut e, &[on(60)]), 0.0);
}

/// KSP manual (`set_snapshot_type`): "Loading a snapshot always resets
/// Kontakt's audio engine". A reset fades every voice and ends every
/// callback waiting to go on, so nothing of the old preset plays on.
#[test]
fn a_reset_ends_the_callbacks_waiting_to_go_on() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $n
        end on
        on note
            while (1 = 1)
                wait(10000)
                inc($n)
                message($n)
            end while
        end on",
    );
    level(&mut e, &[on(60)]);
    let before = e.last_message().to_owned();
    assert_ne!(before, "", "the callback waits and goes on");
    e.reset();
    assert_eq!(level(&mut e, &[]), 0.0, "its voice faded out");
    level(&mut e, &[]);
    assert_eq!(e.last_message(), before, "the loop went on after the reset");
}

/// A known parameter on a target the instrument lacks: the set is dropped,
/// the read is 0, the text is "" and the script runs on, every call
/// answered (Kontakt 8.13.1, its getter's miss path and an oracle probe).
#[test]
fn a_parameter_on_a_missing_target_reads_zero_and_shows_nothing() {
    let source = "on init
            declare @t
            set_engine_par($ENGINE_PAR_CUTOFF, 300000, 9999, 0, -1)
            @t := get_engine_par($ENGINE_PAR_CUTOFF, 9999, 0, -1) & \"|\"
            @t := @t & get_engine_par_disp($ENGINE_PAR_CUTOFF, 9999, 0, -1) & \"|on\"
        end on
        on note
            message(@t)
        end on";
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine(&store, Vec::new(), source);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "0||on");
    assert_eq!(e.unhandled_actions(), []);
}

#[test]
fn pgs_init_is_sized_for_every_key_and_shared_between_slots() {
    use std::fmt::Write;
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut first = String::from("on init\n");
    let mut second = String::from("on init\n declare $errors\n");
    for i in 0..420 {
        let len = i % 7 + 1;
        writeln!(first, "pgs_create_key(K{i}, {len})\npgs_set_key_val(K{i}, {}, {})\npgs_create_str_key(S{i})\npgs_set_str_key_val(S{i}, \"value{i}\")", len - 1, i + 1).unwrap();
        // Kontakt has no string comparison (conformance `str_cond_note`): the
        // string keys are read back by the message on note.
        writeln!(
            second,
            "if (pgs_get_key_val(K{i}, {}) # {})\n inc($errors)\nend if",
            len - 1,
            i + 1
        )
        .unwrap();
    }
    first.push_str(
        "pgs_create_key(K0, 256)\npgs_set_key_val(K0, 1, 123)\npgs_create_str_key(S0)\nend on\n",
    );
    second.push_str("if (pgs_get_key_val(K0, 1) # 0)\n inc($errors)\nend if\n");
    second.push_str("message($errors)\nend on\non note\n message(pgs_get_key_val(K419, 6) & \" \" & pgs_get_str_key_val(S419) & \" \" & pgs_get_str_key_val(S1))\nend on\n");
    let slot = |source: &str| {
        kontra_host::script::plan(&kontra_ksp::compile(source, &[]).unwrap(), &[], &[])
    };
    let mut plan = Plan::new(vec![], 0);
    plan.scripts = vec![slot(&first), slot(&second)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "0");
    assert_eq!(e.pgs_budget().integer_keys, 484);
    assert_eq!(e.pgs_budget().string_keys, 484);
    assert!(e.unhandled_actions().is_empty());
    e.reset();
    assert_eq!(e.pgs_budget().integer_keys, 484);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "420 value419 value1");
}

#[test]
fn pgs_creation_in_note_controller_and_ui_callbacks_is_shared() {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine(
        &store,
        vec![],
        "on init
        declare ui_knob $k (0, 100, 1)
        message(get_ui_id($k))
    end on
    on note
        pgs_create_key(NOTEKEY, 2)
        pgs_set_key_val(NOTEKEY, 1, 42)
    end on
    on controller
        pgs_create_str_key(CCTEXT)
        pgs_set_str_key_val(CCTEXT, \"controller\")
    end on
    on ui_control ($k)
        pgs_create_key(UIKEY, 1)
        pgs_set_key_val(UIKEY, 0, pgs_get_key_val(NOTEKEY, 1))
        if (pgs_str_key_exists(CCTEXT) and not pgs_str_key_exists(NOTEXT))
            message(pgs_get_key_val(UIKEY, 0) & \" \" & pgs_get_str_key_val(CCTEXT))
        end if
    end on",
    );
    let id = e.last_message().parse().unwrap();
    level(&mut e, &[on(60)]);
    let now = e.now();
    level(
        &mut e,
        &[Timed {
            at: now,
            body: Event::midi1(0xb0, 1, 1),
        }],
    );
    e.set_control(0, id, 1);
    assert_eq!(e.last_message(), "42 controller");
    assert!(e.unhandled_actions().is_empty());
}

#[test]
#[ignore = "representative timing measurement; run with --release --ignored --nocapture"]
fn pgs_callback_timing() {
    use std::{fmt::Write, time::Instant};
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut source =
        String::from("on init\n declare ui_knob $k (0, 100, 1)\n message(get_ui_id($k))\n");
    for i in 0..420 {
        writeln!(source, "pgs_create_key(K{i}, 4)\npgs_create_str_key(S{i})").unwrap();
    }
    source.push_str("end on\non ui_control ($k)\n pgs_create_key(NEWKEY, 256)\n pgs_create_str_key(NEWSTRING)\n pgs_set_key_val(K419, 3, 42)\n pgs_set_str_key_val(S419, \"value\")\nend on\n");
    let mut e = engine(&store, vec![], &source);
    let id = e.last_message().parse().unwrap();
    let budget = e.pgs_budget();
    let start = Instant::now();
    e.set_control(0, id, 1);
    let first = start.elapsed().as_nanos();
    let mut times = Vec::with_capacity(10_000);
    for i in 0..10_000 {
        let start = Instant::now();
        e.set_control(0, id, 1 + i % 2);
        times.push(start.elapsed().as_nanos());
    }
    times.sort_unstable();
    println!(
        "budget={budget:?}; first={first}ns p50={}ns p95={}ns p99={}ns max={}ns",
        times[5000], times[9500], times[9900], times[9999]
    );
}

/// Each Kontakt identity reaches the intended physical field and can be read
/// back through the same measured law. The type change exposes the prepared
/// slot without relying on rendered audio to identify a field.
#[test]
fn reverb_controls_write_read_and_keep_missing_target_semantics() {
    use kontra_engine::{Prepared, ir};
    let cases = [
        ("TIME", ir::ReverbPar::Seconds),
        ("SIZE", ir::ReverbPar::Size),
        ("DAMPING", ir::ReverbPar::Damping),
        ("DIFF", ir::ReverbPar::Diffusion),
        ("PREDELAY", ir::ReverbPar::Predelay),
        ("HIGHCUT", ir::ReverbPar::HighCut),
        ("LOWSHELF", ir::ReverbPar::LowShelf),
        ("STEREO", ir::ReverbPar::Stereo),
        ("MOD", ir::ReverbPar::Modulation),
    ];
    for (name, par) in cases {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let original = kontra_format_kontakt::reverb(0, [0.5; 9]);
        plan.inserts = vec![Some(ir::Effect {
            kind: ir::EffectKind::Reverb(original.clone()),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let source = format!(
            "on note\n\
            set_engine_par($ENGINE_PAR_RV2_{name}, 250000, -1, 0, $NI_INSERT_BUS)\n\
            message(get_engine_par($ENGINE_PAR_RV2_{name}, -1, 0, $NI_INSERT_BUS))\n\
            set_engine_par($ENGINE_PAR_RV2_TYPE, $NI_REVERB2_TYPE_HALL, -1, 0, $NI_INSERT_BUS)\n\
            end on"
        );
        let script = kontra_ksp::compile(&source, &[]).unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        level(&mut e, &[on(60)]);
        let read: i32 = e.last_message().parse().unwrap();
        assert!((read - 250_000).abs() <= 1, "{name}: {read}");
        let mut requests = Vec::new();
        e.drain_requests(|r| requests.push(r));
        let [request] = &requests[..] else {
            panic!("{name}: {requests:?}")
        };
        let Some(ir::EffectKind::Reverb(actual)) =
            request.effect.as_ref().map(|effect| effect.kind.clone())
        else {
            panic!("{name}: {request:?}");
        };
        let expected = kontra_format_kontakt::reverb_laws().get(par).eval(0.25);
        for control in ir::ReverbPar::ALL {
            let want = if control == par {
                expected
            } else {
                original.control(control)
            };
            assert_eq!(actual.control(control), want, "{name} changed {control:?}");
        }
        e.install(Prepared::new(request.clone(), None, RATE));
    }

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine(
        &store,
        Vec::new(),
        "on note\n\
        set_engine_par($ENGINE_PAR_RV2_TIME, 250000, -1, 42, $NI_INSERT_BUS)\n\
        message(get_engine_par($ENGINE_PAR_RV2_TIME, -1, 42, $NI_INSERT_BUS))\n\
        end on",
    );
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "0");
    assert_eq!(e.unhandled_actions(), []);
}

#[test]
fn reverb_control_on_non_reverb_remains_unhandled() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Gain(0.75),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let source = "on note\n\
        set_engine_par($ENGINE_PAR_RV2_TIME, 250000, -1, 0, $NI_INSERT_BUS)\n\
        message(get_engine_par($ENGINE_PAR_RV2_TIME, -1, 0, $NI_INSERT_BUS))\n\
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    let actions = e.unhandled_actions();
    assert!(
        actions
            .iter()
            .any(|(action, _)| *action == kontra_engine::Action::SetEnginePar),
        "{actions:?}"
    );
    assert!(
        actions
            .iter()
            .any(|(action, _)| *action == kontra_engine::Action::GetEnginePar),
        "{actions:?}"
    );
}

/// A callback that plays more notes than the note table holds: the table
/// steals the oldest of them before any starts, and the last note played
/// still sounds (it was dropped once a full start list held the stolen ones).
#[test]
fn a_callback_playing_past_the_note_table_still_starts_its_last_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut filler = zone(&mut store, 0.0, 0);
    filler.keys = 72..=72;
    let mut last = zone(&mut store, 0.5, 0);
    last.keys = 84..=84;
    let mut e = engine(
        &store,
        vec![filler, last],
        "on init
            declare $i
        end on
        on note
            ignore_event($EVENT_ID)
            $i := 0
            while ($i < 199)
                play_note(72, $EVENT_VELOCITY, 0, -1)
                inc($i)
            end while
            play_note(84, $EVENT_VELOCITY, 0, -1)
        end on",
    );
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    assert_eq!(e.stats().notes_refused, 0);
}

/// Dolce's empty START groups: an envelope stage written to a group with no
/// envelope (`find_mod` answers 0 for a miss) is a missing target, answered.
#[test]
fn an_envelope_stage_on_a_group_without_one_is_a_missing_target() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (a, b) = (zone(&mut store, 0.5, 0), zone(&mut store, 0.5, 0));
    let mut e = engine(
        &store,
        vec![a],
        "on init
            set_engine_par($ENGINE_PAR_ATTACK, 500000, 0, find_mod(0, \"ENV_AHDSR\"), -1)
            set_engine_par($ENGINE_PAR_SUSTAIN, 1000000, 0, 0, -1)
            message(get_engine_par($ENGINE_PAR_ATTACK, 0, 0, -1) & \"|\" ...
                & get_engine_par_disp($ENGINE_PAR_ATTACK, 0, 0, -1) & \"|\")
        end on",
    );
    assert_eq!(e.unhandled_actions(), vec![]);
    // A missing target reads 0 and shows "".
    assert_eq!(e.last_message(), "0||");
    // The dropped writes leave the group's envelope as it was.
    let mut plain = engine(&store, vec![b], "on init\nend on");
    assert_eq!(level(&mut e, &[on(60)]), level(&mut plain, &[on(60)]));
}

/// `load_performance_view` loads the view the host prepared, by its file
/// name in any case; another name has no view to load.
#[test]
fn a_script_loads_only_the_performance_view_it_has() {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let data = [(
        "performance_view/Main.nckp".to_owned(),
        br#"{"value":{"performanceView":{}}}"#.to_vec(),
    )];
    let run = |name: &str| {
        let source = format!("on init\n load_performance_view(\"{name}\")\nend on");
        let script = kontra_ksp::compile(&source, &[]).unwrap();
        let mut plan = Plan::new(vec![], 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &data)];
        Engine::new(Arc::new(plan), store.client(), RATE).unhandled_actions()
    };
    assert_eq!(run("main"), vec![]);
    assert_eq!(run("Main.nckp"), vec![]);
    assert_eq!(run("MAIN.NCKP"), vec![]);
    assert_eq!(
        run("Other"),
        vec![(kontra_engine::Action::LoadPerformanceView, 1)]
    );
}

/// A knob's declared range reads back as its min and max, a performance
/// view knob's too (Conflux loops its wavetables up to `$WTSelect`'s max).
#[test]
fn a_knobs_declared_range_reads_back() {
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "on init
        load_performance_view(\"v\")
        declare ui_knob $k(-5, 40, 1)
        message(get_control_par(get_ui_id($k), $CONTROL_PAR_MIN_VALUE) & \" \" & ...
            get_control_par(get_ui_id($k), $CONTROL_PAR_MAX_VALUE) & \" \" & ...
            get_control_par(get_ui_id($wt), $CONTROL_PAR_MAX_VALUE))
    end on";
    let script = kontra_ksp::compile_with_view(
        source,
        &[],
        &[("$wt", kontra_ksp::ControlKind::Knob, &[0, 99, 1])],
    )
    .unwrap();
    let mut plan = Plan::new(vec![], 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "-5 40 99");
}

/// Conflux: a route the engine does not carry (a wavetable target) keeps
/// the depth it was saved with; a script reads it, shows it and moves it.
#[test]
fn a_route_not_carried_keeps_its_depth_for_the_script() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].routes = vec![ir::Routes {
        slot: 53,
        name: "CC1".into(),
        names: vec!["WT_POSITION".into()],
        depths: vec![-1.0],
    }];
    let script = kontra_ksp::compile(
        "on init
            declare $before
            $before := get_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 53, -1)
            set_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 1000000, 0, 53, -1)
            message($before & \" \" & get_engine_par($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 53, -1) ...
                & \" \" & get_engine_par_disp($ENGINE_PAR_MOD_TARGET_MP_INTENSITY, 0, 53, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    let message = e.last_message();
    assert!(message.starts_with("0 1000000 "), "{message}");
}

/// Morphology finds its wavetables' zones by name and reads their group;
/// Conflux reads which effect each instrument insert slot holds. Values as
/// Kontakt 8.13.1 answered them (find_zone is exact; a missing zone reads
/// -1; ANALOG's Jump slot reads 31 and an empty one 0).
#[test]
fn a_script_finds_zones_and_reads_their_slots_types() {
    use kontra_engine::{SavedZoneDesc, ir};
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.push_saved_zone(
        SavedZoneDesc {
            id: 3494,
            group: 932,
            keys: 24..=108,
            velocities: 1..=127,
            root: 36,
            start: 0,
            end: 204_800,
            start_mod: 204_800,
            sample_rate: 44_100,
            volume_db: 0.0,
            pan: 0.0,
            tune_semitones: 0.0,
            key_fade: (0, 0),
            velocity_fade: (0, 0),
            sample_idx: None,
            custom_name: Some("Warmth"),
            loops: &[],
        },
        None,
    );
    plan.inserts = vec![
        Some(ir::Effect {
            kind: ir::EffectKind::Gain(1.0),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }),
        None,
    ];
    plan.slot_shapes.saved_types = vec![(ir::RackAt::Inserts, 0, 31)];
    plan.slot_shapes.types = vec![ir::SlotType {
        id: 0,
        subtype: false,
        reads: 0,
        kind: 0,
        effect: None,
        laws: Vec::new().into(),
        model: None,
    }];
    let script = kontra_ksp::compile(
        "on init
            declare ui_waveform $wave(6, 6)
            declare $z
            $z := find_zone(\"Warmth\")
            attach_zone($wave, $z, 0)
            message($z & \" \" & find_zone(\"warmth\") ...
                & \" \" & get_zone_par($z, $ZONE_PAR_GROUP) ...
                & \" \" & get_zone_par($z, $ZONE_PAR_ROOT_KEY) ...
                & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_END) ...
                & \" \" & get_zone_par(1, $ZONE_PAR_GROUP) ...
                & \" \" & get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 0, 1) ...
                & \" \" & get_engine_par($ENGINE_PAR_EFFECT_TYPE, -1, 1, 1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    assert_eq!(e.last_message(), "3494 -1 932 36 204800 -1 31 0");
}

/// A module KONTRA has no processor for keeps the values it was saved with
/// and those a script sets (Replika's saturation): they
/// read back, and on a slot holding another type the control names nothing
/// and reads 0.
#[test]
fn an_uncarried_modules_controls_hold_what_a_script_sets() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let pass = Some(ir::Effect {
        kind: ir::EffectKind::Gain(1.0),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    });
    plan.inserts = vec![pass.clone(), pass];
    // Slot 0 holds AET Filter (25), slot 1 a Jump (31).
    plan.slot_shapes.saved_types = vec![(ir::RackAt::Inserts, 0, 25), (ir::RackAt::Inserts, 1, 31)];
    // What the instrument saved there (the translator's held seeds).
    let link = ir::held_key("$ENGINE_PAR_EXP_FILTER_MORPH");
    plan.slot_shapes.held = vec![(ir::RackAt::Inserts, 0, link, 1)];
    let script = kontra_ksp::compile(
        "on init
            declare $saved
            $saved := get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 0, 1)
            set_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, 2, -1, 0, 1)
            set_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, 1, -1, 1, 1)
            message($saved & \" \" & get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 0, 1) ...
                & \" \" & get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 1, 1))
        end on",
        &[],
    )
    .unwrap();
    let mut sp = kontra_host::script::plan(&script, &[], &[]);
    let idx = script
        .symbols
        .iter()
        .position(|s| s.as_ref() == "$ENGINE_PAR_EXP_FILTER_MORPH")
        .unwrap();
    sp.module_pars.by_id[idx] = Some(kontra_engine::EnginePar::Opaque(link));
    plan.scripts = vec![sp];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    assert_eq!(e.last_message(), "1 2 0");
}

/// A control the reference 8.13's setter takes in its own units refuses a
/// value outside them and keeps what it held (Supercharger's channel link
/// mode: 0..=2; "Phasis notch count must be between 2 and 12!" is the same
/// check).
#[test]
fn a_set_outside_what_a_control_takes_is_refused() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let k = kontra_kontakt_effects::supergt::INIT;
    let model = kontra_kontakt_effects::supergt::MODULE.knob_model(&[
        k.trim,
        k.saturation,
        k.character,
        k.sat_mode,
        k.char_mode,
        k.compress,
        k.attack,
        k.release,
        k.hpf_mode,
        k.mix,
        1.0,
    ]);
    plan.inserts = vec![Some(ir::Effect {
        kind: model.build(&model.saved).unwrap(),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.slot_shapes.saved_types = vec![(ir::RackAt::Inserts, 0, 46)];
    plan.slot_models = vec![(ir::RackAt::Inserts, 0, model)];
    let script = kontra_ksp::compile(
        "on init
            declare @t
            set_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, 500000, -1, 0, 1)
            @t := get_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, 0, 1)
            set_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, 0, -1, 0, 1)
            @t := @t & \" \" & get_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, 0, 1)
            set_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, -1, 0, 1)
            message(@t & \" \" & get_engine_par($ENGINE_PAR_SUPERGT_CHANNEL_LINK_MODE, -1, 0, 1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "1 0 0");
}

/// A module a script loads answers reads at once with Kontakt's fresh
/// values (a held control: AET Filter's EXP_FILTER_MORPH, as a fresh unit holds it).
#[test]
fn a_loaded_module_reads_its_fresh_values() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let unit = |kind| ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    plan.inserts = vec![Some(unit(ir::EffectKind::Gain(1.0)))];
    plan.slot_shapes.types = vec![ir::SlotType {
        id: 25,
        subtype: false,
        reads: 0,
        kind: 25,
        effect: Some(unit(ir::EffectKind::Stereo {
            width: 0.5,
            pan: 0.0,
        })),
        laws: Vec::new().into(),
        model: None,
    }];
    let mode = ir::held_key("$ENGINE_PAR_EXP_FILTER_MORPH");
    plan.slot_shapes.fresh = vec![(25, mode, 1), (40, mode, 2)];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_EFFECT_TYPE, 25, -1, 0, 1)
            message(get_engine_par($ENGINE_PAR_EXP_FILTER_MORPH, -1, 0, 1))
        end on",
        &[],
    )
    .unwrap();
    let mut sp = kontra_host::script::plan(&script, &[], &[]);
    let idx = script
        .symbols
        .iter()
        .position(|s| s.as_ref() == "$ENGINE_PAR_EXP_FILTER_MORPH")
        .unwrap();
    sp.module_pars.by_id[idx] = Some(kontra_engine::EnginePar::Opaque(mode));
    plan.scripts = vec![sp];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "1");
}

/// The LFO and wavetable texts and switches as Kontakt 8.13.1 answered them
/// (ANALOG's stepped LFO, Morphology's wavetable group): a stepped rate
/// shows its count, the phase whole degrees, retrigger is a switch, and a
/// wavetable control not carried yet still shows a value's text.
#[test]
fn lfo_and_wavetable_controls_read_as_kontakt_shows_them() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let g = &mut plan.groups[0];
    g.lfos = vec![ir::Lfo {
        wave: ir::Wave::Sine,
        rate: ir::Rate::Steps {
            beats: 1.0 / 6.0,
            count: 24.0,
        },
        phase: 0.0,
        fade_ms: 0.0,
        clock: ir::Clock::Free,
    }];
    g.mods = vec![ir::Mod {
        name: "LFO".into(),
        slot: 3,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
    }];
    let script = kontra_ksp::compile(
        "on init
            declare @t
            set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
            set_engine_par($ENGINE_PAR_LFO_PHASE, 250000, 0, 3, -1)
            @t := get_engine_par_disp($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_INTMOD_FREQUENCY, 0, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_LFO_PHASE, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_LFO_PHASE, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_RETRIGGER, 0, 3, -1)
            set_engine_par($ENGINE_PAR_INTMOD_RETRIGGER, 500000, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_RETRIGGER, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_WT_POSITION, 375491, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_WT_INHARMONIC, 488462, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par_disp_ext($ENGINE_PAR_WT_MOD_TUNE, 501923, 0, -1, -1)
            message(@t)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    assert_eq!(
        e.last_message(),
        "32.0|4609.0|250000|   90|0|1|37.5|-2.3|0.14"
    );
}

/// An LFO's rate unit switches it between free Hz and a note value
/// (Conflux, Morphology, Shreddage set the unit, then the rate): the unit
/// reads back as set, and a synced rate takes the count law.
#[test]
fn an_lfo_rate_unit_switches_between_hz_and_note_counts() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let g = &mut plan.groups[0];
    g.lfos = vec![ir::Lfo {
        wave: ir::Wave::Sine,
        rate: ir::Rate::Hz(2.0),
        phase: 0.0,
        fade_ms: 0.0,
        clock: ir::Clock::Free,
    }];
    g.mods = vec![ir::Mod {
        name: "LFO".into(),
        slot: 3,
        target: 0,
        bypass: false,
        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pan, 0.0),
    }];
    let script = kontra_ksp::compile(
        "on init
            declare @t
            @t := get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, 0, 3, -1)
            set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, $NI_SYNC_UNIT_16TH, 0, 3, -1)
            set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1)
            set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, $NI_SYNC_UNIT_ABS, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_INTMOD_FREQUENCY_UNIT, 0, 3, -1)
            set_engine_par($ENGINE_PAR_INTMOD_FREQUENCY, 500000, 0, 3, -1)
            @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_INTMOD_FREQUENCY, 0, 3, -1)
            message(@t)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    // The free text as Kontakt 8.13.1 prints it (ANALOG STRINGS: 0.5 reads "  1.5").
    assert_eq!(e.last_message(), "0|15|32.0|0|  1.5");
}

/// A script switches a wavetable form's kind by its `$NI_WT_FORM_*` value
/// (Conflux's shaper menus), and reads the kind back as set.
#[test]
fn a_wavetable_form_mode_switches_the_forms_kind() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].wavetable = Some(kontra_prepare::read(ir::Wavetable {
        position: 0.0,
        phase: 0.0,
        phase_random: 0.0,
        gain: 1.0,
        inharmonic: ir::Inharmonic::OFF,
        modosc: ir::ModOsc::OFF,
        quality: ir::Quality::High,
        warps: [ir::Warp::OFF; 2],
    }));
    let script = kontra_ksp::compile(
        "on init
            declare @t
            @t := get_engine_par($ENGINE_PAR_WT_FORM_MODE, 0, -1, -1)
            set_engine_par($ENGINE_PAR_WT_FORM_MODE, $NI_WT_FORM_SATURATE, 0, -1, -1)
            set_engine_par($ENGINE_PAR_WT_FORM2_MODE, $NI_WT_FORM_BEND2P, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_FORM_MODE, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_FORM2_MODE, 0, -1, -1)
            message(@t)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    assert_eq!(e.last_message(), "0|18|31");
}

/// A script sets the wavetable modulator's wave and tune unit (Conflux's
/// wave and Semi/Ratio/Hz menus) and the table phase, and reads them back;
/// a wave or unit that names nothing is dropped.
#[test]
fn a_wavetable_modulator_wave_and_unit_are_set_and_read_back() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].wavetable = Some(kontra_prepare::read(ir::Wavetable {
        position: 0.0,
        phase: 0.0,
        phase_random: 0.0,
        gain: 1.0,
        inharmonic: ir::Inharmonic::OFF,
        modosc: ir::ModOsc::OFF,
        quality: ir::Quality::High,
        warps: [ir::Warp::OFF; 2],
    }));
    let script = kontra_ksp::compile(
        "on init
            declare @t
            set_engine_par($ENGINE_PAR_WT_MOD_WAVE, 3, 0, -1, -1)
            set_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, $NI_WT_MOD_TUNE_UNIT_HZ, 0, -1, -1)
            set_engine_par($ENGINE_PAR_WT_PHASE, 250000, 0, -1, -1)
            set_engine_par($ENGINE_PAR_WT_QUALITY, $NI_WT_QUALITY_BEST, 0, -1, -1)
            @t := get_engine_par($ENGINE_PAR_WT_MOD_WAVE, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_PHASE, 0, -1, -1)
            set_engine_par($ENGINE_PAR_WT_MOD_WAVE, 9, 0, -1, -1)
            set_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, 3, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_MOD_WAVE, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_MOD_TUNE_UNIT, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par($ENGINE_PAR_WT_QUALITY, 0, -1, -1)
            message(@t)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    // `$ENGINE_PAR_WT_MOD_TUNE_UNIT = 3` is range-refused by `ACCEPTS` (0..=2);
    // `$ENGINE_PAR_WT_MOD_WAVE = 9` is in `ACCEPTS` (0..=12) but beyond implemented
    // waves 0..=8, so only that one write is reported unhandled.
    assert_eq!(e.unhandled_actions().iter().map(|a| a.1).sum::<u32>(), 1);
    assert_eq!(e.last_message(), "3|2|250000|3|2|3");
}

/// `$NI_DATE_*` and `$NI_TIME_*` read the clock in the manual's ranges, and
/// `$NUM_GROUPS` the groups.
#[test]
fn the_date_and_time_variables_read_the_clock() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let script = kontra_ksp::compile(
        "on init
            declare @t
            @t := $NI_DATE_YEAR & \"|\" & $NI_DATE_MONTH & \"|\" & $NI_DATE_DAY
            @t := @t & \"|\" & $NI_TIME_HOUR & \"|\" & $NI_TIME_MINUTE & \"|\" & $NI_TIME_SECOND
            @t := @t & \"|\" & $NUM_GROUPS
            message(@t)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    let m = e.last_message();
    let v: Vec<i32> = m.split('|').map(|n| n.parse().unwrap()).collect();
    assert!(v[0] >= 2026, "{m}");
    assert!((1..=12).contains(&v[1]) && (1..=31).contains(&v[2]), "{m}");
    assert!(v[3] < 24 && v[4] < 60 && v[5] < 60, "{m}");
    assert_eq!(v[6], 1);
}

/// A time-stretch speed reads in %, one decimal (Kontakt 8.13.1, Time
/// Machine 2: .1, .5, 1 read "26.4", "100.0", "800.0").
#[test]
fn a_stretch_speed_reads_in_percent() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].speed = Some(1.0);
    let script = kontra_ksp::compile(
        "on init
            declare @t
            set_engine_par($ENGINE_PAR_SPEED, 100000, 0, -1, -1)
            @t := get_engine_par_disp($ENGINE_PAR_SPEED, 0, -1, -1)
            set_engine_par($ENGINE_PAR_SPEED, 500000, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_SPEED, 0, -1, -1)
            set_engine_par($ENGINE_PAR_SPEED, 1000000, 0, -1, -1)
            @t := @t & \"|\" & get_engine_par_disp($ENGINE_PAR_SPEED, 0, -1, -1)
            message(@t)
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.unhandled_actions(), vec![]);
    assert_eq!(e.last_message(), "26.4|100.0|800.0");
}

/// A parameter of one effect type on a slot of another names nothing: the
/// set is dropped, the read is 0 and the script runs on. The group index
/// wins over a bus `<generic>` (Kontakt 8.13.1, ANALOG STRINGS: STEREO_PAN at
/// group 480, slot 5, generic 1026 reads 0 and leaves bus 2 alone).
#[test]
fn a_parameter_of_another_effect_type_names_nothing() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Crush(ir::Crush {
            rate: 0.1,
            bits: 8.0,
            noise: 0.0,
            noise_tone: 0.8,
            converter: None,
        }),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    let lofi = kontra_ksp::constant("$EFFECT_TYPE_LOFI").unwrap();
    plan.slot_shapes.saved_types = vec![(ir::RackAt::Group(0), 0, lofi)];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_STEREO_PAN, 123456, 0, 0, 1026)
            message(get_engine_par($ENGINE_PAR_STEREO_PAN, 0, 0, 1026))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "0");
    assert!(
        e.unhandled_actions().is_empty(),
        "{:?}",
        e.unhandled_actions()
    );
}

/// Knobs that interact compose in any order: each move rebuilds the slot
/// from all its knobs (saved input 0.4 and make-up 0.8; the input also
/// drives the make-up), and each reads back as set.
#[test]
fn interacting_knobs_rebuild_the_slot_in_any_order() {
    use kontra_engine::ir;
    fn build(p: &[f32]) -> Option<ir::EffectKind> {
        let (input, makeup) = (*p.first()?, *p.get(1)?);
        Some(ir::EffectKind::Compressor(ir::Compressor {
            threshold_db: -50.0 * input,
            ratio: 4.0,
            knee_db: 0.0,
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 50.0 * makeup - 40.0 + 50.0 * input - 10.0,
            makeup_slope: 0.0,
            link: true,
            link_mode: ir::CompLinkMode::StereoMax,
            mix: 1.0,
            detector: ir::Detector::Output,
            sidechain_hz: None,
            sidechain_bus: None,
        }))
    }
    struct Model;
    impl ir::EffectModel for Model {
        fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
            build(p)
        }
    }
    static MODEL: Model = Model;
    let model_id = ir::register_test_model(&MODEL).unwrap();
    let run = |first: &str, second: &str| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let kind = build(&[0.4, 0.8]).unwrap();
        plan.groups[0].inserts = vec![Some(ir::Effect {
            kind,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        plan.slot_models = vec![(
            ir::RackAt::Group(0),
            0,
            ir::KnobModel {
                id: model_id,
                knobs: [ir::SlotKnob::Input, ir::SlotKnob::Makeup].into(),
                saved: [0.4, 0.8].into(),
            },
        )];
        let script = kontra_ksp::compile(
            &format!(
                "on init
                    set_engine_par($ENGINE_PAR_FCOMP_{first}, 0, 0, -1)
                    set_engine_par($ENGINE_PAR_FCOMP_{second}, 0, 0, -1)
                    message(get_engine_par($ENGINE_PAR_FCOMP_INPUT, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_FCOMP_MAKEUP, 0, 0, -1))
                end on"
            ),
            &[],
        )
        .unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let e = Engine::new(Arc::new(plan), store.client(), RATE);
        let sounds = e.group_sounds();
        let effect = sounds[0].1[0].as_ref().map(|e| e.kind.clone());
        (e.last_message().to_owned(), effect)
    };
    let want = build(&[0.8, 0.6]);
    let a = run("INPUT, 800000", "MAKEUP, 600000");
    let b = run("MAKEUP, 600000", "INPUT, 800000");
    assert_eq!(a, ("800000 600000".to_owned(), want));
    assert_eq!(b, a);
}

/// A recalled project's type loaded into an empty slot before the engine is
/// built (Rack::load_built → Plan::load_type) starts at its model's saved
/// knobs: scripts read and move them as in a slot that held it all along.
#[test]
fn a_restored_type_in_an_empty_slot_reads_and_moves_its_modelled_knobs() {
    use kontra_engine::ir;
    fn build(p: &[f32]) -> Option<ir::EffectKind> {
        let (input, makeup) = (*p.first()?, *p.get(1)?);
        Some(ir::EffectKind::Compressor(ir::Compressor {
            threshold_db: -50.0 * input,
            ratio: 4.0,
            knee_db: 0.0,
            attack_ms: 10.0,
            release_ms: 100.0,
            makeup_db: 50.0 * makeup - 40.0,
            makeup_slope: 0.0,
            link: true,
            link_mode: ir::CompLinkMode::StereoMax,
            mix: 1.0,
            detector: ir::Detector::Output,
            sidechain_hz: None,
            sidechain_bus: None,
        }))
    }
    struct Model;
    impl ir::EffectModel for Model {
        fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
            build(p)
        }
    }
    static MODEL: Model = Model;
    let model_id = ir::register_test_model(&MODEL).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].inserts = vec![None];
    let model = ir::KnobModel {
        id: model_id,
        knobs: [ir::SlotKnob::Input, ir::SlotKnob::Makeup].into(),
        saved: [0.4, 0.8].into(),
    };
    let effect = build(&model.saved).map(|kind| ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    });
    plan.slot_shapes.types = vec![ir::SlotType {
        id: 30,
        subtype: false,
        reads: 300,
        kind: 30,
        effect,
        laws: Vec::new().into(),
        model: Some(model),
    }];
    assert!(plan.load_type(ir::RackAt::Group(0), 0, 0));
    let script = kontra_ksp::compile(
        "on init
            declare @was
            @was := get_engine_par($ENGINE_PAR_FCOMP_INPUT, 0, 0, -1)
            set_engine_par($ENGINE_PAR_FCOMP_INPUT, 600000, 0, 0, -1)
            message(@was & \" \" & get_engine_par($ENGINE_PAR_FCOMP_INPUT, 0, 0, -1) & \" \" & get_engine_par($ENGINE_PAR_FCOMP_MAKEUP, 0, 0, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "400000 600000 800000");
    let sounds = e.group_sounds();
    assert_eq!(
        sounds[0].1[0].as_ref().map(|e| e.kind.clone()),
        build(&[0.6, 0.8])
    );
}

/// A Solid G-EQ's bell switch reads any value but 0 back as 1 and shows no
/// text; its gains show ±20 dB (Kontakt 8.13.1, probes/b2).
#[test]
fn a_bell_switch_reads_one_and_shows_nothing() {
    use kontra_engine::ir;
    fn build(p: &[f32]) -> Option<ir::EffectKind> {
        let gain_db = 40.0 * p.first()? - 20.0;
        let shape = if *p.get(1)? > 0.5 {
            ir::Shape::Peak
        } else {
            ir::Shape::LowShelf
        };
        let band = ir::Bell {
            shape,
            hz: 100.0,
            q: 0.7,
            gain_db,
        };
        Some(ir::EffectKind::Eq([
            band,
            ir::Bell::FLAT,
            ir::Bell::FLAT,
            ir::Bell::FLAT,
        ]))
    }
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    plan.groups[0].inserts = vec![Some(ir::Effect {
        kind: build(&[0.5, 0.0]).unwrap(),
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    struct Model;
    impl ir::EffectModel for Model {
        fn build(&self, p: &[f32]) -> Option<ir::EffectKind> {
            build(p)
        }
    }
    static MODEL: Model = Model;
    let model_id = ir::register_test_model(&MODEL).unwrap();
    let model = ir::KnobModel {
        id: model_id,
        knobs: [ir::SlotKnob::BandGain(0), ir::SlotKnob::BandBell(0)].into(),
        saved: [0.5, 0.0].into(),
    };
    plan.slot_models = vec![(ir::RackAt::Group(0), 0, model)];
    plan.slot_shapes.saved_types = vec![(ir::RackAt::Group(0), 0, 28)];
    let script = kontra_ksp::compile(
        "on init
            set_engine_par($ENGINE_PAR_SEQ_LF_BELL, 2, 0, 0, -1)
            set_engine_par($ENGINE_PAR_SEQ_LF_GAIN, 250000, 0, 0, -1)
            message(get_engine_par($ENGINE_PAR_SEQ_LF_BELL, 0, 0, -1) & \"[\" & get_engine_par_disp($ENGINE_PAR_SEQ_LF_BELL, 0, 0, -1) & \"]\" & get_engine_par_disp($ENGINE_PAR_SEQ_LF_GAIN, 0, 0, -1))
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(e.last_message(), "1[]-10.0");
    assert!(e.unhandled_actions().is_empty());
    let sounds = e.group_sounds();
    let eq = sounds[0].1[0].as_ref().map(|e| e.kind.clone());
    assert_eq!(eq, build(&[0.25, 1.0]));
}

/// The end-of-init restore skips what `read_persistent_var` already
/// reloaded, so the script's later writes stand; the rest lands after
/// `on init`. A menu read before its entries reads 0 and selects its saved
/// entry as it gets it. Kontakt 8.13.1 reloading the same script and saved
/// values (probes/b2/reload.lua): read `k70 a5,6,7 m0 p9 q0`, saved
/// `k10 a5,0,7 m2 p1 q4`.
#[test]
fn a_reloaded_variable_keeps_what_init_wrote_after_reading_it() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
    let script = kontra_ksp::compile(
        "on init
            declare ui_knob $k (0, 100, 1)
            declare ui_menu $m
            declare %a[3]
            declare $p
            declare $q
            declare @t
            make_persistent($k)
            make_persistent($m)
            make_persistent(%a)
            make_persistent($p)
            make_persistent($q)
            read_persistent_var($k)
            read_persistent_var(%a)
            read_persistent_var($m)
            read_persistent_var($p)
            @t := \"k\" & $k & \" a\" & %a[0] & \",\" & %a[1] & \",\" & %a[2] & \" m\" & $m & \" p\" & $p & \" q\" & $q
            $k := 10
            %a[1] := 0
            $p := 1
            $q := 3
            add_menu_item($m, \"a\", 0)
            add_menu_item($m, \"b\", 1)
            add_menu_item($m, \"c\", 2)
        end on
        on persistence_changed
            message(@t & \" | k\" & $k & \" a\" & %a[0] & \",\" & %a[1] & \",\" & %a[2] & \" m\" & $m & \" p\" & $p & \" q\" & $q)
        end on",
        &[],
    )
    .unwrap();
    let saved = ["$k 70", "$m 2", "%a 5 6 7", "$p 9", "$q 4"].map(String::from);
    plan.scripts = vec![kontra_host::script::plan(&script, &saved, &[])];
    let e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert_eq!(
        e.last_message(),
        "k70 a5,6,7 m0 p9 q0 | k10 a5,0,7 m2 p1 q4"
    );
}

/// `set_zone_par` (KSP manual; Kontakt 8.13.1, probes/zonepar): a callback's
/// edits wait for the host and go in together; the voice sounding in the
/// zone that changed group fades out, the async ids complete after the
/// swap, and the next note-on plays the zone through its new group.
#[test]
fn a_zone_moved_to_another_group_and_keys_plays_there_from_the_next_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut moved = zone(&mut store, 0.5, 0);
    (moved.id, moved.keys) = (0, 60..=60);
    let mut other = zone(&mut store, 0.25, 1);
    (other.id, other.keys) = (1, 100..=100);
    let script = kontra_ksp::compile(
        "on init
            declare $a
            declare $b
            declare $c
        end on
        on note
            if ($EVENT_NOTE = 61)
                ignore_event($EVENT_ID)
                $a := set_zone_par(0, $ZONE_PAR_GROUP, 1)
                $b := set_zone_par(0, $ZONE_PAR_LOW_KEY, 72)
                $c := set_zone_par(0, $ZONE_PAR_HIGH_KEY, 72)
            end if
        end on
        on async_complete
            message(\"done \" & $NI_ASYNC_ID & \" of \" & $a & \" \" & $b & \" \" & $c)
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![moved, other], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.groups[1].level.gain = 2.0;
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
    level(&mut e, &[on(61)]);
    let mut edits = Vec::new();
    e.drain_zone_edits(|edit| {
        edits.push(edit);
        true
    });
    assert_eq!(edits.len(), 3);
    assert!(!e.last_message().starts_with("done"));
    let mut plan = Plan::clone(e.plan());
    let done: Vec<_> = edits.iter().map(|x| (*x, x.apply(&mut plan))).collect();
    e.swap_plan(&mut Arc::new(plan), &done);
    // The held voice's zone changed group: it fades out.
    assert!(level(&mut e, &[]).abs() < 1e-4);
    assert!(e.last_message().starts_with("done"), "{}", e.last_message());
    assert!((level(&mut e, &[off(60), on(60)])).abs() < 1e-4);
    assert!((level(&mut e, &[on(72)]) - 1.0).abs() < 1e-3);
}

/// `set_zone_par` in `on init` lands at once, and the first note starts
/// from the zones as init left them (Conflux snapshots move a bank zone
/// into the playing group): zone 0 moved from key 60 to group 1 at 72.
#[test]
fn a_zone_init_moves_plays_there_from_the_first_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut moved = zone(&mut store, 0.5, 0);
    (moved.id, moved.keys) = (0, 60..=60);
    let mut other = zone(&mut store, 0.25, 1);
    (other.id, other.keys) = (1, 100..=100);
    let script = kontra_ksp::compile(
        "on init
            set_zone_par(0, $ZONE_PAR_GROUP, 1)
            set_zone_par(0, $ZONE_PAR_LOW_KEY, 72)
            set_zone_par(0, $ZONE_PAR_HIGH_KEY, 72)
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![moved, other], 16);
    for g in &mut plan.groups {
        g.mods.clear();
    }
    plan.groups[1].level.gain = 2.0;
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    assert!(
        level(&mut e, &[on(60)]).abs() < 1e-4,
        "still at its old key"
    );
    assert!((level(&mut e, &[on(72)]) - 1.0).abs() < 1e-3);
}

/// `on midi_in` sees a note before the engine: it can drop it (`ignore_midi`),
/// move it (`set_event_par`) and add notes (`set_midi`), and the engine plays
/// what is left. Key 60 is dropped, 61 moves up an octave to 73, 62 gets a
/// second note on 66.
#[test]
fn midi_in_drops_moves_and_adds_notes_before_the_engine() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 0..=127;
    let mut e = engine(
        &store,
        vec![z],
        "on midi_in
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 60)
                ignore_midi
            end if
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 61)
                set_event_par(0, $EVENT_PAR_MIDI_BYTE_1, 73)
            end if
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 62)
                set_midi($MIDI_CHANNEL, $MIDI_COMMAND, 66, $MIDI_BYTE_2)
            end if
        end on",
    );
    level(&mut e, &[on(60)]);
    assert_eq!(e.active_voices(), 0, "dropped");
    level(&mut e, &[on(61)]);
    assert_eq!(e.active_voices(), 1, "moved");
    level(&mut e, &[on(62)]);
    assert_eq!(e.active_voices(), 3, "added");
}

/// KSP manual, `$MIDI_CHANNEL`: "Since Kontakt can handle four different
/// MIDI ports, this number is in 0 ... 63 range". A note on port B's
/// channel 1 reads 16 in `on note` and `on midi_in`, and a `set_midi` on
/// 16 + 2 leaves on port B's channel 3.
#[test]
fn midi_channel_counts_across_ports() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 0..=127;
    let mut e = engine(
        &store,
        vec![z],
        "on midi_in
            if ($MIDI_BYTE_2 > 0 and $MIDI_BYTE_1 = 60)
                set_midi(18, $MIDI_COMMAND, 64, $MIDI_BYTE_2)
            end if
        end on
        on note
            message($MIDI_CHANNEL & \",\" & $EVENT_NOTE)
        end on",
    );
    let mut b = on(60);
    if let Event::NoteOn { note, .. } = &mut b.body {
        note.port = 1;
    }
    level(&mut e, &[b]);
    // The note itself (B1) and the one `set_midi` sent on 18 (B3), in
    // either order: both read across ports.
    let said = e.last_message();
    assert!(["16,60", "18,64"].contains(&said), "{said}");
    assert_eq!(e.active_voices(), 2);
}

/// A host note-off on any port (CLAP wildcard, -1) that `on midi_in` leaves
/// alone still ends a note held on port B.
#[test]
fn an_untouched_wildcard_note_off_ends_a_note_on_port_b() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 0..=127;
    let mut e = engine(&store, vec![z], "on midi_in\nend on");
    let mut b = on(60);
    if let Event::NoteOn { note, .. } = &mut b.body {
        note.port = 1;
    }
    level(&mut e, &[b]);
    assert_eq!(e.active_voices(), 1);
    let mut any = off(60);
    if let Event::NoteOff(p) = &mut any.body {
        p.port = -1;
    }
    assert_eq!(level(&mut e, &[any]), 0.0);
    assert_eq!(e.active_voices(), 0);
}

/// A script transposing every note keeps a wildcard note-off wild: the
/// note it moved up on port B still ends.
#[test]
fn a_transposed_wildcard_note_off_ends_a_note_on_port_b() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 0..=127;
    let mut e = engine(
        &store,
        vec![z],
        "on midi_in
            if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON or $MIDI_COMMAND = $MIDI_COMMAND_NOTE_OFF)
                ignore_midi
                set_midi($MIDI_CHANNEL, $MIDI_COMMAND, $MIDI_BYTE_1 + 12, $MIDI_BYTE_2)
            end if
        end on",
    );
    let mut b = on(60);
    if let Event::NoteOn { note, .. } = &mut b.body {
        note.port = 1;
    }
    level(&mut e, &[b]);
    assert_eq!(e.active_voices(), 1);
    let mut any = off(60);
    if let Event::NoteOff(p) = &mut any.body {
        p.port = -1;
    }
    assert_eq!(level(&mut e, &[any]), 0.0);
    assert_eq!(e.active_voices(), 0);
}

/// The same, transposed in place with `set_event_par`: the moved note-off
/// keeps its wildcard port and ends the note held on port B.
#[test]
fn an_in_place_transposed_wildcard_note_off_ends_a_note_on_port_b() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.5, 0);
    z.keys = 0..=127;
    let mut e = engine(
        &store,
        vec![z],
        "on midi_in
            set_event_par($EVENT_ID, $EVENT_PAR_MIDI_BYTE_1, $MIDI_BYTE_1 + 12)
        end on",
    );
    let mut b = on(60);
    if let Event::NoteOn { note, .. } = &mut b.body {
        note.port = 1;
    }
    level(&mut e, &[b]);
    assert_eq!(e.active_voices(), 1);
    let mut any = off(60);
    if let Event::NoteOff(p) = &mut any.body {
        p.port = -1;
    }
    assert_eq!(level(&mut e, &[any]), 0.0);
    assert_eq!(e.active_voices(), 0);
}

/// `set_note_controller` runs `on note_controller` in the other script slots
/// only, with the controller, note and value.
#[test]
fn note_controller_reaches_the_other_slots_only() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let sender = kontra_ksp::compile(
        "on note
            set_note_controller(1, $EVENT_NOTE, 77)
        end on
        on note_controller
            message(\"self\")
        end on",
        &[],
    )
    .unwrap();
    let receiver = kontra_ksp::compile(
        "on note_controller
            message($NC_NUM & \",\" & $NC_NOTE & \",\" & $NC_VALUE)
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![z], 16);
    plan.scripts = vec![
        kontra_host::script::plan(&sender, &[], &[]),
        kontra_host::script::plan(&receiver, &[], &[]),
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "1,60,77");
}

/// Pitch bend of `bend` (-1..1) on channel 1.
fn bend(bend: f32) -> Timed<Event> {
    let raw = ((bend * 8192.0 + 8192.0).round() as u16).min(16383);
    Timed {
        at: SampleTime(0),
        body: Event::midi1(0xE0, (raw & 0x7F) as u8, (raw >> 7) as u8),
    }
}

#[test]
fn kontakt_hears_pitch_bend_and_channel_pressure_in_on_controller() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    // The manual: `on controller` runs for CC, pitch bend and channel
    // pressure, which it reads at %CC[$VCC_PITCH_BEND] and %CC[$VCC_MONO_AT].
    let mut e = engine(
        &store,
        zones,
        "on controller
            if ($CC_NUM = $VCC_PITCH_BEND and %CC[$VCC_PITCH_BEND] > 4000)
                play_note(60, 100, 0, -1)
            end if
            if ($CC_NUM = $VCC_MONO_AT and %CC[$VCC_MONO_AT] = 99)
                play_note(64, 100, 0, -1)
            end if
        end on",
    );
    assert_eq!(level(&mut e, &[]), 0.0);
    let bent = level(&mut e, &[bend(0.75)]);
    assert!(bent > 0.1, "on controller did not hear the bend: {bent}");
    let pressed = level(
        &mut e,
        &[Timed {
            at: SampleTime(0),
            body: Event::midi1(0xD0, 99, 0),
        }],
    );
    assert!(
        pressed > bent + 0.1,
        "on controller did not hear the pressure: {pressed}"
    );
}

#[test]
fn uvi_hears_transport_pitch_bend_and_aftertouch_in_their_callbacks() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // UVI's own dispatch (its API's `_onTransport`, `_onPitchBend`,
    // `_onAfterTouch`), with the fields its events carry.
    let mut e = lua_engine(
        &mut store,
        "function onTransport(playing) if playing then playNote(60, 100) end end
        function onPitchBend(e)
            if e.type == Event.PitchBend and e.bend > 0.5 then playNote(64, 100) end
            postEvent(e)
        end
        function onAfterTouch(e)
            if e.type == Event.AfterTouch and e.value == 99 then playNote(67, 100) end
        end
        function onPolyAfterTouch(e)
            if e.type == Event.PolyAfterTouch and e.note == 67 and e.value == 90 then playNote(72, 100) end
        end",
    );
    assert_eq!(level(&mut e, &[]), 0.0);
    e.set_transport(kontra_engine::Play::Running, 0.0, (4, 4));
    let started = level(&mut e, &[]);
    assert!(
        started > 0.1,
        "onTransport did not run at the start: {started}"
    );
    let bent = level(&mut e, &[bend(0.75)]);
    assert!(bent > started + 0.1, "onPitchBend did not run: {bent}");
    let pressed = level(
        &mut e,
        &[Timed {
            at: SampleTime(0),
            body: Event::midi1(0xD0, 99, 0),
        }],
    );
    assert!(pressed > bent + 0.1, "onAfterTouch did not run: {pressed}");
    let poly = level(
        &mut e,
        &[Timed {
            at: SampleTime(0),
            body: Event::midi1(0xA0, 67, 90),
        }],
    );
    assert!(poly > pressed + 0.1, "onPolyAfterTouch did not run: {poly}");
}

fn pressure(value: u8) -> Timed<Event> {
    Timed {
        at: SampleTime(0),
        body: Event::midi1(0xD0, value, 0),
    }
}

/// UVI's API: an event reaches the instrument only through `postEvent`,
/// as posted (a changed value replaces the one that arrived).
#[test]
fn uvi_controllers_reach_the_instrument_only_as_posted() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = lua_engine(
        &mut store,
        "function onAfterTouch(e)
            if e.value == 99 then e.value = 30; postEvent(e) end
            if e.value == 50 then postEvent(e) end
        end
        function onController(e)
            if e.controller == 1 then e.value = 7; postEvent(e) end
        end",
    );
    level(&mut e, &[pressure(50)]);
    assert_eq!(e.controller(129), Some(50), "a posted event passes");
    level(&mut e, &[pressure(99)]);
    assert_eq!(e.controller(129), Some(30), "a changed event replaces");
    level(&mut e, &[pressure(10)]);
    assert_eq!(
        e.controller(129),
        Some(30),
        "an unposted event is kept back"
    );
    level(&mut e, &[cc(1, 100)]);
    assert_eq!(e.controller(1), Some(7), "a changed controller replaces");
}

/// UVI's `postEvent(e, delta)`: a controller posted `delta` ms on reaches
/// the instrument then, sample-timed by the engine's queue.
#[test]
fn a_uvi_controller_posted_later_arrives_later() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = lua_engine(&mut store, "function onAfterTouch(e) postEvent(e, 200) end");
    level(&mut e, &[pressure(80)]);
    assert_eq!(e.controller(129), Some(0), "it went at once");
    for _ in 0..4 {
        level(&mut e, &[]);
    }
    assert_eq!(e.controller(129), Some(80), "it never arrived");
}

/// A handler that waits before posting: the event is kept at the wait (the
/// engine cannot hold the controller), and what it posts after goes then.
#[test]
fn a_uvi_handler_that_waits_posts_its_event_after_the_wait() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = lua_engine(
        &mut store,
        "function onAfterTouch(e) wait(200); e.value = 20; postEvent(e) end",
    );
    level(&mut e, &[pressure(90)]);
    assert_eq!(e.controller(129), Some(0), "it passed before the post");
    for _ in 0..4 {
        level(&mut e, &[]);
    }
    assert_eq!(
        e.controller(129),
        Some(20),
        "the posted value never arrived"
    );
}

/// KSP manual: `set_controller` sends `$VCC_PITCH_BEND` and `$VCC_MONO_AT`
/// too, and `ignore_controller` with it transforms what arrived.
#[test]
fn kontakt_sets_pitch_bend_and_pressure_and_transforms_a_controller() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on controller
            if ($CC_NUM = $VCC_MONO_AT)
                ignore_controller
                set_controller($VCC_MONO_AT, 127 - %CC[$VCC_MONO_AT])
            end if
            if ($CC_NUM = 1)
                set_controller($VCC_PITCH_BEND, 4096)
            end if
            if ($CC_NUM = 2 and %CC[$VCC_PITCH_BEND] = 4096)
                play_note(60, 100, 0, -1)
            end if
        end on",
    );
    level(&mut e, &[pressure(100)]);
    assert_eq!(e.controller(129), Some(27));
    assert_eq!(level(&mut e, &[cc(1, 1)]), 0.0);
    assert!(
        level(&mut e, &[cc(2, 1)]) > 0.1,
        "the script's bend did not stand"
    );
}

/// KSP manual (MIDI object): `mf_insert_file` in `on init` reads at once, a
/// note off becomes the note's length, and the position marker walks the
/// events in time order across tracks.
#[test]
fn a_midi_file_loads_in_init_and_the_marker_walks_its_events() {
    use kontra_engine::midi_file::{Area, Event, Smf, write};
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let note = |pos, key, length| Event {
        track: 0,
        pos,
        command: 0x90,
        byte1: key,
        byte2: 100,
        length,
        ..Event::default()
    };
    let cc = Event {
        track: 1,
        pos: 10,
        command: 0xB0,
        byte1: 7,
        byte2: 90,
        ..Event::default()
    };
    let smf = Smf {
        events: vec![note(0, 60, 240), note(480, 62, 120), cc],
        division: 480,
        tracks: 2,
        area: Area::WHOLE,
    };
    std::fs::write(dir.join("t.mid"), write(&smf).unwrap()).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = format!(
        "on init
            declare $a
            declare $b
            declare $c
            $a := mf_insert_file(\"{}/t.mid\", 0, 0, 0)
            mf_get_first(-1)
            $b := mf_get_id()
            mf_get_next(-1)
            $c := mf_get_pos()
            message(mf_get_num_tracks() & \" \" & $b & \" \" & $c & \" \" & mf_get_length() & \" \" & mf_get_byte_one() & \" \" & mf_get_last_filename())
        end on",
        dir.display()
    );
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine_with_files(&store, zones, &source);
    level(&mut e, &[]);
    // `t.mid` has division 480; `mf_insert_file` rescales ticks to 960 PPQ (10 -> 20).
    assert_eq!(e.last_message(), "2 2 20 0 7 t.mid");
    assert!(
        e.unhandled_actions().is_empty(),
        "{:?}",
        e.unhandled_actions()
    );
}

/// A load's `on persistence_changed` that loads a MIDI file, waits for it
/// and works through loops between waits (a MIDI player reloading its
/// patterns) is done before the first block: the note it gates sounds at
/// once, not seconds later at a few loop turns a block.
#[test]
fn a_load_time_wait_chain_is_done_before_the_first_note() {
    use kontra_engine::midi_file::{Area, Event, Smf, write};
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let smf = Smf {
        events: vec![Event {
            command: 0x90,
            byte1: 60,
            byte2: 100,
            length: 240,
            ..Event::default()
        }],
        division: 480,
        tracks: 1,
        area: Area::WHOLE,
    };
    std::fs::write(dir.join("chain.mid"), write(&smf).unwrap()).unwrap();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = format!(
        "on init
            declare $ready
            declare $id := -1
            declare $i
            declare $j
        end on
        on persistence_changed
            $i := 0
            while ($i < 20)
                $id := mf_insert_file(\"{}/chain.mid\", 0, 0, 0)
                while ($id # -1)
                    wait(100)
                end while
                $j := 0
                while ($j < 50)
                    inc($j)
                end while
                inc($i)
            end while
            $ready := 1
        end on
        on async_complete
            if ($NI_ASYNC_ID = $id)
                $id := -1
            end if
        end on
        on note
            if ($ready = 0)
                ignore_event($EVENT_ID)
            end if
        end on",
        dir.display()
    );
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine_with_files(&store, zones, &source);
    assert!((level(&mut e, &[on(60)]) - 0.5).abs() < 1e-3);
}

/// Measured (Kontakt 8.13, probes/ksp/mf_at_edges.kspp): `mf_get_next_at`
/// and `mf_get_prev_at` land on an event exactly at the position, so a
/// player walking beats from tick 0 plays a chord on the beat.
#[test]
fn the_midi_marker_at_a_position_includes_an_event_there() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            declare $b
            declare $n0
            declare $n50
            declare $p100
            mf_set_buffer_size(10)
            $a := mf_insert_event(0, 0, $MIDI_COMMAND_NOTE_ON, 60, 100)
            $b := mf_insert_event(0, 100, $MIDI_COMMAND_NOTE_ON, 62, 100)
            mf_get_next_at(0, 0)
            $n0 := mf_get_id()
            mf_get_next_at(0, 50)
            $n50 := mf_get_id()
            mf_get_prev_at(0, 100)
            $p100 := mf_get_id()
            mf_get_prev_at(0, 0)
            message($n0 & \" \" & $n50 & \" \" & $p100 & \" \" & mf_get_id())
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "2 3 3 2");
}

/// KSP manual: events are inserted into a buffer of inactive ones (a full
/// buffer inserts nothing), inserting lowers the buffer size and removing
/// raises it.
#[test]
fn the_midi_object_inserts_into_its_buffer() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            declare $b
            declare $c
            declare $d
            $a := mf_insert_event(0, 5, $MIDI_COMMAND_CC, 7, 100)
            mf_set_buffer_size(2)
            $a := mf_insert_event(0, 5, $MIDI_COMMAND_CC, 7, 100)
            $b := mf_insert_event(0, 6, $MIDI_COMMAND_CC, 7, 99)
            $c := mf_insert_event(0, 7, $MIDI_COMMAND_CC, 7, 98)
            mf_set_event_par($b, $EVENT_PAR_0, 42)
            mf_remove_event($a)
            $d := mf_get_buffer_size()
            message($a & \" \" & $b & \" \" & $c & \" \" & $d & \" \" & mf_get_event_par($b, $EVENT_PAR_0) & \" \" & mf_get_event_par($ALL_EVENTS, $EVENT_PAR_POS) & \" \" & mf_get_num_tracks())
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "2 3 0 1 42 6 1");
    assert!(
        e.unhandled_actions().is_empty(),
        "{:?}",
        e.unhandled_actions()
    );
}

/// A zone whose facts carry a one-second 440 Hz mono WAV, for the zone and
/// detection commands.
fn engine_with_tone_zone(store: &mut Store, source: &str) -> Engine {
    let tone: Vec<i16> = (0..44_100)
        .map(|i| (f64::from(i) * 440.0 * std::f64::consts::TAU / 44_100.0).sin() * 16_000.0)
        .map(|v| v as i16)
        .collect();
    engine_with_sample_zone(store, source, "tone440", &tone)
}

/// An engine whose one zone (all keys, root 69) plays `pcm`, 16-bit mono at
/// 44.1 kHz, written to `<name>.wav`.
fn engine_with_sample_zone(store: &mut Store, source: &str, name: &str, pcm: &[i16]) -> Engine {
    use kontra_engine::{SavedZoneDesc, ir};
    let (rate, frames) = (44_100u32, pcm.len() as u32);
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + frames * 2).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend((frames * 2).to_le_bytes());
    for v in pcm {
        wav.extend(v.to_le_bytes());
    }
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.wav"));
    // Tests run in parallel (threads and processes) and share this file: each writes its own
    // copy and renames it over, so no test reads one half-rewritten by another.
    let part = file.with_extension(format!(
        "wav.{}.{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(&part, wav).unwrap();
    std::fs::rename(&part, &file).unwrap();
    let sample = ir::Sample {
        name: name.into(),
        file,
        offset: 0,
        len: None,
        channels: 1,
        frames: u64::from(frames),
        rate,
        keystream: None,
        raw: None,
    };
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let mut plan = Plan::new(vec![zone(store, 0.5, 0)], 16);
    plan.groups = vec![kontra_engine::Group::standard()];
    plan.push_saved_zone(
        SavedZoneDesc {
            id: 0,
            group: 0,
            keys: 0..=127,
            velocities: 1..=127,
            root: 69,
            start: 0,
            end: u64::from(frames),
            start_mod: 0,
            sample_rate: rate,
            volume_db: 0.0,
            pan: 0.0,
            tune_semitones: 0.0,
            key_fade: (0, 0),
            velocity_fade: (0, 0),
            sample_idx: None,
            custom_name: None,
            loops: &[ir::Loop {
                start: 100,
                end: 600,
                crossfade: 20,
                count: 3,
                ..Default::default()
            }],
        },
        Some(Arc::new(sample)),
    );
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

/// KSP manual (Zone Commands): `get_sample` names a zone's file, `get_zone_status`
/// its state and `get_loop_par` a loop's numbers.
#[test]
fn a_script_reads_a_zones_sample_status_and_loop() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine_with_tone_zone(
        &mut store,
        "on init
            message(get_sample(0, $NI_FILE_NAME) & \" \" & get_sample(0, $NI_FILE_EXTENSION) & \" \" & get_zone_status(0) & \" \" & get_zone_status(9) & \" \" & get_loop_par(0, 0, $LOOP_PAR_LENGTH) & \" \" & get_loop_par(0, 0, $LOOP_PAR_COUNT) & \" \" & get_loop_par(0, 1, $LOOP_PAR_START))
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "tone440 wav 1 2 500 3 0");
    assert!(
        e.unhandled_actions().is_empty(),
        "{:?}",
        e.unhandled_actions()
    );
}

/// KSP manual (Music Information Retrieval): in `on init` a detection sets its
/// variable at once; the pitch of a 440 Hz tone is MIDI note 69 and its peak is its level.
#[test]
fn detections_measure_a_zones_sample_in_init() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine_with_tone_zone(
        &mut store,
        "on init
            declare ~pitch
            declare ~peak
            declare $key
            declare $kind
            detect_pitch(0, ~pitch)
            detect_peak(0, ~peak)
            detect_key(0, $key)
            detect_sample_type(0, $kind)
            message(real_to_int(~pitch * 10.0) & \" \" & real_to_int(~peak) & \" \" & $kind)
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "690 -6 0");
}

/// Measured (Kontakt 8.13, probes/ksp/detect_tone.kspp, the same 1 s 440 Hz
/// tone): in `on init` RMS -9.237 dB, BS.1770 loudness -9.961 LUFS (a mono
/// sample counts once), peak -6.227 dB, pitch 69; a zone with no sample
/// leaves the variable as it was; key 14 and tempo 120.
#[test]
fn detections_read_what_kontakt_reads_of_a_tone() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine_with_tone_zone(
        &mut store,
        "on init
            declare ~v := 5.0
            declare @out
            detect_rms(-1, ~v)
            @out := real_to_int(~v * 1000.0)
            detect_rms(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            detect_peak(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            detect_pitch(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            detect_tempo(0, ~v)
            @out := @out & \" \" & real_to_int(~v * 1000.0)
            declare $k
            detect_key(0, $k)
            @out := @out & \" \" & $k
            detect_loudness(0, ~v)
            message(@out & \" \" & real_to_int(~v * 1000.0))
        end on",
    );
    level(&mut e, &[]);
    let got = e.last_message();
    let (head, loudness) = got.rsplit_once(' ').unwrap();
    // Tempo 120 from the 1 s length, key 14 (D minor) from Kontakt's chroma
    // (docs/re/MIR.md).
    assert_eq!(head, "5000 -9237 -6227 69000 120000 14");
    // ponytail: within 0.1 LU; Kontakt's K-weighting at 44.1 kHz is one point off ours (-9.916).
    let loudness: i32 = loudness.parse().unwrap();
    assert!((loudness + 9961).abs() < 100, "{loudness}");
}

/// Kontakt 8.13.1 (probes/ksp/detect_laws.kspp, signals of detect_signals.py):
/// detect_key reads the key's index, -1 under the level gate; detect_tempo
/// follows the sample's length (2.5 s: 96; 0.75 s: 159.995), silent or not.
#[test]
fn detections_follow_kontakts_laws() {
    let chord = |freqs: &[f64], seconds: f64, amp: f64| -> Vec<i16> {
        (0..(seconds * 44_100.0) as usize)
            .map(|i| {
                let t = i as f64 / 44_100.0;
                let x: f64 = freqs
                    .iter()
                    .map(|f| (std::f64::consts::TAU * f * t).sin())
                    .sum();
                (x * amp / freqs.len() as f64 * 32_767.0)
                    .round()
                    .clamp(-32_767.0, 32_767.0) as i16
            })
            .collect()
    };
    let signals = [
        (
            "c_major",
            chord(&[261.63, 329.63, 392.0], 4.0, 0.8),
            "0 120000",
        ),
        (
            "a_minor",
            chord(&[220.0, 261.63, 329.63], 4.0, 0.8),
            "21 120000",
        ),
        (
            "e_major",
            chord(&[329.63, 415.30, 493.88], 2.5, 0.8),
            "4 96000",
        ),
        ("quiet", chord(&[440.0], 1.0, 0.0005), "-1 120000"),
        ("tone_750ms", chord(&[440.0], 0.75, 0.5), "14 159995"),
    ];
    for (name, pcm, want) in signals {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let e = engine_with_sample_zone(
            &mut store,
            "on init
                declare ~v
                declare $k
                detect_key(0, $k)
                detect_tempo(0, ~v)
                message($k & \" \" & real_to_int(~v * 1000.0))
            end on",
            name,
            &pcm,
        );
        assert_eq!(e.last_message(), want, "{name}");
    }
}

/// The path of the tone `engine_with_tone_zone` writes, for a script to load.
fn tone_path() -> String {
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("tone440.wav")
        .to_string_lossy()
        .replace('\\', "/")
}

/// Puts the engine's user zones' samples in, as the host does between ticks.
fn attach_user_zones(e: &mut Engine, store: &mut Store, edits: &[kontra_engine::ZoneEdit]) {
    let mut plan = Plan::clone(e.plan());
    let done: Vec<_> = edits.iter().map(|x| (*x, x.apply(&mut plan))).collect();
    if let Some((grown, _)) = kontra_prepare::user_zones(&plan, store, &|s| kontra_stream::open(s))
    {
        plan = grown;
    }
    e.swap_plan(&mut Arc::new(plan), &done);
}

/// KSP manual (Zone Commands, user zones): `set_num_user_zones` makes zones
/// after the saved ones (ids in `%NI_USER_ZONE_IDS`), `set_zone_par` clamps as
/// Kontakt does, `set_sample` in `on init` loads at once and the zone plays.
#[test]
fn a_user_zone_takes_parameters_a_sample_and_a_loop_in_init() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine_with_tone_zone(
        &mut store,
        &format!(
            "on init
                declare $z
                declare $y
                set_num_user_zones(2)
                $z := %NI_USER_ZONE_IDS[0]
                $y := %NI_USER_ZONE_IDS[1]
                message(get_zone_status($z) & \" \" & get_zone_par($z, $ZONE_PAR_ROOT_KEY))
                set_zone_par($z, $ZONE_PAR_HIGH_KEY, 127)
                set_zone_par($z, $ZONE_PAR_LOW_VELO, 1)
                set_zone_par($z, $ZONE_PAR_HIGH_VELO, 127)
                set_zone_par($z, $ZONE_PAR_VOLUME, 99999)
                set_zone_par($z, $ZONE_PAR_PAN, -99999)
                set_zone_par($z, $ZONE_PAR_ROOT_KEY, 69)
                set_zone_par($z, $ZONE_PAR_TUNE, 150)
                set_sample($z, \"{path}\")
                set_loop_par($z, 0, $LOOP_PAR_MODE, 1)
                set_loop_par($z, 0, $LOOP_PAR_START, 1000)
                set_loop_par($z, 0, $LOOP_PAR_LENGTH, 99999999)
                set_loop_par($z, 3, $LOOP_PAR_MODE, 1)
                message($z & \" \" & $y & \" \" & get_num_zones() & \" \" & get_zone_status($z) & \" \" & get_zone_status($y) & \" \" & get_zone_par($z, $ZONE_PAR_VOLUME) & \" \" & get_zone_par($z, $ZONE_PAR_PAN) & \" \" & get_zone_par($z, $ZONE_PAR_TUNE) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_END) & \" \" & get_loop_par($z, 0, $LOOP_PAR_LENGTH) & \" \" & get_loop_par($z, 1, $LOOP_PAR_MODE) & \" \" & get_loop_par($z, 8, $LOOP_PAR_MODE) & \" \" & get_sample_length($z) & \" \" & get_sample($z, $NI_FILE_NAME) & \" \" & num_elements(%NI_USER_ZONE_IDS))
                set_sample(0, \"{path}\")
                set_loop_par(0, 0, $LOOP_PAR_MODE, 5)
            end on",
            path = tone_path()
        ),
    );
    assert_eq!(
        e.last_message(),
        "1 2 3 1 0 3600 -1000 150 44100 43100 0 -1 1000000 tone440 2"
    );
    assert_eq!(e.plan().user_zone_ids().collect::<Vec<_>>(), [1, 2]);
    // The saved zone is not a user zone: set_sample and set_loop_par leave it be.
    assert_eq!(e.plan().zone_table.loops_at(0).len(), 1);
    // The host builds the zone that plays the sample.
    attach_user_zones(&mut e, &mut store, &[]);
    assert!(e.plan().zones.iter().any(|z| z.id == 1));
}

/// Measured (Kontakt 8.13, probes/ksp/user_zones_sample.kspp, a 1 s 44.1 kHz
/// tone): a user zone's sample reads its rate, start mod range 0 and tempo
/// 240 (four beats in a second); the start moves, and a start past the end
/// stops 4 frames short of it.
#[test]
fn a_user_zones_sample_reads_rate_tempo_and_bounded_start() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let e = engine_with_tone_zone(
        &mut store,
        &format!(
            "on init
                declare $z
                declare @out
                set_num_user_zones(1)
                $z := %NI_USER_ZONE_IDS[0]
                set_sample($z, \"{path}\")
                @out := get_zone_par($z, $ZONE_PAR_SAMPLE_RATE) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_MOD_RANGE) & \" \" & get_zone_par($z, $ZONE_PAR_BPM)
                set_zone_par($z, $ZONE_PAR_SAMPLE_START, 1000)
                @out := @out & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_START)
                set_zone_par($z, $ZONE_PAR_SAMPLE_END, 20000)
                set_zone_par($z, $ZONE_PAR_SAMPLE_START, 30000)
                message(@out & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_START) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_END))
            end on",
            path = tone_path()
        ),
    );
    assert_eq!(e.last_message(), "44100 0 240000 1000 19996 20000");
}

/// Measured (Kontakt 8.13, probes/ksp/user_zones_pars.kspp): a key edge set
/// past the other moves both to it, and a fade clamps to the zone's width
/// (a one-key, one-velocity zone fades at most 1).
#[test]
fn a_user_zones_edges_meet_and_fades_clamp_to_its_width() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let e = engine_with_tone_zone(
        &mut store,
        "on init
            declare $y
            set_num_user_zones(2)
            $y := %NI_USER_ZONE_IDS[1]
            set_zone_par($y, $ZONE_PAR_HIGH_KEY, 127)
            set_zone_par($y, $ZONE_PAR_LOW_KEY, 100)
            set_zone_par($y, $ZONE_PAR_HIGH_KEY, 50)
            set_zone_par($y, $ZONE_PAR_LOW_VELO, 100)
            set_zone_par($y, $ZONE_PAR_HIGH_VELO, 50)
            set_zone_par($y, $ZONE_PAR_FADE_LOW_KEY, 5000)
            set_zone_par($y, $ZONE_PAR_FADE_HIGH_VELO, 7)
            message(get_zone_par($y, $ZONE_PAR_LOW_KEY) & \" \" & get_zone_par($y, $ZONE_PAR_HIGH_KEY) & \" \" & get_zone_par($y, $ZONE_PAR_LOW_VELO) & \" \" & get_zone_par($y, $ZONE_PAR_HIGH_VELO) & \" \" & get_zone_par($y, $ZONE_PAR_FADE_LOW_KEY) & \" \" & get_zone_par($y, $ZONE_PAR_FADE_HIGH_VELO))
        end on",
    );
    assert_eq!(e.last_message(), "50 50 50 50 1 1");
}

/// Kontakt 8.13 (probes/ksp/user_zones_fades.kspp, user_zones_readonly.kspp):
/// a zone's two fades share its key (velocity) width, the later one set
/// shortening the other; a start under 0 reads 0; `$ZONE_PAR_SELECTED`
/// reads 0 and ignores a set, as `$ZONE_PAR_SAMPLE_RATE` does.
#[test]
fn a_user_zones_fades_share_its_width() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let path = tone_path();
    let e = engine_with_tone_zone(
        &mut store,
        &format!(
            "on init
                declare $z
                declare @o
                set_num_user_zones(1)
                $z := %NI_USER_ZONE_IDS[0]
                set_sample($z, \"{path}\")
                set_zone_par($z, $ZONE_PAR_LOW_KEY, 60)
                set_zone_par($z, $ZONE_PAR_HIGH_KEY, 71)
                set_zone_par($z, $ZONE_PAR_LOW_VELO, 1)
                set_zone_par($z, $ZONE_PAR_HIGH_VELO, 100)
                set_zone_par($z, $ZONE_PAR_FADE_LOW_KEY, 5000)
                @o := get_zone_par($z, $ZONE_PAR_FADE_LOW_KEY)
                set_zone_par($z, $ZONE_PAR_FADE_HIGH_KEY, 4)
                @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_HIGH_KEY) & \" \" & get_zone_par($z, $ZONE_PAR_FADE_LOW_KEY)
                set_zone_par($z, $ZONE_PAR_FADE_LOW_VELO, -5)
                @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_LOW_VELO)
                set_zone_par($z, $ZONE_PAR_FADE_HIGH_VELO, 500)
                @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_HIGH_VELO)
                set_zone_par($z, $ZONE_PAR_FADE_LOW_VELO, 30)
                @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_FADE_LOW_VELO) & \" \" & get_zone_par($z, $ZONE_PAR_FADE_HIGH_VELO)
                set_zone_par($z, $ZONE_PAR_SAMPLE_START, -5)
                @o := @o & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_START)
                set_zone_par($z, $ZONE_PAR_SELECTED, 1)
                set_zone_par($z, $ZONE_PAR_SAMPLE_RATE, 22050)
                message(@o & \" \" & get_zone_par($z, $ZONE_PAR_SELECTED) & \" \" & get_zone_par($z, $ZONE_PAR_SAMPLE_RATE))
            end on"
        ),
    );
    assert_eq!(e.last_message(), "12 4 8 0 100 30 70 0 0 44100");
}

/// KSP manual (`set_sample`): outside `on init` it returns an async id; the
/// host loads the file and `on async_complete` follows.
#[test]
fn set_sample_outside_init_completes_when_the_host_loads_it() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine_with_tone_zone(
        &mut store,
        &format!(
            "on init
                declare $id
                declare $z
                set_num_user_zones(1)
                $z := %NI_USER_ZONE_IDS[0]
                set_zone_par($z, $ZONE_PAR_HIGH_KEY, 127)
                set_zone_par($z, $ZONE_PAR_LOW_VELO, 1)
                set_zone_par($z, $ZONE_PAR_HIGH_VELO, 127)
            end on
            on note
                if ($EVENT_NOTE = 61)
                    ignore_event($EVENT_ID)
                    $id := set_sample($z, \"{path}\")
                end if
            end on
            on async_complete
                message(\"done \" & ($NI_ASYNC_ID = $id) & \" \" & $NI_ASYNC_EXIT_STATUS & \" \" & get_zone_status($z) & \" \" & get_sample_length($z))
            end on",
            path = tone_path()
        ),
    );
    level(&mut e, &[on(61)]);
    let mut edits = Vec::new();
    e.drain_zone_edits(|edit| {
        edits.push(edit);
        true
    });
    assert_eq!(edits.len(), 1);
    attach_user_zones(&mut e, &mut store, &edits);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "done 1 1 1 1000000");
    assert!(e.plan().zones.iter().any(|z| z.id == 1));
}

/// KSP manual (`redirect_output`): a note's output follows its own redirect,
/// not its group's; it compiles and runs without an unhandled action.
#[test]
fn a_note_can_be_redirected_to_a_bus() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on note
            redirect_output($EVENT_ID, $OUTPUT_TYPE_BUS_OUT, 0)
            redirect_output($EVENT_ID, $OUTPUT_TYPE_DEFAULT)
        end on",
    );
    level(&mut e, &[on(60)]);
    assert!(
        e.unhandled_actions().is_empty(),
        "{:?}",
        e.unhandled_actions()
    );
}

/// KSP manual (Zone Commands): `get_zone_id` maps an index to the zone's id,
/// `get_sample_length` reads the sample's microseconds, `get_num_zones` counts
/// every zone saved; `make_instr_persistent` compiles beside `make_persistent`.
#[test]
fn a_script_maps_zone_indices_to_ids_and_reads_lengths() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut e = engine_with_tone_zone(
        &mut store,
        "on init
            declare $kept
            declare $both
            make_instr_persistent($kept)
            make_persistent($both)
            message(get_zone_id(0) & \" \" & get_zone_id(1) & \" \" & get_sample_length(0) & \" \" & get_num_zones())
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "0 -1 1000000 1");
}

/// KSP manual (`by_track`, `by_marks`): both name a group of the MIDI object's
/// events for `mf_set_event_par` and `mf_get_event_par`.
#[test]
fn midi_events_are_addressed_by_track_and_by_mark() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            declare $b
            mf_set_buffer_size(4)
            $a := mf_insert_event(0, 100, $MIDI_COMMAND_NOTE_ON, 60, 100)
            $b := mf_insert_event(2, 50, $MIDI_COMMAND_CC, 7, 90)
            mf_set_mark($a, $MARK_1, 1)
            mf_set_event_par(by_marks($MARK_1), $EVENT_PAR_POS, 123)
            mf_set_event_par(by_track(2), $EVENT_PAR_POS, 321)
            message(mf_get_event_par($a, $EVENT_PAR_POS) & \" \" & mf_get_event_par($b, $EVENT_PAR_POS) & \" \" & mf_get_event_par($a, $EVENT_PAR_NOTE_LENGTH))
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "123 321 -1");
    assert!(
        e.unhandled_actions().is_empty(),
        "{:?}",
        e.unhandled_actions()
    );
}

/// Census: runs every UVI program's scripts under `KONTRA_UVI_BANKS` (a
/// folder searched for `.ufs` banks) and prints, per distinct script, what
/// it does with CC 1, CC 64, pitch bend, aftertouch and poly aftertouch:
/// passes it, keeps it back (no `postEvent`) or replaces it.
#[test]
#[ignore = "reads the UVI libraries on this machine"]
fn uvi_controller_census() {
    let Some(root) = std::env::var_os("KONTRA_UVI_BANKS") else {
        return;
    };
    let mut banks = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(root)];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("ufs"))
            {
                banks.push(path);
            }
        }
    }
    banks.sort();
    let mut seen = std::collections::HashMap::<u64, usize>::new();
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let probes: [(&str, Timed<Event>); 5] = [
        ("cc1", cc(1, 90)),
        ("cc64", cc(64, 127)),
        ("bend", bend(0.5)),
        ("at", pressure(70)),
        (
            "polyat",
            Timed {
                at: SampleTime(0),
                body: Event::midi1(0xA0, 60, 70),
            },
        ),
    ];
    println!("banks: {}", banks.len());
    for bank in &banks {
        let programs = kontra_format_uvi::programs(bank).unwrap_or_default();
        let name = bank.file_stem().unwrap().to_string_lossy();
        println!("bank {name}: {} programs", programs.len());
        let started = std::time::Instant::now();
        for (n, program) in programs.into_iter().enumerate() {
            if n % 100 == 99 {
                println!("  ... {} programs", n + 1);
            }
            let Ok(instrument) = kontra_format_uvi::load(&bank.join(&program)) else {
                println!("  {program}: does not load");
                continue;
            };
            for script in &instrument.scripts {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                script.source.hash(&mut h);
                // Its code: the source and the bank's Lua modules (a
                // program's saved state and folder only set values).
                let code = |n: &String| n.ends_with(".lua") && !n.starts_with("__");
                for (n, bytes) in script.data.iter().filter(|(n, _)| code(n)) {
                    (n, bytes.len()).hash(&mut h);
                }
                let key = h.finish();
                if let Some(count) = seen.get_mut(&key) {
                    *count += 1;
                    continue;
                }
                seen.insert(key, 1);
                let modules: Vec<(String, String)> = (script.data.iter())
                    .map(|(n, b)| (n.clone(), String::from_utf8_lossy(b).into_owned()))
                    .collect();
                let compiled = match kontra_lua::compile(&script.source, &modules, &script.saved) {
                    Ok(c) => c,
                    Err(err) => {
                        println!("  {program} [{}]: compile: {err}", script.name);
                        continue;
                    }
                };
                let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
                plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
                let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
                level(&mut e, &[]);
                level(&mut e, &[on(60)]);
                let mut row = Vec::new();
                for (probe, event) in &probes {
                    let before = e.stats();
                    level(&mut e, &[*event]);
                    let after = e.stats();
                    let verdict = if after.controllers_replaced > before.controllers_replaced {
                        "replaced"
                    } else if after.controllers_ignored > before.controllers_ignored {
                        "KEPT"
                    } else {
                        "pass"
                    };
                    row.push(format!("{probe}={verdict}"));
                }
                println!(
                    "  {program} [{}] {key:016x}: {}",
                    script.name,
                    row.join(" ")
                );
            }
        }
        println!("  ({:.0} s)", started.elapsed().as_secs_f64());
    }
    println!("distinct scripts: {}", seen.len());
    for (key, count) in &seen {
        println!("script {key:016x}: {count} programs");
    }
}

/// A file a selector picks runs its callback, where `fs_get_filename`
/// reads its name, its name with extension and its whole path (KSP
/// manual; Kontakt 8 oracle probe fs4.ksp: a double-click on a.mid read
/// "a" and ".../fs2/a.mid").
#[test]
fn a_picked_file_runs_the_selector_callback_with_its_names() {
    let source = "on init
            declare ui_file_selector $f
            message(get_ui_id($f))
        end on
        on ui_control($f)
            declare $id
            $id := get_ui_id($f)
            message(fs_get_filename($id, 0) & \"|\" & fs_get_filename($id, 1) & \"|\" & fs_get_filename($id, 2))
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[]);
    let id: i32 = e.last_message().parse().unwrap();
    e.set_picked(
        0,
        id,
        kontra_engine::Text::from_str_cut("/lib/midi/a.mid").0,
    );
    e.set_click(0, id, [false; 3], 0);
    e.set_control(0, id, 0);
    assert_eq!(e.last_message(), "a|a.mid|/lib/midi/a.mid");
}

/// `fs_navigate` in the selector's callback (script manual: the file
/// before or after the selected one, then its callback) asks the control
/// side to step from the file it picked, with the files it lists; the
/// stepping itself is `kontra_library::selector::step`.
#[test]
fn fs_navigate_asks_to_step_from_the_picked_file() {
    let source = "on init
            declare ui_file_selector $f
            set_control_par(get_ui_id($f), $CONTROL_PAR_FILE_TYPE, $NI_FILE_TYPE_AUDIO)
            message(get_ui_id($f))
        end on
        on ui_control($f)
            fs_navigate(get_ui_id($f), 1)
        end on";
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(Vec::new(), 16);
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[]);
    let id: i32 = e.last_message().parse().unwrap();
    e.set_picked(0, id, kontra_engine::Text::from_str_cut("/lib/a.wav").0);
    e.set_click(0, id, [false; 3], 0);
    e.set_control(0, id, 0);
    let mut asked = Vec::new();
    e.drain_files(|r| {
        asked.push((r.path.as_str().to_owned(), r.navigate));
        true
    });
    let go = kontra_engine::files::Navigate {
        control: id,
        next: true,
        files: 4,
    };
    assert_eq!(asked, [("/lib/a.wav".to_owned(), Some(go))]);
}

/// A chord held in Poly, then a script switches the layer to mono: the next
/// note leaves only itself sounding, not one of the chord's notes besides.
#[test]
fn a_switch_to_mono_under_a_held_chord_keeps_only_the_new_note() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.25, 0);
    z.keys = 0..=127;
    z.voice_group = Some(0);
    let mut plan = Plan::new(vec![z], 16);
    plan.voice_groups = vec![ir::VoiceGroup {
        voices: 0,
        steal: ir::Steal::Oldest,
        prefer_released: false,
        fade_ms: 1.0,
        exclusive: None,
        per_note: true,
        legato: false,
        returns: false,
        ..ir::VoiceGroup::DEFAULT
    }];
    let tree = "return {params={},db=0,pan=0,auxs={},
        layers={{params={PlayMode='0'},line={0,0,0}}}}";
    let source = "function onNote(e)
            if e.note == 67 then Program.layers[1]:setParameter('PlayMode', 2) end
            postEvent(e)
        end";
    let modules = [("__program.lua".to_string(), tree.to_string())];
    let compiled = kontra_lua::compile(source, &modules, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let chord = level(&mut e, &[on(60), on(64), on(65)]);
    assert!((chord - 0.75).abs() < 1e-3, "chord at {chord}");
    level(&mut e, &[on(67)]);
    let mono = level(&mut e, &[]);
    assert!((mono - 0.25).abs() < 1e-3, "after the switch {mono}");
}

/// AO's amplitude attack knob: `modulations["DAHDSR 1"]:setParameter(
/// "AttackTime", v)` reaches the group's envelope for the next note.
#[test]
fn a_scripts_attack_time_reaches_the_next_notes_envelope() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut z = zone(&mut store, 0.25, 0);
    z.keys = 0..=127;
    let plan = Plan::new(vec![z], 16);
    let tree = "return {params={},db=0,pan=0,auxs={},layers={{params={},
        modulations={{params={Name='DAHDSR 1',AttackTime='0'},env={'DAHDSR',{0,-1}}}}}}}";
    let source = "function onNote(e)
            if e.note == 62 then
                Program.layers[1].modulations['DAHDSR 1']:setParameter('AttackTime', 1)
            end
            postEvent(e)
        end";
    let modules = [("__program.lua".to_string(), tree.to_string())];
    let compiled = kontra_lua::compile(source, &modules, &[]).unwrap();
    let mut plan = plan;
    plan.scripts = vec![kontra_host::script::lua_plan(compiled)];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let gate = level(&mut e, &[on(60)]);
    assert!((gate - 0.25).abs() < 1e-3, "no attack: {gate}");
    level(&mut e, &[off(60)]);
    level(&mut e, &[]);
    // A 1 s attack: 4096 frames in, under a tenth of the way.
    let rising = level(&mut e, &[on(62)]);
    assert!(rising > 0.0 && rising < 0.025, "1 s attack at {rising}");
    assert_eq!(e.stats().actions_unhandled, 0);
}

/// Notes a script plays are glide predecessors (Kontakt: the previous note
/// is the last to arrive, played or scripted): a `play_note` phrase glides
/// note to note, 60 then 64, not each note from the ignored trigger key.
#[test]
fn a_play_note_phrase_glides_note_to_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "on init
            declare $id
        end on
        on note
            if ($EVENT_NOTE = 36)
                ignore_event($EVENT_ID)
                $id := play_note(60, 100, 0, 0)
                wait(100000)
                $id := play_note(64, 100, 0, 0)
            end if
        end on";
    let mut e = play_note_glide_engine(&mut store, source);
    level(&mut e, &[on(36)]);
    level(&mut e, &[]); // 64 starts at 100 ms, gliding up from where it starts
    let newest = |e: &Engine| e.voices().map(|(_, p, _)| p).fold(f64::MAX, f64::min);
    let from = newest(&e);
    let mut out = vec![[0.0; 2]; 256];
    e.process(&mut out, &[]);
    // Root 60: from 60 the step is about 1 (0.8 s still to go); from the
    // trigger's 36, capped at 12 st, it would be about 2^(-8/12) = 0.63.
    let step = (newest(&e) - from) / 256.0;
    assert!((0.9..1.1).contains(&step), "{step}");
}

#[test]
fn notes_played_in_one_callback_keep_their_own_glide_predecessors() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let source = "on init
            declare $id
        end on
        on note
            ignore_event($EVENT_ID)
            $id := play_note(60, 100, 0, 0)
            $id := play_note(64, 100, 0, 0)
        end on";
    let mut e = play_note_glide_engine(&mut store, source);
    let mut out = [[0.0; 2]; 256];
    e.process(&mut out, &[on(56)]);
    let positions: Vec<_> = e.voices().map(|(_, position, _)| position).collect();
    assert_eq!(positions.len(), 2);
    // At onset, note 60 reads at key 56 and note 64 reads at key 60.
    let first_step = positions[0] / 256.0;
    let second_step = positions[1] / 256.0;
    assert!(
        (0.78..0.81).contains(&first_step),
        "first note: {first_step}"
    );
    assert!(
        (0.99..1.02).contains(&second_step),
        "second note: {second_step}"
    );
}

fn play_note_glide_engine(store: &mut Store, source: &str) -> Engine {
    let script = kontra_ksp::compile(source, &[]).unwrap();
    let mut plan = Plan::new(vec![zone(store, 0.25, 0)], 16);
    for g in &mut plan.groups {
        g.mods.clear();
        g.glide = Some(kontra_engine::ir::Glide {
            scope: 0,
            depth: 1.0,
            range: 12.0,
            from_heard: true,
            seconds: 1.0,
            per_semitone: false,
            legato: false,
            resume: false,
            curve: 0.0,
        });
    }
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

#[test]
fn live_set_engine_par_updates_active_voice_envelope() {
    use kontra_engine::ir;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let mut plan = Plan::new(vec![zone(&mut store, 1.0, 0)], 16);
    plan.groups[0].mods = vec![ir::Mod {
        name: "ENV_AHDSR".into(),
        slot: 0,
        target: 0,
        bypass: false,
        route: ir::ModRoute::AMP_ENVELOPE,
    }];
    let script = kontra_ksp::compile(
        "on controller
            if ($CC_NUM = 1)
                set_engine_par($ENGINE_PAR_SUSTAIN, 500000, 0, 0, -1)
            end if
        end on",
        &[],
    )
    .unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    let before = level(&mut e, &[on(60)]);
    assert!((before - 1.0).abs() < 1e-3, "{before}");
    // Lower sustain to 0.5 (gain = 0.5^3 = 0.125) while note is held.
    let after = level(&mut e, &[cc(1, 127)]);
    assert!(
        (after - 0.125).abs() < 1e-3,
        "live sustain update should reach active voice: {after}"
    );
}

#[test]
fn ksp_fade_in_on_sounding_note_restarts_from_zero() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $id
        end on
        on note
            $id := $EVENT_ID
        end on
        on controller
            if ($CC_NUM = 1)
                fade_in($id, 50000)
            end if
        end on",
    );
    let initial = level(&mut e, &[on(60)]);
    assert!((initial - 0.5).abs() < 1e-3, "{initial}");
    // Trigger 50 ms fade_in (2400 frames): first frame after CC must drop near 0
    // and ramp back up to 0.5 by the end of a 4096-frame block.
    let mut out = vec![[0.0; 2]; 4096];
    let now = e.now();
    e.process(
        &mut out,
        &[Timed {
            at: now,
            body: Event::midi1(0xB0, 1, 127),
        }],
    );
    assert!(
        out[0][0] < 0.01,
        "fade_in on active voice should restart near 0: {}",
        out[0][0]
    );
    assert!(
        (out[1200][0] - 0.25).abs() < 0.05,
        "midpoint of fade_in: {}",
        out[1200][0]
    );
    assert!(
        (out[4095][0] - 0.5).abs() < 1e-3,
        "finished fade_in: {}",
        out[4095][0]
    );
}

#[test]
fn ksp_note_off_on_held_host_note_runs_on_release_once() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $id
            declare $releases := 0
        end on
        on note
            $id := $EVENT_ID
        end on
        on controller
            if ($CC_NUM = 1)
                note_off($id)
            end if
        end on
        on release
            $releases := $releases + 1
            message($releases)
        end on",
    );
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "");
    // Script calls note_off on the held host note -> runs `on release` once.
    level(&mut e, &[cc(1, 127)]);
    assert_eq!(e.last_message(), "1");
    // Later host key-up must not double-fire `on release`.
    level(&mut e, &[off(60)]);
    assert_eq!(e.last_message(), "1");
}

#[test]
fn play_note_offset_clamps_to_start_mod_only_when_offset_limited() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let frames = 4096u64;
    let bytes = (0..frames)
        .flat_map(|i| (i as f32 / 4096.0).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "ramp-offset-limited".into(),
        offset: frames,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .unwrap();
    let run = |offset_limited: bool| {
        let mut z = Zone::new(
            Region {
                mix: None,
                table: None,
                sample: sample.clone(),
                start: 0,
                end: frames,
                loops: Default::default(),
                reverse: false,
            },
            60,
            RATE,
        );
        z.start_mod = 500;
        z.offset_limited = offset_limited;
        let script = kontra_ksp::compile(
            "on note
                ignore_event($EVENT_ID)
                play_note(60, 127, 25000, 0)
            end on",
            &[],
        )
        .unwrap();
        let mut plan = Plan::new(vec![z], 8);
        plan.groups[0].mods.clear();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let mut out = vec![[0.0; 2]; 16];
        e.process(&mut out, &[on(60)]);
        out[0][0] * 4096.0
    };
    // 25_000 us at 48 kHz = 1200 frames (> start_mod = 500):
    // DFD (offset_limited=true) resets to 0; Sampler (offset_limited=false) plays from 1200.
    assert!(run(true) < 1.0, "DFD offset > start_mod resets to 0");
    assert!(
        (run(false) - 1200.0).abs() < 1.0,
        "Sampler allows offset past start_mod up to region span"
    );
}

/// KSP manual, `get_event_par()`: a note event carries its note number,
/// velocity and MIDI channel ("the same functionality as
/// message($EVENT_NOTE)"), and four freely assignable parameters
/// `$EVENT_PAR_0` … `$EVENT_PAR_3` that `set_event_par()` writes.
#[test]
fn a_note_event_carries_its_built_in_and_free_parameters() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on note
            set_event_par($EVENT_ID, $EVENT_PAR_0, 10)
            set_event_par($EVENT_ID, $EVENT_PAR_1, 11)
            set_event_par($EVENT_ID, $EVENT_PAR_2, 22)
            set_event_par($EVENT_ID, $EVENT_PAR_3, 33)
            message(get_event_par($EVENT_ID, $EVENT_PAR_NOTE) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_VELOCITY) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_MIDI_CHANNEL) & \",\" & $MIDI_CHANNEL & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_0) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_1) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_2) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_3))
        end on",
    );
    let mut note = on(62);
    if let Event::NoteOn { note, .. } = &mut note.body {
        note.channel = 3;
    }
    level(&mut e, &[note]);
    assert_eq!(e.last_message(), "62,127,3,3,10,11,22,33");
}

/// KSP manual, `set_event_par()` example: `set_event_par($EVENT_ID,
/// $EVENT_PAR_NOTE, 60)` moves the event, and on release
/// `set_event_par($EVENT_ID, $EVENT_PAR_REL_VELOCITY, 127)` is read back by
/// `get_event_par($EVENT_ID, $EVENT_PAR_REL_VELOCITY)`.
#[test]
fn set_event_par_moves_the_note_and_the_release_velocity() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $n
        end on
        on note
            set_event_par($EVENT_ID, $EVENT_PAR_NOTE, 60)
            $n := get_event_par($EVENT_ID, $EVENT_PAR_NOTE)
        end on
        on release
            set_event_par($EVENT_ID, $EVENT_PAR_REL_VELOCITY, 127)
            message($n & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_REL_VELOCITY))
        end on",
    );
    level(&mut e, &[on(64)]);
    level(&mut e, &[off(64)]);
    assert_eq!(e.last_message(), "60,127");
}

/// KSP manual, `set_event_par_arr()` examples: `$EVENT_PAR_ALLOW_GROUP` is
/// the event's allow state per group (1 allowed, 0 not), `$EVENT_PAR_CUSTOM`
/// sixteen more parameters (index 0 … 15) read back on release, and the
/// "from script" modulation values: `$EVENT_PAR_MOD_VALUE_ID` "clamped
/// internally between -1000000 and 1000000", `$EVENT_PAR_MOD_VALUE_EX_ID`
/// "unbounded".
#[test]
fn event_parameter_arrays_hold_group_custom_and_modulation_values() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.25, 0), zone(&mut store, 0.5, 1)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare const $CUSTOM_EVENT_PAR_4 := 4
            declare $before
        end on
        on note
            disallow_group($ALL_GROUPS)
            $before := get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 0)
            if (get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 0) = 0)
                set_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 1, 0)
            end if
            set_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, 4321, $CUSTOM_EVENT_PAR_4)
            set_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_EX_ID, 2500000, 1)
        end on
        on release
            message($before & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 0) & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_ALLOW_GROUP, 1) & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_CUSTOM, $CUSTOM_EVENT_PAR_4) & \",\" & get_event_par_arr($EVENT_ID, $EVENT_PAR_MOD_VALUE_EX_ID, 1))
        end on",
    );
    // Only group 0 (level 0.25) plays: the script allowed it back.
    assert!((level(&mut e, &[on(60)]) - 0.25).abs() < 1e-3);
    level(&mut e, &[off(60)]);
    assert_eq!(e.last_message(), "0,1,0,4321,2500000");
}

/// KSP manual, `$EVENT_PAR_PLAY_POS`: the play position of a held note,
/// read in a `while ($NOTE_HELD = 1)` loop; it moves on while the note plays.
#[test]
fn the_play_position_moves_on_while_the_note_plays() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            declare $b
        end on
        on note
            wait(10000)
            $a := get_event_par($EVENT_ID, $EVENT_PAR_PLAY_POS)
            wait(20000)
            $b := get_event_par($EVENT_ID, $EVENT_PAR_PLAY_POS)
            if ($b > $a and $a > 0)
                message(\"moved\")
            else
                message($a & \",\" & $b)
            end if
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "moved");
}

/// KSP manual, `mf_get_event_par()`: an event of the MIDI object carries its
/// command, bytes, id and track (`$EVENT_PAR_MIDI_COMMAND`,
/// `$EVENT_PAR_MIDI_BYTE_2`, `$EVENT_PAR_ID`, `$EVENT_PAR_TRACK_NR`), as
/// `mf_insert_event(<track>, <pos>, <command>, <byte1>, <byte2>)` set them.
#[test]
fn a_midi_object_event_carries_what_it_was_inserted_with() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $a
            mf_set_buffer_size(4)
            $a := mf_insert_event(0, 120, $MIDI_COMMAND_NOTE_ON, 64, 90)
            message((mf_get_event_par($a, $EVENT_PAR_MIDI_COMMAND) = $MIDI_COMMAND_NOTE_ON) & \",\" & mf_get_event_par($a, $EVENT_PAR_MIDI_BYTE_1) & \",\" & mf_get_event_par($a, $EVENT_PAR_MIDI_BYTE_2) & \",\" & (mf_get_event_par($a, $EVENT_PAR_ID) = $a) & \",\" & mf_get_event_par($a, $EVENT_PAR_TRACK_NR) & \",\" & mf_get_event_par($a, $EVENT_PAR_POS))
        end on",
    );
    level(&mut e, &[]);
    assert_eq!(e.last_message(), "1,64,90,1,0,120");
}

/// KSP manual, `change_note()`: "Once the note number of a particular note
/// event is changed, it becomes the new $EVENT_NOTE" (the white-key example).
#[test]
fn change_note_becomes_the_new_event_note() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare %black_keys[5] := (1, 3, 6, 8, 10)
        end on
        on note
            if (search(%black_keys, $EVENT_NOTE mod 12) # -1)
                change_note($EVENT_ID, $EVENT_NOTE - 1)
            end if
            message($EVENT_NOTE & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_NOTE))
        end on",
    );
    level(&mut e, &[on(61)]);
    assert_eq!(e.last_message(), "60,60");
}

/// KSP manual, `set_event_mark()` / `get_event_mark()` /
/// `delete_event_mark()`: marks group events, more than one by summing them;
/// `get_event_mark` is 1 when the event has a mark of those given; a deleted
/// mark no longer reads.
#[test]
fn event_marks_group_events_until_deleted() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare $new_id
            declare $before
        end on
        on note
            set_event_mark($EVENT_ID, $MARK_1)
            $new_id := play_note($EVENT_NOTE + 12, 120, 0, -1)
            set_event_mark($new_id, $MARK_1 + $MARK_2)
            $before := get_event_mark($new_id, $MARK_2)
            delete_event_mark($new_id, $MARK_2)
            message(get_event_mark($EVENT_ID, $MARK_1) & \",\" & get_event_mark($EVENT_ID, $MARK_2) & \",\" & $before & \",\" & get_event_mark($EVENT_ID, $MARK_1 .or. $MARK_2) & \",\" & get_event_mark($new_id, $MARK_2) & \",\" & get_event_mark($new_id, $MARK_1))
        end on",
    );
    level(&mut e, &[on(48)]);
    assert_eq!(e.last_message(), "1,0,1,1,0,1");
}

/// KSP manual, `event_status()`: a live note event is
/// `$EVENT_STATUS_NOTE_QUEUE`, any other id `$EVENT_STATUS_INACTIVE`; and
/// `get_event_ids()` fills the array with the active ids "followed by one
/// array index with its value set to 0".
#[test]
fn event_status_and_get_event_ids_see_the_live_notes() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare %ids[8] := (7, 7, 7, 7, 7, 7, 7, 7)
            declare $a
            declare $note_count
        end on
        on note
            if ($EVENT_NOTE = 62)
                get_event_ids(%ids)
                $note_count := 0
                $a := 0
                while ($a < 8 and %ids[$a] # 0)
                    inc($note_count)
                    inc($a)
                end while
                message($note_count & \",\" & %ids[2] & \",\" & (event_status($EVENT_ID) = $EVENT_STATUS_NOTE_QUEUE) & \",\" & (event_status($EVENT_ID + 1) = $EVENT_STATUS_INACTIVE))
            end if
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[on(62)]);
    assert_eq!(e.last_message(), "2,0,1,1");
}

/// `event_status()` returns `$EVENT_STATUS_INACTIVE` (0) for ignored notes and
/// `$EVENT_STATUS_MIDI_QUEUE` (4) for active MIDI events inside `on midi_in`
/// (becoming 0 once ignored via `ignore_midi` or `ignore_event($EVENT_ID)`).
#[test]
fn event_status_reports_midi_queue_and_inactive_on_ignored() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare @log
        end on
        on midi_in
            if ($MIDI_COMMAND = $MIDI_COMMAND_NOTE_ON and $MIDI_BYTE_2 > 0)
                @log := @log & \"m:\" & event_status($EVENT_ID)
                if ($MIDI_BYTE_1 = 61)
                    ignore_event($EVENT_ID)
                    @log := @log & \",ign:\" & event_status($EVENT_ID)
                end if
                @log := @log & \"|\"
                message(@log)
            end if
        end on
        on note
            @log := @log & \"n:\" & event_status($EVENT_ID)
            if ($EVENT_NOTE = 60)
                ignore_event($EVENT_ID)
                @log := @log & \",ign:\" & event_status($EVENT_ID)
            end if
            @log := @log & \"|\"
            message(@log)
        end on",
    );
    level(&mut e, &[on(60)]);
    level(&mut e, &[on(61)]);
    assert_eq!(e.last_message(), "m:4|n:1,ign:0|m:4,ign:0|");
    assert_eq!(e.active_voices(), 0);
}

/// `change_vol` / `change_tune` / `change_pan` distinguish mode 0 (absolute
/// across all slots), mode 1 (relative accumulation), and mode 2 (per-slot
/// absolute preserving earlier slots), and clamp out-of-range offsets.
#[test]
fn change_vol_tune_pan_mode_two_and_clamps_across_slots() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let z = zone(&mut store, 0.5, 0);
    let slot0 = kontra_ksp::compile(
        "on note
            change_vol($EVENT_ID, -6000, 0)
            change_tune($EVENT_ID, 100000, 0)
            change_pan($EVENT_ID, -400, 0)
        end on",
        &[],
    )
    .unwrap();
    let slot1 = kontra_ksp::compile(
        "on note
            change_vol($EVENT_ID, -3000, 2)
            change_vol($EVENT_ID, -1000, 2)
            change_tune($EVENT_ID, 50000, 2)
            change_tune($EVENT_ID, 25000, 2)
            change_pan($EVENT_ID, 200, 2)
            change_pan($EVENT_ID, 100, 2)
            declare $v1 := get_event_par($EVENT_ID, $EVENT_PAR_VOLUME)
            declare $t1 := get_event_par($EVENT_ID, $EVENT_PAR_TUNE)
            declare $p1 := get_event_par($EVENT_ID, $EVENT_PAR_PAN)
            change_vol($EVENT_ID, 9999999, 0)
            change_tune($EVENT_ID, -99999999, 0)
            change_pan($EVENT_ID, 5000, 0)
            message($v1 & \",\" & $t1 & \",\" & $p1 & \"|\" & get_event_par($EVENT_ID, $EVENT_PAR_VOLUME) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_TUNE) & \",\" & get_event_par($EVENT_ID, $EVENT_PAR_PAN))
        end on",
        &[],
    )
    .unwrap();
    let mut plan = Plan::new(vec![z], 16);
    plan.scripts = vec![
        kontra_host::script::plan(&slot0, &[], &[]),
        kontra_host::script::plan(&slot1, &[], &[]),
    ];
    let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
    level(&mut e, &[on(60)]);
    assert_eq!(e.last_message(), "-7000,125000,-300|200000,-12000000,1000");
}

/// RPN/NRPN address latches, data entry values, and CC 121 Reset All Controllers
/// are isolated per MIDI channel so interleaved channels never clobber each other.
#[test]
fn rpn_nrpn_and_cc_state_are_isolated_per_midi_channel() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let zones = vec![zone(&mut store, 0.5, 0)];
    let mut e = engine(
        &store,
        zones,
        "on init
            declare @log
        end on
        on rpn
            @log := @log & \"rpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \"|\"
            message(@log)
        end on
        on nrpn
            @log := @log & \"nrpn \" & $RPN_ADDRESS & \" \" & $RPN_VALUE & \"|\"
            message(@log)
        end on
        on controller
            if ($CC_NUM = 74)
                @log := @log & \"cc74:\" & %CC[74] & \"|\"
                message(@log)
            end if
        end on",
    );
    let ch_cc = |ch: u8, c: u8, v: u8| Timed {
        at: SampleTime(0),
        body: Event::midi1(0xB0 | (ch & 0x0F), c, v),
    };
    let steps = [
        // Channel 0 sets CC 74 and selects RPN 0/1 with MSB 64.
        ch_cc(0, 74, 90),
        ch_cc(0, 101, 0),
        ch_cc(0, 100, 1),
        ch_cc(0, 6, 64),
        // Channel 1 sets CC 74, selects NRPN 1/5 with MSB 3, and sends CC 121 reset.
        ch_cc(1, 74, 20),
        ch_cc(1, 99, 1),
        ch_cc(1, 98, 5),
        ch_cc(1, 6, 3),
        ch_cc(1, 38, 7),
        ch_cc(1, 121, 0),
        // Channel 0 finishes its RPN with LSB 10 — must still see RPN 1 and MSB 64!
        ch_cc(0, 38, 10),
    ];
    level(&mut e, &steps);
    assert_eq!(e.last_message(), "cc74:90|cc74:20|nrpn 133 391|rpn 1 8202|");
    // Channel 0's CC 74 survived Channel 1's CC 121 reset.
    assert_eq!(e.controller(74), Some(90));
}

/// A UVI note its script delays (`wait` then `postEvent`, as humanize and
/// strum scripts do) ends at its key-up: the engine keeps the host note
/// while its Lua callback waits, so the note-off still finds it.
#[test]
fn a_uvi_note_posted_after_a_wait_ends_at_its_key_up() {
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    // 100 ms is 4800 frames: the note starts in the second block.
    let mut e = lua_engine(&mut store, "function onNote(e) wait(100) postEvent(e) end");
    level(&mut e, &[on(60)]);
    assert!(
        (level(&mut e, &[]) - 0.5).abs() < 1e-3,
        "the delayed note plays"
    );
    level(&mut e, &[off(60)]);
    assert_eq!(level(&mut e, &[]), 0.0, "the key-up ends it");
    // UVI's own idiom for a held note: `waitForRelease` returns at the key-up.
    let latch = "function onNote(e)
            local id = playNote(e.note, e.velocity, 0)
            waitForRelease()
            releaseVoice(id)
        end";
    let mut e = lua_engine(&mut store, latch);
    level(&mut e, &[on(60)]);
    assert!(
        (level(&mut e, &[]) - 0.5).abs() < 1e-3,
        "held while the key is down"
    );
    level(&mut e, &[off(60)]);
    assert_eq!(level(&mut e, &[]), 0.0, "released at the key-up");
}

/// `$ENGINE_PAR_TRACKING` off plays every key at the root's rate; on, an
/// octave up plays twice as fast. The sample is a ramp, so the level a
/// block ends on is how far the voice read.
#[test]
fn tracking_set_by_a_script_moves_the_pitch_a_key_plays() {
    let frames = 96_000u32;
    let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
    let bytes = (0..frames)
        .flat_map(|i| (i as f32 / frames as f32).to_le_bytes())
        .collect();
    let key = BlobKey {
        file: "ramp".into(),
        offset: 0,
        fmt: FMT,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(FMT, bytes)),
            u64::from(frames),
            std::slice::from_ref(&(0..u64::from(frames))),
        )
        .unwrap();
    let region = Region {
        mix: None,
        table: None,
        sample,
        start: 0,
        end: u64::from(frames),
        loops: Default::default(),
        reverse: false,
    };
    let root = 60;
    let read = |tracking: i32| {
        let z = Zone::new(region.clone(), root, RATE);
        let src = format!(
            "on init\n set_engine_par($ENGINE_PAR_TRACKING, {tracking}, 0, -1, -1)\nend on"
        );
        let mut e = engine(&store, vec![z], &src);
        level(&mut e, &[on(root + 12)])
    };
    let (off, on) = (read(0), read(1));
    assert!(off > 0.0, "the voice plays");
    assert!(
        (on / off - 2.0).abs() < 0.05,
        "octave up reads {on}, root rate {off}"
    );
}

/// An insert-bus convolution of a stereo 16-bit response with `taps`,
/// Kontakt's Auto Gain ready for a script's `IRC_AUTO_GAIN`.
fn convolution_engine(store: &mut Store, taps: &[f32], script: &str) -> Engine {
    use kontra_engine::{Response, ir};
    let pcm: Vec<u8> = (taps.iter())
        .flat_map(|&t| {
            let s = ((t * 32_768.0) as i16).to_le_bytes();
            [s, s].concat()
        })
        .collect();
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + pcm.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 2, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 4).to_le_bytes());
    wav.extend([4, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend((pcm.len() as u32).to_le_bytes());
    wav.extend(&pcm);
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("taps{taps:?}.wav"));
    std::fs::write(&file, wav).unwrap();
    let mut plan = Plan::new(vec![zone(store, 0.5, 0)], 16);
    plan.inserts = vec![Some(ir::Effect {
        kind: ir::EffectKind::Convolution { impulse: 0 },
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })];
    plan.impulses = vec![Some(Response {
        left: taps.to_vec(),
        right: taps.to_vec(),
    })];
    plan.slot_shapes.fresh_normalize = Some(ir::Normalize {
        energy: 0.5,
        max_gain: 2.0,
        floor: 0.001,
        channels: ir::EnergyChannels::Loudest,
        after_resample: false,
    });
    let law = ir::Impulse {
        sample: 0,
        reverse: false,
        normalize: None,
        predelay_ms: 0.0,
        cuts: None,
        envelope: None,
        mix: None,
        size: [1.0, 1.0],
        length: 1.0,
        window_whole: false,
        rate_divisor: 1.0,
        er_lr_boundary: None,
    };
    plan.impulse_laws = vec![("taps".into(), law)];
    plan.responses = vec![(
        "taps".into(),
        ir::Sample {
            name: "Taps.wav".into(),
            file,
            offset: 0,
            len: None,
            channels: 0,
            frames: 0,
            rate: 0,
            keystream: None,
            raw: None,
        },
    )];
    let script = kontra_ksp::compile(script, &[]).unwrap();
    plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
    Engine::new(Arc::new(plan), store.client(), RATE)
}

/// `IRC_REVERSE` plays the response back to front, so the first output
/// frame is the last tap's; `IRC_AUTO_GAIN` scales it by
/// `sqrt(0.5 / E)`, E the response's energy. Both read back what was set.
#[test]
fn a_scripts_convolution_reverse_and_auto_gain_prepare_its_response_again() {
    let taps = [0.5f32, 0.25];
    let run = |par: &str, set: i32| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let src = format!(
            "on init\n set_engine_par({par}, {set}, -1, 0, $NI_INSERT_BUS)\n \
             message(get_engine_par({par}, -1, 0, $NI_INSERT_BUS))\nend on"
        );
        let mut e = convolution_engine(&mut store, &taps, &src);
        assert_eq!(e.last_message(), set.to_string(), "{par} reads back");
        let mut out = vec![[0.0f32; 2]; 2_400];
        e.process(&mut out, &[on(60)]);
        let first = out.iter().find(|f| f[0].abs() > 1e-4).unwrap()[0];
        (first, out[2_000][0], e.stats().actions_unhandled)
    };
    let (plain_first, plain_steady, _) = run("$ENGINE_PAR_IRC_REVERSE", 0);
    let (rev_first, rev_steady, unhandled) = run("$ENGINE_PAR_IRC_REVERSE", 1);
    assert_eq!(unhandled, 0);
    let want = taps[1] / taps[0];
    assert!(
        (rev_first / plain_first - want).abs() < 0.01,
        "{rev_first} / {plain_first}"
    );
    assert!(
        (rev_steady - plain_steady).abs() < 1e-3,
        "same energy, same sum"
    );
    let (_, gained, _) = run("$ENGINE_PAR_IRC_AUTO_GAIN", 1);
    let energy: f32 = taps.iter().map(|t| t * t).sum();
    let gain = (0.5 / energy).sqrt().min(2.0);
    assert!(
        (gained / plain_steady - gain).abs() < 0.01,
        "{gained} / {plain_steady} want {gain}"
    );
}

/// A script's `ENVF_*` sets move the group's envelope follower live: more
/// gain boost ducks a follower-driven volume deeper, a longer attack ducks
/// the onset less, and each reads back the value it was set to.
#[test]
fn a_scripts_envelope_follower_sets_move_what_the_follower_ducks() {
    use kontra_engine::ir;
    let run = |sets: &str| {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![zone(&mut store, 0.5, 0)], 16);
        let g = &mut plan.groups[0];
        g.mods.clear();
        g.followers = vec![ir::EnvelopeFollower {
            attack_ms: 5.0,
            release_ms: 40.0,
            adaption_ms: 0.0,
            gain_db: 0.0,
        }];
        g.mods.push(ir::Mod {
            name: "ENVF".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::EnvelopeFollower(0), ir::ParamAddr::Volume, -0.8)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        });
        let script = kontra_ksp::compile(&format!("on init\n{sets}\nend on"), &[]).unwrap();
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut e = Engine::new(Arc::new(plan), store.client(), RATE);
        let msg = e.last_message().to_string();
        let mut out = vec![[0.0f32; 2]; 9_600];
        e.process(&mut out, &[on(60)]);
        let mean = |r: std::ops::Range<usize>| {
            let n = r.len() as f32;
            out[r].iter().map(|f| f[0].abs()).sum::<f32>() / n
        };
        (mean(240..960), mean(4_800..9_600), msg)
    };
    let set = |par: &str, x: i32| {
        format!(
            "set_engine_par($ENGINE_PAR_ENVF_{par}, {x}, 0, 0, -1)\n\
             message(get_engine_par($ENGINE_PAR_ENVF_{par}, 0, 0, -1))"
        )
    };
    let (_, flat, _) = run(&set("GAIN_BOOST", 0));
    let (_, boosted, read) = run(&set("GAIN_BOOST", 1_000_000));
    assert_eq!(read, "1000000");
    assert!(
        boosted < flat,
        "24 dB boost ducks deeper: {boosted} vs {flat}"
    );
    let (fast_onset, fast_steady, _) = run(&set("ATTACK", 0));
    let (slow_onset, slow_steady, read) = run(&set("ATTACK", 1_000_000));
    assert!(
        (read.parse::<i32>().unwrap() - 1_000_000).abs() <= 1,
        "{read}"
    );
    assert!(
        slow_onset > fast_onset,
        "a 2.5 s attack ducks the onset less: {slow_onset} vs {fast_onset}"
    );
    assert!(slow_steady > fast_steady, "and is still rising at 200 ms");
    let (_, _, read) = run(&set("RELEASE", 500_000));
    assert!(
        (read.parse::<i32>().unwrap() - 500_000).abs() <= 1,
        "{read}"
    );
}
