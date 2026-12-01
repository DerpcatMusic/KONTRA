//! Unit 2 proofs: format-neutral `MixerModel` derivation from loaded IR/Plan
//! (no format branches) and bus meter indexing matching `Scope::Bus(b)`.
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use std::path::Path;

use kontra_host::rack::{Event, HostNote, Rack, Store, StoreConfig, ir};
use kontra_protocol::BUSES;
use kontra_protocol::mixer::{MixerRack, SendTarget, StripKind};

const RATE: u32 = 48_000;

fn note_on(key: u8) -> (u32, Event) {
    (
        0,
        Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
                id: -1,
                clap: true,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    )
}

fn effect(kind: ir::EffectKind) -> ir::Effect {
    ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    }
}

fn sine_group(name: &str, bus: usize) -> ir::Group {
    ir::Group {
        name: name.into(),
        bus,
        generator: Some(ir::Generator::Oscillator {
            wave: ir::Wave::Sine,
            tune_semitones: 0.0,
            phase: 0.0,
        }),
        envelope: ir::Envelope::GATE,
        zones: vec![ir::Zone {
            id: 0,
            sample: 0,
            keys: 0..=127,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: 60,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: 0,
            start_mod: 0,
            loops: Vec::new(),
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        }],
        ..ir::Group::DEFAULT
    }
}

/// Bus meters published via `Meters` (`parts[p]` for IR bus 0, `buses[p][b - 1]`
/// for IR bus `b` in `1..=BUSES`, matching `Part::level[b]`) align with
/// `Scope::Bus(b)` parameter writes.
#[test]
fn bus_meter_reads_same_ir_bus_index_as_set_param() {
    let inst = ir::Instrument {
        name: "MeterIndex".into(),
        buses: vec![
            ir::Bus::new("Main"),
            ir::Bus::new("Lead"),
            ir::Bus::new("Silent"),
        ],
        groups: vec![sine_group("Lead", 1)],
        ..ir::Instrument::DEFAULT
    };

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(RATE, store, 512);
    rack.load_ir(0, inst, None).unwrap();

    audio.process(512, &[note_on(69)]);
    for _ in 0..4 {
        audio.process(512, &[]);
    }
    let before = rack.meters();
    // Unified 0-based IR bus index space: `meters.buses[part][b]` == `Scope::Bus(b)`.
    let bus1_before = before.buses[0][1][0].max(before.buses[0][1][1]);
    let bus2_before = before.buses[0][2][0].max(before.buses[0][2][1]);
    assert!(
        bus1_before > 0.05,
        "IR bus 1 meter (meters.buses[0][1]) must register Lead signal, got {bus1_before} (buses[0][0] = {:?})",
        before.buses[0][0]
    );
    assert!(
        bus2_before < 1e-6,
        "IR bus 2 meter (meters.buses[0][2]) must stay silent, got {bus2_before}"
    );

    // Lower IR bus 1 by -12 dB (0.25 linear) through Scope::Bus(1).
    rack.set_param(0, ir::Scope::Bus(1), ir::ParamAddr::Volume, 0.25);
    // Flush one block so the peak accumulator only holds post-gain frames.
    audio.process(512, &[]);
    let _ = rack.meters();
    for _ in 0..4 {
        audio.process(512, &[]);
    }
    let after = rack.meters();
    let bus1_after = after.buses[0][1][0].max(after.buses[0][1][1]);
    let ratio = bus1_after / bus1_before;
    assert!(
        (0.20..0.30).contains(&ratio),
        "Scope::Bus(1) Volume=0.25 must attenuate IR bus 1 meter (meters.buses[0][1]) by ~0.25 (before={bus1_before}, after={bus1_after}, ratio={ratio})"
    );
}

