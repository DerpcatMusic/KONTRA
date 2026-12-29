//! Console mixer channel/master FX, mute/solo, mono collapse, and bus auto-assign tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod console_mixer {
    use kontra_host::rack::{Mix, Store, StoreConfig, ir};
    use kontra_host::state::Saved;
    use kontra_protocol::mixer::{ChannelRoute, ConsoleTarget};

    use super::support::{
        BLOCK, RATE, new_rack, rack_note_off as note_off, rack_note_on as note_on,
        render_rack_blocks as render_blocks, rms_diff_db, rms_mono as rms, write_sine_wav,
    };

    fn saw_instrument(name: &str) -> ir::Instrument {
        ir::Instrument {
            name: name.into(),
            buses: vec![ir::Bus::new("Main")],
            groups: vec![ir::Group {
                name: "Main".into(),
                bus: 0,
                generator: Some(ir::Generator::Oscillator {
                    wave: ir::Wave::Saw,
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
            }],
            ..ir::Instrument::DEFAULT
        }
    }

    fn kind_ty(name: &str) -> u16 {
        kontra_host::kinds::all()
            .iter()
            .position(|k| k.name == name)
            .unwrap_or_else(|| panic!("missing kind {name}")) as u16
    }

    #[test]
    fn every_offered_kind_reflects_params_and_round_trips_apply() {
        let all = kontra_host::kinds::all();
        assert!(all.len() >= 30, "expected full neutral effect palette");
        for k in all {
            let mut effect = k.effect.clone();
            let params = kontra_host::channel_mixer::reflect_slot_params(&effect);
            assert!(
                !params.is_empty(),
                "offered kind '{}' exposed zero editable knobs",
                k.name
            );
            for p in &params {
                assert!(
                    !p.name.is_empty() && !p.display.is_empty(),
                    "kind '{}' param {} missing name/display",
                    k.name,
                    p.id
                );
                let target = if (p.norm - 0.5).abs() > 0.15 {
                    0.5
                } else {
                    0.72
                };
                assert!(
                    kontra_engine::edit::apply_effect_param_norm(&mut effect, p.id, target)
                        .is_some(),
                    "kind '{}' param {} ('{}') failed apply_effect_param_norm",
                    k.name,
                    p.id,
                    p.name
                );
                let after = kontra_host::channel_mixer::reflect_slot_params(&effect);
                let reflected = after
                    .iter()
                    .find(|q| q.id == p.id)
                    .unwrap_or_else(|| panic!("kind '{}' lost param {} after apply", k.name, p.id));
                // Allow wider tolerance for stepped/boolean params (Invert, BeatSlicer style).
                let tol = if k.name == "Invert" {
                    0.51
                } else if k.name == "Beat Slicer" && p.name == "Style" {
                    0.15
                } else {
                    0.03
                };
                assert!(
                    (reflected.norm - target).abs() <= tol,
                    "kind '{}' param {} ('{}') did not round-trip: target={target} got={}",
                    k.name,
                    p.id,
                    p.name,
                    reflected.norm
                );
            }
        }
    }

    #[test]
    fn console_channel_fx_master_fx_bypass_live_knobs_formant_and_tails() {
        // 1. Dry reference
        let (mut rack_dry, mut audio_dry) = new_rack();
        rack_dry.load_ir(0, saw_instrument("Saw"), None).unwrap();
        let dry = render_blocks(&mut audio_dry, 0, 8, &[note_on(60)]);
        assert!(rms(&dry) > 0.1, "dry saw must sound");

        // 2. Filter on Ch 1: audible difference, live cutoff knob move, bypass nulls
        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, saw_instrument("Saw"), None).unwrap();
        rack.swap_console_fx(ConsoleTarget::Channel(0), 0, Some(kind_ty("Filter")));
        rack.set_console_fx_param(ConsoleTarget::Channel(0), 0, 0, 0.25); // low cutoff
        let dark = render_blocks(&mut audio, 0, 8, &[note_on(60)]);
        assert!(
            rms_diff_db(&dark, &dry) > -20.0,
            "Ch 1 Filter must audibly shape signal"
        );

        // Move cutoff knob high in-place -> audibly brighter
        let (mut rack_hi, mut audio_hi) = new_rack();
        rack_hi.load_ir(0, saw_instrument("Saw"), None).unwrap();
        rack_hi.swap_console_fx(ConsoleTarget::Channel(0), 0, Some(kind_ty("Filter")));
        rack_hi.set_console_fx_param(ConsoleTarget::Channel(0), 0, 0, 0.92);
        let bright = render_blocks(&mut audio_hi, 0, 8, &[note_on(60)]);
        assert!(
            rms_diff_db(&dark, &bright) > -20.0,
            "live cutoff knob change must audibly change output"
        );

        // Bypass Ch 1 Filter -> exact null against dry (< -90 dB)
        let (mut rack_byp, mut audio_byp) = new_rack();
        rack_byp.load_ir(0, saw_instrument("Saw"), None).unwrap();
        rack_byp.swap_console_fx(ConsoleTarget::Channel(0), 0, Some(kind_ty("Filter")));
        rack_byp.set_console_fx_bypass(ConsoleTarget::Channel(0), 0, true);
        let bypassed = render_blocks(&mut audio_byp, 0, 8, &[note_on(60)]);
        assert!(
            rms_diff_db(&bypassed, &dry) < -90.0,
            "bypassed Ch 1 Filter must null against dry (got {:.1} dB)",
            rms_diff_db(&bypassed, &dry)
        );

        // 3. Formant live retuning (regression proof for Dsp::Eq retune fix)
        let (mut r_fa, mut a_fa) = new_rack();
        r_fa.load_ir(0, saw_instrument("Saw"), None).unwrap();
        r_fa.swap_console_fx(ConsoleTarget::Channel(0), 0, Some(kind_ty("Formant")));
        r_fa.set_console_fx_param(ConsoleTarget::Channel(0), 0, 0, 0.05);
        let vowel_a = render_blocks(&mut a_fa, 0, 8, &[note_on(60)]);

        let (mut r_fb, mut a_fb) = new_rack();
        r_fb.load_ir(0, saw_instrument("Saw"), None).unwrap();
        r_fb.swap_console_fx(ConsoleTarget::Channel(0), 0, Some(kind_ty("Formant")));
        r_fb.set_console_fx_param(ConsoleTarget::Channel(0), 0, 0, 0.95);
        let vowel_b = render_blocks(&mut a_fb, 0, 8, &[note_on(60)]);
        assert!(
            rms_diff_db(&vowel_a, &vowel_b) > -20.0,
            "Formant Talk knob must retune Dsp::Eq live"
        );

        // 4. Master Reverb: audible, tail rings after note off (`has_ringing_fx`), bypass nulls
        let (mut r_rev, mut a_rev) = new_rack();
        r_rev.load_ir(0, saw_instrument("Saw"), None).unwrap();
        r_rev.swap_console_fx(ConsoleTarget::Master, 0, Some(kind_ty("Reverb")));
        let wet = render_blocks(&mut a_rev, 0, 8, &[note_on(60)]);
        assert!(
            rms_diff_db(&wet, &dry) > -20.0,
            "Master Reverb must audibly process output"
        );
        // Stop note and render tail blocks — reverb tail must stay audible!
        let _ = render_blocks(&mut a_rev, 0, 2, &[note_off(60)]);
        assert!(
            a_rev.has_ringing_fx(),
            "Master Reverb tail must keep has_ringing_fx() true"
        );
        let tail = render_blocks(&mut a_rev, 0, 6, &[]);
        assert!(
            rms(&tail) > 1e-4,
            "Master Reverb tail must ring out cleanly after voice stops (got {})",
            rms(&tail)
        );

        let (mut r_mbyp, mut a_mbyp) = new_rack();
        r_mbyp.load_ir(0, saw_instrument("Saw"), None).unwrap();
        r_mbyp.swap_console_fx(ConsoleTarget::Master, 0, Some(kind_ty("Reverb")));
        r_mbyp.set_console_fx_bypass(ConsoleTarget::Master, 0, true);
        let master_byp = render_blocks(&mut a_mbyp, 0, 8, &[note_on(60)]);
        assert!(
            rms_diff_db(&master_byp, &dry) < -90.0,
            "bypassed Master Reverb must null against dry"
        );
    }

    #[test]
    fn stereo_folding_and_direct_vs_master_channel_routing() {
        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, saw_instrument("Saw"), None).unwrap();
        rack.set_mix(
            0,
            Mix {
                channel: 0,
                output: 1, // Ch 2 / st.2
                gain: 1.0,
                pan: 0.0,
                silent: false,
            },
        );
        // Routing a part to Ch 2 auto-shows Ch 2 in the console snapshot.
        assert!(rack.console_mixer().channels[1].visible);

        // 1. Multi-out host (`0xFFFF`) + Ch 2 Direct (default): renders on st.2 only.
        audio.set_active_outputs(u16::MAX);
        audio.process(BLOCK, &[note_on(60)]);
        assert!(rms(audio.output(1, BLOCK)) > 0.1, "Ch 2 Direct on st.2");
        assert!(
            rms(audio.output(0, BLOCK)) < 1e-6,
            "st.1 silent under Direct"
        );

        // 2. Stereo standalone (`0b1`): Ch 2 folds cleanly into Master -> st.1!
        audio.set_active_outputs(0b1);
        audio.process(BLOCK, &[]);
        assert!(
            rms(audio.output(0, BLOCK)) > 0.1,
            "Ch 2 must fold into st.1 in stereo standalone"
        );
        assert!(
            rms(audio.output(1, BLOCK)) < 1e-6,
            "st.2 buffer cleared after folding into Master"
        );

        // 3. Multi-out host (`0xFFFF`) + Ch 2 explicitly routed to Master -> sums into st.1.
        audio.set_active_outputs(u16::MAX);
        rack.set_console_route(1, ChannelRoute::Master);
        audio.process(BLOCK, &[]);
        assert!(rms(audio.output(0, BLOCK)) > 0.1, "Ch 2 -> Master on st.1");
        assert!(
            rms(audio.output(1, BLOCK)) < 1e-6,
            "st.2 silent when routed to Master"
        );
    }

    #[test]
    fn console_channel_volume_pan_mute_solo_meters_and_persistence() {
        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, saw_instrument("Saw"), None).unwrap();
        let added = rack.add_console_channel();
        assert_eq!(added, Some(1), "first added channel is Ch 2");

        // Mute Ch 1 -> silence after smoother settles.
        rack.set_console_mute(0, true);
        let _ = render_blocks(&mut audio, 0, 12, &[note_on(60)]);
        let muted = render_blocks(&mut audio, 0, 4, &[]);
        assert!(rms(&muted) < 1e-4, "muted Ch 1 must be silent");

        // Unmute & pan hard right -> R active, L silent, channel meter updated.
        rack.set_console_mute(0, false);
        rack.set_console_pan(0, 1.0);
        let _ = render_blocks(&mut audio, 0, 12, &[]);
        let panned = render_blocks(&mut audio, 0, 4, &[]);
        let l_rms = (panned.iter().map(|s| s[0] * s[0]).sum::<f32>() / panned.len() as f32).sqrt();
        let r_rms = (panned.iter().map(|s| s[1] * s[1]).sum::<f32>() / panned.len() as f32).sqrt();
        assert!(
            l_rms < 1e-3 && r_rms > 0.1,
            "hard right pan: L={l_rms} R={r_rms}"
        );
        let meters = rack.meters();
        assert!(
            meters.channels[0][1] > 0.1 && meters.master[1] > 0.1,
            "live channel & master meters populated"
        );

        // Solo Ch 2 -> silences Ch 1.
        rack.set_console_solo(1, true);
        let _ = render_blocks(&mut audio, 0, 12, &[]);
        let solo_other = render_blocks(&mut audio, 0, 4, &[]);
        assert!(rms(&solo_other) < 1e-4, "soloing Ch 2 must silence Ch 1");
        rack.set_console_solo(1, false);

        // Configure FX + knobs live on `r_orig` (no restore), save JSON, parse, and
        // restore into fresh `r_copy` -> model equality and < -90 dB null render!
        let (mut r_orig, mut a_orig) = new_rack();
        r_orig.load_ir(0, saw_instrument("Saw"), None).unwrap();
        let _ = r_orig.add_console_channel();
        r_orig.set_console_pan(0, -0.35);
        r_orig.set_console_volume(0, -6.0);
        r_orig.set_console_route(1, ChannelRoute::Master);
        r_orig.swap_console_fx(ConsoleTarget::Channel(0), 0, Some(kind_ty("Filter")));
        r_orig.set_console_fx_param(ConsoleTarget::Channel(0), 0, 0, 0.33);
        r_orig.swap_console_fx(ConsoleTarget::Master, 0, Some(kind_ty("Clipper")));
        r_orig.set_console_fx_param(ConsoleTarget::Master, 0, 0, 0.72);

        let json = r_orig.save().write();
        let parsed = Saved::parse(&json).expect("saved console JSON parses cleanly");
        assert!(!parsed.console_channels.is_empty());
        assert!(parsed.master_channel.is_some());

        let (mut r_copy, mut a_copy) = new_rack();
        r_copy.restore(&parsed);
        r_copy.load_ir(0, saw_instrument("Saw"), None).unwrap();

        assert_eq!(r_orig.console_mixer(), r_copy.console_mixer());
        let out_a = render_blocks(&mut a_orig, 0, 10, &[note_on(60)]);
        let out_b = render_blocks(&mut a_copy, 0, 10, &[note_on(60)]);
        assert!(
            rms(&out_a) > 0.05 && rms(&out_b) > 0.05,
            "both live and restored racks must produce audible output: a={}, b={}",
            rms(&out_a),
            rms(&out_b)
        );
        assert!(
            rms_diff_db(&out_a, &out_b) < -90.0,
            "restored console mixer & FX must null against live pre-save rack (got {:.1} dB)",
            rms_diff_db(&out_a, &out_b)
        );
    }

    #[test]
    fn patch_bus_slot_param_edit_persists_in_mixer_edits() {
        use kontra_protocol::mixer::{MixerRack, SlotEdit};

        let mut inst = saw_instrument("PatchFx");
        inst.buses[0].inserts.push(Some(
            kontra_host::kinds::unit("Filter", ir::RackAt::MainBus).unwrap(),
        ));

        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, inst.clone(), None).unwrap();
        let dry_before = render_blocks(&mut audio, 0, 6, &[note_on(60)]);

        // Edit cutoff knob live via Small FX UI path (`SlotEdit::Param`).
        let (mut r_edited, mut a_edited) = new_rack();
        r_edited.load_ir(0, inst.clone(), None).unwrap();
        r_edited.edit_slot(
            0,
            MixerRack::Bus(0),
            0,
            SlotEdit::Param {
                param: 0,
                norm: 0.18,
            },
            1,
        );
        let edited_out = render_blocks(&mut a_edited, 0, 6, &[note_on(60)]);
        assert!(
            rms_diff_db(&dry_before, &edited_out) > -20.0,
            "patch bus SlotEdit::Param must audibly change output"
        );

        // Verify `MixerEdit::SlotParam` is recorded and replays identically onto a fresh plan.
        let saved_edits = r_edited.parts()[0].as_ref().unwrap().mixer.edits().to_vec();
        assert!(
            saved_edits.iter().any(|e| matches!(
                e,
                kontra_host::state::MixerEdit::SlotParam {
                    slot: 0,
                    param: 0,
                    ..
                }
            )),
            "SlotEdit::Param must persist as MixerEdit::SlotParam: {saved_edits:?}"
        );
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let (mut plan, _) = kontra_prepare::prepare(&inst, RATE, &mut store, &|_| {
            Err(std::io::Error::other("unused"))
        });
        let kept = kontra_host::mixer::put(&mut plan, &saved_edits);
        assert_eq!(kept.len(), saved_edits.len());
        let replayed = kontra_host::mixer::Mixer::with_edits(&plan, kept);
        let slot0 = &replayed.model().strips[0].inserts[0];
        assert!(
            (slot0.params[0].norm - 0.18).abs() < 0.02,
            "replayed patch bus param norm must match saved 0.18, got {}",
            slot0.params[0].norm
        );
    }

    /// Regression test for the REAPER envelope-reset bug ("after reopening I always
    /// get 1.5s release and 50ms attack") across all three envelope & direct-control
    /// paths:
    /// 1. Sound tab (`Rack::set_sound` Attack/Hold/Decay/Sustain/Release + Filter Hz),
    /// 2. Instrument Editor Mode (`EditOp::SetGroupEnvelope`),
    /// 3. Direct-bound face knobs (`Binding::Param` `ENV_ATTACK` / `ENV_RELEASE` in
    ///    DecentSampler `.dspreset`, updating both the live engine and face UI).
    #[test]
    fn envelope_and_direct_control_edits_persist_across_save_and_restore() {
        use kontra_host::sound::Param as SoundParam;
        use kontra_protocol::edit::EditOp;

        // Create a minimal file-backed DecentSampler `.dspreset` with a 1-second
        // generated WAV sample and default 50ms attack / 1.5s release envelope knobs.
        let dir = std::env::temp_dir().join(format!(
            "kontra_env_persist_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let wav_path = dir.join("tone.wav");
        write_sine_wav(&wav_path, 220.0, 0.5, RATE as usize, &[]);
        let ds_path = dir.join("Pad.dspreset");
        std::fs::write(
        &ds_path,
        r#"<DecentSampler minVersion="1.0.0">
  <ui width="812" height="375">
    <tab name="Main">
      <labeled-knob x="40" y="60" width="80" height="96" label="Attack" minValue="0" maxValue="5" value="0.05">
        <binding type="amp" level="group" position="0" parameter="ENV_ATTACK"/>
      </labeled-knob>
      <labeled-knob x="140" y="60" width="80" height="96" label="Release" minValue="0" maxValue="5" value="1.5">
        <binding type="amp" level="group" position="0" parameter="ENV_RELEASE"/>
      </labeled-knob>
    </tab>
  </ui>
  <groups attack="0.05" decay="0.1" sustain="1.0" release="1.5">
    <group name="Pad" attack="0.05" decay="0.1" sustain="1.0" release="1.5">
      <sample path="tone.wav" rootNote="60" loNote="0" hiNote="127"/>
    </group>
  </groups>
</DecentSampler>"#,
    )
    .unwrap();

        // Case 1: Direct-bound face knobs (`ENV_ATTACK` -> 0.002s, `ENV_RELEASE` -> 0.04s).
        {
            let (mut rack, mut audio) = new_rack();
            rack.load(0, &ds_path).unwrap();
            let initial_env = rack.parts()[0]
                .as_ref()
                .unwrap()
                .sounds
                .envelope(0)
                .expect("group 0 envelope");
            assert!(
                (initial_env[0] - 0.05).abs() < 0.005,
                "initial attack 50ms: {initial_env:?}"
            );
            assert!(
                (initial_env[4] - 1.5).abs() < 0.01,
                "initial release 1.5s: {initial_env:?}"
            );

            // Move direct face Attack knob (idx 0) to 0.002s and Release knob (idx 1) to 0.04s.
            rack.control_with_seq(0, 0, None, 0.002, Default::default(), 1);
            rack.control_with_seq(0, 1, None, 0.04, Default::default(), 2);

            let saved_json = rack.save().write();
            let parsed = Saved::parse(&saved_json).unwrap();
            assert_eq!(parsed.parts[0].direct_controls.len(), 2);

            let (mut restored, mut audio_restored) = new_rack();
            let errs = restored.restore(&parsed);
            assert!(errs.is_empty(), "restore errors: {errs:?}");

            let env_after = restored.parts()[0]
                .as_ref()
                .unwrap()
                .sounds
                .envelope(0)
                .expect("restored envelope");
            assert!(
                (env_after[0] - 0.002).abs() < 0.002 && (env_after[4] - 0.04).abs() < 0.005,
                "direct face envelope must restore to (2ms, 40ms), not (50ms, 1.5s): {env_after:?}"
            );
            let view = restored.parts()[0].as_ref().unwrap().view.as_ref().unwrap();
            let w0 = match view.tree().widgets[0].value {
                Some(kontra_ui_model::Value::Real(v)) => v,
                ref other => panic!("expected Real widget 0 value, got {other:?}"),
            };
            let w1 = match view.tree().widgets[1].value {
                Some(kontra_ui_model::Value::Real(v)) => v,
                ref other => panic!("expected Real widget 1 value, got {other:?}"),
            };
            assert!(
                (w0 - 0.002).abs() < 1e-4 && (w1 - 0.04).abs() < 1e-4,
                "restored direct face knobs must keep their saved positions: ({w0}, {w1})"
            );

            // Audio proof: release dies out cleanly after 0.04s (does NOT ring for 1.5s!)
            // and live pre-save rack nulls against restored rack.
            let live_out = render_blocks(&mut audio, 0, 8, &[note_on(60)]);
            let live_rel = render_blocks(&mut audio, 0, 20, &[note_off(60)]);
            let rest_out = render_blocks(&mut audio_restored, 0, 8, &[note_on(60)]);
            let rest_rel = render_blocks(&mut audio_restored, 0, 20, &[note_off(60)]);
            assert!(rms(&rest_out) > 0.05, "restored part must sound");
            assert!(
                rms_diff_db(&live_out, &rest_out) < -90.0
                    && rms_diff_db(&live_rel, &rest_rel) < -90.0,
                "restored direct-control envelope must null against live rack"
            );
            // Last block (~106ms after note_off) must already be near silence with 40ms release.
            let tail = &rest_rel[rest_rel.len() - BLOCK..];
            assert!(
                rms(tail) < 0.02,
                "40ms restored release must decay quickly (not 1.5s!), tail rms={}",
                rms(tail)
            );
        }

        // Case 2: Sound tab (`Rack::set_sound`) Attack/Sustain/Release persistence.
        {
            let (mut rack, _audio) = new_rack();
            rack.load(0, &ds_path).unwrap();
            rack.set_sound(0, None, SoundParam::Attack, 0.25);
            rack.set_sound(0, None, SoundParam::Sustain, 0.6);
            rack.set_sound(0, None, SoundParam::Release, 0.35);

            let parsed = Saved::parse(&rack.save().write()).unwrap();
            assert_eq!(parsed.parts[0].sound_edits.len(), 3);

            let (mut restored, _audio2) = new_rack();
            assert!(restored.restore(&parsed).is_empty());
            let env = restored.parts()[0]
                .as_ref()
                .unwrap()
                .sounds
                .envelope(0)
                .unwrap();
            assert!(
                (env[0] - 0.25).abs() < 0.002
                    && (env[3] - 0.6).abs() < 0.002
                    && (env[4] - 0.35).abs() < 0.002,
                "Sound tab envelope edits must persist: {env:?}"
            );
        }

        // Case 3: Instrument Editor Mode (`EditOp::SetGroupEnvelope`) persistence.
        {
            let (mut rack, _audio) = new_rack();
            rack.load(0, &ds_path).unwrap();
            let op = EditOp::SetGroupEnvelope {
                group: 0,
                attack_ms: 12.0,
                hold_ms: 5.0,
                decay_ms: 80.0,
                sustain: 0.75,
                release_ms: 220.0,
            };
            assert!(rack.apply_edit(0, 1, op.clone(), op).is_some());

            let parsed = Saved::parse(&rack.save().write()).unwrap();
            assert_eq!(parsed.parts[0].editor_ops.len(), 1);

            let (mut restored, _audio2) = new_rack();
            assert!(restored.restore(&parsed).is_empty());
            let env = restored.parts()[0]
                .as_ref()
                .unwrap()
                .sounds
                .envelope(0)
                .unwrap();
            assert!(
                (env[0] - 0.012).abs() < 0.002
                    && (env[1] - 0.005).abs() < 0.002
                    && (env[2] - 0.080).abs() < 0.002
                    && (env[3] - 0.75).abs() < 0.002
                    && (env[4] - 0.220).abs() < 0.002,
                "Editor Mode SetGroupEnvelope must persist: {env:?}"
            );

            // Double-restore idempotency (`same()` check keeps part intact with exact values).
            assert!(restored.restore(&parsed).is_empty());
            let env_twice = restored.parts()[0]
                .as_ref()
                .unwrap()
                .sounds
                .envelope(0)
                .unwrap();
            assert_eq!(
                env, env_twice,
                "second restore with same state is idempotent"
            );
        }

        // Case 4: Mixed `Some(0)` -> `None` -> `Some(0)` Sound-tab coalescing order
        // AND cross-view Editor Mode -> Sound tab latest-wins precedence.
        {
            let (mut rack, _audio) = new_rack();
            rack.load(0, &ds_path).unwrap();
            // Edit Mode sets release to 400ms, then Sound tab overrides group 0 -> all -> group 0.
            let op = EditOp::SetGroupEnvelope {
                group: 0,
                attack_ms: 30.0,
                hold_ms: 0.0,
                decay_ms: 100.0,
                sustain: 1.0,
                release_ms: 400.0,
            };
            assert!(rack.apply_edit(0, 1, op.clone(), op).is_some());
            rack.set_sound(0, Some(0), SoundParam::Attack, 0.010);
            rack.set_sound(0, None, SoundParam::Attack, 0.090);
            rack.set_sound(0, Some(0), SoundParam::Attack, 0.015);
            rack.set_sound(0, Some(0), SoundParam::Release, 0.180);

            let parsed = Saved::parse(&rack.save().write()).unwrap();
            let (mut restored, _audio2) = new_rack();
            assert!(restored.restore(&parsed).is_empty());
            let env = restored.parts()[0]
                .as_ref()
                .unwrap()
                .sounds
                .envelope(0)
                .unwrap();
            assert!(
                (env[0] - 0.015).abs() < 0.002 && (env[4] - 0.180).abs() < 0.002,
                "latest Some(0) attack (15ms) and Sound release (180ms) must beat earlier None/Edit Mode: {env:?}"
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn direct_daw_outputs_bypass_master_fader_and_meter() {
        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, saw_instrument("Saw"), None).unwrap();
        rack.set_mix(
            0,
            Mix {
                channel: 0,
                output: 1, // Ch 2 / st.2 (Direct by default)
                gain: 1.0,
                pan: 0.0,
                silent: false,
            },
        );
        audio.set_active_outputs(u16::MAX);
        rack.set_master(0.0); // Master fully muted (-inf dB)
        let _ = render_blocks(&mut audio, 0, 12, &[note_on(60)]);
        audio.process(BLOCK, &[]);
        assert!(
            rms(audio.output(1, BLOCK)) > 0.1,
            "Direct DAW output st.2 must bypass Master fader gain"
        );
        assert!(
            rms(audio.output(0, BLOCK)) < 1e-6,
            "Master st.1 stays silent"
        );
        let meters = rack.meters();
        assert!(
            meters.channels[1][0] > 0.1,
            "Direct channel meter populated: {:?}",
            meters.channels[1]
        );
        assert!(
            meters.master[0] < 1e-6 && meters.master[1] < 1e-6,
            "Direct DAW output must NOT pollute Master peak meter: {:?}",
            meters.master
        );
    }

    #[test]
    fn console_channel_mono_collapses_stereo_and_persists() {
        use kontra_protocol::mixer::ChannelMode;
        let mut inst = saw_instrument("HardLeft");
        inst.groups[0].zones[0].pan = -1.0;

        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, inst.clone(), None).unwrap();
        let _ = render_blocks(&mut audio, 0, 4, &[note_on(60)]);
        let stereo = render_blocks(&mut audio, 0, 4, &[]);
        let l_st = stereo.iter().map(|s| s[0].abs()).fold(0.0f32, f32::max);
        let r_st = stereo.iter().map(|s| s[1].abs()).fold(0.0f32, f32::max);
        assert!(
            l_st > 0.1 && r_st < 1e-4,
            "hard-left baseline: L={l_st} R={r_st}"
        );

        rack.set_console_mode(0, ChannelMode::Mono);
        let mono = render_blocks(&mut audio, 0, 4, &[]);
        let mut max_diff = 0.0f32;
        let mut l_mo = 0.0f32;
        for s in &mono {
            l_mo = l_mo.max(s[0].abs());
            max_diff = max_diff.max((s[0] - s[1]).abs());
        }
        assert!(
            l_mo > 0.05 && max_diff < 1e-5,
            "mono L=R expected: L={l_mo} diff={max_diff}"
        );
        assert!(
            (l_mo / l_st - 0.5).abs() < 0.08,
            "mono collapse should average 0.5*(L+R): stereo={l_st} mono={l_mo}"
        );

        let json = rack.save().write();
        let parsed = Saved::parse(&json).expect("saved JSON parses");
        let (mut restored, _) = new_rack();
        restored.restore(&parsed);
        assert_eq!(restored.console_mixer().channels[0].mode, ChannelMode::Mono);
    }

    #[test]
    fn auto_assign_buses_batches_swap_skips_aux_and_preserves_to_main() {
        let mut inst = saw_instrument("DrumKit");
        let mut aux = ir::Bus::new("Hall");
        aux.to_main = true;
        let mut send_only = ir::Bus::new("SendOnly");
        send_only.to_main = false;
        let mut kick = ir::Bus::new("Kick");
        kick.sends.push(ir::BusSend {
            bus: 3, // feeds Hall -> Aux
            level: 0.5,
            post_fader: true,
            ..ir::BusSend::DEFAULT
        });
        let snare = ir::Bus::new("Snare");
        inst.buses = vec![ir::Bus::new("Main"), kick, snare, aux, send_only];
        let base_grp = inst.groups[0].clone();
        let mut g_kick = base_grp.clone();
        g_kick.name = "Kick".into();
        g_kick.bus = 1;
        let mut g_snare = base_grp.clone();
        g_snare.name = "Snare".into();
        g_snare.bus = 2;
        inst.groups = vec![g_kick, g_snare];

        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, inst, None).unwrap();
        audio.set_active_outputs(u16::MAX);

        let moved = rack.auto_assign_buses(0, true);
        assert_eq!(
            moved, 2,
            "only Kick and Snare move when skipping Aux/send-only"
        );
        let m = rack.parts()[0].as_ref().unwrap().mixer.model();
        assert_eq!(m.strips[0].output, 0, "Bus 0 stays on st.1");
        assert_eq!(m.strips[1].output, 1, "Kick -> stem 1");
        assert_eq!(m.strips[2].output, 2, "Snare -> stem 2");
        assert_eq!(m.strips[3].output, 0, "Aux Hall skipped");
        assert!(
            !m.strips[4].to_main && m.strips[4].output == 0,
            "SendOnly preserved"
        );
        let con = rack.console_mixer();
        assert!(
            con.channels[1].visible && con.channels[2].visible,
            "mapped console channels revealed"
        );

        // E::Output on send-only bus preserves to_main == false.
        let mut plan = rack.parts()[0]
            .as_ref()
            .unwrap()
            .plan
            .as_deref()
            .cloned()
            .unwrap();
        kontra_host::mixer::put(
            &mut plan,
            &[kontra_host::state::MixerEdit::Output { bus: 4, output: 3 }],
        );
        assert!(
            !plan.buses[4].to_main,
            "MixerEdit::Output must not force to_main = true"
        );

        // Reset moves Kick & Snare back to stem 0 in one batched swap.
        let reset = rack.reset_bus_outputs(0);
        assert_eq!(reset, 2);
        let m2 = rack.parts()[0].as_ref().unwrap().mixer.model();
        assert_eq!(m2.strips[1].output, 0);
        assert_eq!(m2.strips[2].output, 0);
    }

    #[test]
    fn rapid_route_bus_swaps_do_not_drop_earlier_bus() {
        let mut inst = saw_instrument("Dual");
        inst.buses = vec![ir::Bus::new("Main"), ir::Bus::new("A"), ir::Bus::new("B")];
        let g_base = inst.groups[0].clone();
        let mut ga = g_base.clone();
        ga.bus = 1;
        let mut gb = g_base;
        gb.bus = 2;
        inst.groups = vec![ga, gb];

        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, inst, None).unwrap();
        audio.set_active_outputs(u16::MAX);
        audio.process(BLOCK, &[note_on(60)]);
        // Issue two reroutes back-to-back inside the 30 ms fade window.
        rack.route_bus(0, 1, 1);
        audio.process(BLOCK, &[]);
        rack.route_bus(0, 2, 2);
        // Still inside B's 30 ms fade window: stem 0 must decay monotonically
        // (if superseded Bus A ever unmuted on its old stem, peak would jump up).
        let mut prev_peak = f32::INFINITY;
        for b in 0..4 {
            rack.tick();
            audio.process(BLOCK, &[]);
            let peak = audio
                .output(0, BLOCK)
                .iter()
                .map(|s| s[0].abs().max(s[1].abs()))
                .fold(0.0f32, f32::max);
            assert!(
                peak <= prev_peak + 1e-4,
                "old stem jumped at block {b}: prev={prev_peak} peak={peak}"
            );
            prev_peak = peak;
        }
        assert!(
            prev_peak < 0.05,
            "superseded Bus A must stay muted on old stem until swap B: peak={prev_peak}"
        );
        for _ in 0..20 {
            rack.tick();
            audio.process(BLOCK, &[]);
        }
        assert!(
            rms(audio.output(1, BLOCK)) > 0.05,
            "Bus A must play on st.2"
        );
        assert!(
            rms(audio.output(2, BLOCK)) > 0.05,
            "Bus B must play on st.3"
        );
    }

    #[test]
    fn bus_mono_collapses_stereo_and_persists() {
        use kontra_protocol::mixer::ChannelMode;
        let mut inst = saw_instrument("BusMono");
        inst.buses = vec![ir::Bus::new("Main"), ir::Bus::new("Side")];
        inst.groups[0].bus = 1;
        inst.groups[0].zones[0].pan = -1.0;

        let (mut rack, mut audio) = new_rack();
        rack.load_ir(0, inst, None).unwrap();
        let _ = render_blocks(&mut audio, 0, 4, &[note_on(60)]);
        let stereo = render_blocks(&mut audio, 0, 4, &[]);
        let l_st = stereo.iter().map(|s| s[0].abs()).fold(0.0f32, f32::max);
        let r_st = stereo.iter().map(|s| s[1].abs()).fold(0.0f32, f32::max);
        assert!(
            l_st > 0.1 && r_st < 1e-4,
            "hard-left bus baseline: L={l_st} R={r_st}"
        );

        rack.set_bus_mode(0, 1, true);
        let mono = render_blocks(&mut audio, 0, 4, &[]);
        let mut max_diff = 0.0f32;
        let mut l_mo = 0.0f32;
        for s in &mono {
            l_mo = l_mo.max(s[0].abs());
            max_diff = max_diff.max((s[0] - s[1]).abs());
        }
        assert!(
            l_mo > 0.05 && max_diff < 1e-5,
            "bus mono L=R expected: L={l_mo} diff={max_diff}"
        );
        assert!(
            (l_mo / l_st - 0.5).abs() < 0.08,
            "bus mono collapse should average 0.5*(L+R): stereo={l_st} mono={l_mo}"
        );
        assert_eq!(
            rack.parts()[0].as_ref().unwrap().mixer.model().strips[1].mode,
            ChannelMode::Mono
        );

        let edits = rack.parts()[0].as_ref().unwrap().mixer.edits().to_vec();
        assert!(
            edits.iter().any(|e| matches!(
                e,
                kontra_host::state::MixerEdit::Mode { bus: 1, mono: true }
            )),
            "mixer edits should record bus mono mode: {edits:?}"
        );
        let json = serde_json::to_string(&edits).expect("serialize MixerEdit");
        let round_trip: Vec<kontra_host::state::MixerEdit> =
            serde_json::from_str(&json).expect("deserialize MixerEdit");
        let mut plan = rack.parts()[0]
            .as_ref()
            .unwrap()
            .plan
            .as_deref()
            .cloned()
            .unwrap();
        plan.buses[1].mono = false;
        kontra_host::mixer::put(&mut plan, &round_trip);
        assert!(
            plan.buses[1].mono,
            "replayed MixerEdit::Mode must set plan.buses[1].mono"
        );
    }
}
