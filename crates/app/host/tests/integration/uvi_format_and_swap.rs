//! UVI XML format/DSP live Lua proofs and UVI runtime sound/layer/effect swap tests.
#![cfg(test)]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing
)]

use crate::support;

mod format_dsp {
    use std::f64::consts::TAU;

    use kontra_engine::ir;

    use super::support::{
        self, RATE, TempDir, dft_mag_hann_mono as dft_mag_at, first_peak_index,
        load_uvip_rack as load_rack, pump, release_key, rms_stereo as rms_lr, set_widget,
        widget_text, write_wav_stereo,
    };

    fn render_stereo_held(
        rack: &mut kontra_host::rack::Rack,
        audio: &mut kontra_host::rack::RackAudio,
        key: u8,
        blocks: usize,
    ) -> Vec<[f32; 2]> {
        support::render_stereo_held(rack, audio, key, 127, blocks)
    }

    #[test]
    fn layer_processor_posts_in_its_own_layer() {
        let dir = TempDir::new("scope");
        write_wav_stereo(&dir.path().join("left.wav"), &[[0.5, 0.0]; 4096]);
        write_wav_stereo(&dir.path().join("right.wav"), &[[0.0, 0.5]; 4096]);
        let pass = r#"<EventProcessors><ScriptProcessor><script>
             function onNote(e) postEvent(e) end
             function onRelease(e) playNote(60, 127, 20) end
           </script></ScriptProcessor></EventProcessors>"#;
        // The left layer plays the original key, with or without its own script.
        // Only the right layer receives the transposed note. A forwarded left
        // child must not enter the right script again and double its level.
        for left_script in ["", pass] {
            let xml = format!(
                r#"<UVI4><Program><Layers>
              <Layer>{left_script}<Keygroups><Keygroup><Oscillators>
                <SamplePlayer BaseNote="60" SamplePath="./left.wav"/>
              </Oscillators></Keygroup></Keygroups></Layer>
              <Layer>
                <EventProcessors><ScriptProcessor><script><![CDATA[
                  function onNote(e) e.note = e.note + 2 postEvent(e) end
                  function onRelease(e) playNote(62, 127, 20) end
                ]]></script></ScriptProcessor></EventProcessors>
                <Keygroups><Keygroup LowKey="62" HighKey="62"><Oscillators>
                  <SamplePlayer BaseNote="62" SamplePath="./right.wav"/>
                </Oscillators></Keygroup></Keygroups>
              </Layer>
            </Layers></Program></UVI4>"#
            );
            let (mut rack, mut audio) = load_rack(dir.path(), &xml);
            let stereo = rms_lr(&render_stereo_held(&mut rack, &mut audio, 60, 8));
            assert_eq!(stereo, (0.5, 0.5), "left script {left_script:?}");
            pump(&mut rack, &mut audio, 10);
            let released = support::pump_events(
                &mut rack,
                &mut audio,
                &[(0, support::note_off_midi(-1, 60))],
                2,
            );
            let expected_left = if left_script.is_empty() { 0.0 } else { 0.5 };
            assert_eq!(rms_lr(&released), (expected_left, 0.5), "each release once");
            pump(&mut rack, &mut audio, 20);
            // At 62 the right layer's raw input would sound, but its posted
            // note (64) falls outside the map. Left must still play.
            let (left, right) = rms_lr(&render_stereo_held(&mut rack, &mut audio, 62, 8));
            assert!((left - 0.5).abs() < 1e-4 && right < 1e-6, "{left}, {right}");
        }
    }

    #[test]
    fn scoped_post_event_explicitly_targets_all_layers() {
        let dir = TempDir::new("scope-all");
        write_wav_stereo(&dir.path().join("left.wav"), &[[0.5, 0.0]; 1024]);
        write_wav_stereo(&dir.path().join("right.wav"), &[[0.0, 0.5]; 1024]);
        let xml = r#"<UVI4><Program><Layers>
          <Layer><Keygroups><Keygroup LowKey="64" HighKey="64"><Oscillators>
            <SamplePlayer BaseNote="64" SamplePath="./left.wav"/>
          </Oscillators></Keygroup></Keygroups></Layer>
          <Layer>
            <EventProcessors><ScriptProcessor><script><![CDATA[
              function onNote(e)
                postEvent({type=Event.NoteOn, note=64, velocity=127, layer=60-e.note})
              end
            ]]></script></ScriptProcessor></EventProcessors>
            <Keygroups><Keygroup LowKey="64" HighKey="64"><Oscillators>
              <SamplePlayer BaseNote="64" SamplePath="./right.wav"/>
            </Oscillators></Keygroup></Keygroups>
          </Layer>
        </Layers></Program></UVI4>"#;
        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        for key in [60, 61] {
            let frames = render_stereo_held(&mut rack, &mut audio, key, 2);
            assert_eq!(rms_lr(&frames), (0.5, 0.5), "key {key}");
            release_key(&mut rack, &mut audio, key);
        }
    }

    #[test]
    fn empty_routing_layer_receives_host_events_once() {
        let dir = TempDir::new("scope-empty");
        write_wav_stereo(&dir.path().join("hit.wav"), &[[0.5; 2]; 512]);
        let xml = r#"<UVI4><Program><Layers>
          <Layer>
            <EventProcessors><ScriptProcessor><script>
              function onNote(e) postEvent(e) end
            </script></ScriptProcessor></EventProcessors>
            <Keygroups><Keygroup LowKey="64" HighKey="64"><Oscillators>
              <SamplePlayer BaseNote="64" SamplePath="./hit.wav"/>
            </Oscillators></Keygroup></Keygroups>
          </Layer>
          <Layer><Keygroups/>
            <EventProcessors><ScriptProcessor><script>
              function onNote(e) playNote(64, 127, 20, 1) end
              function onRelease(e) playNote(64, 127, 20, 1) end
            </script></ScriptProcessor></EventProcessors>
          </Layer>
        </Layers></Program></UVI4>"#;
        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        assert_eq!(
            rms_lr(&render_stereo_held(&mut rack, &mut audio, 60, 2)),
            (0.5, 0.5)
        );
        pump(&mut rack, &mut audio, 4);
        let released = support::pump_events(
            &mut rack,
            &mut audio,
            &[(0, support::note_off_midi(-1, 60))],
            2,
        );
        assert_eq!(rms_lr(&released), (0.5, 0.5));
    }

    #[test]
    fn midi_player_loops_after_the_end_of_track_rest() {
        let dir = TempDir::new("sequence");
        // 96 PPQN. One note at tick 0, off at tick 12, then rest to tick 48.
        let midi = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x0c\0\x90\x40\x7f\x0c\x80\x40\0\x24\xff\x2f\0";
        std::fs::write(dir.path().join("phrase.mid"), midi).unwrap();
        write_wav_stereo(&dir.path().join("hit.wav"), &[[0.5; 2]; 512]);
        let xml = r#"<UVI4><Program>
          <EventProcessors><MidiPlayer File="./phrase.mid" Loop="1" BaseNote="60"/></EventProcessors>
          <Layers><Layer><Keygroups><Keygroup LowKey="64" HighKey="64"><Oscillators>
            <SamplePlayer BaseNote="64" SamplePath="./hit.wav"/>
          </Oscillators></Keygroup></Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        let mut frames = render_stereo_held(&mut rack, &mut audio, 60, 12);
        audio.set_transport(true, 1.0, (4, 4));
        // Starting transport must not invalidate this key-triggered sequence.
        frames.extend(pump(&mut rack, &mut audio, 92));
        // At 120 BPM the half-beat pattern must restart every 12,000 frames.
        let hits: Vec<_> = frames
            .iter()
            .enumerate()
            .filter_map(|(i, f)| (f[0] > 0.1 && (i == 0 || frames[i - 1][0] <= 0.1)).then_some(i))
            .collect();
        assert_eq!(hits, [0, 12000, 24000]);
        release_key(&mut rack, &mut audio, 60);
        assert_eq!(rms_lr(&pump(&mut rack, &mut audio, 52)), (0.0, 0.0));

        // Release and press again before the old loop wakes. Only the
        // new sequence may sound, even though the same key is held again.
        let _ = render_stereo_held(&mut rack, &mut audio, 60, 12);
        release_key(&mut rack, &mut audio, 60);
        let retrigger = render_stereo_held(&mut rack, &mut audio, 60, 52);
        assert_eq!(first_peak_index(&retrigger, 512, 0.1), Some(12000));
        release_key(&mut rack, &mut audio, 60);

        // The other held key owns its own loop. Releasing the first key
        // must not cancel the second one or revive the released pattern.
        let _ = render_stereo_held(&mut rack, &mut audio, 61, 12);
        let _ = render_stereo_held(&mut rack, &mut audio, 60, 8);
        release_key(&mut rack, &mut audio, 61);
        let overlap = pump(&mut rack, &mut audio, 48);
        assert_eq!(
            first_peak_index(&overlap, 0, 0.1),
            Some(12000 - 12 * support::BLOCK)
        );
        release_key(&mut rack, &mut audio, 60);

        // RackAudio sends key-ups on transport stop, which must still end it.
        let frames = render_stereo_held(&mut rack, &mut audio, 60, 12);
        assert_eq!(first_peak_index(&frames, 0, 0.1), Some(0));
        audio.set_transport(false, 1.0, (4, 4));
        assert_eq!(rms_lr(&pump(&mut rack, &mut audio, 52)), (0.0, 0.0));
    }