/// Real UVI `.uvip` with layers + `<AuxEffect>` sends, multi-bus Kontakt-shaped
/// IR with instrument inserts/sends/main racks, and a `> BUSES` instrument all
/// derive their `MixerModel` strips directly from their loaded `Plan` without
/// pinned counts or format branches.
#[test]
fn mixer_model_derives_strips_from_kontakt_multibus_and_uvi_aux_ir() {
    // 1. Real UVI `.uvip` program loaded through `Rack::load`.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_mixer_model_uvi");
    std::fs::create_dir_all(&dir).unwrap();
    let uvip = dir.join("AuxDemo.uvip");
    let xml = r#"<Program Name="AuxDemo" Gain="1">
      <Layers>
        <Layer Name="Close" Gain="1" Pan="-0.25">
          <BusRouters>
            <BusRouter Bypass="0" Gain="0.5" Destination="../../Aux0" PreFader="0"/>
          </BusRouters>
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><AnalogOscillator Bypass="0"/></Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
        <Layer Name="Room" Gain="0.5" Pan="0.25">
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><AnalogOscillator Bypass="0"/></Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
      </Layers>
      <Auxs>
        <AuxEffect Name="Aux0" DisplayName="Plate" Bypass="0" Gain="1" Pan="0" PreInsert="1">
          <Inserts>
            <DigitalEq Bypass="0"/>
            <Gain Bypass="1" Volume="0.5"/>
          </Inserts>
        </AuxEffect>
      </Auxs>
    </Program>"#;
    std::fs::write(&uvip, xml).unwrap();

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, _audio) = Rack::new(RATE, store, 512);
    rack.load(0, &uvip).unwrap();
    let part = rack.parts()[0].as_ref().unwrap();
    let plan = part.plan.as_ref().unwrap();
    let model = part.mixer.model();

    // Bus strips derive directly from `plan.buses` (never pinned to a magic constant).
    let bus_strips: Vec<_> = model.strips.iter().filter(|s| s.bus.is_some()).collect();
    assert_eq!(bus_strips.len(), plan.buses.len());
    for (idx, (strip, bus)) in bus_strips.iter().zip(&plan.buses).enumerate() {
        assert_eq!(strip.bus, Some(idx as u16));
        assert_eq!(strip.meter_bus, Some(idx as u8));
        assert!(strip.read_only_reason.is_none());
        if !bus.name.trim().is_empty() {
            assert_eq!(strip.name, bus.name.trim());
        }
    }
    assert_eq!(bus_strips[0].kind, StripKind::Main);
    let aux_strip = bus_strips
        .iter()
        .find(|s| s.kind == StripKind::Aux)
        .expect("UVI AuxEffect with BusRouter send must classify as StripKind::Aux");
    assert!(!aux_strip.inserts.is_empty(), "aux inserts must publish");
    assert!(
        aux_strip.inserts.iter().any(|s| s.bypassed),
        "bypassed insert must preserve bypassed=true"
    );
    let sender_strip = bus_strips
        .iter()
        .find(|s| !s.sends.is_empty())
        .expect("layer with BusRouter must publish a BusSend");
    assert!(sender_strip.sends.iter().any(|s| {
        matches!(
            s.target,
            SendTarget::BusSend { dest_bus, .. } if Some(dest_bus) == aux_strip.bus
        )
    }));

    // 2. Kontakt-shaped multi-bus IR with instrument inserts/sends/main racks.
    let mut send_levels = [0.0_f32; 8];
    send_levels[0] = 0.5;
    let mut kick_bus = ir::Bus::new("Kick");
    kick_bus.volume_db = -3.0;
    kick_bus.inserts = vec![Some(effect(ir::EffectKind::Eq([ir::Bell::FLAT; 4])))];
    let mut snare_bus = ir::Bus::new("Snare");
    snare_bus.pan = -0.2;
    let kontakt_like = ir::Instrument {
        name: "MultiBusKit".into(),
        buses: vec![
            ir::Bus::new("Main"),
            kick_bus,
            snare_bus,
            ir::Bus::new("Overheads"),
        ],
        groups: vec![
            sine_group("Kick", 1),
            sine_group("Snare", 2),
            sine_group("OH", 3),
        ],
        inserts: vec![Some(effect(ir::EffectKind::Sends(send_levels)))],
        sends: vec![Some(effect(ir::EffectKind::Reverb(ir::Reverb {
            seconds: 1.8,
            size: 0.7,
            network: None,
            damping: 0.4,
            diffusion: 0.7,
            predelay_ms: 10.0,
            high_cut_hz: 12_000.0,
            low_shelf_db: 0.0,
            stereo: 1.0,
            modulation_ms: 0.0,
            modulation_hz: 0.0,
        })))],
        main: vec![Some(effect(ir::EffectKind::Limiter(ir::Limiter::PEAK)))],
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(1, kontakt_like, None).unwrap();
    let kpart = rack.parts()[1].as_ref().unwrap();
    let kplan = kpart.plan.as_ref().unwrap();
    let kmodel = kpart.mixer.model();
    let kbus_strips: Vec<_> = kmodel.strips.iter().filter(|s| s.bus.is_some()).collect();
    assert_eq!(kbus_strips.len(), kplan.buses.len());
    assert_eq!(kbus_strips[0].kind, StripKind::Main);
    assert_eq!(kbus_strips[0].rack, Some(MixerRack::Inserts));
    assert!(kbus_strips[0].sends.iter().any(|s| matches!(
        s.target,
        SendTarget::InstrumentSend {
            insert_slot: 0,
            send_slot: 0
        }
    )));
    assert_eq!(kbus_strips[1].name, "Kick");
    assert_eq!(kbus_strips[1].inserts.len(), 1);
    assert_eq!(kbus_strips[1].inserts[0].name, "EQ");
    assert!(
        kmodel
            .strips
            .iter()
            .any(|s| s.kind == StripKind::Rack && s.rack == Some(MixerRack::Sends)),
        "instrument send rack must publish as a Rack strip"
    );
    assert!(
        kmodel
            .strips
            .iter()
            .any(|s| s.kind == StripKind::Rack && s.rack == Some(MixerRack::Main)),
        "instrument main rack must publish as a Rack strip"
    );

    // 3. Buses past `BUSES` cap are reported read-only with a reason (never hidden).
    let over_cap = ir::Instrument {
        name: "ManyBuses".into(),
        buses: (0..BUSES + 2)
            .map(|i| {
                ir::Bus::new(if i == 0 {
                    "Main".into()
                } else {
                    format!("Mic {i}")
                })
            })
            .collect(),
        groups: vec![sine_group("G0", 1)],
        ..ir::Instrument::DEFAULT
    };
    rack.load_ir(2, over_cap, None).unwrap();
    let opart = rack.parts()[2].as_ref().unwrap();
    let oplan = opart.plan.as_ref().unwrap();
    let omodel = opart.mixer.model();
    assert_eq!(omodel.strips.len(), oplan.buses.len());
    for (i, strip) in omodel.strips.iter().enumerate() {
        assert_eq!(strip.bus, Some(i as u16));
        if i < BUSES {
            assert_eq!(strip.meter_bus, Some(i as u8));
            assert!(strip.read_only_reason.is_none());
        } else {
            assert_eq!(strip.meter_bus, None);
            assert!(
                strip.read_only_reason.is_some(),
                "bus {i} past BUSES={BUSES} must report read_only_reason"
            );
        }
    }
}

