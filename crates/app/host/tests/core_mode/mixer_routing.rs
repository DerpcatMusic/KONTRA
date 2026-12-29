//! Patch mixer model, bus rerouting, and multi-stem output routing tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod mixer_model {
    use std::path::Path;

    use kontra_host::rack::{Rack, Store, StoreConfig, ir};
    #[cfg(feature = "compat")]
    use kontra_protocol::BUSES;
    #[cfg(feature = "compat")]
    use kontra_protocol::mixer::SendTarget;
    use kontra_protocol::mixer::{MixerRack, StripKind};

    #[cfg(feature = "compat")]
    use super::support::sine_wav_bytes;
    use super::support::{RATE, null_db, rack_note_on as note_on};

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
                one_shot: false,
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

        let (mut rack, mut audio) = super::support::new_rack_with_block(512);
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
    #[cfg(feature = "compat")]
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
        let kick_fx: Vec<_> = kbus_strips[1].inserts.iter().filter(|i| !i.empty).collect();
        assert_eq!(kick_fx.len(), 1);
        assert_eq!(kick_fx[0].name, "EQ");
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

        // 3. Buses past the `BUSES` meter cap stay editable: only the meter is capped.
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
            assert!(
                strip.read_only_reason.is_none(),
                "bus {i} must be editable whatever the meter cap"
            );
            let metered = (i < BUSES).then_some(i as u8);
            assert_eq!(strip.meter_bus, metered);
        }
        // Every bus past the cap takes a mute and a fader edit.
        let last = u16::try_from(omodel.strips.len() - 1).unwrap();
        let past: Vec<u16> = (u16::try_from(BUSES).unwrap()..=last).collect();
        assert!(!past.is_empty(), "the patch must reach past the meter cap");
        for &b in &past {
            rack.set_bus_mute(2, b, true);
            rack.set_param(2, ir::Scope::Bus(b), ir::ParamAddr::Volume, 0.5);
        }
        let omodel = rack.parts()[2].as_ref().unwrap().mixer.model();
        for &b in &past {
            let strip = omodel.strips.iter().find(|s| s.bus == Some(b)).unwrap();
            assert!(strip.mute, "bus {b} past the meter cap must take a mute");
            assert!((strip.volume_db - 20.0 * 0.5_f32.log10()).abs() < 1e-3);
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

        let (mut rack, mut audio) = super::support::new_rack_with_block(512);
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
            ..ir::BusSend::DEFAULT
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
        let (mut rack, mut audio) = super::support::new_rack_with_block(512);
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
            let model_db =
                rack_moved.parts()[0].as_ref().unwrap().mixer.model().strips[1].volume_db;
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
    /// get it too. Levels are read against the gain the slot applies. Replace
    /// offers the neutral kinds, though the instrument names no effect types.
    #[test]
    fn a_mixer_bypasses_removes_and_replaces_a_slot_with_no_script() {
        use kontra_protocol::mixer::{MixerRack, SlotEdit};
        let cut = 0.25_f32;
        let mut bus = ir::Bus::new("Lead");
        bus.inserts = vec![Some(effect(ir::EffectKind::Gain(cut)))];
        let inst = ir::Instrument {
            name: "NoScript".into(),
            buses: vec![ir::Bus::new("Main"), bus],
            groups: vec![sine_group("Lead", 1)],
            ..ir::Instrument::DEFAULT
        };
        assert!(
            inst.scripts.is_empty() && inst.slot_shapes.types.is_empty(),
            "the proof needs a script-free part with no effect-type table"
        );

        let (mut rack, mut audio) = super::support::new_rack_with_block(512);
        rack.load_ir(0, inst, None).unwrap();
        let kinds = rack.parts()[0]
            .as_ref()
            .unwrap()
            .mixer
            .model()
            .kinds
            .clone();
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

        // A low-pass default: the sine it filters comes out at another level.
        let other = kinds
            .iter()
            .find(|k| k.name == "Filter")
            .expect("neutral kinds are offered");
        rack.swap_slot(0, rack_of, 0, Some(other.ty));
        let replaced = settled_bus_peak(&rack, &mut audio, 1);
        assert!(
            !near(replaced, cut_peak),
            "replace swaps in {} ({cut_peak} -> {replaced})",
            other.name
        );
        let shown = &rack.parts()[0].as_ref().unwrap().mixer.model().strips[1].inserts[0];
        assert_eq!(shown.name, other.name, "the model shows the replacement");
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
                ..ir::BusSend::DEFAULT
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
                let (mut rack, mut audio) = super::support::new_rack_with_block(512);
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
        let (mut rack, mut audio) = super::support::new_rack_with_block(512);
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

    /// A UVI program with two layers, a send and an aux with two inserts, written
    /// to `dir`: every kind of mixer edit has something to act on.
    #[cfg(feature = "compat")]
    fn aux_program(dir: &Path) -> std::path::PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let uvip = dir.join("Persist.uvip");
        std::fs::create_dir_all(dir.join("Samples")).unwrap();
        std::fs::write(
            dir.join("Samples/tone.wav"),
            sine_wav_bytes(RATE, 440.0, 0.5, RATE as usize, &[]),
        )
        .unwrap();
        let xml = r#"<Program Name="Persist" Gain="1">
      <Layers>
        <Layer Name="Close" Gain="1" Pan="-0.25">
          <BusRouters>
            <BusRouter Bypass="0" Gain="0.5" Destination="../../Aux0" PreFader="0"/>
          </BusRouters>
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="69"/></Oscillators>
            </Keygroup>
          </Keygroups>
        </Layer>
        <Layer Name="Room" Gain="0.5" Pan="0.25">
          <Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer SamplePath="Samples/tone.wav" BaseNote="69"/></Oscillators>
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
        uvip
    }

    /// Output 0 over `blocks` blocks after a note starts, the control side
    /// ticking between blocks as a host's would.
    fn render_note(
        rack: &mut Rack,
        audio: &mut kontra_host::rack::RackAudio,
        blocks: usize,
    ) -> Vec<[f32; 2]> {
        rack.tick();
        audio.process(512, &[note_on(69)]);
        let mut out = Vec::new();
        for _ in 0..blocks {
            rack.tick();
            audio.process(512, &[]);
            out.extend_from_slice(audio.output(0, 512));
        }
        out
    }

    /// Gap 1: every mixer edit (bus fader, pan, send level, solo, insert bypass,
    /// slot removal) is saved with the part, in the project state and in a user
    /// preset, and a reload plays and shows the same: the render nulls against
    /// the edited part and the `MixerModel` is equal. The edits are audible (the
    /// unedited part does not null), so the proof is not vacuous.
    #[cfg(feature = "compat")]
    #[test]
    fn mixer_edits_save_with_the_part_and_reload_to_the_same_render_and_model() {
        use kontra_host::presets::Overwrite;
        use kontra_protocol::mixer::SlotEdit;
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_mixer_persist");
        let _ = std::fs::remove_dir_all(&dir);
        let uvip = aux_program(&dir);
        let fresh = || {
            let (rack, mut audio) = super::support::new_rack_with_block(512);
            audio.set_render_mode(kontra_host::rack::RenderMode::Offline);
            (rack, audio)
        };

        let (mut plain, mut plain_audio) = fresh();
        plain.load(0, &uvip).unwrap();
        let unedited = render_note(&mut plain, &mut plain_audio, 24);

        let (mut rack, mut audio) = fresh();
        rack.load(0, &uvip).unwrap();
        let model = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
        let strip_of = |kind: StripKind| {
            model
                .strips
                .iter()
                .find(|s| s.kind == kind)
                .unwrap_or_else(|| panic!("a {kind:?} strip"))
                .clone()
        };
        let aux = strip_of(StripKind::Aux);
        let aux_rack = aux.rack.expect("the aux strip names its rack");
        let sender = (model.strips.iter())
            .find(|s| {
                s.sends
                    .iter()
                    .any(|t| matches!(t.target, SendTarget::BusSend { .. }))
            })
            .expect("a strip with a bus send")
            .clone();
        let SendTarget::BusSend { send, .. } = sender.sends[0].target else {
            panic!("the first send is a bus send: {sender:?}")
        };
        let sender_bus = sender.bus.unwrap();
        let other_bus = (model.strips.iter())
            .filter_map(|s| s.bus)
            .find(|&b| b != 0 && b != sender_bus && Some(b) != aux.bus)
            .expect("a second layer bus");
        assert!(aux.inserts.len() >= 2, "the aux has two inserts: {aux:?}");

        rack.set_param(0, ir::Scope::Bus(sender_bus), ir::ParamAddr::Volume, 0.5);
        rack.set_param(0, ir::Scope::Bus(other_bus), ir::ParamAddr::Pan, -0.5);
        rack.set_param(
            0,
            ir::Scope::Bus(sender_bus),
            ir::ParamAddr::BusSend { send },
            0.25,
        );
        rack.set_bus_solo(0, sender_bus, true);
        rack.set_bus_solo(0, other_bus, true);
        rack.edit_slot(0, aux_rack, aux.inserts[1].slot, SlotEdit::Bypass(false), 0);
        rack.swap_slot(0, aux_rack, aux.inserts[0].slot, None);
        let edited_model = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
        // Faders glide: let them settle before the note.
        for _ in 0..16 {
            rack.tick();
            audio.process(512, &[]);
        }
        let edited = render_note(&mut rack, &mut audio, 24);
        let changed = null_db(&unedited, &edited);
        assert!(
            changed > -20.0,
            "the edits are audible ({changed:.1} dB against the unedited part)"
        );

        // Project state: save, write, read, restore into a new rack.
        let json = rack.save().write();
        let saved = kontra_host::state::Saved::read(&json);
        assert!(
            !saved.parts[0].mixer.is_empty(),
            "the state saves the mixer edits: {json}"
        );
        let (mut restored, mut restored_audio) = fresh();
        assert!(restored.restore(&saved).is_empty());
        let shown = restored.parts()[0].as_ref().unwrap().mixer.model().clone();
        assert_eq!(
            shown, edited_model,
            "the restored part shows the same mixer"
        );
        let again = render_note(&mut restored, &mut restored_audio, 24);
        let state_null = null_db(&again, &edited);
        assert!(
            state_null < -90.0,
            "the restored part renders as edited ({state_null:.1} dB)"
        );

        // User preset: save, then load into a new rack.
        let presets = dir.join("presets");
        let path = rack
            .save_preset(0, &presets, "Persist", "Edited", Overwrite::Create)
            .unwrap();
        let (mut from_preset, mut preset_audio) = fresh();
        from_preset.load(0, &path).unwrap();
        let shown = from_preset.parts()[0]
            .as_ref()
            .unwrap()
            .mixer
            .model()
            .clone();
        assert_eq!(shown, edited_model, "the preset shows the same mixer");
        let again = render_note(&mut from_preset, &mut preset_audio, 24);
        let preset_null = null_db(&again, &edited);
        assert!(
            preset_null < -90.0,
            "the preset renders as edited ({preset_null:.1} dB)"
        );
    }

    /// Every effect unit `plan` runs, by rack: each bus's inserts, each group
    /// chain's, and the instrument's insert, send and main racks.
    fn plan_units(plan: &kontra_host::rack::Plan) -> Vec<(MixerRack, u8)> {
        let occupied = |rack: MixerRack, slots: &[Option<ir::Effect>]| {
            slots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.is_some())
                .map(move |(i, _)| (rack, u8::try_from(i).unwrap()))
                .collect::<Vec<_>>()
        };
        let mut out = Vec::new();
        for (b, bus) in plan.buses.iter().enumerate() {
            out.extend(occupied(
                MixerRack::Bus(u16::try_from(b).unwrap()),
                &bus.inserts,
            ));
        }
        for (g, group) in plan.groups.iter().enumerate() {
            out.extend(occupied(
                MixerRack::Group(u32::try_from(g).unwrap()),
                &group.inserts,
            ));
        }
        out.extend(occupied(MixerRack::Inserts, &plan.inserts));
        out.extend(occupied(MixerRack::Sends, &plan.sends));
        out.extend(occupied(MixerRack::Main, &plan.main));
        out.sort_by_key(|u| format!("{u:?}"));
        out
    }

    /// Every occupied unit the mixer lists, by the rack its edits address.
    fn listed_units(model: &kontra_protocol::mixer::MixerModel) -> Vec<(MixerRack, u8)> {
        let mut out: Vec<(MixerRack, u8)> = model
            .strips
            .iter()
            .flat_map(|s| {
                s.inserts.iter().filter(|i| !i.empty).map(move |i| {
                    (
                        i.rack.or(s.rack).expect("every unit names its rack"),
                        i.slot,
                    )
                })
            })
            .collect();
        out.sort_by_key(|u| format!("{u:?}"));
        out
    }

    /// An SFZ program of a sine through a group low-pass, written to `dir`.
    fn sfz_with_filter(dir: &Path) -> std::path::PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let sfz = dir.join("Filtered.sfz");
        std::fs::write(
        &sfz,
        "<group> cutoff=300 fil_type=lpf_2p\n<region> sample=*sine lokey=0 hikey=127 pitch_keycenter=69\n",
    )
    .unwrap();
        sfz
    }

    /// A Kontakt-shaped instrument: a group on bus 0 and one on bus 1 with its
    /// own chain, bus 0's rack, a bus insert, and instrument insert and main
    /// racks, each an audible gain.
    fn every_rack(cuts: [f32; 5]) -> ir::Instrument {
        let gain = |g: f32| Some(effect(ir::EffectKind::Gain(g)));
        let mut main_bus = ir::Bus::new("Main");
        main_bus.inserts = vec![gain(cuts[0])];
        let mut lead = ir::Bus::new("Lead");
        lead.inserts = vec![gain(cuts[1])];
        let mut group = sine_group("Lead", 1);
        group.inserts = vec![gain(cuts[2])];
        ir::Instrument {
            name: "EveryRack".into(),
            buses: vec![main_bus, lead],
            groups: vec![sine_group("Body", 0), group],
            inserts: vec![gain(cuts[3])],
            main: vec![gain(cuts[4])],
            ..ir::Instrument::DEFAULT
        }
    }

    /// `inst` with the unit at slot `slot` of `rack` taken out.
    fn without(mut inst: ir::Instrument, rack: MixerRack, slot: u8) -> ir::Instrument {
        let slots = match rack {
            MixerRack::Bus(b) => &mut inst.buses[usize::from(b)].inserts,
            MixerRack::Group(g) => &mut inst.groups[g as usize].inserts,
            MixerRack::Inserts => &mut inst.inserts,
            MixerRack::Sends => &mut inst.sends,
            MixerRack::Main => &mut inst.main,
        };
        slots[usize::from(slot)] = None;
        inst
    }

    /// Gap 2 (all processing listed): for a UVI program (layers, a send, an aux
    /// with inserts), an SFZ program (a group filter) and a Kontakt-shaped
    /// instrument (bus 0's rack, a bus insert, a group chain, instrument racks),
    /// the mixer lists every effect unit the part's plan runs exactly once, each
    /// under the rack its edits address. Counted from the plan, not pinned.
    #[cfg(feature = "compat")]
    #[test]
    fn every_effect_unit_of_a_part_is_listed_once_with_its_rack() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_mixer_every_unit");
        let _ = std::fs::remove_dir_all(&dir);
        let uvip = aux_program(&dir);
        let sfz = sfz_with_filter(&dir);
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut rack, _audio) = Rack::new(RATE, store, 512);
        rack.load(0, &uvip).unwrap();
        rack.load(1, &sfz).unwrap();
        rack.load_ir(2, every_rack([0.5; 5]), None).unwrap();
        for part in 0..3 {
            let p = rack.parts()[part].as_ref().unwrap();
            let want = plan_units(p.plan.as_ref().unwrap());
            assert!(!want.is_empty(), "part {part} runs effects");
            let got = listed_units(p.mixer.model());
            assert_eq!(got, want, "part {part}: the mixer lists every unit once");
        }
        let sfz_part = rack.parts()[1].as_ref().unwrap();
        assert!(
            listed_units(sfz_part.mixer.model())
                .iter()
                .any(|(r, _)| matches!(r, MixerRack::Group(_))),
            "the SFZ group filter is listed on the bus it feeds"
        );
    }

    /// Gap 2 (every unit editable): bypassing each unit of every rack kind —
    /// bus 0's own rack (no KSP address), a bus insert, a group chain, the
    /// instrument insert and main racks — nulls against the instrument built
    /// without that unit, and differs from the unedited render; the model shows
    /// it bypassed. An SFZ group filter bypassed lets its sine through.
    #[test]
    fn every_listed_unit_takes_bypass_and_nulls_against_its_removal() {
        use kontra_protocol::mixer::SlotEdit;
        let cuts = [0.5_f32, 0.6, 0.7, 0.8, 0.9];
        let fresh = |inst: ir::Instrument| {
            let (mut rack, mut audio) = super::support::new_rack_with_block(512);
            audio.set_render_mode(kontra_host::rack::RenderMode::Offline);
            rack.load_ir(0, inst, None).unwrap();
            (rack, audio)
        };
        let peak = |x: &[[f32; 2]]| {
            x[x.len() / 2..]
                .iter()
                .flatten()
                .fold(0.0_f32, |m, s| m.max(s.abs()))
        };
        let (mut base, mut base_audio) = fresh(every_rack(cuts));
        let unedited = render_note(&mut base, &mut base_audio, 16);
        let units = listed_units(base.parts()[0].as_ref().unwrap().mixer.model());
        assert_eq!(
            units,
            plan_units(base.parts()[0].as_ref().unwrap().plan.as_ref().unwrap())
        );
        for (at, slot) in units {
            let (mut plain, mut plain_audio) = fresh(without(every_rack(cuts), at, slot));
            let want = render_note(&mut plain, &mut plain_audio, 16);
            let (mut rack, mut audio) = fresh(every_rack(cuts));
            rack.edit_slot(0, at, slot, SlotEdit::Bypass(true), 0);
            let got = render_note(&mut rack, &mut audio, 16);
            let null = null_db(&got, &want);
            let moved = null_db(&unedited, &want);
            assert!(
                null < -90.0 && moved > -40.0,
                "bypassing {at:?} slot {slot} plays as without it ({null:.1} dB; unedited {moved:.1} dB)"
            );
            let shown = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
            let bypassed = shown
                .strips
                .iter()
                .flat_map(|s| s.inserts.iter().map(move |i| (i.rack.or(s.rack), i)))
                .any(|(r, i)| r == Some(at) && i.slot == slot && i.bypassed);
            assert!(bypassed, "{at:?} slot {slot} shows bypassed");
        }

        // SFZ: the group's low-pass, bypassed, passes its sine.
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_mixer_sfz_bypass");
        let _ = std::fs::remove_dir_all(&dir);
        let sfz = sfz_with_filter(&dir);
        let load = || {
            let (mut rack, mut audio) = super::support::new_rack_with_block(512);
            audio.set_render_mode(kontra_host::rack::RenderMode::Offline);
            rack.load(0, &sfz).unwrap();
            (rack, audio)
        };
        let (mut rack, mut audio) = load();
        let filtered = peak(&render_note(&mut rack, &mut audio, 16));
        let (mut rack, mut audio) = load();
        let (at, slot) = listed_units(rack.parts()[0].as_ref().unwrap().mixer.model())[0];
        rack.edit_slot(0, at, slot, SlotEdit::Bypass(true), 0);
        let open = peak(&render_note(&mut rack, &mut audio, 16));
        assert!(
            open > filtered * 1.5,
            "bypassing the SFZ filter ({at:?}) opens it: {filtered} -> {open}"
        );
    }

    /// Gap 3: every patch offers the same neutral kinds, one per IR effect kind
    /// the engine builds, whatever its format names. Swapping any listed unit
    /// of a UVI program, an SFZ program and a Kontakt-shaped instrument for each
    /// of a few kinds changes the render, the model shows the new kind, and a
    /// swapped part saves and restores to the same model and render.
    #[cfg(feature = "compat")]
    #[test]
    fn any_patch_replaces_any_unit_with_a_neutral_kind_and_keeps_it_on_reload() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_mixer_neutral_kinds");
        let _ = std::fs::remove_dir_all(&dir);
        let uvip = aux_program(&dir);
        let sfz = sfz_with_filter(&dir);
        let fresh = || {
            let (rack, mut audio) = super::support::new_rack_with_block(512);
            audio.set_render_mode(kontra_host::rack::RenderMode::Offline);
            (rack, audio)
        };
        type Load<'a> = dyn Fn(&mut Rack) + 'a;
        let patches: [(&str, Box<Load<'_>>); 3] = [
            ("uvi", Box::new(|r: &mut Rack| r.load(0, &uvip).unwrap())),
            ("sfz", Box::new(|r: &mut Rack| r.load(0, &sfz).unwrap())),
            (
                "kontakt-shaped",
                Box::new(|r: &mut Rack| r.load_ir(0, every_rack([0.5; 5]), None).unwrap()),
            ),
        ];
        let mut offered = None;
        for (what, load) in &patches {
            let (mut base, mut base_audio) = fresh();
            load(&mut base);
            let model = base.parts()[0].as_ref().unwrap().mixer.model().clone();
            let names: Vec<String> = model.kinds.iter().map(|k| k.name.clone()).collect();
            assert!(
                names.len() > 10,
                "{what}: the neutral kinds are offered: {names:?}"
            );
            match &offered {
                None => offered = Some(names.clone()),
                Some(o) => assert_eq!(o, &names, "{what}: every patch offers the same kinds"),
            }
            let unedited = render_note(&mut base, &mut base_audio, 16);
            // A tone-shaping kind, a level kind and a time kind.
            let picks: Vec<_> = ["Filter", "Lo-Fi", "Reverb"]
                .iter()
                .map(|n| {
                    model
                        .kinds
                        .iter()
                        .find(|k| k.name == *n)
                        .unwrap_or_else(|| panic!("{n} is offered: {names:?}"))
                        .clone()
                })
                .collect();
            for (at, slot) in listed_units(&model) {
                for kind in &picks {
                    let (mut rack, mut audio) = fresh();
                    load(&mut rack);
                    let before = listed_units(rack.parts()[0].as_ref().unwrap().mixer.model());
                    rack.swap_slot(0, at, slot, Some(kind.ty));
                    let got = render_note(&mut rack, &mut audio, 16);
                    let moved = null_db(&got, &unedited);
                    // The unit it replaces may already be that kind.
                    let shown = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
                    assert_eq!(
                        listed_units(&shown),
                        before,
                        "{what}: the unit stays listed"
                    );
                    let row = (shown.strips.iter())
                        .flat_map(|s| s.inserts.iter().map(move |i| (i.rack.or(s.rack), i)))
                        .find(|(r, i)| *r == Some(at) && i.slot == slot)
                        .unwrap()
                        .1;
                    assert_eq!(row.name, kind.name, "{what}: {at:?} shows {}", kind.name);
                    assert!(
                        moved > -60.0,
                        "{what}: {at:?} slot {slot} as {} changes the render ({moved:.1} dB)",
                        kind.name
                    );
                }
            }
        }

        // A swap is saved: the restored part shows and plays it.
        let (mut rack, mut audio) = fresh();
        rack.load(0, &uvip).unwrap();
        let model = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
        let (at, slot) = listed_units(&model)[0];
        let reverb = model.kinds.iter().find(|k| k.name == "Reverb").unwrap().ty;
        rack.swap_slot(0, at, slot, Some(reverb));
        let edited_model = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
        let edited = render_note(&mut rack, &mut audio, 24);
        let saved = kontra_host::state::Saved::read(&rack.save().write());
        let (mut restored, mut restored_audio) = fresh();
        assert!(restored.restore(&saved).is_empty());
        let shown = restored.parts()[0].as_ref().unwrap().mixer.model().clone();
        assert_eq!(shown, edited_model, "the restored part shows the swap");
        let again = render_note(&mut restored, &mut restored_audio, 24);
        let null = null_db(&again, &edited);
        assert!(
            null < -90.0,
            "the restored swap renders the same ({null:.1} dB)"
        );
    }

    /// Gap 3: each offered kind is one the engine builds: swapped into a bus
    /// slot of a sine, it changes the render (none is a silent placeholder).
    #[test]
    fn every_offered_kind_builds_and_changes_the_render() {
        // Panned hard left, so a unit that only moves or swaps the channels
        // changes the render too.
        let make = || {
            let mut lead = ir::Bus::new("Lead");
            lead.inserts = vec![None];
            let mut group = sine_group("Lead", 1);
            group.zones[0].pan = -1.0;
            ir::Instrument {
                name: "Kinds".into(),
                buses: vec![ir::Bus::new("Main"), lead],
                groups: vec![group],
                ..ir::Instrument::DEFAULT
            }
        };
        // A running transport, so a tempo-synced unit has beats to cut.
        let play = |rack: &mut Rack, audio: &mut kontra_host::rack::RackAudio| {
            audio.set_tempo(120.0);
            rack.tick();
            audio.set_transport(true, 0.0, (4, 4));
            audio.process(512, &[note_on(69)]);
            let quarter = 512.0 * 2.0 / f64::from(RATE);
            let mut out = Vec::new();
            for block in 1..=96_u32 {
                rack.tick();
                audio.set_transport(true, f64::from(block) * quarter, (4, 4));
                audio.process(512, &[]);
                out.extend_from_slice(audio.output(0, 512));
            }
            out
        };
        let fresh = || {
            let (mut rack, mut audio) = super::support::new_rack_with_block(512);
            audio.set_render_mode(kontra_host::rack::RenderMode::Offline);
            rack.load_ir(0, make(), None).unwrap();
            (rack, audio)
        };
        let (mut plain, mut plain_audio) = fresh();
        let dry = play(&mut plain, &mut plain_audio);
        let kinds = plain.parts()[0]
            .as_ref()
            .unwrap()
            .mixer
            .model()
            .kinds
            .clone();
        let mut silent = Vec::new();
        let mut idle = Vec::new();
        for kind in &kinds {
            let unit = &kontra_host::kinds::named(&kind.name)
                .expect("offered kinds are named")
                .effect;
            if engaged_off(&unit.kind) {
                idle.push(kind.name.clone());
            }
            let (mut rack, mut audio) = fresh();
            rack.swap_slot(0, MixerRack::Bus(1), 0, Some(kind.ty));
            let model = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
            let lead = model
                .strips
                .iter()
                .find(|s| s.rack == Some(MixerRack::Bus(1)))
                .unwrap();
            let shown = lead
                .inserts
                .iter()
                .find(|i| i.rack.is_none() && i.slot == 0);
            assert_eq!(
                shown.map(|i| i.name.as_str()),
                Some(kind.name.as_str()),
                "the slot shows its new kind"
            );
            let wet = play(&mut rack, &mut audio);
            if null_db(&wet, &dry) < -60.0 {
                silent.push(kind.name.clone());
            }
        }
        // A kind may start at rest only where its own settings say so (a masher
        // not mashing, an EQ at 0 dB), and then it must start at rest.
        assert_eq!(
            silent,
            idle,
            "kinds that leave the render alone, of {}",
            kinds.len()
        );
        assert!(
            silent.len() < kinds.len() / 4,
            "most kinds sound at once: {silent:?}"
        );
    }

    /// Whether `kind`'s settings leave audio as it is: a switch not engaged,
    /// zero gain, a wet of 0 or the unity width.
    fn engaged_off(kind: &ir::EffectKind) -> bool {
        match kind {
            ir::EffectKind::BeatMasher(m) => !m.mash,
            ir::EffectKind::BeatSlicer(s) => !s.slice,
            ir::EffectKind::Cascade(c) => c.stages.iter().all(|s| s.wet == 0.0),
            ir::EffectKind::Eq(bands) => bands.iter().all(|b| b.gain_db == 0.0),
            ir::EffectKind::Stereo { width, pan } => *width == 0.5 && *pan == 0.0,
            _ => false,
        }
    }

    /// A strip whose rack a translator sized exactly to its effects (no empty
    /// slot) still offers one past its end; filling it grows the live rack (the
    /// render changes), shows the new effect with room for one more, and saves
    /// the edit. Strips stop offering room at `MAX_INSERTS`.
    #[test]
    fn a_full_rack_offers_a_slot_past_its_end_until_the_insert_cap() {
        use kontra_host::mixer::MAX_INSERTS;
        let cut = 0.25_f32;
        let mut bus = ir::Bus::new("Lead");
        bus.inserts = vec![Some(effect(ir::EffectKind::Gain(cut)))];
        let full = bus.inserts.len();
        let inst = ir::Instrument {
            name: "Full".into(),
            buses: vec![ir::Bus::new("Main"), bus],
            groups: vec![sine_group("Lead", 1)],
            ..ir::Instrument::DEFAULT
        };
        let (mut rack, mut audio) = super::support::new_rack_with_block(512);
        rack.load_ir(0, inst, None).unwrap();
        let rack_of = MixerRack::Bus(1);
        let lead = |rack: &Rack| {
            let model = rack.parts()[0].as_ref().unwrap().mixer.model().clone();
            model
                .strips
                .into_iter()
                .find(|s| s.rack == Some(rack_of))
                .unwrap()
        };
        let room = |rack: &Rack| {
            let strip = lead(rack);
            let empty: Vec<u8> = (strip.inserts.iter())
                .filter(|i| i.empty && i.rack.is_none())
                .map(|i| i.slot)
                .collect();
            empty
        };
        assert_eq!(
            room(&rack),
            [u8::try_from(full).unwrap()],
            "one slot past the end"
        );
        let kinds = rack.parts()[0]
            .as_ref()
            .unwrap()
            .mixer
            .model()
            .kinds
            .clone();
        let filter = kinds.iter().find(|k| k.name == "Filter").unwrap();

        audio.process(512, &[note_on(60)]);
        let before = settled_bus_peak(&rack, &mut audio, 1);
        let slot = room(&rack)[0];
        rack.swap_slot(0, rack_of, slot, Some(filter.ty));
        let after = settled_bus_peak(&rack, &mut audio, 1);
        assert!(
            (after / before - 1.0).abs() > 0.02,
            "the added {} sounds ({before} -> {after})",
            filter.name
        );
        let p = rack.parts()[0].as_ref().unwrap();
        let plan_len = p.plan.as_ref().unwrap().buses[1].inserts.len();
        assert_eq!(plan_len, full + 1, "the rack grew by the added slot");
        let strip = lead(&rack);
        let added = strip.inserts.iter().find(|i| i.slot == slot).unwrap();
        assert_eq!(added.name, filter.name);
        let first = strip.inserts.iter().find(|i| i.slot == 0).unwrap();
        assert!(!first.empty, "the translator's effect stays");
        assert_eq!(room(&rack), [slot + 1], "room for one more");
        let edits = rack.parts()[0].as_ref().unwrap().mixer.edits().to_vec();
        assert!(
            edits.iter().any(|e| e.slot().map(|s| s.1) == Some(slot)),
            "the added effect saves with the part: {edits:?}"
        );

        // Fill to the cap: then no slot is offered.
        while let Some(&next) = room(&rack).first() {
            rack.swap_slot(0, rack_of, next, Some(filter.ty));
        }
        let p = rack.parts()[0].as_ref().unwrap();
        assert_eq!(p.plan.as_ref().unwrap().buses[1].inserts.len(), MAX_INSERTS);
        let shown = lead(&rack)
            .inserts
            .iter()
            .filter(|i| i.rack.is_none())
            .count();
        assert_eq!(shown, MAX_INSERTS);
    }

    /// One player edit of a rack, for tests that try each.
    type Edit = dyn Fn(&mut Rack);

    /// Every mixer edit the player makes marks the part changed, as a script
    /// control does, so its preset shows as edited and a project saves it so.
    #[test]
    fn every_mixer_edit_marks_the_part_changed() {
        use kontra_protocol::mixer::SlotEdit;
        let make = || {
            let mut bus = ir::Bus::new("Lead");
            bus.inserts = vec![Some(effect(ir::EffectKind::Gain(0.5)))];
            ir::Instrument {
                name: "Edits".into(),
                buses: vec![ir::Bus::new("Main"), bus],
                groups: vec![sine_group("Lead", 1)],
                ..ir::Instrument::DEFAULT
            }
        };
        let rack_of = MixerRack::Bus(1);
        let edits: Vec<(&str, Box<Edit>)> = vec![
            (
                "volume",
                Box::new(|r| r.set_param(0, ir::Scope::Bus(1), ir::ParamAddr::Volume, 0.5)),
            ),
            (
                "pan",
                Box::new(|r| r.set_param(0, ir::Scope::Bus(1), ir::ParamAddr::Pan, -0.5)),
            ),
            ("mute", Box::new(|r| r.set_bus_mute(0, 1, true))),
            ("solo", Box::new(|r| r.set_bus_solo(0, 1, true))),
            (
                "bypass",
                Box::new(move |r| r.edit_slot(0, rack_of, 0, SlotEdit::Bypass(true), 0)),
            ),
            (
                "remove",
                Box::new(move |r| r.swap_slot(0, rack_of, 0, None)),
            ),
            ("route", Box::new(|r| r.route_bus(0, 1, 1))),
        ];
        for (what, edit) in &edits {
            let store = Store::new(StoreConfig::DEFAULT).unwrap();
            let (mut rack, _audio) = Rack::new(RATE, store, 512);
            rack.load_ir(0, make(), None).unwrap();
            assert!(!rack.parts()[0].as_ref().unwrap().modified, "a fresh load");
            edit(&mut rack);
            let p = rack.parts()[0].as_ref().unwrap();
            assert!(!p.mixer.edits().is_empty(), "{what} is a mixer edit");
            assert!(p.modified, "{what} marks the part changed");
        }
    }
}