    #[test]
    fn midi_player_handles_transport_restarts_and_filtered_tracks() {
        let dir = TempDir::new("transport");
        // Type 1 with an extra chunk, a conductor track and a note without
        // key-up at tick 12. Both tracks end at tick 48 (one half beat).
        let midi = b"MThd\0\0\0\x06\0\x01\0\x02\0\x60\
                    JUNK\0\0\0\x02abMTrk\0\0\0\x04\x30\xff\x2f\0\
                    MTrk\0\0\0\x08\x0c\x91\x40\x7f\x24\xff\x2f\0";
        let file = dir.path().join("phrase.mid");
        std::fs::write(&file, midi).unwrap();
        write_wav_stereo(&dir.path().join("hit.wav"), &[[0.5; 2]; 512]);
        let xml = r#"<UVI4><Program>
          <Layers><Layer>
            <EventProcessors><MidiPlayer Path="./PHRASE.mid" Loop="1" AutoPlay="1"/></EventProcessors>
            <Keygroups><Keygroup LowKey="64" HighKey="64"><Oscillators>
              <SamplePlayer BaseNote="64" SamplePath="./hit.wav"/>
            </Oscillators></Keygroup></Keygroups>
          </Layer></Layers>
        </Program></UVI4>"#;
        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        audio.set_transport(true, 0.0, (4, 4));
        let frames = pump(&mut rack, &mut audio, 20);
        assert_eq!(first_peak_index(&frames, 0, 0.1), Some(3000));
        audio.set_transport(false, 0.0, (4, 4));
        assert_eq!(rms_lr(&pump(&mut rack, &mut audio, 4)), (0.0, 0.0));
        audio.set_transport(true, 0.0, (4, 4));
        let frames = pump(&mut rack, &mut audio, 64);
        assert_eq!(first_peak_index(&frames, 0, 0.1), Some(3000));
        assert_eq!(first_peak_index(&frames, 4000, 0.1), Some(15000));

        // When no sequence notes remain, preserve the live, untransposed key.
        let filtered = xml.replace("AutoPlay=\"1\"", "ChannelBypass1=\"1\"");
        let (mut rack, mut audio) = load_rack(dir.path(), &filtered);
        let frames = render_stereo_held(&mut rack, &mut audio, 64, 16);
        assert_eq!(first_peak_index(&frames, 0, 0.1), Some(0));
        assert_eq!(first_peak_index(&frames, 600, 0.1), None);
        std::fs::write(
            &file,
            b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x04\x30\xff\x2f\0",
        )
        .unwrap();
        let (mut rack, mut audio) = load_rack(dir.path(), &xml.replace("AutoPlay=\"1\"", ""));
        let frames = render_stereo_held(&mut rack, &mut audio, 64, 4);
        assert_eq!(first_peak_index(&frames, 0, 0.1), Some(0));
        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        audio.set_transport(true, 0.0, (4, 4));
        assert_eq!(rms_lr(&pump(&mut rack, &mut audio, 52)), (0.0, 0.0));
        let frames = render_stereo_held(&mut rack, &mut audio, 64, 4);
        assert_eq!(first_peak_index(&frames, 0, 0.1), Some(0));
    }

    #[test]
    fn microtuner_reads_standalone_scala_file_and_reports_truncation() {
        let dir = TempDir::new("tuning");
        let scale = dir.path().join("test.scl");
        let program = dir.path().join("scale.uvip");
        write_wav_stereo(&dir.path().join("hit.wav"), &[[0.5; 2]; 512]);
        std::fs::write(&scale, "Two steps\n2\n3/2\n2\n").unwrap();
        std::fs::write(
            &program,
            r#"<UVI4><Program>
          <EventProcessors><MicroTuner File="./test.scl"/></EventProcessors>
          <Layers><Layer><Keygroups><Keygroup LowKey="60" HighKey="62"><Oscillators>
            <SamplePlayer BaseNote="60" SamplePath="./hit.wav"/>
          </Oscillators></Keygroup></Keygroups></Layer></Layers>
        </Program></UVI4>"#,
        )
        .unwrap();
        let inst = kontra_format_uvi::load(&program).unwrap();
        let zones = &inst.groups[0].zones;
        assert_eq!(zones.len(), 3);
        assert!((zones[1].tune + 1.0 - 12.0 * 1.5f64.log2()).abs() < 1e-5);
        assert_eq!(zones[2].tune, 10.0);

        std::fs::write(&scale, "Two steps\n2\n3/2\n").unwrap();
        let inst = kontra_format_uvi::load(&program).unwrap();
        assert!(
            inst.diagnostics
                .iter()
                .any(|d| d.feature == "MicroTuner scale data")
        );
        assert_eq!(inst.groups[0].zones.len(), 1);
    }

    #[test]
    fn l2_feedback_machine_delay_time_seconds_and_loop_topology() {
        let dir = TempDir::new("fb");
        let mut impulse = vec![[0.0f32; 2]; 4096];
        impulse[0] = [0.9, 0.9];
        write_wav_stereo(&dir.path().join("imp.wav"), &impulse);

        // 1. DelayTime="0.004" (4 ms = 192 samples) vs DelayTime="0.04" (40 ms = 1920 samples).
        let make_xml = |delay_s: &str| {
            format!(
                r#"<UVI4><Program Gain="1">
              <Layers><Layer Gain="1" Pan="0">
                <Inserts>
                  <FeedbackMachine Bypass="0" DelayTime="{delay_s}" Feedback="0.6" Mix="0.5"/>
                </Inserts>
                <Keygroups><Keygroup LowKey="0" HighKey="127">
                  <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
                </Keygroup></Keygroups>
              </Layer></Layers>
            </Program></UVI4>"#
            )
        };

        let (mut r4, mut a4) = load_rack(dir.path(), &make_xml("0.004"));
        let out_4ms = render_stereo_held(&mut r4, &mut a4, 60, 16);

        let (mut r40, mut a40) = load_rack(dir.path(), &make_xml("0.04"));
        let out_40ms = render_stereo_held(&mut r40, &mut a40, 60, 16);

        let echo_4ms = first_peak_index(&out_4ms, 40, 0.1).expect("4ms echo");
        let echo_40ms = first_peak_index(&out_40ms, 40, 0.1).expect("40ms echo");
        assert!(
            (echo_4ms as i32 - 192).abs() <= 10,
            "DelayTime=0.004 must echo near 192 samples (4ms), got {echo_4ms}"
        );
        assert!(
            (echo_40ms as i32 - 1920).abs() <= 10,
            "DelayTime=0.04 must echo near 1920 samples (40ms), got {echo_40ms}"
        );

        // 2. Feedback loop topology: LPF inside <Chains> must re-filter every feedback pass!
        let loop_xml = r#"<UVI4><Program Gain="1">
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <FeedbackMachine Bypass="0" DelayTime="0.015" Feedback="0.7" Mix="1.0"><Chains>
            <AuxEffect Name="Chain1" Bypass="0" Gain="1" Pan="0"><Inserts>
              <XpanderFilter Bypass="0" Freq="1200" Q="0" Mode="3" DistortionType="0" Drive="0" Fat="0" Algorithm="0"/>
            </Inserts></AuxEffect>
          </Chains></FeedbackMachine>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;
        let (mut rl, mut al) = load_rack(dir.path(), loop_xml);
        let out_loop = render_stereo_held(&mut rl, &mut al, 60, 12);
        let hf_ratio = |slice: &[[f32; 2]]| {
            let hi = dft_mag_at(slice, 4000.0) + dft_mag_at(slice, 6000.0);
            let lo = dft_mag_at(slice, 200.0) + dft_mag_at(slice, 400.0);
            hi / lo.max(1e-9)
        };
        let r0 = hf_ratio(&out_loop[0..400]);
        let r1 = hf_ratio(&out_loop[720..1120]);
        assert!(
            r1 < r0 * 0.7,
            "feedback echo must re-enter chain LPF (r1={r1:.4} should be < 0.7 * r0={r0:.4})"
        );
    }

    #[test]
    fn l2_track_delay_onset_sample_delay_and_live_lua_knob() {
        let dir = TempDir::new("td");
        let mut impulse = vec![[0.0f32; 2]; 4096];
        impulse[0] = [0.9, 0.9];
        write_wav_stereo(&dir.path().join("imp.wav"), &impulse);

        let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local td = Program.layers[1].inserts[1]
        local k = Knob("DelayMs", 15, 0, 50)
        k.changed = function(self)
          td:setParameter("DelayTime", self.value / 1000)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <TrackDelay Bypass="0" DelayTime="0.015" SyncToHost="0"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

        let (mut rack, mut audio) = load_rack(dir.path(), xml);

        // Initial DelayTime = 0.015 s = 720 samples @ 48 kHz.
        let out1 = render_stereo_held(&mut rack, &mut audio, 60, 8);
        let onset1 = first_peak_index(&out1, 0, 0.2).expect("delayed impulse at 15ms");
        assert!(
            (onset1 as i32 - 720).abs() <= 8,
            "TrackDelay 0.015s must delay onset to ~720 samples, got {onset1}"
        );
        release_key(&mut rack, &mut audio, 60);

        // Live Lua `:setParameter("DelayTime", 5 / 1000)` -> 240 samples (allow delay smoother to settle).
        set_widget(&mut rack, &mut audio, 0, "DelayMs", 5.0);
        pump(&mut rack, &mut audio, 32);
        let out2 = render_stereo_held(&mut rack, &mut audio, 60, 8);
        let onset2 = first_peak_index(&out2, 0, 0.2).expect("delayed impulse at 5ms");
        assert!(
            (onset2 as i32 - 240).abs() <= 8,
            "live Lua TrackDelay 0.005s must shift onset to ~240 samples, got {onset2}"
        );
    }