/// `BusState::muted` silences a bus as a gain multiplier without overwriting
/// `bus.gain` or purging voices (unmute restores the exact fader level), and
/// solo is resolved on the host (`effective_mute = muted || (any_solo && !solo)`).
#[test]
fn bus_mute_restores_fader_and_host_resolves_solo() {
    let mut bus1 = ir::Bus::new("Kick");
    bus1.volume_db = -6.0;
    let inst = ir::Instrument {
        name: "MuteSolo".into(),
        buses: vec![ir::Bus::new("Main"), bus1, ir::Bus::new("Snare")],
        groups: vec![sine_group("Kick", 1), sine_group("Snare", 2)],
        ..ir::Instrument::DEFAULT
    };

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(RATE, store, 512);
    rack.load_ir(0, inst, None).unwrap();

    audio.process(512, &[note_on(60)]);
    let settle_and_read = |rack: &Rack, audio: &mut kontra_host::rack::RackAudio| {
        // 3.7 ms fader glide settles well within 8 blocks (~85 ms).
        for _ in 0..8 {
            audio.process(512, &[]);
        }
        let _ = rack.meters();
        for _ in 0..4 {
            audio.process(512, &[]);
        }
        let m = rack.meters();
        (
            m.buses[0][1][0].max(m.buses[0][1][1]),
            m.buses[0][2][0].max(m.buses[0][2][1]),
        )
    };

    let (b1_init, b2_init) = settle_and_read(&rack, &mut audio);
    assert!(
        b1_init > 0.25 && b1_init < 0.75,
        "bus 1 at -6 dB: {b1_init}"
    );
    assert!(b2_init > 0.75, "bus 2 at 0 dB: {b2_init}");

    // Mute bus 1: bus 1 drops to silence, bus 2 stays untouched.
    rack.set_bus_mute(0, 1, true);
    let (b1_muted, b2_while_muted) = settle_and_read(&rack, &mut audio);
    assert!(b1_muted < 1e-4, "muted bus 1 must silence, got {b1_muted}");
    assert!(
        (b2_while_muted - b2_init).abs() < 0.05,
        "muting bus 1 must not alter bus 2 ({b2_while_muted} vs {b2_init})"
    );

    // Unmute bus 1: restores the exact -6 dB fader level (never overwrote gain to 0).
    rack.set_bus_mute(0, 1, false);
    let (b1_restored, _) = settle_and_read(&rack, &mut audio);
    assert!(
        (b1_restored - b1_init).abs() < 0.02,
        "unmuting bus 1 must restore exact fader level ({b1_restored} vs {b1_init})"
    );

    // Solo bus 1: host resolves effective_mute for bus 2 -> true while bus 1 plays.
    rack.set_bus_solo(0, 1, true);
    let (b1_solo, b2_under_solo) = settle_and_read(&rack, &mut audio);
    assert!(
        (b1_solo - b1_init).abs() < 0.02,
        "soloed bus 1 must keep playing ({b1_solo} vs {b1_init})"
    );
    assert!(
        b2_under_solo < 1e-4,
        "non-soloed bus 2 must be muted by host-resolved solo, got {b2_under_solo}"
    );

    // Mute bus 2 explicitly while bus 1 is soloed, then un-solo bus 1:
    // bus 2 must stay muted because its own `mute` flag is true.
    rack.set_bus_mute(0, 2, true);
    rack.set_bus_solo(0, 1, false);
    let (b1_after, b2_after) = settle_and_read(&rack, &mut audio);
    assert!((b1_after - b1_init).abs() < 0.02);
    assert!(
        b2_after < 1e-4,
        "explicitly muted bus 2 must stay muted after un-soloing bus 1, got {b2_after}"
    );

    // Unmute bus 2 -> restores full level.
    rack.set_bus_mute(0, 2, false);
    let (_, b2_final) = settle_and_read(&rack, &mut audio);
    assert!(
        (b2_final - b2_init).abs() < 0.02,
        "unmuting bus 2 must restore level ({b2_final} vs {b2_init})"
    );
}