mod bus_route {
    use kontra_host::rack::{Rack, RackAudio, ir};

    use super::support::{RATE, rack_note_on as note_on};

    const BLOCK: usize = 512;
    const TO: u8 = 2;

    /// A sine on bus 1 ("Lead"), which plays on the main stem.
    fn instrument() -> ir::Instrument {
        let zone = ir::Zone {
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
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        };
        ir::Instrument {
            name: "Route".into(),
            buses: vec![ir::Bus::new("Main"), ir::Bus::new("Lead")],
            groups: vec![ir::Group {
                name: "Lead".into(),
                bus: 1,
                generator: Some(ir::Generator::Oscillator {
                    wave: ir::Wave::Sine,
                    tune_semitones: 0.0,
                    phase: 0.0,
                }),
                envelope: ir::Envelope::GATE,
                zones: vec![zone],
                ..ir::Group::DEFAULT
            }],
            ..ir::Instrument::DEFAULT
        }
    }

    /// Left channel of ports 0 and [`TO`] over one block.
    fn block(audio: &RackAudio) -> [Vec<f32>; 2] {
        [0, usize::from(TO)].map(|port| audio.output(port, BLOCK).iter().map(|s| s[0]).collect())
    }

    /// Each 5 ms window's energy of the second difference: a step or a kink in
    /// the wave shows as a burst of it, a sine or a smooth fade does not.
    fn bursts(wave: &[f32]) -> Vec<f32> {
        let n = (RATE as usize) / 200;
        wave.windows(3)
            .map(|w| (w[2] - 2.0 * w[1] + w[0]).powi(2))
            .collect::<Vec<_>>()
            .chunks_exact(n)
            .map(|c| c.iter().sum())
            .collect()
    }