    #[test]
    fn l2_gain_matrix_live_lua_stereo_channel_routing() {
        let dir = TempDir::new("gm");
        let frames: Vec<[f32; 2]> = (0..24_000)
            .map(|i| {
                let s = (TAU * 440.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.6;
                [s, 0.0] // Left-only source
            })
            .collect();
        write_wav_stereo(&dir.path().join("left_only.wav"), &frames);

        let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local gm = Program.layers[1].inserts[1]
        local sw = OnOffButton("SwapLR", false)
        sw.changed = function(self)
          if self.value then
            gm:setParameter("Gain_1_1", 0)
            gm:setParameter("Gain_1_2", 1)
          else
            gm:setParameter("Gain_1_1", 1)
            gm:setParameter("Gain_1_2", 0)
          end
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <GainMatrix Bypass="0" Gain_1_1="1" Gain_1_2="0" Gain_2_1="0" Gain_2_2="0"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./left_only.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

        let (mut rack, mut audio) = load_rack(dir.path(), xml);

        // Initial: Gain_1_1=1, Gain_1_2=0 -> L loud, R silent.
        let a = render_stereo_held(&mut rack, &mut audio, 60, 8);
        let (l1, r1) = rms_lr(&a[512..]);
        assert!(
            l1 > 0.1 && r1 < 1e-4,
            "expected L>0.1 R~0 initially, got L={l1} R={r1}"
        );

        // Flip via real Lua script -> Gain_1_1=0, Gain_1_2=1 -> L silent, R loud!
        set_widget(&mut rack, &mut audio, 0, "SwapLR", 1.0);
        let b = pump(&mut rack, &mut audio, 8);
        let (l2, r2) = rms_lr(&b[512..]);
        assert!(
            l2 < 1e-4 && r2 > 0.1,
            "after live Lua GainMatrix swap expected L~0 R>0.1, got L={l2} R={r2}"
        );
    }

    #[test]
    fn l2_bus_router_send_gain_live_lua_audio_delta() {
        let dir = TempDir::new("br");
        let frames: Vec<[f32; 2]> = (0..24_000)
            .map(|i| {
                let s = (TAU * 440.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.5;
                [s, s]
            })
            .collect();
        write_wav_stereo(&dir.path().join("tone.wav"), &frames);

        // Exact Augmented Orchestra pattern: Program.layers[1].sends[1]:setParameter("Gain", v).
        let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local send = Program.layers[1].sends[1]
        local k = Knob("SendGain", 0, 0, 1)
        k.changed = function(self)
          send:setParameter("Gain", self.value)
        end
        local ty = Label("SendType")
        ty.text = send:getType()
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1" Gain="0" Pan="0">
        <BusRouters>
          <BusRouter Name="Send1" Bypass="0" Gain="0" Destination="../../Aux0" PreFader="1"/>
        </BusRouters>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./tone.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
      <Auxs>
        <AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1"/>
      </Auxs>
    </Program></UVI4>"#;

        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        assert_eq!(widget_text(&rack, 0, "SendType"), "BusRouter");

        // At initial Gain="0", output is silent.
        let quiet = render_stereo_held(&mut rack, &mut audio, 60, 8);
        let (ql, qr) = rms_lr(&quiet[256..]);
        assert!(
            ql < 1e-4 && qr < 1e-4,
            "BusRouter Gain=0 must be silent, got ({ql}, {qr})"
        );

        // Turn send up to 1.0 via Lua `Program.layers[1].sends[1]:setParameter("Gain", 1.0)`!
        set_widget(&mut rack, &mut audio, 0, "SendGain", 1.0);
        let loud = pump(&mut rack, &mut audio, 8);
        let (ll, lr) = rms_lr(&loud[256..]);
        assert!(
            ll > 0.15 && lr > 0.15,
            "live BusRouter Gain=1.0 must audibly feed Aux0, got ({ll}, {lr})"
        );
    }

    #[test]
    fn l2_keygroup_one_pole_and_xpander_filters_live_lua_freq_mode_and_keytracking() {
        let dir = TempDir::new("kgf");
        let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local kg = Program.layers[1].keygroups[1]
        local op = kg.inserts[1]
        local xf = kg.inserts[2]
        local bus_xf = Program.layers[1].inserts[1]
        local k_op = Knob("OpFreq", 16000, 50, 20000)
        k_op.changed = function(self) op:setParameter("Freq", self.value) end
        local k_xf_f = Knob("XfFreq", 16000, 50, 20000)
        k_xf_f.changed = function(self) xf:setParameter("Freq", self.value) end
        local k_bxf_f = Knob("BusXfFreq", 16000, 50, 20000)
        k_bxf_f.changed = function(self) bus_xf:setParameter("Freq", self.value) end
        local k_bxf_m = Knob("BusXfMode", 3, 0, 11)
        k_bxf_m.changed = function(self) bus_xf:setParameter("Mode", self.value) end
        local ty = Label("Types")
        ty.text = op:getType() .. ":" .. xf:getType()
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <XpanderFilter Name="BusXF" Bypass="0" Freq="16000" Q="0.2" Drive="0" Mode="3" Algorithm="0" Fat="0"/>
        </Inserts>
        <Keygroups>
          <Keygroup LowKey="0" HighKey="127">
            <Inserts>
              <OnePole Name="OP" Bypass="0" Freq="16000" Mode="0" KeyTracking="1"/>
              <XpanderFilter Name="XF" Bypass="0" Freq="16000" Q="0.2" Drive="0" Mode="3" Algorithm="0" Fat="0" KeyTracking="1"/>
            </Inserts>
            <Oscillators><MinBlepGenerator Bypass="0" BaseNote="60" Waveform="1"/></Oscillators>
          </Keygroup>
        </Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        assert_eq!(widget_text(&rack, 0, "Types"), "OnePole:XpanderFilter");

        // 1. Open filters (16 kHz) on bright C3 sawtooth (~131 Hz).
        let bright = render_stereo_held(&mut rack, &mut audio, 48, 16);
        let hi_open = dft_mag_at(&bright[1024..], 2620.0) + dft_mag_at(&bright[1024..], 3930.0);

        // 2. Live Lua `op:setParameter("Freq", 200)` on keygroup OnePole (KeyTracking="1") -> highs drop >10 dB.
        set_widget(&mut rack, &mut audio, 0, "OpFreq", 200.0);
        let dark_op = pump(&mut rack, &mut audio, 16);
        let hi_closed_op =
            dft_mag_at(&dark_op[1024..], 2620.0) + dft_mag_at(&dark_op[1024..], 3930.0);
        let op_drop_db = 20.0 * (hi_open / hi_closed_op.max(1e-9)).log10();
        assert!(
            op_drop_db > 10.0,
            "live Lua OnePole Freq 16kHz -> 200Hz must cut highs by >10 dB, got {op_drop_db:.2} dB"
        );

        // 3. Re-open OnePole, live-close keygroup XpanderFilter (KeyTracking="1") Freq -> 300 Hz -> highs drop >15 dB!
        set_widget(&mut rack, &mut audio, 0, "OpFreq", 16_000.0);
        set_widget(&mut rack, &mut audio, 0, "XfFreq", 300.0);
        let dark_xf = pump(&mut rack, &mut audio, 16);
        let hi_closed_xf =
            dft_mag_at(&dark_xf[1024..], 2620.0) + dft_mag_at(&dark_xf[1024..], 3930.0);
        let xf_drop_db = 20.0 * (hi_open / hi_closed_xf.max(1e-9)).log10();
        assert!(
            xf_drop_db > 15.0,
            "live Lua keygroup XpanderFilter Freq 16kHz -> 300Hz must cut highs by >15 dB, got {xf_drop_db:.2} dB"
        );

        // 4. Re-open keygroup XpanderFilter, switch Layer XpanderFilter to HP2 (Mode=5) @ 1500 Hz -> cuts 131 Hz fundamental >12 dB!
        set_widget(&mut rack, &mut audio, 0, "XfFreq", 16_000.0);
        let lo_lp = dft_mag_at(&pump(&mut rack, &mut audio, 16)[1024..], 130.81);
        set_widget(&mut rack, &mut audio, 0, "BusXfFreq", 1500.0);
        set_widget(&mut rack, &mut audio, 0, "BusXfMode", 5.0);
        let lo_hp = dft_mag_at(&pump(&mut rack, &mut audio, 16)[1024..], 130.81);
        let hp_cut_db = 20.0 * (lo_lp / lo_hp.max(1e-9)).log10();
        assert!(
            hp_cut_db > 12.0,
            "live Lua XpanderFilter LP->HP @ 1500Hz must cut 131Hz fundamental by >12 dB, got {hp_cut_db:.2} dB"
        );
    }

    #[test]
    fn l2_digital_eq_disabled_band_live_lua_enabled_toggle() {
        let dir = TempDir::new("deq");
        let frames: Vec<[f32; 2]> = (0..24_000)
            .map(|i| {
                let s = (TAU * 1000.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.1;
                [s, s]
            })
            .collect();
        write_wav_stereo(&dir.path().join("sine1k.wav"), &frames);

        // Exact VWinds pattern: Lua script concatenates `"Enabled"..i`.
        let xml = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local eq = Program.layers[1].inserts[1]
        local b = OnOffButton("Band1", false)
        b.changed = function(self)
          local i = 1
          eq:setParameter("Enabled"..i, self.value)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <DigitalEq Bypass="0" GainScale="1"
            Enabled1="0" Type1="6" Slope1="0" Freq1="1000" Gain1="12" Bandwidth1="0.5"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine1k.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;

        let (mut rack, mut audio) = load_rack(dir.path(), xml);

        // Band 1 disabled initially -> flat 0 dB.
        let off_buf = render_stereo_held(&mut rack, &mut audio, 60, 16);
        let (rms_off, _) = rms_lr(&off_buf[1024..]);

        // Enable band 1 live (+12 dB peak @ 1000 Hz) via real Lua `setParameter("Enabled"..1, true)`!
        set_widget(&mut rack, &mut audio, 0, "Band1", 1.0);
        let on_buf = pump(&mut rack, &mut audio, 16);
        let (rms_on, _) = rms_lr(&on_buf[1024..]);
        let boost_db = 20.0 * (rms_on / rms_off.max(1e-9)).log10();
        assert!(
            (10.5..=13.5).contains(&boost_db),
            "toggling DigitalEq Enabled1 0->1 (+12 dB @ 1kHz) must boost by ~12 dB, got {boost_db:.2} dB"
        );
    }

    #[test]
    fn l2_sampled_reverb_damping_and_live_normalize_power() {
        let dir = TempDir::new("sr");
        let mut imp = vec![[0.0f32; 2]; 4096];
        imp[0] = [0.8, 0.8];
        write_wav_stereo(&dir.path().join("imp.wav"), &imp);

        // Broadband decaying stereo IR with low (200 Hz) and high (8 kHz) content.
        let ir_frames: Vec<[f32; 2]> = (0..9600)
            .map(|i| {
                let env = (-4.0 * i as f64 / 9600.0).exp();
                let lo = (TAU * 200.0 * i as f64 / f64::from(RATE)).sin();
                let hi = (TAU * 8000.0 * i as f64 / f64::from(RATE)).sin();
                let v = (0.35 * (lo + hi) * env) as f32;
                [v, v]
            })
            .collect();
        write_wav_stereo(&dir.path().join("ir.wav"), &ir_frames);

        let xml_open = r#"<UVI4><Program Gain="1">
      <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
        local sr = Program.layers[1].inserts[1]
        local b = OnOffButton("Norm", false)
        b.changed = function(self)
          sr:setParameter("NormalizePower", self.value)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Gain="1" Pan="0">
        <Inserts>
          <SampledReverb Bypass="0" SamplePath="./ir.wav" Wet="1" Dry="0" NormalizePower="0" DampingLow="0" DampingHigh="0" Width="0"/>
        </Inserts>
        <Keygroups><Keygroup LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
        </Keygroup></Keygroups>
      </Layer></Layers>
    </Program></UVI4>"#;
        let xml_damped = xml_open.replace(r#"DampingHigh="0""#, r#"DampingHigh="0.95""#);

        let (mut ro, mut ao) = load_rack(dir.path(), xml_open);
        let (mut rd, mut ad) = load_rack(dir.path(), &xml_damped);

        let out_open = render_stereo_held(&mut ro, &mut ao, 60, 32);
        let out_damped = render_stereo_held(&mut rd, &mut ad, 60, 32);

        let hi_open = dft_mag_at(&out_open[2048..], 8000.0);
        let hi_damped = dft_mag_at(&out_damped[2048..], 8000.0);
        let damp_db = 20.0 * (hi_open / hi_damped.max(1e-9)).log10();
        assert!(
            damp_db > 6.0,
            "SampledReverb DampingHigh=0.95 must attenuate 8kHz tail by >6 dB, got {damp_db:.2} dB"
        );

        // Live Lua NormalizePower toggle (0 -> 1) boosts wet gain by ~20 dB (1 / RAW_WET = 10x).
        let (rms_raw, _) = rms_lr(&out_open[512..4096]);
        release_key(&mut ro, &mut ao, 60);
        set_widget(&mut ro, &mut ao, 0, "Norm", 1.0);
        pump(&mut ro, &mut ao, 48);
        let out_norm = render_stereo_held(&mut ro, &mut ao, 60, 32);
        let (rms_norm, _) = rms_lr(&out_norm[512..4096]);
        let norm_db = 20.0 * (rms_norm / rms_raw.max(1e-9)).log10();
        assert!(
            (18.0..=22.0).contains(&norm_db),
            "live Lua NormalizePower 0->1 must boost wet gain by ~20 dB, got {norm_db:.2} dB"
        );
    }

    #[test]
    fn l2_attack_decay_env_has_zero_hold_no_one_second_bug() {
        let dir = TempDir::new("ad");
        let xml = r#"<UVI4><Program Gain="1">
      <ControlSignalSources>
        <AttackDecayEnv Name="AD1" Bypass="0" Attack="0.005" DecayTime="0.04"/>
      </ControlSignalSources>
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Connections>
            <SignalConnection Ratio="1" Source="$Program/AD1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
          </Connections>
          <Oscillators><MinBlepGenerator Bypass="0" BaseNote="60" Waveform="0"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#;

        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        // Hold note for 250 ms (48 blocks * 256 = 12,288 samples) without releasing.
        let out = render_stereo_held(&mut rack, &mut audio, 60, 48);
        let (peak_rms, _) = rms_lr(&out[240..960]); // 5..20 ms
        let (tail_rms, _) = rms_lr(&out[7200..11_520]); // 150..240 ms (must be fully decayed!)
        assert!(
            peak_rms > 0.1,
            "expected audible attack peak, got {peak_rms}"
        );
        let decay_db = 20.0 * (peak_rms / tail_rms.max(1e-9)).log10();
        assert!(
            decay_db > 25.0,
            "AttackDecayEnv (5ms/40ms, hold=0) must decay >25 dB by 150ms, got {decay_db:.2} dB"
        );
    }

    #[test]
    fn l2_drunk_and_std_random_honor_rate_attribute() {
        let dir = TempDir::new("rand");
        let run_mod = |tag: &str, rate: &str| {
            let xml = format!(
                r#"<UVI4><Program Gain="1">
              <ControlSignalSources>
                <{tag} Name="R1" Bypass="0" Rate="{rate}" Depth="1.0" Step="0.8"/>
              </ControlSignalSources>
              <Layers><Layer Gain="1" Pan="0"><Keygroups>
                <Keygroup LowKey="0" HighKey="127">
                  <Connections>
                    <SignalConnection Ratio="1.0" Source="$Program/R1" Destination="Pan" ConnectionMode="0" Bypass="0" Inverted="0"/>
                  </Connections>
                  <Oscillators><MinBlepGenerator Bypass="0" BaseNote="60" Waveform="0"/></Oscillators>
                </Keygroup>
              </Keygroups></Layer></Layers>
            </Program></UVI4>"#
            );
            let (mut rack, mut audio) = load_rack(dir.path(), &xml);
            let buf = render_stereo_held(&mut rack, &mut audio, 60, 94); // ~0.5 s
            let pan_series: Vec<f64> = buf
                .chunks(128)
                .skip(2)
                .map(|c| {
                    let (l, r) = rms_lr(c);
                    (r - l) / (r + l + 1e-9)
                })
                .collect();
            pan_series
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .sum::<f64>()
        };

        let drunk_slow = run_mod("Drunk", "1.0");
        let drunk_fast = run_mod("Drunk", "16.0");
        assert!(
            drunk_fast > drunk_slow * 2.0 && drunk_fast > 0.05,
            "Drunk Rate=16Hz must vary >2x faster than Rate=1Hz (slow={drunk_slow:.4}, fast={drunk_fast:.4})"
        );

        let std_slow = run_mod("StdRandom", "1.0");
        let std_fast = run_mod("StdRandom", "24.0");
        assert!(
            std_fast > std_slow * 2.0 && std_fast > 0.5,
            "StdRandom Rate=24Hz must vary >2x faster than Rate=1Hz (slow={std_slow:.4}, fast={std_fast:.4})"
        );
    }

    #[test]
    fn l2_fm_oscillator_produces_real_spectral_sidebands_not_pure_sine() {
        let dir = TempDir::new("fm");
        let render_fm = |level_b: &str, fb: &str| {
            let xml = format!(
                r#"<UVI4><Program Gain="1">
              <Layers><Layer Gain="1" Pan="0"><Keygroups>
                <Keygroup LowKey="0" HighKey="127">
                  <Oscillators>
                    <FmOscillator Bypass="0" BaseNote="69" RatioA="1" RatioB="2" LevelB="{level_b}" Feedback="{fb}"/>
                  </Oscillators>
                </Keygroup>
              </Keygroups></Layer></Layers>
            </Program></UVI4>"#
            );
            let (mut rack, mut audio) = load_rack(dir.path(), &xml);
            let buf = render_stereo_held(&mut rack, &mut audio, 69, 32); // A4 = 440 Hz
            let seg = &buf[2048..6144];
            let fund = dft_mag_at(seg, 440.0);
            let sidebands =
                dft_mag_at(seg, 1320.0) + dft_mag_at(seg, 2200.0) + dft_mag_at(seg, 3080.0);
            (fund, sidebands)
        };

        let (fund_clean, sb_clean) = render_fm("0.0", "0.0");
        let (fund_fm, sb_fm) = render_fm("0.8", "0.3");
        let clean_ratio_db = 20.0 * (sb_clean / fund_clean.max(1e-9)).log10();
        let fm_ratio_db = 20.0 * (sb_fm / fund_fm.max(1e-9)).log10();
        assert!(
            clean_ratio_db < -35.0,
            "unmodulated FmOscillator should be clean sine, got sideband ratio {clean_ratio_db:.2} dB"
        );
        assert!(
            fm_ratio_db > -12.0,
            "modulated FmOscillator must emit strong FM/PM sidebands (>-12 dB), got {fm_ratio_db:.2} dB"
        );
    }

    #[test]
    fn l2_organ_drawbar_gain_0_to_8_harmonic_spectrum_single_group() {
        let dir = TempDir::new("organ");
        // DrawbarGain0 (16' = 220Hz) = 1.0, DrawbarGain2 (8' = 440Hz) = 0.0 (OFF!),
        // DrawbarGain3 (4' = 880Hz) = 1.0, DrawbarGain4 (2⅔' = 1320Hz) = 1.0.
        let xml = r#"<UVI4><Program Gain="1">
      <Layers><Layer Gain="1" Pan="0"><Keygroups>
        <Keygroup LowKey="0" HighKey="127">
          <Oscillators>
            <Organ Bypass="0" BaseNote="69"
              DrawbarGain0="1.0" DrawbarGain1="0.0" DrawbarGain2="0.0"
              DrawbarGain3="1.0" DrawbarGain4="1.0"/>
          </Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#;

        let uvip = dir.path().join("organ.uvip");
        std::fs::write(&uvip, xml).unwrap();
        let inst = kontra_format_uvi::load(&uvip).expect("load organ uvip");
        assert_eq!(
            inst.groups.len(),
            1,
            "Organ must lower into ONE single ir::Group, not clone 9 groups"
        );
        assert_eq!(inst.groups[0].zones.len(), 3);

        let (mut rack, mut audio) = load_rack(dir.path(), xml);
        let buf = render_stereo_held(&mut rack, &mut audio, 69, 32); // A4 = 440 Hz
        let seg = &buf[2048..6144];
        let p_220 = dft_mag_at(seg, 220.0);
        let p_440 = dft_mag_at(seg, 440.0);
        let p_880 = dft_mag_at(seg, 880.0);
        let p_1320 = dft_mag_at(seg, 1320.0);

        // Exact theoretical Hann-windowed DFT magnitude for 3 equal drawbars: 1/3 * 0.5 * 0.5 * 0.5 = 0.04167.
        assert!(p_220 > 0.03, "16' drawbar (220 Hz) missing: {p_220}");
        assert!(p_880 > 0.03, "4' drawbar (880 Hz) missing: {p_880}");
        assert!(p_1320 > 0.03, "2⅔' drawbar (1320 Hz) missing: {p_1320}");
        assert!(
            (p_220 / p_880 - 1.0).abs() < 0.15 && (p_1320 / p_880 - 1.0).abs() < 0.15,
            "equal-gain drawbars must have matched DFT amplitudes: 220={p_220:.4}, 880={p_880:.4}, 1320={p_1320:.4}"
        );
        let notch_db = 20.0 * (p_880 / p_440.max(1e-9)).log10();
        assert!(
            notch_db > 35.0,
            "8' drawbar (DrawbarGain2=0.0, 440 Hz) must be silent (>35 dB below active drawbars), got {notch_db:.2} dB"
        );
    }

    #[test]
    fn l2_event_processors_order_layer_scope_and_element_get_type() {
        let dir = TempDir::new("ep");
        let xml = r#"<UVI4><Program Name="MultiLayerEP" Gain="1">
      <EventProcessors>
        <Arpeggiator Name="ProgArp" Bypass="0" Mode="0" Resolution="0.25" StepLength="0.5" Octave="1" Hold="1"/>
        <ScriptProcessor Name="ProgScript" Bypass="0"><script><![CDATA[
          local info = Label("Types")
          info.text = Program:getType() .. "," .. Program.layers[1]:getType() .. "," .. Program.layers[1].keygroups[1]:getType() .. "," .. Program.layers[1].keygroups[1].oscillators[1]:getType()
        ]]></script></ScriptProcessor>
      </EventProcessors>
      <Layers>
        <Layer Name="L1" Gain="1" Pan="0">
          <Keygroups><Keygroup LowKey="0" HighKey="59">
            <Oscillators><MinBlepGenerator Bypass="0" Waveform="0"/></Oscillators>
          </Keygroup></Keygroups>
        </Layer>
        <Layer Name="L2" Gain="1" Pan="0">
          <EventProcessors>
            <ScriptProcessor Name="L2Script" Bypass="0"><script><![CDATA[
              function onNote(e) end
            ]]></script></ScriptProcessor>
            <MidiOut Name="L2Out" Bypass="0" MidiChannel="5"/>
          </EventProcessors>
          <Keygroups><Keygroup LowKey="60" HighKey="127">
            <Oscillators><MinBlepGenerator Bypass="0" Waveform="1"/></Oscillators>
          </Keygroup></Keygroups>
        </Layer>
      </Layers>
    </Program></UVI4>"#;

        let uvip = dir.path().join("ep.uvip");
        std::fs::write(&uvip, xml).unwrap();
        let inst = kontra_format_uvi::load(&uvip).expect("load ep uvip");
        assert!(ir::validate(&inst).is_empty(), "{:?}", ir::validate(&inst));

        // Exact XML order: ProgArp (0) -> ProgScript (1) -> L2Script (2) -> L2Out (3).
        let names: Vec<&str> = inst.scripts.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["ProgArp", "ProgScript", "L2Script", "L2Out"]);

        // Layer 2 script carries __scope.lua `{ layer = 2 }` and binds `this.parent = Program.layers[2]`.
        let l2_scope = inst.scripts[2]
            .data
            .iter()
            .find(|(k, _)| k == "__scope.lua")
            .map(|(_, v)| std::str::from_utf8(v).unwrap())
            .unwrap();
        assert!(l2_scope.contains("layer = 2"), "got {l2_scope}");
        assert!(inst.scripts[2].source.contains("Program.layers[2]"));

        // MidiOut emits both Event.NoteOn and Event.NoteOff on channel 5 (no hanging notes!).
        assert!(inst.scripts[3].source.contains("Event.NoteOn"));
        assert!(inst.scripts[3].source.contains("Event.NoteOff"));
        assert!(inst.scripts[3].source.contains("channel = 5"));

        // Real Luau VM executes Element:getType() against __program.lua `kind` metadata!
        let type_xml = r#"<UVI4><Program Name="TypesCheck" Gain="1">
      <EventProcessors>
        <ScriptProcessor Name="TypeScript" Bypass="0"><script><![CDATA[
          local info = Label("Types")
          info.text = Program:getType() .. "," .. Program.layers[1]:getType() .. "," .. Program.layers[1].keygroups[1]:getType() .. "," .. Program.layers[1].keygroups[1].oscillators[1]:getType()
        ]]></script></ScriptProcessor>
      </EventProcessors>
      <Layers>
        <Layer Name="L1" Gain="1" Pan="0">
          <Keygroups><Keygroup LowKey="0" HighKey="127">
            <Oscillators><MinBlepGenerator Bypass="0" Waveform="0"/></Oscillators>
          </Keygroup></Keygroups>
        </Layer>
      </Layers>
    </Program></UVI4>"#;
        let (rack, _audio) = load_rack(dir.path(), type_xml);
        assert_eq!(
            widget_text(&rack, 0, "Types"),
            "Program,Layer,Keygroup,MinBlepGenerator"
        );
    }
}

mod runtime_swap {
    use std::path::Path;
    use std::sync::Arc;

    use kontra_host::rack::{Rack, ir};
    use kontra_ui_model::{UiModifiers, Value as UiValue};

    use super::support::{
        TempDir, dft_mag_slice as dft_mag, estimate_hz_rate, new_offline_rack as new_rack, pump,
        render_mono_note as render_note, rms_slice as rms, widget_index,
        write_sine_wav_loop as write_sine_wav,
    };

    fn make_temp_dir(tag: &str) -> TempDir {
        TempDir::with_samples(tag)
    }

    /// Estimates fundamental frequency of a pure sine render via positive zero crossings.

    #[test]
    fn runtime_load_sample_replaces_rendered_audio_slices_and_fires_done() {
        let root = make_temp_dir("load-sample");
        write_sine_wav(
            &root.join("Samples/low_220.wav"),
            220.0,
            0.8,
            12_000,
            &[],
            None,
        );
        write_sine_wav(
            &root.join("Samples/high_880.wav"),
            880.0,
            0.8,
            12_000,
            &[],
            None,
        );
        write_sine_wav(
            &root.join("Samples/silence.wav"),
            0.0,
            0.0,
            4_096,
            &[],
            None,
        );
        write_sine_wav(
            &root.join("Samples/sliced.wav"),
            440.0,
            0.8,
            8_000,
            &[0, 2000, 4000, 6000],
            None,
        );

        let uvip = root.join("SwapTest.uvip");
        let xml = r#"<UVI4><Program Name="SwapTest">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local osc = Program.layers[1].keygroups[1].oscillators[1]
        local status = Label("Status")
        status.text = "init"
        local b_high = Button("LoadHigh")
        b_high.changed = function()
            loadSample(osc, "Samples/high_880.wav", function(t)
                status.text = t.success and "high_ok" or "high_fail"
            end)
        end
        local b_sil = Button("LoadSilence")
        b_sil.changed = function()
            loadSample(osc, "Samples/silence.wav", function(t)
                status.text = t.success and "sil_ok" or "sil_fail"
            end)
        end
        local b_slice = Button("LoadSliced")
        b_slice.changed = function()
            loadSample(osc, "Samples/sliced.wav", function(t)
                local sl = osc:getSliceInfo()
                status.text = string.format("slices:%d:%d:%d", #sl, sl[2] and sl[2].start or -1, sl[2] and sl[2].length or -1)
            end)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/low_220.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#;
        std::fs::write(&uvip, xml).expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 4);

        // 1. Baseline plays ~220 Hz.
        let base = render_note(&mut rack, &mut audio, 60, 100, 24);
        assert!(
            rms(&base) > 0.2,
            "baseline should be audible: {}",
            rms(&base)
        );
        let hz_base = estimate_hz_rate(&base);
        assert!(
            (hz_base - 220.0).abs() < 25.0,
            "expected ~220 Hz, got {hz_base}"
        );

        // 2. Replace with 880 Hz at runtime and verify zero Luau heap spills on audio thread.
        let spills_before = kontra_lua::alloc::spills();
        let w_high = widget_index(&rack, 0, "LoadHigh");
        rack.control(0, w_high, None, 1.0, UiModifiers::default());
        pump(&mut rack, &mut audio, 10);
        let spills_after = kontra_lua::alloc::spills();
        assert_eq!(
            spills_after, spills_before,
            "runtime loadSample spilled off the preallocated Luau arena on the audio thread"
        );

        let after_high = render_note(&mut rack, &mut audio, 60, 100, 24);
        assert!(rms(&after_high) > 0.2, "replaced sample should be audible");
        let hz_high = estimate_hz_rate(&after_high);
        assert!(
            (hz_high - 880.0).abs() < 40.0,
            "expected ~880 Hz after loadSample, got {hz_high}"
        );
        let label = &rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets[widget_index(&rack, 0, "Status")];
        assert_eq!(label.text, "high_ok");

        // 3. Replace with Silence.wav -> must truly silence playback.
        let w_sil = widget_index(&rack, 0, "LoadSilence");
        rack.control(0, w_sil, None, 1.0, UiModifiers::default());
        pump(&mut rack, &mut audio, 10);
        let after_sil = render_note(&mut rack, &mut audio, 60, 100, 16);
        assert!(
            rms(&after_sil) < 1e-5,
            "expected silence after swapping to Silence.wav, got rms {}",
            rms(&after_sil)
        );

        // 4. Replace with cue-chunk WAV -> getSliceInfo returns real cue offsets & lengths.
        let w_slice = widget_index(&rack, 0, "LoadSliced");
        rack.control(0, w_slice, None, 1.0, UiModifiers::default());
        pump(&mut rack, &mut audio, 10);
        let label = &rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets[widget_index(&rack, 0, "Status")];
        assert_eq!(label.text, "slices:4:2000:2000");
    }

    #[test]
    fn runtime_load_mapping_replaces_zones_and_key_splits() {
        let root = make_temp_dir("load-mapping");
        write_sine_wav(
            &root.join("Samples/low_220.wav"),
            220.0,
            0.8,
            12_000,
            &[],
            None,
        );
        write_sine_wav(
            &root.join("Samples/high_880.wav"),
            880.0,
            0.8,
            12_000,
            &[],
            None,
        );
        let map_xml = r#"<Program><Layers><Layer><Keygroups>
      <Keygroup LowKey="48" HighKey="59"><Oscillators>
        <SamplePlayer SamplePath="Samples/low_220.wav" BaseNote="55"/>
      </Oscillators></Keygroup>
      <Keygroup LowKey="60" HighKey="72"><Oscillators>
        <SamplePlayer SamplePath="Samples/high_880.wav" BaseNote="65"/>
      </Oscillators></Keygroup>
    </Keygroups></Layer></Layers></Program>"#;
        std::fs::write(root.join("split.xml"), map_xml).expect("write mapping");

        let uvip = root.join("MapTest.uvip");
        let xml = r#"<UVI4><Program Name="MapTest">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local osc = Program.layers[1].keygroups[1].oscillators[1]
        local status = Label("Status")
        local btn = Button("LoadMap")
        btn.changed = function()
            osc:loadMapping("split.xml", function(t)
                status.text = string.format("%s:%d", tostring(t.success), osc:getNumZones())
            end)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/low_220.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#;
        std::fs::write(&uvip, xml).expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 4);

        let w_btn = widget_index(&rack, 0, "LoadMap");
        rack.control(0, w_btn, None, 1.0, UiModifiers::default());
        pump(&mut rack, &mut audio, 10);

        let label = &rack.parts()[0]
            .as_ref()
            .unwrap()
            .view
            .as_ref()
            .unwrap()
            .tree()
            .widgets[widget_index(&rack, 0, "Status")];
        assert_eq!(label.text, "true:2");

        let low_note = render_note(&mut rack, &mut audio, 55, 100, 20);
        let high_note = render_note(&mut rack, &mut audio, 65, 100, 20);
        assert!((estimate_hz_rate(&low_note) - 220.0).abs() < 25.0);
        assert!((estimate_hz_rate(&high_note) - 880.0).abs() < 40.0);
    }

    #[test]
    fn runtime_osc_params_playback_options_and_dynamic_effects_affect_audio() {
        let root = make_temp_dir("params-fx");
        write_sine_wav(
            &root.join("Samples/tone_220.wav"),
            220.0,
            0.8,
            4_000,
            &[],
            None,
        );

        let uvip = root.join("ParamFx.uvip");
        let xml = r#"<UVI4><Program Name="ParamFx">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local kg = Program.layers[1].keygroups[1]
        local osc = kg.oscillators[1]
        local b_root = Button("ShiftBaseNote")
        b_root.changed = function()
            osc:setParameter("BaseNote", 48)
        end
        local b_loop = Button("EnableLoop")
        b_loop.changed = function()
            setPlaybackOptions(osc, { LoopMode = 1, LoopStart = 200, LoopEnd = 1800 })
        end
        local b_fx = Button("SwapFx")
        b_fx.changed = function()
            kg:insertEffect("WaveShaper", 1)
            kg:removeEffect(2)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Inserts><OnePole Freq="20000" Mode="0" Bypass="0"/></Inserts>
          <Oscillators><SamplePlayer SamplePath="Samples/tone_220.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#;
        std::fs::write(&uvip, xml).expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 4);

        // Lowering BaseNote 60 -> 48 pitches MIDI 60 up one octave (~440 Hz).
        // At 2x playback speed the 4,000-frame sample lasts 2,000 frames (~7.8 blocks),
        // so measure frequency over 6 blocks (1,536 frames) before the sample ends.
        rack.control(
            0,
            widget_index(&rack, 0, "ShiftBaseNote"),
            None,
            1.0,
            UiModifiers::default(),
        );
        pump(&mut rack, &mut audio, 6);
        let pitched = render_note(&mut rack, &mut audio, 60, 100, 6);
        let hz = estimate_hz_rate(&pitched);
        assert!(
            (hz - 440.0).abs() < 35.0,
            "expected ~440 Hz after BaseNote=48, got {hz}"
        );

        // Enabling LoopMode=1 sustains audio well past the 4,000-frame sample length (~83ms).
        rack.control(
            0,
            widget_index(&rack, 0, "EnableLoop"),
            None,
            1.0,
            UiModifiers::default(),
        );
        pump(&mut rack, &mut audio, 6);
        let looped = render_note(&mut rack, &mut audio, 60, 100, 40);
        let tail = &looped[looped.len() - 1024..];
        assert!(
            rms(tail) > 0.15,
            "looped sample should still sound past 4000 frames; tail rms = {}",
            rms(tail)
        );

        // Dynamic insertEffect updates live plan & group inserts cleanly.
        rack.control(
            0,
            widget_index(&rack, 0, "SwapFx"),
            None,
            1.0,
            UiModifiers::default(),
        );
        pump(&mut rack, &mut audio, 6);
        let plan = rack.parts()[0].as_ref().unwrap().plan.as_ref().unwrap();
        assert!(matches!(
            plan.groups[0]
                .inserts
                .first()
                .and_then(Option::as_ref)
                .map(|e| &e.kind),
            Some(ir::EffectKind::Shaper(_))
        ));
    }

    #[test]
    fn four_sound_independent_replacement_keeps_other_layers_and_saves_state() {
        let root = make_temp_dir("four-sounds");
        let freqs = [200.0, 300.0, 400.0, 500.0, 600.0, 700.0, 800.0, 900.0];
        for (i, &f) in freqs.iter().enumerate() {
            write_sine_wav(
                &root.join(format!("Samples/s{i}.wav")),
                f,
                0.5,
                12_000,
                &[],
                None,
            );
        }

        let uvip = root.join("FourSounds.uvip");
        let xml = r#"<UVI4><Program Name="FourSounds">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        loaded = { "s0", "s1", "s2", "s3" }
        function onSave()
            return { loaded = loaded }
        end
        function onLoad(s)
            if s and s.loaded then loaded = s.loaded end
        end
        for i = 1, 4 do
            local btn = Button("Replace_" .. i)
            btn.changed = function()
                local next_name = "s" .. tostring(i + 3)
                local osc = Program.layers[i].keygroups[1].oscillators[1]
                loadSample(osc, "Samples/" .. next_name .. ".wav", function(t)
                    if t.success then loaded[i] = next_name end
                end)
            end
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers>
        <Layer Name="L1"><Keygroups><Keygroup Name="K1" LowKey="48" HighKey="48"><Oscillators><SamplePlayer SamplePath="Samples/s0.wav" BaseNote="48"/></Oscillators></Keygroup></Keygroups></Layer>
        <Layer Name="L2"><Keygroups><Keygroup Name="K2" LowKey="52" HighKey="52"><Oscillators><SamplePlayer SamplePath="Samples/s1.wav" BaseNote="52"/></Oscillators></Keygroup></Keygroups></Layer>
        <Layer Name="L3"><Keygroups><Keygroup Name="K3" LowKey="55" HighKey="55"><Oscillators><SamplePlayer SamplePath="Samples/s2.wav" BaseNote="55"/></Oscillators></Keygroup></Keygroups></Layer>
        <Layer Name="L4"><Keygroups><Keygroup Name="K4" LowKey="60" HighKey="60"><Oscillators><SamplePlayer SamplePath="Samples/s3.wav" BaseNote="60"/></Oscillators></Keygroup></Keygroups></Layer>
      </Layers>
    </Program></UVI4>"#;
        std::fs::write(&uvip, xml).expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 4);

        let keys = [48u8, 52, 55, 60];
        let sample_ptrs = |rack: &Rack| -> Vec<usize> {
            let plan = rack.parts()[0].as_ref().unwrap().plan.as_ref().unwrap();
            (0..4u32)
                .map(|g| {
                    let z = plan.zones.iter().find(|z| z.group == g).expect("zone");
                    Arc::as_ptr(&z.region.sample) as usize
                })
                .collect()
        };

        let initial_ptrs = sample_ptrs(&rack);
        let mut current_ptrs = initial_ptrs.clone();

        // Replace each of the 4 sounds one by one and verify isolation.
        for slot in 0..4usize {
            let btn = widget_index(&rack, 0, &format!("Replace_{}", slot + 1));
            rack.control(0, btn, None, 1.0, UiModifiers::default());
            pump(&mut rack, &mut audio, 10);

            let next_ptrs = sample_ptrs(&rack);
            assert_ne!(
                next_ptrs[slot],
                current_ptrs[slot],
                "sound {} sample pointer did not change",
                slot + 1
            );
            for other in 0..4usize {
                if other != slot {
                    assert_eq!(
                        next_ptrs[other],
                        current_ptrs[other],
                        "replacing sound {} unexpectedly mutated sound {}",
                        slot + 1,
                        other + 1
                    );
                }
            }
            current_ptrs = next_ptrs;

            let expected_hz = freqs[slot + 4];
            let rendered = render_note(&mut rack, &mut audio, keys[slot], 100, 20);
            let got_hz = estimate_hz_rate(&rendered);
            assert!(
                (got_hz - expected_hz).abs() < 35.0,
                "sound {} expected ~{expected_hz} Hz, got {got_hz}",
                slot + 1
            );
        }

        // Saved state reflects all 4 replacements.
        pump(&mut rack, &mut audio, 8);
        let saved = rack.saved_scripts(0);
        let joined = saved
            .iter()
            .flat_map(|s| s.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        for expected in ["s4", "s5", "s6", "s7"] {
            assert!(
                joined.contains(expected),
                "saved state missing {expected}: {joined}"
            );
        }
    }

    #[test]
    fn augmented_orchestra_real_four_sound_replacement_when_installed() {
        let Some(path) = std::env::var_os("KONTRA_UVI_TEST_PRESET").map(std::path::PathBuf::from)
        else {
            // silent-skip-ok: optional local commercial UVI bank via env var, absent on CI
            eprintln!("skipped: KONTRA_UVI_TEST_PRESET unset");
            return;
        };
        if !path.ancestors().any(Path::is_file) {
            // silent-skip-ok: optional local commercial UVI bank, absent on CI
            eprintln!("skipped: no {}", path.display());
            return;
        }

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &path).expect("load Augmented Orchestra");
        // Advance > 100ms of audio so startup onLoad wait(50) echo completes cleanly.
        pump(&mut rack, &mut audio, 40);

        // Helper: snapshot Arc<Sample> pointers per layer (97 keygroups per layer in AO).
        let layer_ptrs = |rack: &Rack| -> [Vec<usize>; 4] {
            let plan = rack.parts()[0].as_ref().unwrap().plan.as_ref().unwrap();
            let groups_per_layer = (plan.groups.len() / 4).max(1) as u32;
            std::array::from_fn(|layer| {
                let lo = layer as u32 * groups_per_layer;
                let hi = lo + groups_per_layer;
                plan.zones
                    .iter()
                    .filter(|z| z.group >= lo && z.group < hi)
                    .map(|z| Arc::as_ptr(&z.region.sample) as usize)
                    .collect()
            })
        };

        let base_ptrs = layer_ptrs(&rack);
        let base_audio = render_note(&mut rack, &mut audio, 60, 100, 40);
        let base_rms = rms(&base_audio);
        assert!(
            base_rms > 1e-4,
            "Augmented Orchestra baseline should be audible (rms={base_rms})"
        );

        // Locate a real replacement LayerButton_<id>_<cat>_<inst> for each of the 4 layers.
        let pick_button = |rack: &Rack, layer_id: usize| -> Option<(usize, String)> {
            let view = rack.parts()[0].as_ref()?.view.as_ref()?;
            let prefix = format!("LayerButton_{layer_id}_");
            // Pick a button that is NOT currently selected (value == 0) in a different category/articulation.
            view.tree()
                .widgets
                .iter()
                .enumerate()
                .find(|(_, w)| {
                    w.name.starts_with(&prefix)
                        && !matches!(w.value, Some(UiValue::Integer(v)) if v != 0)
                        && !matches!(w.value, Some(UiValue::Real(v)) if v >= 0.5)
                })
                .map(|(i, w)| (i, w.name.clone()))
        };

        let mut prev_ptrs = base_ptrs.clone();
        let mut swapped_layers = 0usize;
        for layer_idx in 0..4usize {
            let Some((w_idx, w_name)) = pick_button(&rack, layer_idx + 1) else {
                continue;
            };
            rack.control(0, w_idx, None, 1.0, UiModifiers::default());
            // AO Layer:load runs wait(50) (~10 blocks at 256/48k) then loads ~1,746 oscillators.
            pump(&mut rack, &mut audio, 60);

            let next_ptrs = layer_ptrs(&rack);
            let changed = next_ptrs[layer_idx]
                .iter()
                .zip(&prev_ptrs[layer_idx])
                .filter(|(a, b)| a != b)
                .count();
            assert!(
                changed > 0,
                "layer {} ({w_name}) had 0 replaced zone sample pointers after runtime swap!",
                layer_idx + 1
            );
            for other in 0..4usize {
                if other != layer_idx {
                    assert_eq!(
                        next_ptrs[other],
                        prev_ptrs[other],
                        "replacing AO layer {} unexpectedly altered layer {}",
                        layer_idx + 1,
                        other + 1
                    );
                }
            }
            prev_ptrs = next_ptrs;
            swapped_layers += 1;
        }
        assert_eq!(
            swapped_layers, 4,
            "expected to replace all 4 Augmented Orchestra sound layers"
        );

        // Render note 60 again after replacing all 4 layers and verify audible audio genuinely changed!
        let new_audio = render_note(&mut rack, &mut audio, 60, 100, 40);
        let new_rms = rms(&new_audio);
        assert!(
            new_rms > 1e-4,
            "Augmented Orchestra after 4-sound replacement should still be audible (rms={new_rms})"
        );
        let diff_rms = {
            let n = base_audio.len().min(new_audio.len());
            let sum: f64 = base_audio[..n]
                .iter()
                .zip(&new_audio[..n])
                .map(|(&a, &b)| {
                    let d = f64::from(a - b);
                    d * d
                })
                .sum();
            (sum / n.max(1) as f64).sqrt()
        };
        assert!(
            diff_rms > 1e-4,
            "rendered audio must genuinely differ after replacing all 4 AO sounds (diff_rms={diff_rms})"
        );

        // Saved script state reflects the replaced layers (no longer all Bartok).
        pump(&mut rack, &mut audio, 12);
        let saved = rack.saved_scripts(0);
        let state_blob = saved
            .iter()
            .flat_map(|s| s.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            state_blob.contains("loadedLayer"),
            "expected saved AO script state to contain loadedLayer entries"
        );
        assert!(
            !state_blob.contains("Bartok"),
            "expected saved AO script state to reflect all 4 replaced layers (no Bartok remaining)"
        );
    }