/// Soloing a bus keeps the aux return its sends feed open (its reverb stays)
/// while every other bus is muted.
#[test]
fn solo_keeps_the_soloed_bus_aux_return_open() {
    let mut dry = ir::Bus::new("Dry");
    dry.sends = vec![ir::BusSend {
        bus: 3,
        level: 0.5,
        post_fader: true,
    }];
    let inst = ir::Instrument {
        name: "SoloAux".into(),
        buses: vec![
            ir::Bus::new("Main"),
            dry,
            ir::Bus::new("Other"),
            ir::Bus::new("Return"),
        ],
        groups: vec![sine_group("Dry", 1), sine_group("Other", 2)],
        ..ir::Instrument::DEFAULT
    };
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(RATE, store, 512);
    rack.load_ir(0, inst, None).unwrap();
    let ret = rack.parts()[0]
        .as_ref()
        .unwrap()
        .mixer
        .model()
        .strips
        .iter()
        .find(|s| s.kind == StripKind::Aux)
        .and_then(|s| s.bus)
        .map(usize::from)
        .expect("the send target classifies as an aux strip");
    audio.process(512, &[note_on(60)]);
    rack.set_bus_solo(0, 1, true);
    for _ in 0..8 {
        audio.process(512, &[]);
    }
    let _ = rack.meters();
    for _ in 0..4 {
        audio.process(512, &[]);
    }
    let m = rack.meters();
    let peak = |b: usize| m.buses[0][b][0].max(m.buses[0][b][1]);
    assert!(peak(1) > 0.05, "soloed bus plays: {}", peak(1));
    assert!(peak(ret) > 0.05, "its aux return stays open: {}", peak(ret));
    assert!(peak(2) < 1e-4, "an unrelated bus is muted: {}", peak(2));
}