    /// What `audio` played on ports 0 and [`TO`] (left channel) over `blocks`
    /// blocks, the route sent from the control thread before block `at`.
    fn play_and_route(at: usize, blocks: usize) -> ([Vec<f32>; 2], Rack) {
        let (mut rack, mut audio) = super::support::new_rack_with_block(BLOCK);
        rack.load_ir(0, instrument(), None).unwrap();
        rack.tick();
        audio.process(BLOCK, &[note_on(69)]);
        let mut heard: [Vec<f32>; 2] = [Vec::new(), Vec::new()];
        for n in 0..blocks {
            rack.tick();
            if n == at {
                rack.route_bus(0, 1, TO);
            }
            audio.process(BLOCK, &[]);
            for (h, b) in heard.iter_mut().zip(block(&audio)) {
                h.extend(b);
            }
        }
        (heard, rack)
    }

    fn peak(wave: &[f32]) -> f32 {
        wave.iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    /// The most of a click the audit lets through: a 5 ms window of the second
    /// difference this far (dB) above the steady tone's, as the playtest's
    /// sweep audit counts one (`plugin/src/playtest.rs` `CLICK_DB`).
    const CLICK_DB: f32 = 10.0;

    #[test]
    fn a_bus_rerouted_while_playing_moves_to_the_new_port_without_a_click() {
        let (at, blocks) = (24, 72);
        let (heard, rack) = play_and_route(at, blocks);
        let [main, stem] = &heard;
        let before = ..at * BLOCK;
        let after = (blocks - 16) * BLOCK..;
        let level = peak(&main[before]);
        assert!(
            level > 0.05,
            "the bus plays on the main port first: {level}"
        );
        assert!(
            peak(&stem[before]) < 1e-6,
            "port {TO} is silent before the route"
        );
        assert!(
            peak(&main[after.clone()]) < 1e-6,
            "the main port is silent after"
        );
        let moved = peak(&stem[after.clone()]);
        assert!(
            (moved / level - 1.0).abs() < 0.01,
            "the bus plays on port {TO} at its level: {moved} vs {level}"
        );

        // Neither port has a window whose wave bends harder than the steady
        // tone's by the audit's margin.
        let steady = bursts(&main[at * BLOCK / 2..at * BLOCK])
            .into_iter()
            .fold(0.0_f32, f32::max);
        for (port, wave) in [(0, main), (TO, stem)] {
            let worst = bursts(&wave[..]).into_iter().fold(0.0_f32, f32::max);
            let db = 10.0 * (worst / steady).log10();
            assert!(
                db < CLICK_DB,
                "port {port} clicks: +{db:.1} dB over the steady tone"
            );
            let jump = wave
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(
                jump < kontra_protocol::CLICK_THRESHOLD,
                "port {port} jumps {jump} in one sample"
            );
        }

        // The strip shows the route and the part keeps it.
        let part = rack.parts()[0].as_ref().unwrap();
        let lead = part
            .mixer
            .model()
            .strips
            .iter()
            .find(|s| s.bus == Some(1))
            .unwrap();
        assert_eq!(lead.output, TO);
        let edit = kontra_host::state::MixerEdit::Output { bus: 1, output: TO };
        assert!(part.mixer.edits().contains(&edit));

        // Saved edits round-trip through JSON and re-apply to a fresh plan.
        let json = serde_json::to_string(part.mixer.edits()).unwrap();
        let back: Vec<kontra_host::state::MixerEdit> = serde_json::from_str(&json).unwrap();
        assert!(back.contains(&edit));
        let mut plan = part.plan.as_deref().unwrap().clone();
        plan.buses[1].output = 0;
        kontra_host::mixer::put(&mut plan, &back);
        assert_eq!(plan.buses[1].output, TO);
    }
}

mod multistem_rack {
    use std::path::Path;