    fn verify_empty_chain_live_effect_growth(tag: &str, target_expr: &str) {
        let root = make_temp_dir(tag);
        write_sine_wav(
            &root.join("Samples/tone_2000.wav"),
            2000.0,
            0.75,
            24_000,
            &[],
            None,
        );

        let uvip = root.join("EmptyChain.uvip");
        let xml = format!(
            r#"<UVI4><Program Name="EmptyChain">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local target = {target_expr}
        local ws, lp
        local b_add_ws = Button("AddWS")
        b_add_ws.changed = function()
            ws = target:insertEffect("WaveShaper", 1)
            ws:setParameter("Mode", 2)
            ws:setParameter("Amount", 0.5)
            ws:setParameter("Mix", 1.0)
        end
        local b_add_lp = Button("AddLP")
        b_add_lp.changed = function()
            lp = target:insertEffect("OnePole", 2)
            lp:setParameter("Freq", 300)
            lp:setParameter("Mode", 0)
        end
        local b_move = Button("MoveLPFirst")
        b_move.changed = function()
            target:moveEffect(2, 1)
        end
        local b_clear = Button("ClearFx")
        b_clear.changed = function()
            target:removeEffect(1)
            target:removeEffect(1)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers><Layer Name="L1"><Keygroups>
        <Keygroup Name="KG1" LowKey="0" HighKey="127">
          <Oscillators><SamplePlayer SamplePath="Samples/tone_2000.wav" BaseNote="60"/></Oscillators>
        </Keygroup>
      </Keygroups></Layer></Layers>
    </Program></UVI4>"#
        );
        std::fs::write(&uvip, xml).expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 4);