/// Unit 3 proof (null test): moving a bus fader to a shown dB value changes
/// that bus's rendered output by exactly `10^(shown_db / 20)` — the residual
/// against the scaled 0 dB reference nulls below `-90 dB`.
#[test]
fn bus_fader_move_changes_render_level_by_shown_db_null_test() {
    let make_inst = || ir::Instrument {
        name: "NullBus".into(),
        buses: vec![ir::Bus::new("Main"), ir::Bus::new("Lead")],
        groups: vec![sine_group("Lead", 1)],
        ..ir::Instrument::DEFAULT
    };

    for shown_db in [-12.0_f32, -6.0_f32, 3.0_f32] {
        let store_ref = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack_ref, mut audio_ref) = Rack::new(RATE, store_ref, 512);
        rack_ref.load_ir(0, make_inst(), None).unwrap();

        let store_moved = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack_moved, mut audio_moved) = Rack::new(RATE, store_moved, 512);
        rack_moved.load_ir(0, make_inst(), None).unwrap();

        // Start identical notes on both racks.
        audio_ref.process(512, &[note_on(69)]);
        audio_moved.process(512, &[note_on(69)]);

        // Move bus 1 fader by `shown_db` (exact dB-to-linear law used by editor.rs).
        let linear = 10.0_f32.powf(shown_db / 20.0);
        rack_moved.set_param(0, ir::Scope::Bus(1), ir::ParamAddr::Volume, linear);

        // Verify the published MixerModel mirrors the shown dB.
        let model_db = rack_moved.parts()[0].as_ref().unwrap().mixer.model().strips[1].volume_db;
        assert!(
            (model_db - shown_db).abs() < 1e-3,
            "published MixerStrip volume_db ({model_db}) must match shown dB ({shown_db})"
        );

        // Let the 3.7 ms fader glide settle fully (~170 ms = 16 blocks of 512).
        for _ in 0..16 {
            audio_ref.process(512, &[]);
            audio_moved.process(512, &[]);
        }

        // Capture steady-state blocks on stereo output 0 and compute null residual.
        let mut sig_sq = 0.0_f64;
        let mut err_sq = 0.0_f64;
        for _ in 0..8 {
            audio_ref.process(512, &[]);
            audio_moved.process(512, &[]);
            let r_out = audio_ref.output(0, 512);
            let m_out = audio_moved.output(0, 512);
            for (&r, &m) in r_out.iter().zip(m_out.iter()) {
                for ch in 0..2 {
                    let expected = f64::from(r[ch]) * f64::from(linear);
                    let got = f64::from(m[ch]);
                    let diff = got - expected;
                    sig_sq += got * got;
                    err_sq += diff * diff;
                }
            }
        }
        assert!(sig_sq > 1.0, "expected audible steady-state signal");
        let null_db = if err_sq <= 1e-30 {
            -300.0
        } else {
            10.0 * (err_sq / sig_sq).log10()
        };
        assert!(
            null_db < -90.0,
            "bus fader move to {shown_db} dB must null below -90 dB, got {null_db:.2} dB"
        );
    }
}

fn reverb() -> ir::Effect {
    effect(ir::EffectKind::Reverb(ir::Reverb {
        seconds: 1.8,
        size: 0.7,
        network: None,
        damping: 0.4,
        diffusion: 0.7,
        predelay_ms: 10.0,
        high_cut_hz: 12_000.0,
        low_shelf_db: 0.0,
        stereo: 1.0,
        modulation_ms: 0.0,
        modulation_hz: 0.0,
    }))
}

/// Peak of IR bus `bus` over a few blocks after the faders settle.
fn settled_bus_peak(rack: &Rack, audio: &mut kontra_host::rack::RackAudio, bus: usize) -> f32 {
    for _ in 0..8 {
        audio.process(512, &[]);
    }
    let _ = rack.meters();
    for _ in 0..4 {
        audio.process(512, &[]);
    }
    let m = rack.meters();
    m.buses[0][bus][0].max(m.buses[0][bus][1])
}