    use kontra_host::rack::{Mix, ir};

    use super::support::rack_note_on as note_on;

    #[test]
    fn rack_routes_multi_stem_audio_graph_to_host_outputs_and_honors_set_param() {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("kontra_rack_multistem");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("MultiStem.kontra");
        let toml = r#"
version = 1
name = "MultiStem"
voices = 8

[[graph.effects]]
kind = "gain"
gain = 0.5

[[graph.effects]]
kind = "gain"
gain = 0.5

[[graph.nodes]]
kind = "group_input"
group = 0

[[graph.nodes]]
kind = "split"
pre_amp = [0]
post_amp = [1]
amp_gain = 0.5
amp_pan = 0.0

[[graph.nodes]]
kind = "output"
bus_index = 0

[[graph.nodes]]
kind = "output"
bus_index = 1

[[graph.edges]]
from = 0
to = 1
gain = 1.0
post_fader = true

[[graph.edges]]
from = 1
to = 2
gain = 1.0
post_fader = true

[[graph.edges]]
from = 1
to = 3
gain = 1.0
post_fader = false

[[groups]]
name = "Lead"

[groups.generator]
kind = "oscillator"
wave = "sine"

[groups.envelope]
attack = 0.0
sustain = 1.0
release = 0.05

[[groups.zones]]
keys = [0, 127]
velocities = [1, 127]
"#;
        std::fs::write(&path, toml).unwrap();

        let (mut rack, mut audio) = super::support::new_rack_with_block(512);
        let part = 0;
        rack.load(part, &path).unwrap();

        audio.process(512, &[note_on(69)]);
        for _ in 0..8 {
            audio.process(512, &[]);
        }

        let main_peak = audio
            .output(0, 512)
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0_f32, f32::max);
        let aux_peak = audio
            .output(1, 512)
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0_f32, f32::max);
        assert!(
            main_peak > 0.05 && aux_peak > 0.2,
            "expected both host stems audible: main={main_peak}, aux={aux_peak}"
        );
        let ratio = aux_peak / main_peak;
        assert!(
            (ratio - 4.0).abs() < 0.05,
            "expected aux/main ratio ~4.0, got {ratio}"
        );

        // Live ParamAddr write via Rack::set_param scales instrument output cleanly.
        rack.set_param(part, ir::Scope::Instrument, ir::ParamAddr::Volume, 0.25);
        for _ in 0..8 {
            audio.process(512, &[]);
        }
        let scaled_main = audio
            .output(0, 512)
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0_f32, f32::max);
        assert!(
            scaled_main < main_peak * 0.4,
            "set_param Volume=0.25 should reduce Main Out: before={main_peak}, after={scaled_main}"
        );

        // Shifting the part's base output pair to 2 moves stems to host outputs 2 and 3.
        rack.set_mix(
            part,
            Mix {
                output: 2,
                ..Mix::DEFAULT
            },
        );
        audio.process(512, &[]);
        let out0 = audio
            .output(0, 512)
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0_f32, f32::max);
        let out2 = audio
            .output(2, 512)
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0_f32, f32::max);
        let out3 = audio
            .output(3, 512)
            .iter()
            .map(|f| f[0].abs())
            .fold(0.0_f32, f32::max);
        assert!(out0 < 1e-6, "output 0 should now be silent: {out0}");
        assert!(
            out2 > 0.01 && out3 > 0.2,
            "stems should land on outputs 2 & 3: {out2}, {out3}"
        );
    }
}