        // 1. Baseline: initially 0 inserts everywhere -> clean 2000 Hz sine, negligible 6000 Hz 3rd harmonic.
        let base = render_note(&mut rack, &mut audio, 60, 100, 16);
        let base_win = &base[1024..3072];
        let base_rms = rms(base_win);
        let base_f1 = dft_mag(base_win, 2000.0);
        let base_f3 = dft_mag(base_win, 6000.0);
        assert!(base_rms > 1e-3, "{tag}: baseline silent ({base_rms})");
        assert!(
            base_f3 / base_f1.max(1e-9) < 0.01,
            "{tag}: baseline should be clean sine, f3/f1 = {}",
            base_f3 / base_f1
        );

        // 2. insertEffect("WaveShaper") on initially empty chain -> audible odd-harmonic distortion.
        let spills_before = kontra_lua::alloc::spills();
        rack.control(
            0,
            widget_index(&rack, 0, "AddWS"),
            None,
            1.0,
            UiModifiers::default(),
        );
        pump(&mut rack, &mut audio, 8);
        let ws_audio = render_note(&mut rack, &mut audio, 60, 100, 16);
        let ws_win = &ws_audio[1024..3072];
        let ws_f1 = dft_mag(ws_win, 2000.0);
        let ws_f3 = dft_mag(ws_win, 6000.0);
        let ws_thd = ws_f3 / ws_f1.max(1e-9);
        assert!(
            ws_thd > 0.10,
            "{tag}: WaveShaper inserted into empty chain must audibly distort (f3/f1={ws_thd:.4}, f1={ws_f1:.4}, f3={ws_f3:.4})"
        );