/// A script-free instrument's insert slot takes the mixer's bypass, remove
/// and replace live: the engine path needs no script, so UVI and SFZ racks
/// get it too. Levels are read against the gain the slot applies.
#[test]
fn a_mixer_bypasses_removes_and_replaces_a_slot_with_no_script() {
    use kontra_protocol::mixer::{MixerRack, SlotEdit};
    let cut = 0.25_f32;
    let mut bus = ir::Bus::new("Lead");
    bus.inserts = vec![Some(effect(ir::EffectKind::Gain(cut)))];
    let half_gain = 0.5_f32;
    let half = effect(ir::EffectKind::Gain(half_gain));
    let ty = |effect: Option<ir::Effect>| ir::SlotType {
        id: 0,
        subtype: false,
        reads: 0,
        kind: 0,
        effect,
        laws: Vec::new().into(),
        model: None,
    };
    let mut inst = ir::Instrument {
        name: "NoScript".into(),
        buses: vec![ir::Bus::new("Main"), bus],
        groups: vec![sine_group("Lead", 1)],
        ..ir::Instrument::DEFAULT
    };
    inst.slot_shapes.types = vec![ty(None), ty(Some(half.clone()))];
    assert!(
        inst.scripts.is_empty(),
        "the proof needs a script-free part"
    );

    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(RATE, store, 512);
    rack.load_ir(0, inst, None).unwrap();
    let kinds = rack.parts()[0]
        .as_ref()
        .unwrap()
        .mixer
        .model()
        .kinds
        .clone();
    let gain_ty = kinds
        .iter()
        .find(|k| !k.empty)
        .expect("the gain type is offered")
        .ty;
    let rack_of = MixerRack::Bus(1);
    audio.process(512, &[note_on(60)]);
    let cut_peak = settled_bus_peak(&rack, &mut audio, 1);
    let open = cut_peak / cut;
    let near = |got: f32, want: f32| (got / want - 1.0).abs() < 0.02;

    rack.edit_slot(0, rack_of, 0, SlotEdit::Bypass(true), 0);
    assert!(
        near(settled_bus_peak(&rack, &mut audio, 1), open),
        "bypass opens the cut"
    );
    let shown = &rack.parts()[0].as_ref().unwrap().mixer.model().strips[1].inserts[0];
    assert!(shown.bypassed && !shown.empty);
    rack.edit_slot(0, rack_of, 0, SlotEdit::Bypass(false), 0);
    assert!(
        near(settled_bus_peak(&rack, &mut audio, 1), cut_peak),
        "un-bypass cuts again"
    );

    rack.swap_slot(0, rack_of, 0, Some(gain_ty));
    assert!(
        near(settled_bus_peak(&rack, &mut audio, 1), open * half_gain),
        "replace swaps in the chosen type's effect"
    );
    rack.swap_slot(0, rack_of, 0, None);
    assert!(
        near(settled_bus_peak(&rack, &mut audio, 1), open),
        "remove empties the slot"
    );
    let shown = &rack.parts()[0].as_ref().unwrap().mixer.model().strips[1].inserts[0];
    assert!(shown.empty, "the model shows the emptied slot");
}