        // 3. insertEffect("OnePole", 2) with Freq=300 AFTER WaveShaper -> strong lowpass roll-off.
        rack.control(
            0,
            widget_index(&rack, 0, "AddLP"),
            None,
            1.0,
            UiModifiers::default(),
        );
        pump(&mut rack, &mut audio, 8);
        let ws_then_lp = render_note(&mut rack, &mut audio, 60, 100, 16);
        let ws_lp_win = &ws_then_lp[1024..3072];
        let ws_lp_rms = rms(ws_lp_win);
        let ws_lp_f1 = dft_mag(ws_lp_win, 2000.0);
        let ws_lp_f3 = dft_mag(ws_lp_win, 6000.0);
        let ws_lp_ratio = ws_lp_f3 / ws_lp_f1.max(1e-9);
        assert!(
            ws_lp_rms < rms(ws_win) * 0.35,
            "{tag}: OnePole(300Hz) must strongly roll off 2kHz signal (before={}, after={ws_lp_rms})",
            rms(ws_win)
        );

        // 4. moveEffect(2, 1): OnePole(300Hz) BEFORE WaveShaper -> order changes nonlinear output!
        // Putting OnePole before WaveShaper attenuates input before tanh, leaving post-shaper
        // harmonics unfiltered (higher f3/f1 ratio or higher overall level than post-filtered tanh).
        rack.control(
            0,
            widget_index(&rack, 0, "MoveLPFirst"),
            None,
            1.0,
            UiModifiers::default(),
        );
        pump(&mut rack, &mut audio, 8);
        let lp_then_ws = render_note(&mut rack, &mut audio, 60, 100, 16);
        let lp_ws_win = &lp_then_ws[1024..3072];
        let lp_ws_f1 = dft_mag(lp_ws_win, 2000.0);
        let lp_ws_f3 = dft_mag(lp_ws_win, 6000.0);
        let lp_ws_ratio = lp_ws_f3 / lp_ws_f1.max(1e-9);
        let order_diff = (rms(lp_ws_win) - ws_lp_rms).abs() + (lp_ws_ratio - ws_lp_ratio).abs();
        assert!(
            order_diff > 0.03,
            "{tag}: moveEffect(2, 1) must audibly change WaveShaper/OnePole order (ws->lp rms={ws_lp_rms:.4} f3/f1={ws_lp_ratio:.4} vs lp->ws rms={:.4} f3/f1={lp_ws_ratio:.4})",
            rms(lp_ws_win)
        );

        // 5. removeEffect(1) twice -> clean baseline audio restored!
        rack.control(
            0,
            widget_index(&rack, 0, "ClearFx"),
            None,
            1.0,
            UiModifiers::default(),
        );
        pump(&mut rack, &mut audio, 8);
        let restored = render_note(&mut rack, &mut audio, 60, 100, 16);
        let rest_win = &restored[1024..3072];
        let rest_rms = rms(rest_win);
        let rest_f1 = dft_mag(rest_win, 2000.0);
        let rest_f3 = dft_mag(rest_win, 6000.0);
        assert!(
            (rest_rms - base_rms).abs() < base_rms * 0.05,
            "{tag}: removeEffect must restore baseline level (base={base_rms:.4}, restored={rest_rms:.4})"
        );
        assert!(
            rest_f3 / rest_f1.max(1e-9) < 0.01,
            "{tag}: removeEffect must remove distortion harmonics (f3/f1={:.4})",
            rest_f3 / rest_f1
        );

        assert_eq!(
            kontra_lua::alloc::spills(),
            spills_before,
            "{tag}: dynamic insertEffect/moveEffect/removeEffect spilled Luau audio arena"
        );
    }

    #[test]
    fn live_empty_chain_effect_growth_remove_and_reorder_on_keygroup_bus_and_program() {
        verify_empty_chain_live_effect_growth("empty-kg", "Program.layers[1].keygroups[1]");
        verify_empty_chain_live_effect_growth("empty-bus", "Program.layers[1]");
        verify_empty_chain_live_effect_growth("empty-prog", "Program");
    }

    /// Which of the 128 keys `ranges` cover.
    fn covered(ranges: &[(u8, u8)]) -> Vec<bool> {
        (0..=127u8)
            .map(|k| ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&k)))
            .collect()
    }

    #[test]
    fn the_keyboard_plays_exactly_the_keygroups_of_every_layer_and_follows_a_mapping_swap() {
        let root = make_temp_dir("keyboard-zones");
        write_sine_wav(&root.join("Samples/s.wav"), 220.0, 0.8, 4_096, &[], None);
        // Two layers, with a gap between their keygroups and one inside the
        // first; the mapping the script loads covers other keys.
        let layers: [&[(u8, u8)]; 2] = [&[(24, 35), (40, 47)], &[(60, 72), (70, 84)]];
        let swapped: &[(u8, u8)] = &[(48, 59), (90, 96)];
        let keygroups = |ranges: &[(u8, u8)]| -> String {
            (ranges.iter())
            .map(|(lo, hi)| {
                format!(
                    r#"<Keygroup LowKey="{lo}" HighKey="{hi}"><Oscillators>
                    <SamplePlayer SamplePath="Samples/s.wav" BaseNote="60"/></Oscillators></Keygroup>"#
                )
            })
            .collect()
        };
        let map = format!(
            "<Program><Layers><Layer><Keygroups>{}</Keygroups></Layer></Layers></Program>",
            keygroups(swapped)
        );
        std::fs::write(root.join("map.xml"), map).expect("write mapping");
        let layer_xml: String = (layers.iter().enumerate())
            .map(|(n, r)| {
                format!(
                    r#"<Layer Name="L{n}"><Keygroups>{}</Keygroups></Layer>"#,
                    keygroups(r)
                )
            })
            .collect();
        let xml = format!(
            r##"<UVI4><Program Name="Zones">
      <Scripts><ScriptProcessor Name="Main" Bypass="0"><script><![CDATA[
        local osc = Program.layers[1].keygroups[1].oscillators[1]
        local done = Label("Done")
        setKeyColour(30, "red")
        setKeyColour(50, "#00FFFFFF")
        setKeyColour(40, "#00000000")
        Button("LoadMap").changed = function()
            osc:loadMapping("map.xml", function(t) done.text = tostring(t.success) end)
        end
      ]]></script></ScriptProcessor></Scripts>
      <Layers>{layer_xml}</Layers>
    </Program></UVI4>"##
        );
        let uvip = root.join("Zones.uvip");
        std::fs::write(&uvip, xml).expect("write uvip");

        let (mut rack, mut audio) = new_rack();
        rack.load(0, &uvip).expect("load uvip");
        pump(&mut rack, &mut audio, 4);
        let part = |rack: &Rack| rack.parts()[0].as_ref().expect("part").played_keys();
        let all: Vec<(u8, u8)> = layers.concat();
        assert_eq!(
            covered(&part(&rack)),
            covered(&all),
            "every key a keygroup covers plays, no other"
        );

        // The script's colours reach the keyboard as it gave them.
        let tree = rack.parts()[0]
            .as_ref()
            .and_then(|p| p.view.as_ref())
            .expect("view")
            .tree();
        let colour = |k: u8| tree.keybed.iter().find(|e| e.0 == k).map(|e| e.1);
        let rgba = |r, g, b, a| Some(kontra_ui_model::Rgba { r, g, b, a });
        assert_eq!(colour(30), rgba(255, 0, 0, 255));
        assert_eq!(colour(50), rgba(255, 255, 255, 0));
        assert_eq!(colour(40), rgba(0, 0, 0, 0));
        assert_eq!(tree.keybed.len(), 3, "only the keys the script coloured");

        // A live mapping swap replaces the first layer's first keygroup's zones.
        let w = widget_index(&rack, 0, "LoadMap");
        rack.control(0, w, None, 1.0, UiModifiers::default());
        pump(&mut rack, &mut audio, 10);
        let now: Vec<(u8, u8)> = (swapped.iter().chain(&layers[0][1..]).chain(layers[1]))
            .copied()
            .collect();
        assert_eq!(
            covered(&part(&rack)),
            covered(&now),
            "the keyboard follows the swap"
        );
    }
}