/// Unit 4 proof: removing a reverb send nulls against a render of the same
/// instrument built without that reverb, for both send kinds the IR has (an
/// instrument send-levels slot feeding the send rack, and a bus send into an
/// aux bus whose insert is the reverb). Keeping the reverb does not null.
#[test]
fn removing_a_reverb_send_nulls_against_the_instrument_without_it() {
    use kontra_protocol::mixer::MixerRack;
    let mut levels = [0.0_f32; 8];
    levels[0] = 0.5;
    // Instrument send: Inserts slot 0 sends to send-rack slot 0.
    let instrument_send = move |with: bool| ir::Instrument {
        name: "InstSend".into(),
        buses: vec![ir::Bus::new("Main")],
        groups: vec![sine_group("Dry", 0)],
        inserts: vec![Some(effect(ir::EffectKind::Sends(levels)))],
        sends: vec![with.then(reverb)],
        ..ir::Instrument::DEFAULT
    };
    // Bus send: bus 1 sends to aux bus 2, whose insert is the reverb.
    let bus_send = |with: bool| {
        let mut dry = ir::Bus::new("Dry");
        dry.sends = vec![ir::BusSend {
            bus: 2,
            level: 0.5,
            post_fader: true,
        }];
        let mut aux = ir::Bus::new("Plate");
        aux.inserts = vec![with.then(reverb)];
        ir::Instrument {
            name: "BusSend".into(),
            buses: vec![ir::Bus::new("Main"), dry, aux],
            groups: vec![sine_group("Dry", 1)],
            ..ir::Instrument::DEFAULT
        }
    };
    type Make = dyn Fn(bool) -> ir::Instrument;
    let cases: [(&str, &Make, MixerRack); 2] = [
        ("instrument send", &instrument_send, MixerRack::Sends),
        ("bus send", &bus_send, MixerRack::Bus(2)),
    ];
    for (what, make, rack_of) in cases {
        let render = |inst: ir::Instrument, remove: bool| {
            let store = Store::new(StoreConfig::DEFAULT).unwrap();
            let (mut rack, mut audio) = Rack::new(RATE, store, 512);
            rack.load_ir(0, inst, None).unwrap();
            if remove {
                rack.swap_slot(0, rack_of, 0, None);
            }
            audio.process(512, &[note_on(69)]);
            let mut out = Vec::new();
            for _ in 0..24 {
                audio.process(512, &[]);
                out.extend_from_slice(audio.output(0, 512));
            }
            out
        };
        let without = render(make(false), false);
        let null_db = |got: &[[f32; 2]]| {
            let (mut sig, mut err) = (0.0_f64, 0.0_f64);
            for (g, w) in got.iter().zip(&without) {
                for ch in 0..2 {
                    sig += f64::from(w[ch]).powi(2);
                    err += (f64::from(g[ch]) - f64::from(w[ch])).powi(2);
                }
            }
            assert!(sig > 1.0, "{what}: the reference is audible");
            10.0 * (err.max(1e-30) / sig).log10()
        };
        let kept = null_db(&render(make(true), false));
        let removed = null_db(&render(make(true), true));
        assert!(
            kept > -20.0,
            "{what}: the reverb is audible when kept ({kept:.1} dB)"
        );
        assert!(removed < -90.0, "{what}: removal nulls ({removed:.1} dB)");
    }
}

/// Peak per plugin port after a held note settles; `route` sets IR bus 1's stem.
fn port_peaks(route: u8, main_rack: f32) -> Vec<f32> {
    let mut lead = ir::Bus::new("Lead");
    lead.output = route;
    let inst = ir::Instrument {
        name: "Stems".into(),
        buses: vec![ir::Bus::new("Main"), lead],
        groups: vec![sine_group("Lead", 1)],
        main: vec![Some(effect(ir::EffectKind::Gain(main_rack)))],
        ..ir::Instrument::DEFAULT
    };
    let store = Store::new(StoreConfig::DEFAULT).unwrap();
    let (mut rack, mut audio) = Rack::new(RATE, store, 512);
    rack.load_ir(0, inst, None).unwrap();
    audio.process(512, &[note_on(69)]);
    for _ in 0..8 {
        audio.process(512, &[]);
    }
    (0..=usize::from(route).max(2))
        .map(|port| {
            let out = audio.output(port, 512);
            out.iter().flatten().fold(0.0_f32, |m, s| m.max(s.abs()))
        })
        .collect()
}

/// Unit 5: a bus routed to stem n renders only on plugin port n, and skips
/// the instrument's main rack there, as Kontakt does for a bus routed to an
/// output; on the main stem the rack still applies.
#[test]
fn a_bus_routed_to_output_n_renders_only_on_port_n_past_the_instrument_racks() {
    let cut = 0.25_f32;
    let main = port_peaks(0, cut);
    let heard = main[0];
    assert!(heard > 0.01, "main stem plays: {main:?}");
    for stem in [1_u8, 2] {
        let peaks = port_peaks(stem, cut);
        for (port, &p) in peaks.iter().enumerate() {
            if port == usize::from(stem) {
                let ratio = p / heard;
                assert!(
                    (ratio - 1.0 / cut).abs() < 0.05 / cut,
                    "stem {stem} skips the main rack: {p} vs {heard} on main (ratio {ratio})"
                );
            } else {
                assert!(
                    p < 1e-6,
                    "stem {stem}: port {port} must stay silent, got {p} ({peaks:?})"
                );
            }
        }
    }
}
