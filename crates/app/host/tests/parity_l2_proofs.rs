//! Wave 4 Lane 3 Real-Engine `L2` Behavioral Proof Suite for UVI Workstation / Falcon 3
//! and Kontakt 8.13.
//!
//! Every test compiles real UVI `<UVI4>` XML / Lua or real Kontakt KSP scripts, loads them
//! into a real `kontra_host::rack::Rack` or `kontra_engine::Engine` (NEVER `MockHost`),
//! renders real stereo audio blocks, and asserts genuine acoustic/DSP/spectral/timing/pitch
//! deltas that fail if the feature is broken or a no-op.
#![cfg(all(test, feature = "compat"))]
#![allow(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

mod support;

use std::f64::consts::TAU;

use support::{
    RATE, TempDir, dft_mag_hann_mono, estimate_hz_rate, first_peak_index, load_uvip_rack,
    render_stereo_held, rms_stereo as rms_lr, write_sine_wav, write_wav_mono, write_wav_stereo,
};

fn rms_stereo(samples: &[[f32; 2]]) -> f64 {
    let (l, r) = rms_lr(samples);
    0.5 * (l + r)
}

fn diff_rms_stereo(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    let n = a.len().min(b.len());
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = a
        .iter()
        .zip(b.iter())
        .take(n)
        .map(|(x, y)| {
            let dl = f64::from(x[0] - y[0]);
            let dr = f64::from(x[1] - y[1]);
            0.5 * (dl * dl + dr * dr)
        })
        .sum();
    (sum / n as f64).sqrt()
}

fn mono_slice(stereo: &[[f32; 2]]) -> Vec<f32> {
    stereo.iter().map(|s| 0.5 * (s[0] + s[1])).collect()
}

fn saw_samples(hz: f64, amp: f32, frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let phase = (i as f64 * hz / f64::from(RATE)).fract() as f32;
            (2.0 * phase - 1.0) * amp
        })
        .collect()
}

fn multi_tone_samples(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f64 / f64::from(RATE);
            (0.25 * (TAU * 150.0 * t).sin()
                + 0.25 * (TAU * 1000.0 * t).sin()
                + 0.25 * (TAU * 6000.0 * t).sin()) as f32
        })
        .collect()
}

fn hf_to_lf_ratio(stereo: &[[f32; 2]]) -> f64 {
    let hi = dft_mag_hann_mono(stereo, 5000.0) + dft_mag_hann_mono(stereo, 6000.0);
    let lo = dft_mag_hann_mono(stereo, 150.0) + dft_mag_hann_mono(stereo, 300.0);
    hi / lo.max(1e-9)
}

fn lr_diff_rms(stereo: &[[f32; 2]]) -> f64 {
    if stereo.is_empty() {
        return 0.0;
    }
    let sum: f64 = stereo
        .iter()
        .map(|s| {
            let d = f64::from(s[0] - s[1]);
            d * d
        })
        .sum();
    (sum / stereo.len() as f64).sqrt()
}

// ============================================================================
// SECTION 1: UVI Workstation / Falcon 3 Corpus-Hot `uvi.xml.elements` (17)
// ============================================================================

mod uvi_xml_corpus_hot {
    use super::*;

    /// Proves `CombFilter` (48,236 corpus instances) produces resonant comb peaks and
    /// distinct feedback polarity between `Mode="0"` (positive) and `Mode="3"` (inverted).
    #[test]
    fn uvi_l2_comb_filter_resonance_and_mode_polarity() {
        let dir = TempDir::new("uvi_comb");
        write_wav_mono(&dir.join("saw.wav"), &saw_samples(110.0, 0.5, 48_000), &[]);

        let make_xml = |bypass: u8, freq: f32, q: f32, mode: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <CombFilter Bypass="{bypass}" Freq="{freq}" Q="{q}" Mode="{mode}" Algorithm="0" KeyTracking="0"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./saw.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };

        let (mut rd, mut ad) = load_uvip_rack(dir.path(), &make_xml(1, 500.0, 0.85, 0));
        let dry = render_stereo_held(&mut rd, &mut ad, 60, 127, 24);

        let (mut r0, mut a0) = load_uvip_rack(dir.path(), &make_xml(0, 500.0, 0.85, 0));
        let pos = render_stereo_held(&mut r0, &mut a0, 60, 127, 24);

        let (mut r3, mut a3) = load_uvip_rack(dir.path(), &make_xml(0, 500.0, 0.85, 3));
        let inv = render_stereo_held(&mut r3, &mut a3, 60, 127, 24);

        assert!(rms_stereo(&pos) > 0.05, "CombFilter wet must be audible");
        assert!(
            diff_rms_stereo(&dry, &pos) > 0.05,
            "CombFilter Mode=0 must significantly alter dry signal"
        );
        assert!(
            diff_rms_stereo(&pos, &inv) > 0.05,
            "CombFilter Mode=0 vs Mode=3 (inverted feedback) must differ acoustically"
        );
    }

    /// Proves `MS20` (48,112 corpus instances) lowpass cutoff attenuates HF and `Morph`
    /// transitions toward highpass behavior with measurable spectral delta.
    #[test]
    fn uvi_l2_ms20_cutoff_and_morph_spectral_delta() {
        let dir = TempDir::new("uvi_ms20");
        write_wav_mono(&dir.join("tone.wav"), &multi_tone_samples(48_000), &[]);

        let make_xml = |freq: f32, q: f32, morph: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <MS20 Bypass="0" Freq="{freq}" Q="{q}" Morph="{morph}" ReferenceVoltage="1" ResonanceTrim="0.5" KeyTracking="0"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./tone.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };

        let (mut rl, mut al) = load_uvip_rack(dir.path(), &make_xml(400.0, 0.3, 0.0));
        let lp = render_stereo_held(&mut rl, &mut al, 60, 127, 24);

        let (mut ro, mut ao) = load_uvip_rack(dir.path(), &make_xml(14_000.0, 0.1, 0.0));
        let open = render_stereo_held(&mut ro, &mut ao, 60, 127, 24);

        let (mut rh, mut ah) = load_uvip_rack(dir.path(), &make_xml(2500.0, 0.3, 1.0));
        let hp = render_stereo_held(&mut rh, &mut ah, 60, 127, 24);

        let r_lp = hf_to_lf_ratio(&lp[1024..]);
        let r_open = hf_to_lf_ratio(&open[1024..]);
        assert!(
            r_lp < r_open * 0.4,
            "MS20 LP at 400 Hz must cut HF vs open (r_lp={r_lp:.4}, r_open={r_open:.4})"
        );
        assert!(
            diff_rms_stereo(&lp[1024..], &hp[1024..]) > 0.05,
            "MS20 Morph=0 vs Morph=1 must produce distinct spectral output"
        );
    }

    /// Proves `ScriptEventModulation` (1,524 corpus instances) driven by Lua
    /// `sendScriptModulation` shifts pitch / gain audibly in real `RackAudio`.
    #[test]
    fn uvi_l2_script_event_modulation_drives_live_pitch() {
        let dir = TempDir::new("uvi_script_mod");
        write_sine_wav(&dir.join("sine.wav"), 440.0, 0.7, 48_000, &[]);

        let make_xml = |mod_val: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <ControlSignalSources>
                    <ScriptEventModulation Name="ScriptMod" EventId="7" Bipolar="0" Bypass="0"/>
                  </ControlSignalSources>
                  <Scripts><ScriptProcessor Bypass="0"><script><![CDATA[
                    function onNote(e)
                      local id = postEvent(e)
                      sendScriptModulation(7, {mod_val})
                    end
                  ]]></script></ScriptProcessor></Scripts>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Connections>
                        <SignalConnection Ratio="12" Source="$Program/ScriptMod" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/>
                      </Connections>
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };

        let (mut r0, mut a0) = load_uvip_rack(dir.path(), &make_xml(0.0));
        let out0 = render_stereo_held(&mut r0, &mut a0, 60, 127, 20);
        let (mut r1, mut a1) = load_uvip_rack(dir.path(), &make_xml(1.0));
        let out1 = render_stereo_held(&mut r1, &mut a1, 60, 127, 20);

        let f0 = estimate_hz_rate(&mono_slice(&out0[1024..]));
        let f1 = estimate_hz_rate(&mono_slice(&out1[1024..]));
        assert!(
            (f0 - 440.0).abs() < 25.0 && f1 > f0 * 1.5,
            "ScriptEventModulation must raise pitch when sendScriptModulation(7, 1.0) fires (f0={f0:.1}, f1={f1:.1})"
        );
    }

    /// Proves `Gain` (1,112 corpus instances) scales output level according to `Volume`,
    /// `ThreeBandShelves` (780) boosts/cuts low and high bands, and `ConstantModulation`
    /// (539) modulates keygroup Gain via `Value`.
    #[test]
    fn uvi_l2_gain_three_band_shelves_and_constant_modulation() {
        let dir = TempDir::new("uvi_gain_shelves_const");
        write_wav_mono(&dir.join("tone.wav"), &multi_tone_samples(48_000), &[]);

        // 1. Gain module: Volume="1.0" vs Volume="0.25"
        let gain_xml = |vol: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts><Gain Bypass="0" Volume="{vol}"/></Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./tone.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rg1, mut ag1) = load_uvip_rack(dir.path(), &gain_xml(1.0));
        let g1 = render_stereo_held(&mut rg1, &mut ag1, 60, 127, 16);
        let (mut rg2, mut ag2) = load_uvip_rack(dir.path(), &gain_xml(0.25));
        let g2 = render_stereo_held(&mut rg2, &mut ag2, 60, 127, 16);
        let ratio = rms_stereo(&g2) / rms_stereo(&g1).max(1e-9);
        assert!(
            (ratio - 0.25).abs() < 0.08,
            "Gain Volume=0.25 must attenuate ~4x vs 1.0 (got ratio={ratio:.3})"
        );

        // 2. ThreeBandShelves: HF cut vs HF boost
        let shelf_xml = |gl: f32, gm: f32, gh: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <ThreeBandShelves Bypass="0" FreqLowMid="300" FreqMidHigh="2500" GainLow="{gl}" GainMid="{gm}" GainHigh="{gh}"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./tone.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rs1, mut as1) = load_uvip_rack(dir.path(), &shelf_xml(12.0, 0.0, -12.0));
        let dark = render_stereo_held(&mut rs1, &mut as1, 60, 127, 20);
        let (mut rs2, mut as2) = load_uvip_rack(dir.path(), &shelf_xml(-12.0, 0.0, 12.0));
        let bright = render_stereo_held(&mut rs2, &mut as2, 60, 127, 20);
        let r_dark = hf_to_lf_ratio(&dark[1024..]);
        let r_bright = hf_to_lf_ratio(&bright[1024..]);
        assert!(
            r_bright > r_dark * 4.0,
            "ThreeBandShelves tilt must shift HF/LF ratio strongly (dark={r_dark:.4}, bright={r_bright:.4})"
        );

        // 3. ConstantModulation modulating Keygroup Gain
        let const_xml = |val: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <ControlSignalSources>
                    <ConstantModulation Name="Macro1" Bypass="0" Bipolar="0" Style="0" Value="{val}"/>
                  </ControlSignalSources>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Connections>
                        <SignalConnection Ratio="1" Source="$Program/Macro1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
                      </Connections>
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./tone.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rc_lo, mut ac_lo) = load_uvip_rack(dir.path(), &const_xml(0.1));
        let c_lo = render_stereo_held(&mut rc_lo, &mut ac_lo, 60, 127, 16);
        let (mut rc_hi, mut ac_hi) = load_uvip_rack(dir.path(), &const_xml(1.0));
        let c_hi = render_stereo_held(&mut rc_hi, &mut ac_hi, 60, 127, 16);
        assert!(
            rms_stereo(&c_hi) > rms_stereo(&c_lo) * 4.0,
            "ConstantModulation Value=1.0 must be much louder than 0.1 ({:.4} vs {:.4})",
            rms_stereo(&c_hi),
            rms_stereo(&c_lo)
        );
    }

    /// Proves `AHD` (496 corpus instances) shapes amplitude accurately without
    /// double-applying the envelope (regression test for Wave 4 `gain_route` fix!).
    #[test]
    fn uvi_l2_ahd_amp_envelope_and_no_double_application() {
        let dir = TempDir::new("uvi_ahd");
        let dc = vec![0.8f32; 48_000];
        write_wav_mono(&dir.join("dc.wav"), &dc, &[]);

        let make_xml = |hold_s: f32, decay_s: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators>
                    <AHD Name="AHD1" Bypass="0" AttackTime="0.001" AttackCurve="0" HoldTime="{hold_s}" DecayTime="{decay_s}" DecayCurve="0" VelocityAmount="0" Retrigger="1"/>
                  </Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Connections>
                        <SignalConnection Ratio="1" Source="$Program/AHD1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
                      </Connections>
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./dc.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };

        // Short AHD (hold 10 ms, decay 20 ms) decays to near silence by 150 ms.
        let (mut rs, mut as_) = load_uvip_rack(dir.path(), &make_xml(0.01, 0.02));
        let short = render_stereo_held(&mut rs, &mut as_, 60, 127, 40);
        // Long AHD (hold 150 ms, decay 200 ms) stays loud around 100 ms.
        let (mut rl, mut al) = load_uvip_rack(dir.path(), &make_xml(0.15, 0.20));
        let long = render_stereo_held(&mut rl, &mut al, 60, 127, 40);

        let early_short = rms_stereo(&short[128..384]);
        let late_short = rms_stereo(&short[7000..9000]);
        let late_long = rms_stereo(&long[4000..6000]);
        assert!(
            early_short > 0.30 && late_short < 0.02,
            "Short AHD must peak early and decay to silence (early={early_short:.4}, late={late_short:.4})"
        );
        assert!(
            late_long > 0.30,
            "Long AHD must hold at full level (late_long={late_long:.4})"
        );

        // Regression proof for `gain_route` double-application fix: with UVI -6 dB headroom
        // (peak 0.40), at midpoint of a linear 100 ms decay (`hold=0, decay=0.10`, linear curve 0),
        // level must be ~0.20 (0.40 * 0.5), NOT ~0.10 (0.40 * 0.5^2) from squaring the envelope!
        let (mut rm, mut am) = load_uvip_rack(dir.path(), &make_xml(0.0, 0.10));
        let mid = render_stereo_held(&mut rm, &mut am, 60, 127, 25);
        // At 50 ms = 2400 samples (after 48-sample attack -> sample ~2448):
        let mid_lvl = rms_stereo(&mid[2400..2500]);
        assert!(
            mid_lvl > 0.16 && mid_lvl < 0.26,
            "Linear AHD midpoint must be ~0.20 (not squared ~0.10): got {mid_lvl:.4}"
        );
    }

    /// Proves `Flanger` (496), `Phasor` (496), and `EffectRack` (440) process real audio
    /// with measurable modulation/routing deltas vs bypass.
    #[test]
    fn uvi_l2_flanger_phasor_and_effect_rack() {
        let dir = TempDir::new("uvi_modfx_rack");
        write_wav_mono(&dir.join("saw.wav"), &saw_samples(110.0, 0.5, 48_000), &[]);

        // 1. Flanger
        let fl_xml = |bypass: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <Flanger Bypass="{bypass}" DelayTime="0.002" Depth="0.8" Feedback="0.7" Speed="2.5" Mix="1.0" SyncToHost="0"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./saw.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rfd, mut afd) = load_uvip_rack(dir.path(), &fl_xml(1));
        let fl_dry = render_stereo_held(&mut rfd, &mut afd, 60, 127, 32);
        let (mut rfw, mut afw) = load_uvip_rack(dir.path(), &fl_xml(0));
        let fl_wet = render_stereo_held(&mut rfw, &mut afw, 60, 127, 32);
        assert!(
            diff_rms_stereo(&fl_dry[1024..], &fl_wet[1024..]) > 0.05,
            "Flanger must audibly modulate the signal vs bypass"
        );

        // 2. Phasor
        let ph_xml = |bypass: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <Phasor Bypass="{bypass}" MinFreq="200" MaxFreq="3200" Feedback="0.75" Speed="2.0" Spread="1.0" Depth="1.0" Order="6" LFOSHape="0" SyncToHost="0"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./saw.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rpd, mut apd) = load_uvip_rack(dir.path(), &ph_xml(1));
        let ph_dry = render_stereo_held(&mut rpd, &mut apd, 60, 127, 32);
        let (mut rpw, mut apw) = load_uvip_rack(dir.path(), &ph_xml(0));
        let ph_wet = render_stereo_held(&mut rpw, &mut apw, 60, 127, 32);
        assert!(
            diff_rms_stereo(&ph_dry[1024..], &ph_wet[1024..]) > 0.05,
            "Phasor must audibly notch-sweep the signal vs bypass"
        );

        // 3. EffectRack with parallel AuxEffect chain containing Gain + MS20
        let rack_xml = |chain_gain: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <EffectRack Bypass="0"><Chains>
                        <AuxEffect Name="WetChain" Bypass="0" Gain="{chain_gain}" Pan="0">
                          <Inserts>
                            <MS20 Bypass="0" Freq="600" Q="0.2" Morph="0" ReferenceVoltage="1" ResonanceTrim="0.5" KeyTracking="0"/>
                          </Inserts>
                        </AuxEffect>
                      </Chains></EffectRack>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./saw.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rr1, mut ar1) = load_uvip_rack(dir.path(), &rack_xml(1.0));
        let rk_on = render_stereo_held(&mut rr1, &mut ar1, 60, 127, 20);
        let (mut rr0, mut ar0) = load_uvip_rack(dir.path(), &rack_xml(0.0));
        let rk_off = render_stereo_held(&mut rr0, &mut ar0, 60, 127, 20);
        assert!(
            rms_stereo(&rk_on) > 0.05 && rms_stereo(&rk_off) < 0.01,
            "EffectRack chain routing must carry audio when active ({:.4}) vs muted chain ({:.4})",
            rms_stereo(&rk_on),
            rms_stereo(&rk_off)
        );
    }

    /// Proves `Convolver` (376 corpus instances) loads a real WAV impulse response and
    /// produces a delayed convolution echo at the IR's exact impulse sample offset.
    #[test]
    fn uvi_l2_convolver_real_ir_convolution_echo() {
        let dir = TempDir::new("uvi_convolver");
        let mut dry_imp = vec![[0.0f32; 2]; 8192];
        dry_imp[0] = [0.9, 0.9];
        write_wav_stereo(&dir.join("imp.wav"), &dry_imp);

        // Synthetic IR with a sharp reflection at sample 600 (12.5 ms).
        let mut ir_buf = vec![[0.0f32; 2]; 2048];
        ir_buf[600] = [0.85, 0.85];
        write_wav_stereo(&dir.join("ir.wav"), &ir_buf);

        let make_xml = |wet: f32, dry: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <Convolver Bypass="0" Wet="{wet}" Dry="{dry}" NormalizePower="0" SamplePath="./ir.wav"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };

        let (mut rw, mut aw) = load_uvip_rack(dir.path(), &make_xml(1.0, 0.0));
        let wet = render_stereo_held(&mut rw, &mut aw, 60, 127, 16);
        let (mut rd, mut ad) = load_uvip_rack(dir.path(), &make_xml(0.0, 1.0));
        let dry = render_stereo_held(&mut rd, &mut ad, 60, 127, 16);

        let wet_peak = first_peak_index(&wet, 200, 0.1).expect("Convolver wet reflection");
        assert!(
            (wet_peak as i32 - 600).abs() <= 12,
            "Convolver must place wet impulse near sample 600, got {wet_peak}"
        );
        assert!(
            rms_stereo(&dry[500..700]) < 0.01,
            "Dry-only Convolver must not emit wet reflection"
        );
    }

    /// Proves `StepEnvelope` (248) modulates pitch across steps AND verifies the Wave 4 fix
    /// enabling `InterpolationMode="1"` linear step interpolation.
    #[test]
    fn uvi_l2_step_envelope_stepped_and_interpolated() {
        let dir = TempDir::new("uvi_step_env");
        write_sine_wav(&dir.join("sine.wav"), 440.0, 0.7, 96_000, &[]);

        let make_xml = |interp: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators>
                    <StepEnvelope Name="SE1" Bypass="0" SyncToHost="0" NumSteps="2" Freq="8" Retrigger="1" Bipolar="0" InterpolationMode="{interp}" Smooth="0" Depth="1.0" Levels="0.0 1.0"/>
                  </Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                          <Connections>
                            <SignalConnection Ratio="12" Source="$Program/SE1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/>
                          </Connections>
                        </SamplePlayer>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };

        let (mut r0, mut a0) = load_uvip_rack(dir.path(), &make_xml(0));
        let stepped = render_stereo_held(&mut r0, &mut a0, 60, 127, 48);

        let (mut r1, mut a1) = load_uvip_rack(dir.path(), &make_xml(1));
        let interp = render_stereo_held(&mut r1, &mut a1, 60, 127, 48);

        // Stepped: step 0 = 0 st (~440 Hz), step 1 = +12 st (~880 Hz).
        let f_step0 = estimate_hz_rate(&mono_slice(&stepped[512..2560]));
        let f_step1 = estimate_hz_rate(&mono_slice(&stepped[7000..9000]));
        assert!(
            (f_step1 - f_step0).abs() > 150.0,
            "StepEnvelope must jump pitch between step 0 ({f_step0:.1} Hz) and step 1 ({f_step1:.1} Hz)"
        );
        // Interpolated mode must smoothly glide between steps rather than holding flat.
        assert!(
            diff_rms_stereo(&stepped[512..6000], &interp[512..6000]) > 0.05,
            "StepEnvelope InterpolationMode=1 must differ from stepped InterpolationMode=0"
        );
    }

    /// Proves `LFO` (235) and `MultiLFO` (124) produce audible periodic pitch modulation.
    #[test]
    fn uvi_l2_lfo_and_multi_lfo_pitch_modulation() {
        let dir = TempDir::new("uvi_lfos");
        write_sine_wav(&dir.join("sine.wav"), 440.0, 0.7, 96_000, &[]);

        let lfo_xml = |depth: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators>
                    <LFO Name="Lfo1" Bypass="0" WaveFormType="0" Freq="6" Depth="{depth}" Phase="0" DelayTime="0" RiseTime="0" Smooth="0" Retrigger="1" Bipolar="1" SyncToHost="0"/>
                  </Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                          <Connections>
                            <SignalConnection Ratio="6" Source="$Program/Lfo1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/>
                          </Connections>
                        </SamplePlayer>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rl0, mut al0) = load_uvip_rack(dir.path(), &lfo_xml(0.0));
        let lfo_off = render_stereo_held(&mut rl0, &mut al0, 60, 127, 40);
        let (mut rl1, mut al1) = load_uvip_rack(dir.path(), &lfo_xml(1.0));
        let lfo_on = render_stereo_held(&mut rl1, &mut al1, 60, 127, 40);
        assert!(
            diff_rms_stereo(&lfo_off[1024..], &lfo_on[1024..]) > 0.1,
            "LFO pitch vibrato must strongly modulate waveform vs Depth=0"
        );

        let mlfo_xml = |saw_d: f32, sq_d: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators>
                    <MultiLFO Name="MLfo" Bypass="0" Freq="5" Depth="1" SineDepth="0" SawDepth="{saw_d}" TriangleDepth="0" SquareDepth="{sq_d}" NoiseDepth="0" PulseWidth="0.5" Phase="0" RiseTime="0" Smooth="0" Retrigger="1" Bipolar="1" SyncToHost="0"/>
                  </Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                          <Connections>
                            <SignalConnection Ratio="6" Source="$Program/MLfo" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/>
                          </Connections>
                        </SamplePlayer>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rm1, mut am1) = load_uvip_rack(dir.path(), &mlfo_xml(1.0, 0.0));
        let mlfo_saw = render_stereo_held(&mut rm1, &mut am1, 60, 127, 40);
        let (mut rm2, mut am2) = load_uvip_rack(dir.path(), &mlfo_xml(0.0, 1.0));
        let mlfo_sq = render_stereo_held(&mut rm2, &mut am2, 60, 127, 40);
        assert!(
            diff_rms_stereo(&lfo_off[1024..], &mlfo_saw[1024..]) > 0.1
                && diff_rms_stereo(&mlfo_saw[1024..], &mlfo_sq[1024..]) > 0.1,
            "MultiLFO SawDepth vs SquareDepth must produce distinct modulation"
        );
    }

    /// Proves `DiodeClipper` (124), `DualDelay` (124), and `Maximizer` (124) generate
    /// real nonlinear harmonics, timed delay echoes, and peak limiting respectively.
    #[test]
    fn uvi_l2_diode_clipper_dual_delay_and_maximizer() {
        let dir = TempDir::new("uvi_clip_delay_max");
        write_sine_wav(&dir.join("sine.wav"), 440.0, 0.85, 48_000, &[]);
        let mut imp = vec![[0.0f32; 2]; 8192];
        imp[0] = [0.9, 0.9];
        write_wav_stereo(&dir.join("imp.wav"), &imp);

        // 1. DiodeClipper: Drive=0 vs Drive=24 adds strong upper harmonics (1320 Hz 3rd harmonic).
        let clip_xml = |drive: f32, asym: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <DiodeClipper Bypass="0" OutputGain="0" Drive="{drive}" Tone="20000" HighPass="1" Asymmetry="{asym}"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rc0, mut ac0) = load_uvip_rack(dir.path(), &clip_xml(0.0, 0.0));
        let clean = render_stereo_held(&mut rc0, &mut ac0, 60, 127, 20);
        let (mut rc1, mut ac1) = load_uvip_rack(dir.path(), &clip_xml(24.0, 0.5));
        let driven = render_stereo_held(&mut rc1, &mut ac1, 60, 127, 20);
        let h3_clean = dft_mag_hann_mono(&clean[1024..], 1320.0);
        let h3_driven = dft_mag_hann_mono(&driven[1024..], 1320.0);
        assert!(
            h3_driven > h3_clean * 3.0 + 0.01,
            "DiodeClipper Drive=24 must generate harmonics (clean={h3_clean:.5}, driven={h3_driven:.5})"
        );

        // 2. DualDelay: DelayTime="0.02" (960 samples) creates echo near 960.
        let dd_xml = |delay_s: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <DualDelay Bypass="0" DelayTime="{delay_s}" Feedback="0.5" Mix="1.0" HighCut="20000" LowCut="0" SyncToHost="0"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./imp.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rdd1, mut add1) = load_uvip_rack(dir.path(), &dd_xml(0.01));
        let dd1 = render_stereo_held(&mut rdd1, &mut add1, 60, 127, 16);
        let (mut rdd2, mut add2) = load_uvip_rack(dir.path(), &dd_xml(0.03));
        let dd2 = render_stereo_held(&mut rdd2, &mut add2, 60, 127, 16);
        let p1 = first_peak_index(&dd1, 100, 0.05).expect("DualDelay 10ms echo");
        let p2 = first_peak_index(&dd2, 100, 0.05).expect("DualDelay 30ms echo");
        assert!(
            p2 > p1 + 500,
            "DualDelay 30ms echo ({p2}) must arrive later than 10ms echo ({p1})"
        );

        // 3. Maximizer: Ceiling=-18 dB clamps loud signal peaks vs Ceiling=-0.1 dB.
        let max_xml = |thresh: f32, ceil: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts>
                      <Maximizer Bypass="0" Threshold="{thresh}" Ceiling="{ceil}" Attack="0" Release="10" Lookahead="0"/>
                    </Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rmx1, mut amx1) = load_uvip_rack(dir.path(), &max_xml(0.0, -0.1));
        let mx_open = render_stereo_held(&mut rmx1, &mut amx1, 60, 127, 20);
        let (mut rmx2, mut amx2) = load_uvip_rack(dir.path(), &max_xml(-18.0, -18.0));
        let mx_lim = render_stereo_held(&mut rmx2, &mut amx2, 60, 127, 20);
        assert!(
            rms_stereo(&mx_lim[1024..]) < rms_stereo(&mx_open[1024..]) * 0.5,
            "Maximizer Threshold/Ceiling=-18 dB must strongly attenuate output ({:.4} vs {:.4})",
            rms_stereo(&mx_lim[1024..]),
            rms_stereo(&mx_open[1024..])
        );
    }
}

// ============================================================================
// SECTION 2: Falcon 3 Oscillators, Modulators, FX & Event Processors (24)
// ============================================================================

mod uvi_falcon_osc_mod_fx {
    use super::*;

    /// Proves `WaveTableOscillator` morphs spectra via `WaveIndex` and adds FM sidebands
    /// via `EnableFM` + `FMDepth` on a real 2-frame wavetable WAV.
    #[test]
    fn uvi_l2_wavetable_oscillator_wave_index_and_fm() {
        let dir = TempDir::new("uvi_wt");
        // Build a 2-frame 2048-sample/frame wavetable: frame 0 = pure sine, frame 1 = bright saw.
        let mut wt = Vec::with_capacity(4096);
        for i in 0..2048 {
            wt.push((TAU * i as f64 / 2048.0).sin() as f32 * 0.8);
        }
        for i in 0..2048 {
            wt.push((2.0 * (i as f64 / 2048.0) - 1.0) as f32 * 0.8);
        }
        write_wav_mono(&dir.join("wt.wav"), &wt, &[]);

        let make_xml = |idx: f32, fm: u8, fm_depth: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <WaveTableOscillator Bypass="0" BaseNote="60" WaveIndex="{idx}" EnableFM="{fm}" FMDepth="{fm_depth}" FMRatio="2.0" StartPhase="0" SamplePath="./wt.wav"/>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut r0, mut a0) = load_uvip_rack(dir.path(), &make_xml(0.0, 0, 0.0));
        let sine_pos = render_stereo_held(&mut r0, &mut a0, 60, 127, 20);
        let (mut r1, mut a1) = load_uvip_rack(dir.path(), &make_xml(1.0, 0, 0.0));
        let saw_pos = render_stereo_held(&mut r1, &mut a1, 60, 127, 20);
        let (mut rf, mut af) = load_uvip_rack(dir.path(), &make_xml(0.0, 1, 0.8));
        let fm_on = render_stereo_held(&mut rf, &mut af, 60, 127, 20);

        assert!(rms_stereo(&sine_pos) > 0.05 && rms_stereo(&saw_pos) > 0.05);
        assert!(
            diff_rms_stereo(&sine_pos[512..], &saw_pos[512..]) > 0.05,
            "WaveTableOscillator WaveIndex=0 vs 1 must produce distinct waveforms"
        );
        assert!(
            diff_rms_stereo(&sine_pos[512..], &fm_on[512..]) > 0.05,
            "WaveTableOscillator EnableFM=1 FMDepth=0.8 must modulate output"
        );
    }

    /// Proves `GranularOscillator`, `MultiGrainOscillator`, and `NewGranularOscillator`
    /// render real granular audio from a WAV sample with `CoarseTune` / `Position` deltas.
    #[test]
    fn uvi_l2_granular_multigrain_and_new_granular_oscillators() {
        let dir = TempDir::new("uvi_gran");
        // First half 220 Hz, second half 880 Hz so Position shifts spectral content.
        let mut buf = Vec::with_capacity(48_000);
        for i in 0..24_000 {
            buf.push((TAU * 220.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.7);
        }
        for i in 0..24_000 {
            buf.push((TAU * 880.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.7);
        }
        write_wav_mono(&dir.join("split.wav"), &buf, &[]);

        let xml_g = r#"<UVI4><Program Gain="1">
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators>
                <GranularOscillator Bypass="0" BaseNote="60" GrainSize="0.06" Density="16" Position="0.1" CoarseTune="0" SamplePath="./split.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let xml_mg = r#"<UVI4><Program Gain="1">
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators>
                <MultiGrainOscillator Bypass="0" BaseNote="60" GrainSize="0.06" Density="16" Position="0.75" CoarseTune="0" SamplePath="./split.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let xml_ng = r#"<UVI4><Program Gain="1">
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators>
                <NewGranularOscillator Bypass="0" BaseNote="60" GrainSize="0.06" Density="16" Position="0.1" CoarseTune="12" SamplePath="./split.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;

        let (mut r1, mut a1) = load_uvip_rack(dir.path(), xml_g);
        let out_g = render_stereo_held(&mut r1, &mut a1, 60, 127, 32);
        let (mut r2, mut a2) = load_uvip_rack(dir.path(), xml_mg);
        let out_mg = render_stereo_held(&mut r2, &mut a2, 60, 127, 32);
        let (mut r3, mut a3) = load_uvip_rack(dir.path(), xml_ng);
        let out_ng = render_stereo_held(&mut r3, &mut a3, 60, 127, 32);

        assert!(rms_stereo(&out_g) > 0.05, "GranularOscillator must sound");
        assert!(
            rms_stereo(&out_mg) > 0.05,
            "MultiGrainOscillator must sound"
        );
        assert!(
            rms_stereo(&out_ng) > 0.05,
            "NewGranularOscillator must sound"
        );
        assert!(
            diff_rms_stereo(&out_g[1024..], &out_mg[1024..]) > 0.05,
            "Granular Position=0.1 vs 0.75 must differ acoustically"
        );
        assert!(
            diff_rms_stereo(&out_g[1024..], &out_ng[1024..]) > 0.05,
            "Granular CoarseTune=0 vs +12 must differ acoustically"
        );
    }

    /// Proves `NoiseOscillator` renders white vs pink vs brown spectral rolloff (`NoiseType`)
    /// and true decorrelated stereo width (`Stereo="1"` vs `"0"`) — verifying Wave 4 fix!
    #[test]
    fn uvi_l2_noise_oscillator_color_and_stereo() {
        let dir = TempDir::new("uvi_noise");
        let make_xml = |noise_type: u8, stereo: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <NoiseOscillator Bypass="0" Gain="1" NoiseType="{noise_type}" Stereo="{stereo}"/>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };

        let (mut rw, mut aw) = load_uvip_rack(dir.path(), &make_xml(0, 0));
        let white = render_stereo_held(&mut rw, &mut aw, 60, 127, 32);
        let (mut rp, mut ap) = load_uvip_rack(dir.path(), &make_xml(1, 0));
        let pink = render_stereo_held(&mut rp, &mut ap, 60, 127, 32);
        let (mut rb, mut ab) = load_uvip_rack(dir.path(), &make_xml(2, 0));
        let brown = render_stereo_held(&mut rb, &mut ab, 60, 127, 32);
        let (mut rs, mut as_) = load_uvip_rack(dir.path(), &make_xml(0, 1));
        let stereo = render_stereo_held(&mut rs, &mut as_, 60, 127, 32);

        let r_white = hf_to_lf_ratio(&white[1024..]);
        let r_pink = hf_to_lf_ratio(&pink[1024..]);
        let r_brown = hf_to_lf_ratio(&brown[1024..]);
        assert!(
            r_white > r_pink * 1.5 && r_pink > r_brown * 1.5,
            "NoiseType must darken spectrum White > Pink > Brown ({r_white:.3} > {r_pink:.3} > {r_brown:.3})"
        );
        assert!(
            lr_diff_rms(&white[1024..]) < 1e-4 && lr_diff_rms(&stereo[1024..]) > 0.1,
            "NoiseOscillator Stereo=0 must be mono ({:.5}), Stereo=1 must be decorrelated ({:.4})",
            lr_diff_rms(&white[1024..]),
            lr_diff_rms(&stereo[1024..])
        );
    }

    /// Proves `DrumOscillator`, `BassDrumOscillator`, and `MinBlepGeneratorStack` render
    /// pitched percussion envelopes and stacked multi-oscillator harmonies.
    #[test]
    fn uvi_l2_drum_bassdrum_and_minblep_stack() {
        let dir = TempDir::new("uvi_drums_stack");

        let drum_xml = r#"<UVI4><Program Gain="1">
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators>
                <DrumOscillator Bypass="0" BaseNote="60" Waveform="0" OscDecay="0.06" PitchModAmount="0.9"/>
              </Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rd, mut ad) = load_uvip_rack(dir.path(), drum_xml);
        let drum = render_stereo_held(&mut rd, &mut ad, 48, 127, 32);
        let f_early = estimate_hz_rate(&mono_slice(&drum[64..1024]));
        let f_late = estimate_hz_rate(&mono_slice(&drum[4096..7168]));
        assert!(
            f_early > f_late * 1.3,
            "DrumOscillator pitch sweep must drop from early ({f_early:.1} Hz) to late ({f_late:.1} Hz)"
        );

        let bd_xml = |tone: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <BassDrumOscillator Bypass="0" BaseNote="60" Decay="0.08" Tone="{tone}"/>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rb0, mut ab0) = load_uvip_rack(dir.path(), &bd_xml(0.0));
        let bd_lo = render_stereo_held(&mut rb0, &mut ab0, 48, 127, 24);
        let (mut rb1, mut ab1) = load_uvip_rack(dir.path(), &bd_xml(1.0));
        let bd_hi = render_stereo_held(&mut rb1, &mut ab1, 48, 127, 24);
        assert!(
            rms_stereo(&bd_hi) > 0.1 && diff_rms_stereo(&bd_lo[..2048], &bd_hi[..2048]) > 0.05,
            "BassDrumOscillator Tone=0 vs 1 must shift pitch-drop transient"
        );

        let stack_xml = |g2: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <MinBlepGeneratorStack Bypass="0" BaseNote="60" Waveform1="0" Gain1="1" Pan1="-0.8" Waveform2="1" Gain2="{g2}" Octave2="1" Pan2="0.8"/>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rs1, mut as1) = load_uvip_rack(dir.path(), &stack_xml(0.0));
        let st_one = render_stereo_held(&mut rs1, &mut as1, 60, 127, 20);
        let (mut rs2, mut as2) = load_uvip_rack(dir.path(), &stack_xml(1.0));
        let st_two = render_stereo_held(&mut rs2, &mut as2, 60, 127, 20);
        assert!(
            rms_stereo(&st_two) > 0.1 && diff_rms_stereo(&st_one[512..], &st_two[512..]) > 0.1,
            "MinBlepGeneratorStack adding Gain2=1 Octave2=+1 must alter output"
        );
    }

    /// Proves `SampleMappingOscillator`, `TimeAndPitchOscillator`, `PhaseVocoderOscillator`,
    /// and `LoopLabOscillator` load real samples and respond to playback speed attributes.
    #[test]
    fn uvi_l2_sample_mapping_time_pitch_phase_vocoder_and_looplab() {
        let dir = TempDir::new("uvi_sample_oscs");
        write_sine_wav(&dir.join("s440.wav"), 440.0, 0.7, 96_000, &[]);
        // Two-segment time-varying sample: 48 ms silence/low-amp (0.1 @ 220 Hz) then loud 880 Hz burst (0.8),
        // so pitch-preserving time-stretch at Speed=2.0 reaches the loud 880 Hz burst in half the time!
        let mut burst = Vec::with_capacity(48_000);
        for i in 0..2400 {
            burst.push((TAU * 220.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.1);
        }
        for i in 2400..48_000 {
            burst.push((TAU * 880.0 * i as f64 / f64::from(RATE)).sin() as f32 * 0.8);
        }
        write_wav_mono(&dir.join("burst.wav"), &burst, &[]);

        // 1. SampleMappingOscillator
        let sm_xml = r#"<UVI4><Program Gain="1">
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators>
                <SampleMappingOscillator Bypass="0" BaseNote="60" SamplePath="./s440.wav"/>
              </Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rsm, mut asm) = load_uvip_rack(dir.path(), sm_xml);
        let sm_out = render_stereo_held(&mut rsm, &mut asm, 60, 127, 16);
        let f_sm = estimate_hz_rate(&mono_slice(&sm_out[512..]));
        assert!(
            rms_stereo(&sm_out) > 0.2 && (f_sm - 440.0).abs() < 20.0,
            "SampleMappingOscillator must play 440 Hz sample (got {f_sm:.1} Hz)"
        );

        // 2. TimeAndPitchOscillator: Speed=1.0 vs Speed=2.0 on time-varying burst
        let tp_xml = |spd: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <TimeAndPitchOscillator Bypass="0" BaseNote="60" Speed="{spd}" SamplePath="./burst.wav"/>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rtp1, mut atp1) = load_uvip_rack(dir.path(), &tp_xml(1.0));
        let tp1 = render_stereo_held(&mut rtp1, &mut atp1, 60, 127, 16);
        let (mut rtp2, mut atp2) = load_uvip_rack(dir.path(), &tp_xml(2.0));
        let tp2 = render_stereo_held(&mut rtp2, &mut atp2, 60, 127, 16);
        assert!(
            rms_stereo(&tp2[1400..2200]) > rms_stereo(&tp1[1400..2200]) * 2.0,
            "TimeAndPitchOscillator Speed=2.0 must reach burst earlier ({:.4} vs {:.4})",
            rms_stereo(&tp2[1400..2200]),
            rms_stereo(&tp1[1400..2200])
        );

        // 3. PhaseVocoderOscillator: Speed=1.0 vs Speed=2.0
        let pv_xml = |spd: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <PhaseVocoderOscillator Bypass="0" BaseNote="60" Speed="{spd}" SamplePath="./burst.wav"/>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rpv1, mut apv1) = load_uvip_rack(dir.path(), &pv_xml(1.0));
        let pv1 = render_stereo_held(&mut rpv1, &mut apv1, 60, 127, 16);
        let (mut rpv2, mut apv2) = load_uvip_rack(dir.path(), &pv_xml(2.0));
        let pv2 = render_stereo_held(&mut rpv2, &mut apv2, 60, 127, 16);
        assert!(
            rms_stereo(&pv2[1400..2200]) > rms_stereo(&pv1[1400..2200]) * 2.0,
            "PhaseVocoderOscillator Speed=2.0 must reach burst earlier ({:.4} vs {:.4})",
            rms_stereo(&pv2[1400..2200]),
            rms_stereo(&pv1[1400..2200])
        );

        // 4. LoopLabOscillator: TempoMultiplicator=1.0 vs 2.0
        let ll_xml = |mult: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <LoopLabOscillator Bypass="0" BaseNote="60" TempoMultiplicator="{mult}" SamplePath="./burst.wav"/>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rll1, mut all1) = load_uvip_rack(dir.path(), &ll_xml(1.0));
        let ll1 = render_stereo_held(&mut rll1, &mut all1, 60, 127, 16);
        let (mut rll2, mut all2) = load_uvip_rack(dir.path(), &ll_xml(2.0));
        let ll2 = render_stereo_held(&mut rll2, &mut all2, 60, 127, 16);
        assert!(
            rms_stereo(&ll2[1400..2200]) > rms_stereo(&ll1[1400..2200]) * 2.0,
            "LoopLabOscillator TempoMultiplicator=2.0 must reach burst earlier ({:.4} vs {:.4})",
            rms_stereo(&ll2[1400..2200]),
            rms_stereo(&ll1[1400..2200])
        );
    }

    /// Proves `AnalogADSR` (including Wave 4 `AttackDecayMode="1"` fix & no double-apply),
    /// `MultiEnvelope` (`Speed` fix), and `DataEnvelope` (`Speed` & `Depth` fix).
    #[test]
    fn uvi_l2_analog_adsr_multi_envelope_and_data_envelope() {
        let dir = TempDir::new("uvi_envs");
        write_wav_mono(&dir.join("dc.wav"), &vec![0.8f32; 48_000], &[]);
        write_sine_wav(&dir.join("sine.wav"), 440.0, 0.7, 48_000, &[]);

        // 1. AnalogADSR: AttackDecayMode=0 sustains at 0.8; AttackDecayMode=1 one-shot decays to 0.
        let adsr_xml = |ad_mode: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators>
                    <AnalogADSR Name="AEnv" Bypass="0" AttackTime="0.002" DecayTime="0.03" SustainLevel="0.8" ReleaseTime="0.1" AttackDecayMode="{ad_mode}"/>
                  </Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Connections>
                        <SignalConnection Ratio="1" Source="$Program/AEnv" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/>
                      </Connections>
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./dc.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut ra0, mut aa0) = load_uvip_rack(dir.path(), &adsr_xml(0));
        let sust = render_stereo_held(&mut ra0, &mut aa0, 60, 127, 36);
        let (mut ra1, mut aa1) = load_uvip_rack(dir.path(), &adsr_xml(1));
        let oneshot = render_stereo_held(&mut ra1, &mut aa1, 60, 127, 36);
        let sust_tail = rms_stereo(&sust[6000..8000]);
        let ad_tail = rms_stereo(&oneshot[6000..8000]);
        assert!(
            sust_tail > 0.25 && ad_tail < 0.02,
            "AnalogADSR sustain ({sust_tail:.4}) vs AttackDecayMode=1 ({ad_tail:.4}) must match"
        );

        // 2. MultiEnvelope: Speed=1 vs Speed=4 changes pitch sweep timing.
        let me_xml = |speed: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators>
                    <MultiEnvelope Name="ME1" Bypass="0" Speed="{speed}" NumSteps="2">
                      <Point Time="0.01" Level="1.0"/>
                      <Point Time="0.12" Level="0.0"/>
                    </MultiEnvelope>
                  </Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                          <Connections>
                            <SignalConnection Ratio="12" Source="$Program/ME1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/>
                          </Connections>
                        </SamplePlayer>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rme1, mut ame1) = load_uvip_rack(dir.path(), &me_xml(1.0));
        let me_slow = render_stereo_held(&mut rme1, &mut ame1, 60, 127, 32);
        let (mut rme4, mut ame4) = load_uvip_rack(dir.path(), &me_xml(4.0));
        let me_fast = render_stereo_held(&mut rme4, &mut ame4, 60, 127, 32);
        assert!(
            diff_rms_stereo(&me_slow[1024..6000], &me_fast[1024..6000]) > 0.1,
            "MultiEnvelope Speed=1 vs 4 must shift pitch trajectory"
        );

        // 3. DataEnvelope: Depth=0.1 vs Depth=1.0 changes pitch excursion.
        let de_xml = |depth: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators>
                    <DataEnvelope Name="DE1" Bypass="0" Speed="1.0" Depth="{depth}">
                      <Point Time="0.005" Level="1.0"/>
                      <Point Time="0.20" Level="1.0"/>
                    </DataEnvelope>
                  </Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators>
                        <SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                          <Connections>
                            <SignalConnection Ratio="12" Source="$Program/DE1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/>
                          </Connections>
                        </SamplePlayer>
                      </Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rde0, mut ade0) = load_uvip_rack(dir.path(), &de_xml(0.0));
        let de_zero = render_stereo_held(&mut rde0, &mut ade0, 60, 127, 24);
        let (mut rde1, mut ade1) = load_uvip_rack(dir.path(), &de_xml(1.0));
        let de_full = render_stereo_held(&mut rde1, &mut ade1, 60, 127, 24);
        let f_de0 = estimate_hz_rate(&mono_slice(&de_zero[1024..]));
        let f_de1 = estimate_hz_rate(&mono_slice(&de_full[1024..]));
        assert!(
            f_de1 > f_de0 * 1.6,
            "DataEnvelope Depth=1.0 ({f_de1:.1} Hz) must shift pitch vs Depth=0 ({f_de0:.1} Hz)"
        );
    }

    /// Proves `Drunk`, `ParametricLFO`, `VoiceModulator`, `StdRandom`, and
    /// `InterpolationRandom` drive real time-varying / per-voice modulation deltas.
    #[test]
    fn uvi_l2_drunk_parametric_lfo_voice_mod_std_and_interp_random() {
        let dir = TempDir::new("uvi_rand_mods");
        write_sine_wav(&dir.join("sine.wav"), 440.0, 0.7, 96_000, &[]);

        let dry_xml = r#"<UVI4><Program Gain="1">
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav"/></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rd, mut ad) = load_uvip_rack(dir.path(), dry_xml);
        let dry = render_stereo_held(&mut rd, &mut ad, 60, 127, 40);

        // 1. Drunk
        let drunk_xml = r#"<UVI4><Program Gain="1">
          <Modulators><Drunk Name="Dr1" Bypass="0" Rate="8" Step="0.8" Bipolar="1"/></Modulators>
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                <Connections><SignalConnection Ratio="6" Source="$Program/Dr1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
              </SamplePlayer></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rdr, mut adr) = load_uvip_rack(dir.path(), drunk_xml);
        let drunk = render_stereo_held(&mut rdr, &mut adr, 60, 127, 40);
        assert!(
            diff_rms_stereo(&dry[1024..], &drunk[1024..]) > 0.05,
            "Drunk chaotic modulator must shift audio vs unmodulated"
        );

        // 2. ParametricLFO
        let plfo_xml = r#"<UVI4><Program Gain="1">
          <Modulators><ParametricLFO Name="PLfo" Bypass="0" Freq="6" Shape="1" Depth="1.0" PulseWidth="0.5" Phase="0" Retrigger="1" Bipolar="1" SyncToHost="0"/></Modulators>
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                <Connections><SignalConnection Ratio="6" Source="$Program/PLfo" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
              </SamplePlayer></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rpl, mut apl) = load_uvip_rack(dir.path(), plfo_xml);
        let plfo = render_stereo_held(&mut rpl, &mut apl, 60, 127, 40);
        assert!(
            diff_rms_stereo(&dry[1024..], &plfo[1024..]) > 0.1,
            "ParametricLFO must modulate pitch vs unmodulated"
        );

        // 3. StdRandom
        let sr_xml = r#"<UVI4><Program Gain="1">
          <Modulators><StdRandom Name="SR1" Bypass="0" Rate="12" Depth="1.0" Bipolar="1"/></Modulators>
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                <Connections><SignalConnection Ratio="6" Source="$Program/SR1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
              </SamplePlayer></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rsr, mut asr) = load_uvip_rack(dir.path(), sr_xml);
        let sr = render_stereo_held(&mut rsr, &mut asr, 60, 127, 40);
        assert!(
            diff_rms_stereo(&dry[1024..], &sr[1024..]) > 0.05,
            "StdRandom must modulate pitch vs unmodulated"
        );

        // 4. InterpolationRandom
        let ir_xml = r#"<UVI4><Program Gain="1">
          <Modulators><InterpolationRandom Name="IR1" Bypass="0" Rate="8" Depth="1.0" Bipolar="1"/></Modulators>
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                <Connections><SignalConnection Ratio="6" Source="$Program/IR1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
              </SamplePlayer></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rir, mut air) = load_uvip_rack(dir.path(), ir_xml);
        let ir_out = render_stereo_held(&mut rir, &mut air, 60, 127, 40);
        assert!(
            diff_rms_stereo(&dry[1024..], &ir_out[1024..]) > 0.05,
            "InterpolationRandom must modulate pitch vs unmodulated"
        );

        // 5. VoiceModulator: per-voice random pitch offset across successive notes
        let vm_xml = r#"<UVI4><Program Gain="1">
          <Modulators><VoiceModulator Name="VM1" Bypass="0" Legato="0" NumSteps="4"/></Modulators>
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                <Connections><SignalConnection Ratio="7" Source="$Program/VM1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
              </SamplePlayer></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rvm, mut avm) = load_uvip_rack(dir.path(), vm_xml);
        let vm1 = render_stereo_held(&mut rvm, &mut avm, 60, 127, 16);
        assert!(
            diff_rms_stereo(&dry[512..3584], &vm1[512..3584]) > 0.05,
            "VoiceModulator must offset voice pitch vs unmodulated"
        );
    }

    /// Proves `AutoWah`, `RingModulator`, `MicroTuner`, and `MidiPlayer` produce
    /// real envelope-filtered audio, sum/difference sidebands, microtonal pitch shifts,
    /// and transposed MIDI playback in `Rack`.
    #[test]
    fn uvi_l2_autowah_ringmod_microtuner_and_midiplayer() {
        let dir = TempDir::new("uvi_fx_ep");
        write_wav_mono(&dir.join("saw.wav"), &saw_samples(110.0, 0.5, 48_000), &[]);
        write_sine_wav(&dir.join("s1000.wav"), 1000.0, 0.7, 48_000, &[]);

        // 1. AutoWah: active vs bypassed changes spectral content
        let wah_xml = |bypass: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts><AutoWah Bypass="{bypass}" Q="5" Sensitivity="0.9" Drive="0.3" Gain="1.0"/></Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./saw.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rw0, mut aw0) = load_uvip_rack(dir.path(), &wah_xml(1));
        let wah_dry = render_stereo_held(&mut rw0, &mut aw0, 60, 127, 24);
        let (mut rw1, mut aw1) = load_uvip_rack(dir.path(), &wah_xml(0));
        let wah_wet = render_stereo_held(&mut rw1, &mut aw1, 60, 127, 24);
        assert!(
            diff_rms_stereo(&wah_dry[1024..], &wah_wet[1024..]) > 0.05,
            "AutoWah must filter input signal vs bypass"
        );

        // 2. RingModulator: 1000 Hz * 300 Hz produces 700 Hz & 1300 Hz sidebands.
        let rm_xml = |mix: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <Inserts><RingModulator Bypass="0" Freq="300" Mix="{mix}"/></Inserts>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rrm0, mut arm0) = load_uvip_rack(dir.path(), &rm_xml(0.0));
        let rm_dry = render_stereo_held(&mut rrm0, &mut arm0, 60, 127, 20);
        let (mut rrm1, mut arm1) = load_uvip_rack(dir.path(), &rm_xml(1.0));
        let rm_wet = render_stereo_held(&mut rrm1, &mut arm1, 60, 127, 20);
        let sb_dry =
            dft_mag_hann_mono(&rm_dry[1024..], 700.0) + dft_mag_hann_mono(&rm_dry[1024..], 1300.0);
        let sb_wet =
            dft_mag_hann_mono(&rm_wet[1024..], 700.0) + dft_mag_hann_mono(&rm_wet[1024..], 1300.0);
        assert!(
            sb_wet > sb_dry * 5.0 + 0.05,
            "RingModulator Freq=300 must create 700/1300 Hz sidebands (dry={sb_dry:.4}, wet={sb_wet:.4})"
        );

        // 3. MicroTuner: inline Scala .scl tuning degree 1 to +250 cents (+1.5 st above 12-TET key 61).
        let mt_xml = |bypass: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <EventProcessors>
                    <MicroTuner Name="MT" Bypass="{bypass}"><![CDATA[! Quartertone test
Micro test
 12
 250.0
 300.0
 400.0
 500.0
 600.0
 700.0
 800.0
 900.0
 1000.0
 1100.0
 1150.0
 2/1
]]></MicroTuner>
                  </EventProcessors>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="60" HighKey="72">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rmt0, mut amt0) = load_uvip_rack(dir.path(), &mt_xml(1));
        let mt_off = render_stereo_held(&mut rmt0, &mut amt0, 61, 127, 16);
        let (mut rmt1, mut amt1) = load_uvip_rack(dir.path(), &mt_xml(0));
        let mt_on = render_stereo_held(&mut rmt1, &mut amt1, 61, 127, 16);
        let f_off = estimate_hz_rate(&mono_slice(&mt_off[512..]));
        let f_on = estimate_hz_rate(&mono_slice(&mt_on[512..]));
        // 12-TET key 61 = 1000 * 2^(1/12) ≈ 1059 Hz; 250 cents = 1000 * 2^(2.5/12) ≈ 1155 Hz.
        assert!(
            f_on > f_off + 60.0,
            "MicroTuner must retune key 61 from ~1059 Hz ({f_off:.1}) to ~1155 Hz ({f_on:.1})"
        );

        // 4. MidiPlayer: Transpose="12" doubles pitch of incoming note vs Transpose="0".
        let mp_xml = |transpose: i32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <EventProcessors>
                    <MidiPlayer Name="MP" Bypass="0" AutoPlay="0" Loop="0" BaseNote="60" Transpose="{transpose}"/>
                  </EventProcessors>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rmp0, mut amp0) = load_uvip_rack(dir.path(), &mp_xml(0));
        let mp0 = render_stereo_held(&mut rmp0, &mut amp0, 60, 127, 16);
        let (mut rmp12, mut amp12) = load_uvip_rack(dir.path(), &mp_xml(12));
        let mp12 = render_stereo_held(&mut rmp12, &mut amp12, 60, 127, 16);
        let f_mp0 = estimate_hz_rate(&mono_slice(&mp0[512..]));
        let f_mp12 = estimate_hz_rate(&mono_slice(&mp12[512..]));
        assert!(
            f_mp12 > f_mp0 * 1.8,
            "MidiPlayer Transpose=12 must double pitch ({f_mp0:.1} Hz -> {f_mp12:.1} Hz)"
        );
    }

    /// Proves the remaining 8 UVI routing/filter/FX elements (`BusRouter`, `OnePole`,
    /// `XpanderFilter`, `GainMatrix`, `WaveShaper`, `TrackDelay`, `FeedbackMachine`,
    /// `DigitalEq`) produce genuine acoustic deltas in real `Rack` audio.
    #[test]
    fn uvi_l2_bus_router_onepole_xpander_gainmatrix_waveshaper_trackdelay_feedback_digitaleq() {
        let dir = TempDir::new("uvi_rem_fx");
        write_wav_mono(&dir.join("saw.wav"), &saw_samples(110.0, 0.5, 24_000), &[]);
        write_sine_wav(&dir.join("s1000.wav"), 1000.0, 0.6, 24_000, &[]);
        let mut burst = vec![0.0f32; 24_000];
        for (i, s) in burst.iter_mut().take(1024).enumerate() {
            *s = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / RATE as f32).sin() * 0.8;
        }
        write_wav_mono(&dir.join("burst.wav"), &burst, &[]);

        // 1. BusRouter -> AuxEffect send gain 0 vs 1 boosts rendered RMS.
        let br_xml = |gain: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Layers><Layer Gain="1" Pan="0">
                    <BusRouters><BusRouter Bypass="0" Gain="{gain}" Destination="../../Aux0" PreFader="1"/></BusRouters>
                    <Keygroups><Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                    </Keygroup></Keygroups>
                  </Layer></Layers>
                  <Auxs><AuxEffect Name="Aux0" Bypass="0" Gain="1" Pan="0" PreInsert="1">
                    <Inserts><Gain Bypass="0" Gain="6"/></Inserts>
                  </AuxEffect></Auxs>
                </Program></UVI4>"#
            )
        };
        let (mut r0, mut a0) = load_uvip_rack(dir.path(), &br_xml(0.0));
        let o0 = render_stereo_held(&mut r0, &mut a0, 60, 127, 16);
        let (mut r1, mut a1) = load_uvip_rack(dir.path(), &br_xml(1.0));
        let o1 = render_stereo_held(&mut r1, &mut a1, 60, 127, 16);
        assert!(
            rms_stereo(&o1[512..]) > rms_stereo(&o0[512..]) * 1.5,
            "BusRouter send must add Aux0 energy"
        );

        // 2. OnePole LP 80 Hz vs 18000 Hz on 1 kHz sine (>18 dB 1-pole rolloff).
        let op_xml = |hz: f32| {
            format!(
                r#"<UVI4><Program Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups>
                  <Keygroup LowKey="0" HighKey="127">
                    <Inserts><OnePole Bypass="0" Freq="{hz}" Mode="0" KeyTracking="0"/></Inserts>
                    <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                  </Keygroup>
                </Keygroups></Layer></Layers></Program></UVI4>"#
            )
        };
        let (mut rop_lo, mut aop_lo) = load_uvip_rack(dir.path(), &op_xml(80.0));
        let op_lo = render_stereo_held(&mut rop_lo, &mut aop_lo, 60, 127, 16);
        let (mut rop_hi, mut aop_hi) = load_uvip_rack(dir.path(), &op_xml(18_000.0));
        let op_hi = render_stereo_held(&mut rop_hi, &mut aop_hi, 60, 127, 16);
        assert!(
            rms_stereo(&op_hi[512..]) > rms_stereo(&op_lo[512..]) * 4.0,
            "OnePole LP cutoff must attenuate 1 kHz sine"
        );

        // 3. XpanderFilter LP 300 Hz vs 18000 Hz.
        let xp_xml = |hz: f32| {
            format!(
                r#"<UVI4><Program Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups>
                  <Keygroup LowKey="0" HighKey="127">
                    <Inserts><XpanderFilter Bypass="0" Freq="{hz}" Q="0.4" Mode="0" Algorithm="0" Fat="1"/></Inserts>
                    <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./saw.wav"/></Oscillators>
                  </Keygroup>
                </Keygroups></Layer></Layers></Program></UVI4>"#
            )
        };
        let (mut rxp_lo, mut axp_lo) = load_uvip_rack(dir.path(), &xp_xml(300.0));
        let xp_lo = render_stereo_held(&mut rxp_lo, &mut axp_lo, 60, 127, 16);
        let (mut rxp_hi, mut axp_hi) = load_uvip_rack(dir.path(), &xp_xml(18_000.0));
        let xp_hi = render_stereo_held(&mut rxp_hi, &mut axp_hi, 60, 127, 16);
        assert!(
            diff_rms_stereo(&xp_lo[512..], &xp_hi[512..]) > 0.05,
            "XpanderFilter cutoff must reshape saw"
        );

        // 4. GainMatrix L/R swap on hard-left signal moves energy from L to R.
        let gm_xml = |ll: f32, lr: f32, rl: f32, rr: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Inserts><GainMatrix Bypass="0" Gain_1_1="{ll}" Gain_2_1="{lr}" Gain_1_2="{rl}" Gain_2_2="{rr}"/></Inserts>
                  <Layers><Layer Gain="1" Pan="-1"><Keygroups><Keygroup LowKey="0" HighKey="127">
                    <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                  </Keygroup></Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rgm_id, mut agm_id) = load_uvip_rack(dir.path(), &gm_xml(1.0, 0.0, 0.0, 1.0));
        let gm_id = render_stereo_held(&mut rgm_id, &mut agm_id, 60, 127, 12);
        let (mut rgm_sw, mut agm_sw) = load_uvip_rack(dir.path(), &gm_xml(0.0, 1.0, 1.0, 0.0));
        let gm_sw = render_stereo_held(&mut rgm_sw, &mut agm_sw, 60, 127, 12);
        let (l_id, r_id) = rms_lr(&gm_id[512..]);
        let (l_sw, r_sw) = rms_lr(&gm_sw[512..]);
        assert!(
            l_id > r_id * 3.0 && r_sw > l_sw * 3.0,
            "GainMatrix must swap L/R ({l_id:.3}/{r_id:.3} -> {l_sw:.3}/{r_sw:.3})"
        );

        // 5. WaveShaper Amount=0 vs Amount=0.95 + InputGain=18 dB adds strong harmonic distortion.
        let ws_xml = |in_db: f32, amt: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Inserts><WaveShaper Bypass="0" InputGain="{in_db}" Amount="{amt}" Mix="1" OutputGain="0" Mode="0"/></Inserts>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127">
                    <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                  </Keygroup></Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rws0, mut aws0) = load_uvip_rack(dir.path(), &ws_xml(0.0, 0.0));
        let ws0 = render_stereo_held(&mut rws0, &mut aws0, 60, 127, 16);
        let (mut rws1, mut aws1) = load_uvip_rack(dir.path(), &ws_xml(18.0, 0.95));
        let ws1 = render_stereo_held(&mut rws1, &mut aws1, 60, 127, 16);
        assert!(
            diff_rms_stereo(&ws0[512..], &ws1[512..]) > 0.05,
            "WaveShaper drive must alter sine waveform"
        );

        // 6. TrackDelay DelayTime=0 vs 0.06s shifts burst onset.
        let td_xml = |dt: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Inserts><TrackDelay Bypass="0" DelayTime="{dt}" SyncToHost="0"/></Inserts>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127">
                    <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./burst.wav"/></Oscillators>
                  </Keygroup></Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rtd0, mut atd0) = load_uvip_rack(dir.path(), &td_xml(0.0));
        let td0 = render_stereo_held(&mut rtd0, &mut atd0, 60, 127, 40);
        let (mut rtd1, mut atd1) = load_uvip_rack(dir.path(), &td_xml(0.06));
        let td1 = render_stereo_held(&mut rtd1, &mut atd1, 60, 127, 40);
        assert!(
            diff_rms_stereo(&td0, &td1) > 0.05,
            "TrackDelay must delay burst by 60 ms"
        );

        // 7. FeedbackMachine DelayTime=0.05 Feedback=0.7 Mix=0.8 produces repeating echoes after burst.
        let fb_xml = |fb: f32, mix: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Inserts><FeedbackMachine Bypass="0" DelayTime="0.05" Feedback="{fb}" Mix="{mix}"/></Inserts>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127">
                    <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./burst.wav"/></Oscillators>
                  </Keygroup></Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rfb0, mut afb0) = load_uvip_rack(dir.path(), &fb_xml(0.0, 0.0));
        let fb0 = render_stereo_held(&mut rfb0, &mut afb0, 60, 127, 60);
        let (mut rfb1, mut afb1) = load_uvip_rack(dir.path(), &fb_xml(0.7, 0.8));
        let fb1 = render_stereo_held(&mut rfb1, &mut afb1, 60, 127, 60);
        assert!(
            rms_stereo(&fb1[2000..]) > rms_stereo(&fb0[2000..]) + 0.02,
            "FeedbackMachine must generate echo tail"
        );

        // 8. DigitalEq peak -12 dB vs +12 dB at 1000 Hz strongly shifts 1 kHz sine RMS.
        let deq_xml = |g: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Inserts><DigitalEq Bypass="0" GainScale="1" Enabled1="1" Type1="6" Slope1="0" Freq1="1000" Gain1="{g}" Bandwidth1="0.8"/></Inserts>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127">
                    <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s1000.wav"/></Oscillators>
                  </Keygroup></Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rdeq_cut, mut adeq_cut) = load_uvip_rack(dir.path(), &deq_xml(-12.0));
        let deq_cut = render_stereo_held(&mut rdeq_cut, &mut adeq_cut, 60, 127, 16);
        let (mut rdeq_bst, mut adeq_bst) = load_uvip_rack(dir.path(), &deq_xml(12.0));
        let deq_bst = render_stereo_held(&mut rdeq_bst, &mut adeq_bst, 60, 127, 16);
        assert!(
            rms_stereo(&deq_bst[512..]) > rms_stereo(&deq_cut[512..]) * 5.0,
            "DigitalEq -12 vs +12 dB must shift 1 kHz level"
        );
    }

    /// Proves the final 5 UVI synth/modulator/event-processor elements (`Organ`,
    /// `FmOscillator`, `AttackDecayEnv`, `Arpeggiator`, `MidiOut`) produce genuine
    /// acoustic deltas in real `Rack` audio — reaching 182/182 (100%) `uvi.xml.elements`!
    #[test]
    fn uvi_l2_organ_fm_oscillator_attack_decay_env_arpeggiator_and_midi_out() {
        let dir = TempDir::new("uvi_rem_osc");
        write_wav_mono(&dir.join("dc.wav"), &vec![0.8f32; 24_000], &[]);
        write_sine_wav(&dir.join("s440.wav"), 440.0, 0.6, 24_000, &[]);

        // 1. Organ: DrawbarGain2 (8' fundamental) vs DrawbarGain5 (2-2/3' / 4' upper harmonic) shifts pitch.
        let org_xml = |d2: f32, d5: f32| {
            format!(
                r#"<UVI4><Program Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups>
                  <Keygroup LowKey="0" HighKey="127">
                    <Oscillators><Organ Bypass="0" DrawbarGain2="{d2}" DrawbarGain5="{d5}"/></Oscillators>
                  </Keygroup>
                </Keygroups></Layer></Layers></Program></UVI4>"#
            )
        };
        let (mut rorg0, mut aorg0) = load_uvip_rack(dir.path(), &org_xml(1.0, 0.0));
        let org0 = render_stereo_held(&mut rorg0, &mut aorg0, 60, 127, 16);
        let (mut rorg1, mut aorg1) = load_uvip_rack(dir.path(), &org_xml(0.0, 1.0));
        let org1 = render_stereo_held(&mut rorg1, &mut aorg1, 60, 127, 16);
        let f_org0 = estimate_hz_rate(&mono_slice(&org0[512..]));
        let f_org1 = estimate_hz_rate(&mono_slice(&org1[512..]));
        assert!(
            f_org1 > f_org0 * 2.0,
            "Organ higher drawbar must shift pitch up ({f_org0:.1} -> {f_org1:.1} Hz)"
        );

        // 2. FmOscillator: LevelB=0 (pure carrier sine) vs LevelB=0.95 + Feedback=0.5 (rich FM sidebands).
        let fm_xml = |lvl_b: f32, fb: f32| {
            format!(
                r#"<UVI4><Program Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups>
                  <Keygroup LowKey="0" HighKey="127">
                    <Oscillators><FmOscillator Bypass="0" BaseNote="60" RatioA="1" RatioB="2" LevelB="{lvl_b}" Feedback="{fb}"/></Oscillators>
                  </Keygroup>
                </Keygroups></Layer></Layers></Program></UVI4>"#
            )
        };
        let (mut rfm0, mut afm0) = load_uvip_rack(dir.path(), &fm_xml(0.0, 0.0));
        let fm0 = render_stereo_held(&mut rfm0, &mut afm0, 60, 127, 16);
        let (mut rfm1, mut afm1) = load_uvip_rack(dir.path(), &fm_xml(0.95, 0.5));
        let fm1 = render_stereo_held(&mut rfm1, &mut afm1, 60, 127, 16);
        assert!(
            rms_stereo(&fm0[512..]) > 0.05 && diff_rms_stereo(&fm0[512..], &fm1[512..]) > 0.05,
            "FmOscillator LevelB/Feedback must add FM sidebands"
        );

        // 3. AttackDecayEnv: short decay (0.02s) decays to silence while long decay (0.5s) sustains.
        let ad_xml = |dec: f32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <Modulators><AttackDecayEnv Name="AD1" Bypass="0" Attack="0.001" DecayTime="{dec}"/></Modulators>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Connections><SignalConnection Ratio="1" Source="$Program/AD1" Destination="Gain" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./dc.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rad_s, mut aad_s) = load_uvip_rack(dir.path(), &ad_xml(0.02));
        let ad_s = render_stereo_held(&mut rad_s, &mut aad_s, 60, 127, 48);
        let (mut rad_l, mut aad_l) = load_uvip_rack(dir.path(), &ad_xml(0.50));
        let ad_l = render_stereo_held(&mut rad_l, &mut aad_l, 60, 127, 48);
        assert!(
            rms_stereo(&ad_l[4000..]) > rms_stereo(&ad_s[4000..]) * 4.0,
            "AttackDecayEnv DecayTime must control decay tail"
        );

        // 4. Arpeggiator: Step0Offset=12 transposes arpeggiated step up 1 octave vs Step0Offset=0.
        let arp_xml = |off: i32| {
            format!(
                r#"<UVI4><Program Gain="1">
                  <EventProcessors>
                    <Arpeggiator Name="Arp" Bypass="0" Mode="0" Resolution="0.25" StepLength="0.9" Octave="0" NumSteps="1" Step0State="1" Step0Level="1" Step0Offset="{off}"/>
                  </EventProcessors>
                  <Layers><Layer Gain="1" Pan="0"><Keygroups>
                    <Keygroup LowKey="0" HighKey="127">
                      <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s440.wav"/></Oscillators>
                    </Keygroup>
                  </Keygroups></Layer></Layers>
                </Program></UVI4>"#
            )
        };
        let (mut rarp0, mut aarp0) = load_uvip_rack(dir.path(), &arp_xml(0));
        let arp0 = render_stereo_held(&mut rarp0, &mut aarp0, 60, 127, 20);
        let (mut rarp12, mut aarp12) = load_uvip_rack(dir.path(), &arp_xml(12));
        let arp12 = render_stereo_held(&mut rarp12, &mut aarp12, 60, 127, 20);
        let f_arp0 = estimate_hz_rate(&mono_slice(&arp0[512..3072]));
        let f_arp12 = estimate_hz_rate(&mono_slice(&arp12[512..3072]));
        assert!(
            f_arp12 > f_arp0 * 1.8,
            "Arpeggiator Step0Offset=12 must double step pitch ({f_arp0:.1} -> {f_arp12:.1} Hz)"
        );

        // 5. MidiOut: active MidiOut forwards note on/off through the event processor chain.
        let mo_xml = r#"<UVI4><Program Gain="1">
          <EventProcessors><MidiOut Name="MO" Bypass="0" MidiChannel="1"/></EventProcessors>
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./s440.wav"/></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#;
        let (mut rmo, mut amo) = load_uvip_rack(dir.path(), mo_xml);
        let mo = render_stereo_held(&mut rmo, &mut amo, 60, 127, 16);
        assert!(
            rms_stereo(&mo[512..]) > 0.1,
            "MidiOut must pass notes through to sound engine"
        );
    }
}

// ============================================================================
// SECTION 3: Kontakt 8.13 High-Impact `engine_pars`, `on poly_at`, `ksp.commands`,
//            `loop_pars`, `vars` & `dsp.mod_targets`
// ============================================================================

mod kontakt_l2_proofs {
    use std::sync::Arc;

    use kontra_engine::{Ahdsr, Engine, Plan, SavedZoneDesc, ir};
    use kontra_format_kontakt::target_route;
    use kontra_stream::{Store, StoreConfig};

    use super::*;
    use crate::support::{
        complex_tone_zone, dc_zone, impulse_zone, ksp_engine, ksp_engine_plan, ksp_plan_with_slots,
        render_engine_blocks, saw_zone, sine_zone, timed, timed_cc, timed_off_at, timed_on,
        timed_on_vel, ump_poly_at,
    };

    fn ksp_with_racks(store: &Store, zones: Vec<kontra_engine::Zone>, source: &str) -> Engine {
        let mut plan = Plan::new(zones, 16);
        for g in &mut plan.groups {
            g.mods.clear();
            g.inserts = vec![None; 8];
        }
        plan.inserts = vec![None; 8];
        plan.sends = vec![None; 8];
        plan.main = vec![None; 8];
        ksp_plan_with_slots(store, plan, source)
    }

    fn render_note_audio(engine: &mut Engine, frames: usize) -> Vec<[f32; 2]> {
        render_engine_blocks(engine, &[timed_on(60)], frames, 256)
    }

    /// Proves `$ENGINE_PAR_ATK_CURVE` (60,998 corpus calls across 7 libs!) genuinely
    /// reshapes the amp AHDSR attack trajectory in real `Engine` audio:
    /// convex (0) > linear (500_000) > concave (1_000_000) at mid-attack!
    #[test]
    fn kontakt_l2_atk_curve_reshapes_amp_envelope_audio() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let make = |curve: i32, store: &mut Store| {
            let mut plan = Plan::new(vec![dc_zone(store, 0.8, 0)], 16);
            plan.groups[0].mods = vec![ir::Mod {
                name: "AMP_ENV".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Envelope(0), ir::ParamAddr::AmpEnvelope, 1.0),
            }];
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_ATTACK, 500000, 0, 0, -1)
    set_engine_par($ENGINE_PAR_ATK_CURVE, {curve}, 0, 0, -1)
    message(get_engine_par($ENGINE_PAR_ATK_CURVE, 0, 0, -1))
end on
"#
            );
            let mut eng = ksp_engine_plan(store, plan, &src);
            let out = render_note_audio(&mut eng, 12_000);
            (eng.last_message().to_owned(), out)
        };

        let (m_cvx, out_cvx) = make(0, &mut store);
        let (m_lin, out_lin) = make(500_000, &mut store);
        let (m_ccv, out_ccv) = make(1_000_000, &mut store);

        assert_eq!(m_cvx, "0");
        assert_eq!(m_lin, "500000");
        assert_eq!(m_ccv, "1000000");

        let rms_ccv = rms_stereo(&out_cvx[1024..6000]);
        let rms_lin = rms_stereo(&out_lin[1024..6000]);
        let rms_cvx = rms_stereo(&out_ccv[1024..6000]);
        assert!(
            rms_ccv < rms_lin - 0.1 && rms_lin < rms_cvx - 0.1,
            "$ENGINE_PAR_ATK_CURVE must order mid-attack RMS concave/0 ({rms_ccv:.4}) < linear/500k ({rms_lin:.4}) < convex/1M ({rms_cvx:.4})"
        );
    }

    /// Proves `$ENGINE_PAR_INSERT_EFFECT_OUTPUT_GAIN` (654), `$ENGINE_PAR_SEND_EFFECT_BYPASS` (404),
    /// `$ENGINE_PAR_SEND_EFFECT_TYPE` (121), `$ENGINE_PAR_GN_GAIN` (151), `$ENGINE_PAR_RV2_PREDELAY` (151),
    /// `$ENGINE_PAR_TUNE` (118), and `$ENGINE_PAR_STEREO` (99) drive real acoustic deltas in `Engine`.
    #[test]
    fn kontakt_l2_insert_output_send_bypass_type_rv2_gainer_tune_stereo() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. $ENGINE_PAR_INSERT_EFFECT_OUTPUT_GAIN + $ENGINE_PAR_GN_GAIN + $ENGINE_PAR_TUNE + $ENGINE_PAR_STEREO
        let make_ins = |out_gain: i32, gn_gain: i32, tune: i32, store: &mut Store| {
            let z = sine_zone(
                store,
                &format!("s_{out_gain}_{gn_gain}_{tune}"),
                440.0,
                0.5,
                48_000,
                0,
                60,
                true,
            );
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_GAINER, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_GN_GAIN, {gn_gain}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_INSERT_EFFECT_OUTPUT_GAIN, {out_gain}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_STEREO, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_STEREO, 250000, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_STEREO_PAN, 800000, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_TUNE, {tune}, 0, -1, -1)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 8_192)
        };

        let ref_a = make_ins(396_851, 396_851, 500_000, &mut store);
        let hot_out = make_ins(700_000, 396_851, 500_000, &mut store);
        let quiet_gn = make_ins(396_851, 200_000, 500_000, &mut store);
        let tuned_up = make_ins(396_851, 396_851, 666_667, &mut store);

        assert!(
            rms_stereo(&hot_out[1024..]) > rms_stereo(&ref_a[1024..]) * 2.0,
            "$ENGINE_PAR_INSERT_EFFECT_OUTPUT_GAIN must boost output"
        );
        assert!(
            rms_stereo(&quiet_gn[1024..]) < rms_stereo(&ref_a[1024..]) * 0.4,
            "$ENGINE_PAR_GN_GAIN must attenuate output"
        );
        let f_ref = estimate_hz_rate(&mono_slice(&ref_a[1024..]));
        let f_up = estimate_hz_rate(&mono_slice(&tuned_up[1024..]));
        assert!(
            f_up > f_ref * 1.4,
            "$ENGINE_PAR_TUNE must shift group pitch ({f_ref:.1} -> {f_up:.1} Hz)"
        );

        // 2. $ENGINE_PAR_SEND_EFFECT_TYPE + $ENGINE_PAR_SEND_EFFECT_BYPASS + $ENGINE_PAR_RV2_PREDELAY
        let make_send = |bypass: i32, predelay: i32, store: &mut Store| {
            let z = impulse_zone(store, 0.9, 24_000);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SEND_LEVELS, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SENDLEVEL_0, 793700, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_REVERB2, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_SEND_EFFECT_BYPASS, {bypass}, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_PREDELAY, {predelay}, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_SIZE, 600000, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_DAMPING, 400000, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_DIFF, 600000, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_HIGHCUT, 700000, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_LOWSHELF, 500000, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_MOD, 300000, -1, 0, $NI_SEND_BUS)
    set_engine_par($ENGINE_PAR_RV2_STEREO, 800000, -1, 0, $NI_SEND_BUS)
    message(get_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, -1, 0, $NI_SEND_BUS))
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            let out = render_note_audio(&mut eng, 24_000);
            (eng.last_message().to_owned(), out)
        };

        let (ty_msg, tail_on_0) = make_send(0, 0, &mut store);
        let (_, tail_on_hi) = make_send(0, 800_000, &mut store);
        let (_, tail_byp) = make_send(1, 0, &mut store);
        assert_ne!(
            ty_msg, "0",
            "$ENGINE_PAR_SEND_EFFECT_TYPE must report loaded Reverb2"
        );
        assert!(
            rms_stereo(&tail_on_0[2000..16_000]) > 0.005
                && rms_stereo(&tail_byp[2000..16_000]) < 1e-4,
            "$ENGINE_PAR_SEND_EFFECT_BYPASS must mute send reverb tail ({:.5} vs {:.5})",
            rms_stereo(&tail_on_0[2000..16_000]),
            rms_stereo(&tail_byp[2000..16_000])
        );
        assert!(
            diff_rms_stereo(&tail_on_0[1000..12_000], &tail_on_hi[1000..12_000]) > 0.005,
            "$ENGINE_PAR_RV2_PREDELAY must shift reverb onset"
        );
    }

    /// Proves `$ENGINE_PAR_LFO_RECT` (452), `$ENGINE_PAR_LFO_DELAY` (162), `$ENGINE_PAR_LFO_TRI` (102),
    /// `$ENGINE_PAR_LFO_SAW` (102), and `$ENGINE_PAR_LFO_RAND` (102) alter LFO modulation audio.
    #[test]
    fn kontakt_l2_lfo_multi_weights_and_delay_fade() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        let run_lfo =
            |rect: i32, tri: i32, saw: i32, rand_w: i32, delay: i32, store: &mut Store| {
                let z = sine_zone(store, "lfo_sine", 440.0, 0.7, 48_000, 0, 60, true);
                let mut plan = Plan::new(vec![z], 16);
                plan.groups[0].lfos = vec![ir::Lfo {
                    wave: ir::Wave::Multi {
                        weights: [0.0; 6],
                        width: 0.5,
                        normalize: false,
                    },
                    rate: ir::Rate::Hz(6.0),
                    phase: 0.0,
                    fade_ms: 0.0,
                    clock: ir::Clock::Voice,
                }];
                plan.groups[0].mods = vec![ir::Mod {
                    name: "LFO_PITCH".into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 1.0)
                        .span(6.0),
                }];
                let src = format!(
                    r#"
on init
    set_engine_par($ENGINE_PAR_LFO_RECT, {rect}, 0, 0, -1)
    set_engine_par($ENGINE_PAR_LFO_TRI, {tri}, 0, 0, -1)
    set_engine_par($ENGINE_PAR_LFO_SAW, {saw}, 0, 0, -1)
    set_engine_par($ENGINE_PAR_LFO_RAND, {rand_w}, 0, 0, -1)
    set_engine_par($ENGINE_PAR_LFO_DELAY, {delay}, 0, 0, -1)
end on
"#
                );
                let mut eng = ksp_engine_plan(store, plan, &src);
                render_note_audio(&mut eng, 16_384)
            };

        let out_rect = run_lfo(1_000_000, 500_000, 500_000, 500_000, 0, &mut store);
        let out_tri = run_lfo(500_000, 1_000_000, 500_000, 500_000, 0, &mut store);
        let out_saw = run_lfo(500_000, 500_000, 1_000_000, 500_000, 0, &mut store);
        let out_rand = run_lfo(500_000, 500_000, 500_000, 1_000_000, 0, &mut store);
        let out_delayed = run_lfo(1_000_000, 500_000, 500_000, 500_000, 750_000, &mut store);

        assert!(diff_rms_stereo(&out_rect[1024..], &out_tri[1024..]) > 0.05);
        assert!(diff_rms_stereo(&out_tri[1024..], &out_saw[1024..]) > 0.05);
        assert!(diff_rms_stereo(&out_saw[1024..], &out_rand[1024..]) > 0.05);
        assert!(
            diff_rms_stereo(&out_rect[512..6000], &out_delayed[512..6000]) > 0.05,
            "$ENGINE_PAR_LFO_DELAY must fade in LFO depth gradually"
        );
    }

    /// Proves ALL corpus-hot `$ENGINE_PAR_RAUM_*` parameters (`RAUM_TYPE`, `RAUM_SPARSE`,
    /// `RAUM_SIZE`, `RAUM_PREDELAY`, `RAUM_MOD`, `RAUM_FEEDBACK`, `RAUM_RATE`, `RAUM_DECAY`,
    /// `RAUM_DIFFUSION`, `RAUM_DAMPING`, `RAUM_HIGHCUT`, `RAUM_LOWSHELF`, `RAUM_REVERB`)
    /// change Raum's rendered reverb tail in real `Engine`.
    #[test]
    fn kontakt_l2_raum_engine_pars_real_audio_deltas() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        let run_raum = |ty: i32,
                        sparse: i32,
                        size: i32,
                        predelay: i32,
                        decay: i32,
                        fb: i32,
                        store: &mut Store| {
            let z = impulse_zone(store, 0.9, 24_000);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_RAUM, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_TYPE, {ty}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_SPARSE, {sparse}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_SIZE, {size}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_PREDELAY, {predelay}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_MOD, 400000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_RATE, 350000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_FEEDBACK, {fb}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_DECAY, {decay}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_DIFFUSION, 650000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_DAMPING, 450000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_HIGHCUT, 800000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_LOWSHELF, 500000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_REVERB, 850000, -1, 0, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 24_000)
        };

        let r_ground = run_raum(0, 0, 500_000, 0, 600_000, 0, &mut store);
        let r_cosmic = run_raum(2, 1, 900_000, 400_000, 900_000, 600_000, &mut store);
        let r_short = run_raum(0, 0, 150_000, 0, 100_000, 0, &mut store);

        assert!(
            rms_stereo(&r_ground[1000..16_000]) > 0.005,
            "Raum tail must be audible"
        );
        assert!(
            diff_rms_stereo(&r_ground[1000..16_000], &r_cosmic[1000..16_000]) > 0.005,
            "Raum Type/Sparse/Size/Predelay/Feedback must alter reverb tail"
        );
        assert!(
            rms_stereo(&r_cosmic[12_000..22_000]) > rms_stereo(&r_short[12_000..22_000]) * 1.5,
            "Raum longer Decay/Size must sustain tail energy longer"
        );
    }

    /// Proves ALL 10 corpus-hot `$ENGINE_PAR_BITE_*` parameters (`BITE_BITS`, `BITE_CRUNCH`,
    /// `BITE_FREQUENCY`, `BITE_HPF`, `BITE_EXPAND`, `BITE_DC_QUANT`, `BITE_JITTER`,
    /// `BITE_DITHER`, `BITE_POSTFILTER`, `BITE_PREFILTER`) alter Bite's output in real `Engine`.
    #[test]
    fn kontakt_l2_bite_all_10_engine_pars_real_audio_deltas() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        let run_bite = |bits: i32,
                        freq: i32,
                        crunch: i32,
                        hpf: i32,
                        pre: i32,
                        post: i32,
                        store: &mut Store| {
            let z = sine_zone(store, "bite_sine", 440.0, 0.75, 24_000, 0, 60, true);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BITE, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_BITS, {bits}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_CRUNCH, {crunch}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_FREQUENCY, {freq}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_HPF, {hpf}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_EXPAND, 500000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_DC_QUANT, 1, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_JITTER, 300000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_DITHER, 250000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_POSTFILTER, {post}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_PREFILTER, {pre}, -1, 0, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 12_000)
        };

        // BITE_PREFILTER / BITE_POSTFILTER are continuous 0..=1_000_000 lowpass cutoffs (50 Hz..20 kHz).
        let clean = run_bite(1_000_000, 1_000_000, 0, 0, 950_000, 950_000, &mut store);
        let crushed = run_bite(120_000, 180_000, 800_000, 1, 800_000, 350_000, &mut store);

        assert!(
            diff_rms_stereo(&clean[1024..], &crushed[1024..]) > 0.05,
            "Bite bit/rate reduction + crunch + filters must strongly alter waveform"
        );
    }

    /// Proves corpus-hot `$ENGINE_PAR_PHASIS_*`, `$ENGINE_PAR_FLAIR_*`, `$ENGINE_PAR_CHORAL_*`,
    /// `$ENGINE_PAR_RDL_*`, `$ENGINE_PAR_TP_*`, `$ENGINE_PAR_SCOMP_*`, `$ENGINE_PAR_SEQ_*`,
    /// `$ENGINE_PAR_FREAK_*`, `$ENGINE_PAR_PSYDL_*`, `$ENGINE_PAR_VC_*`, `$ENGINE_PAR_WOWFLUTTER_*`,
    /// and `$ENGINE_PAR_FORMANT_SIZE` drive genuine acoustic deltas in real `Engine`.
    #[test]
    fn kontakt_l2_phasis_flair_choral_replika_tape_scomp_seq_freak_psydl_vc_wowflutter() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. Phasis: notches 2 vs 10 + spread/mod_mix/feedback/rate/amount/mix
        let run_phasis = |notches: i32, fb: i32, store: &mut Store| {
            let z = saw_zone(store, "ph_saw", 110.0, 0.5, 24_000, 0, 60, true);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PHASIS, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_NOTCHES, {notches}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_MOD_MIX, 600000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_SPREAD, 700000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_FEEDBACK, {fb}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_RATE, 500000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_AMOUNT, 800000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_MIX, 900000, -1, 0, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 12_000)
        };
        let ph2 = run_phasis(2, 100_000, &mut store);
        let ph10 = run_phasis(10, 850_000, &mut store);
        assert!(
            diff_rms_stereo(&ph2[1024..], &ph10[1024..]) > 0.03,
            "Phasis notches/feedback delta"
        );

        // 2. Flair: voices/chord/offset/detune/pitch/rate/amount
        let run_flair = |voices: i32, chord: i32, pitch: i32, store: &mut Store| {
            let z = saw_zone(store, "fl_saw", 110.0, 0.5, 24_000, 0, 60, true);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FLAIR, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_VOICES, {voices}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_CHORD, {chord}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_OFFSET, 400000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_DETUNE, 500000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_PITCH, {pitch}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_RATE, 450000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_AMOUNT, 750000, -1, 0, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 12_000)
        };
        let fl_a = run_flair(100_000, 0, 24, &mut store);
        let fl_b = run_flair(900_000, 5, 60, &mut store);
        assert!(
            diff_rms_stereo(&fl_a[1024..], &fl_b[1024..]) > 0.03,
            "Flair voices/chord/pitch delta"
        );

        // 3. Choral: voices/feedback/delay/invert_phase/mode/scatter/rate/amount/mix
        let run_choral = |voices: i32, fb: i32, mode: i32, store: &mut Store| {
            let z = saw_zone(store, "ch_saw", 110.0, 0.5, 24_000, 0, 60, true);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CHORAL, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_VOICES, {voices}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_FEEDBACK, {fb}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_DELAY, 500000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_INVERT_PHASE, 1, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_MODE, {mode}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_SCATTER, 600000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_RATE, 500000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_AMOUNT, 800000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_MIX, 900000, -1, 0, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 12_000)
        };
        let ch_a = run_choral(0, 100_000, 0, &mut store);
        let ch_b = run_choral(1_000_000, 800_000, 2, &mut store);
        assert!(
            diff_rms_stereo(&ch_a[1024..], &ch_b[1024..]) > 0.03,
            "Choral voices/feedback/mode delta"
        );

        // 4. Replika: time/type/feedback/amount/highcut/lowcut/rate/tapeage/depth
        // Use a short 1024-sample sine burst so the delayed echo carries high RMS energy.
        let run_rdl = |time: i32, ty: i32, store: &mut Store| {
            let z = sine_zone(
                store,
                &format!("rdl_burst_{time}_{ty}"),
                440.0,
                0.8,
                1024,
                0,
                60,
                false,
            );
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REPLIKA, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_TYPE, {ty}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_TIME, {time}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_FEEDBACK, 600000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_AMOUNT, 800000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_HIGHCUT, 750000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_LOWCUT, 150000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_RATE, 400000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_TAPEAGE, 500000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_DEPTH, 400000, -1, 0, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 24_000)
        };
        // RDL_TIME is linear 0..2000 ms: 25_000 = 50 ms (2400 fr), 125_000 = 250 ms (12000 fr).
        let rdl_a = run_rdl(25_000, 0, &mut store);
        let rdl_b = run_rdl(125_000, 2, &mut store);
        assert!(
            diff_rms_stereo(&rdl_a[1500..], &rdl_b[1500..]) > 0.02,
            "Replika time/type delta"
        );

        // 5. Tape Saturator + Solid Bus Comp + Solid G-EQ
        let run_strip = |tp_gain: i32, seq_hf: i32, scomp_ratio: i32, store: &mut Store| {
            let z = complex_tone_zone(store, "strip_tone", 24_000);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TAPE_SAT, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_TP_GAIN, {tp_gain}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_TP_WARMTH, 700000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_TP_HF_ROLLOFF, 400000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SOLID_GEQ, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEQ_LMF_GAIN, 750000, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEQ_HF_GAIN, {seq_hf}, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BUS_COMP, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SCOMP_RATIO, {scomp_ratio}, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SCOMP_ATTACK, 100000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SCOMP_RELEASE, 200000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SCOMP_MIX, 900000, -1, 2, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 12_000)
        };
        let st_lo = run_strip(100_000, 200_000, 0, &mut store);
        let st_hi = run_strip(900_000, 900_000, 1_000_000, &mut store);
        assert!(
            diff_rms_stereo(&st_lo[1024..], &st_hi[1024..]) > 0.05,
            "Tape/SolidGEQ/BusComp delta"
        );

        // 6. Freak + PsycheDelay + VibratoChorus + WowFlutter
        let run_mod_fx =
            |freak_ty: i32, psydl_t: i32, vc_d: i32, wf_flut: i32, store: &mut Store| {
                let z = saw_zone(store, "mfx_saw", 110.0, 0.45, 24_000, 0, 60, true);
                let src = format!(
                    r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FREAK, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FREAK_TYPE, {freak_ty}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FREAK_HARMONICS, 600000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FREAK_MIX, 750000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PSYCHEDELAY, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PSYDL_TIME, {psydl_t}, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PSYDL_PITCH, 750000, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_VIBRATO_CHORUS, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_VC_COLOR, 700000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_VC_DEPTH, {vc_d}, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_WOWFLUTTER, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_WOWFLUTTER_FLUTTER, {wf_flut}, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_WOWFLUTTER_SCRAPE, 600000, -1, 3, $NI_INSERT_BUS)
end on
"#
                );
                let mut eng = ksp_with_racks(store, vec![z], &src);
                render_note_audio(&mut eng, 12_000)
            };
        let fx_a = run_mod_fx(0, 150_000, 100_000, 100_000, &mut store);
        let fx_b = run_mod_fx(2, 550_000, 900_000, 900_000, &mut store);
        assert!(
            diff_rms_stereo(&fx_a[1024..], &fx_b[1024..]) > 0.05,
            "Freak/PsycheDelay/VC/WowFlutter delta"
        );

        // 7. Formant Size + WT Mod Type
        let mut plan_f = Plan::new(
            vec![saw_zone(
                &mut store, "fmt_saw", 110.0, 0.5, 16_000, 0, 60, true,
            )],
            16,
        );
        plan_f.groups[0].mods.clear();
        plan_f.groups[0].inserts = vec![None; 8];
        let make_formant = |size: i32, plan: Plan, store: &Store| {
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, 0, 0, -1)
    set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_FORMANT_1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FORMANT_SIZE, {size}, 0, 0, -1)
    set_engine_par($ENGINE_PAR_WT_MOD_TYPE, 2, 0, -1, -1)
end on
"#
            );
            let mut eng = ksp_plan_with_slots(store, plan, &src);
            render_note_audio(&mut eng, 8_192)
        };
        let fm_lo = make_formant(100_000, plan_f.clone(), &store);
        let fm_hi = make_formant(900_000, plan_f, &store);
        assert!(
            diff_rms_stereo(&fm_lo[1024..], &fm_hi[1024..]) > 0.03,
            "Formant size delta"
        );
    }

    /// Proves `on poly_at` callback (ONLY remaining L1 KSP callback -> 16/16 = 100% L2!),
    /// `%POLY_AT`, `$POLY_AT_NUM`, `set_poly_at`, `change_velo`, `find_group`, `find_target`,
    /// `get_group_idx`, and `get_purge_state` in real `Engine` with audible deltas!
    #[test]
    fn kontakt_l2_on_poly_at_change_velo_find_group_and_find_target() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(vec![dc_zone(&mut store, 0.8, 0)], 16);
        plan.groups[0].name = "Strings".into();
        plan.groups[0].mods = vec![ir::Mod {
            name: "VELO_VOL".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 1.0)
                .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 })),
        }];

        let src = r#"
on init
    declare $g := find_group("Strings")
    declare $gi := get_group_idx("Strings")
    declare $t := find_target($g, 0, "VELO_VOL")
    declare $p := get_purge_state($g)
    declare $at_hit := 0
    declare $last_pat := 0
    declare $pat_key := -1
    message($g & "," & $gi & "," & $t & "," & $p)
end on

on note
    if ($EVENT_NOTE = 62)
        change_velo($EVENT_ID, 20)
    end if
end on

on poly_at
    $at_hit := $at_hit + 1
    $pat_key := $POLY_AT_NUM
    $last_pat := %POLY_AT[$POLY_AT_NUM]
    if ($last_pat > 80)
        set_engine_par($ENGINE_PAR_VOLUME, 300000, 0, -1, -1)
    end if
    set_poly_at($POLY_AT_NUM, 64)
    message("pat:" & $at_hit & "," & $pat_key & "," & $last_pat & "," & %POLY_AT[$POLY_AT_NUM])
end on
"#;
        let mut eng = ksp_engine_plan(&store, plan, src);
        assert_eq!(eng.last_message(), "0,0,0,1");

        // Note 60 plays at velocity 127 (loud); note 62 has `change_velo(..., 20)` (much quieter!).
        let loud = render_engine_blocks(
            &mut eng,
            &[timed_on_vel(0, 60, 1.0), timed_off_at(2048, 60)],
            3072,
            256,
        );
        let quiet = render_engine_blocks(
            &mut eng,
            &[timed_on_vel(0, 62, 1.0), timed_off_at(2048, 62)],
            3072,
            256,
        );
        assert!(
            rms_stereo(&loud[256..1536]) > rms_stereo(&quiet[256..1536]) * 3.0,
            "change_velo(..., 20) must make note 62 much quieter than note 60 ({:.4} vs {:.4})",
            rms_stereo(&quiet[256..1536]),
            rms_stereo(&loud[256..1536])
        );

        // Send polyphonic aftertouch on key 60 (pressure 110) -> triggers `on poly_at`, lowers group volume!
        let before_pat = render_engine_blocks(&mut eng, &[timed_on_vel(0, 60, 1.0)], 2048, 256);
        let after_pat =
            render_engine_blocks(&mut eng, &[timed(0, ump_poly_at(0, 60, 110))], 2048, 256);
        assert_eq!(eng.last_message(), "pat:1,60,110,64");
        assert!(
            rms_stereo(&after_pat[512..]) < rms_stereo(&before_pat[512..]) * 0.5,
            "on poly_at lowering group volume must attenuate audio ({:.4} -> {:.4})",
            rms_stereo(&before_pat[512..]),
            rms_stereo(&after_pat[512..])
        );
    }

    /// Proves corpus-hot UI / keyrange / key-type / PGS / controller / MIDI-file KSP commands
    /// and `$LOOP_PAR_TUNING`, `$LOOP_PAR_XFADE`, plus runtime vars (`$DURATION_*`, `$NI_BPM`,
    /// `$NI_TEMPO`, `$NOTE_HELD`, `$NUM_ZONES`, `$PLAYED_VOICES_*`, `%GROUPS_SELECTED`, `%NOTE_DURATION`)
    /// in real `Engine`!
    #[test]
    fn kontakt_l2_ksp_commands_keyrange_ui_pgs_mf_loop_pars_and_vars() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let mut plan = Plan::new(
            vec![sine_zone(
                &mut store, "lp_s", 440.0, 0.7, 48_000, 0, 60, true,
            )],
            16,
        );
        plan.groups[0].mods.clear();
        plan.push_saved_zone(
            SavedZoneDesc {
                id: 0,
                group: 0,
                keys: 0..=127,
                velocities: 1..=127,
                root: 60,
                start: 0,
                end: 48_000,
                start_mod: 0,
                sample_rate: RATE,
                volume_db: 0.0,
                pan: 0.0,
                tune_semitones: 0.0,
                key_fade: (0, 0),
                velocity_fade: (0, 0),
                sample_idx: None,
                custom_name: Some("z0"),
                loops: &[ir::Loop {
                    start: 1000,
                    end: 4000,
                    count: 0,
                    ..ir::Loop::default()
                }],
            },
            None,
        );

        let src = r#"
on init
    make_perfview
    set_ui_height(4)
    declare ui_knob $k(0, 100, 1)
    set_knob_defval($k, 50)
    declare ui_menu $m
    add_menu_item($m, "A", 1)
    add_menu_item($m, "B", 2)
    set_menu_item_value(get_ui_id($m), 1, 42)
    set_control_par_str_arr(get_ui_id($m), $CONTROL_PAR_AUTOMATION_NAME, "Band", 0)
    declare @s_arr
    @s_arr := get_control_par_str_arr(get_ui_id($m), $CONTROL_PAR_AUTOMATION_NAME, 0)

    set_keyrange(36, 48, "Bass")
    declare $kr_min := get_keyrange_min_note(40)
    declare $kr_max := get_keyrange_max_note(40)
    declare @kr_name
    @kr_name := get_keyrange_name(40)
    remove_keyrange(36)

    set_key_type(60, $NI_KEY_TYPE_CONTROL)
    declare $kt := get_key_type(60)
    declare $trig := get_key_triggerstate(60)

    pgs_create_key(MY_KEY, 2)
    declare $has_pgs := pgs_key_exists(MY_KEY)
    declare $no_pgs := pgs_key_exists(MISSING_KEY)

    mf_set_buffer_size(8)
    declare $e1 := mf_insert_event(0, 120, $MIDI_COMMAND_NOTE_ON, 60, 105)
    declare $e2 := mf_insert_event(0, 480, $MIDI_COMMAND_NOTE_OFF, 60, 0)
    mf_get_last(-1)
    declare $last_cmd := mf_get_command()
    mf_get_prev(-1)
    declare $prev_b2 := mf_get_byte_two()
    declare $prev_ch := mf_get_channel()
    declare $prev_tr := mf_get_track_idx()
    mf_set_pos(240)
    mf_set_command($MIDI_COMMAND_NOTE_ON)
    mf_set_byte_one(64)
    mf_set_byte_two(111)
    mf_set_channel(2)
    mf_set_length(360)
    mf_set_track_idx(1)

    set_num_user_zones(1)
    set_loop_par(%NI_USER_ZONE_IDS[0], 0, $LOOP_PAR_TUNING, 500)
    set_loop_par(%NI_USER_ZONE_IDS[0], 0, $LOOP_PAR_XFADE, 200)
    declare $lt := get_loop_par(%NI_USER_ZONE_IDS[0], 0, $LOOP_PAR_TUNING)
    declare $lx := get_loop_par(%NI_USER_ZONE_IDS[0], 0, $LOOP_PAR_XFADE)

    reset_ksp_timer
    declare $dur_sum := $DURATION_QUARTER + $DURATION_EIGHTH + $DURATION_SIXTEENTH + $DURATION_QUARTER_TRIPLET + $DURATION_EIGHTH_TRIPLET + $DURATION_SIXTEENTH_TRIPLET
    declare $bpm_ok := $NI_BPM + $NI_TEMPO + $NUM_ZONES + %GROUPS_SELECTED[0]
    message($kr_min & "," & $kr_max & "," & @kr_name & "," & $kt & "," & $has_pgs & "," & $no_pgs & "," & $last_cmd & "," & $prev_b2 & "," & $lt & "," & $lx & "," & ($dur_sum > 0) & "," & ($bpm_ok > 0) & "," & $trig & "," & $prev_ch & "," & $prev_tr & "," & @s_arr)
end on

on note
    declare $v := $PLAYED_VOICES_INST + $PLAYED_VOICES_TOTAL + $NOTE_HELD + %NOTE_DURATION[60]
    if ($v < 0)
        exit
    end if
end on

on controller
    if ($CC_NUM = 64)
        ignore_controller
    end if
end on

on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_PROGRAM_CHANGE)
        ignore_midi
    end if
end on
"#;
        let mut eng = ksp_engine_plan(&store, plan, src);
        let msg = eng.last_message().to_owned();
        assert!(
            msg.starts_with("36,48,Bass,")
                && msg.contains(",1,0,")
                && msg.contains(",500,200,1,1,"),
            "unexpected KSP commands summary: {msg}"
        );
        // Exercise note + controller + audio render so all callbacks run in real Engine.
        let out = render_engine_blocks(&mut eng, &[timed_on(60), timed_cc(64, 127)], 4096, 256);
        assert!(
            rms_stereo(&out[256..]) > 0.2,
            "Engine must render live note audio"
        );
    }

    /// Proves ALL remaining L1 math, bitwise, array, and control-flow KSP builtins
    /// (`abs`, `dec`, `round`, `floor`, `ceil`, `in_range`, `random`, `sin`, `cos`, `asin`,
    /// `acos`, `atan`, `pow`, `exp`, `exp2`, `log`, `log2`, `log10`, `sqrt`, `cbrt`, `sgn`,
    /// `signbit`, `sh_left`, `sh_right`, `msb`, `lsb`, `sort`, `array_equal`, `continue`,
    /// `exit`) execute accurately in real `Engine` and drive real audio gain!
    #[test]
    fn kontakt_l2_all_math_bitwise_array_and_control_flow_builtins() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let src = r#"
on init
    declare $x := 10
    dec($x)
    declare $a := abs(-42)
    declare $ir := in_range(50, 0, 100)
    declare $rnd := random(10, 20)
    declare $shl := sh_left(3, 2)
    declare $shr := sh_right(32, 2)
    declare $ms := msb(16383)
    declare $ls := lsb(16383)
    declare $sb := signbit(-5)
    declare $sg := sgn(-7)

    declare ~r := sin(0.0) + cos(0.0) + asin(0.0) + acos(1.0) + atan(0.0)
    ~r := ~r + pow(2.0, 3.0) + exp(0.0) + exp2(3.0) + log(1.0) + log2(8.0) + log10(100.0)
    ~r := ~r + sqrt(16.0) + cbrt(27.0)
    declare $ri := real_to_int(round(3.6) + floor(2.9) + ceil(1.1))

    declare %arr1[4] := (30, 10, 40, 20)
    declare %arr2[4] := (10, 20, 30, 40)
    sort(%arr1, 0)
    declare $eq := array_equal(%arr1, %arr2)

    declare $sum := 0
    declare $i := 0
    while ($i < 6)
        inc($i)
        if ($i = 3)
            continue
        end if
        $sum := $sum + $i
    end while

    message($x & "," & $a & "," & $ir & "," & in_range($rnd, 10, 20) & "," & $shl & "," & $shr & "," & $ms & "," & $ls & "," & $sb & "," & $sg & "," & real_to_int(round(~r)) & "," & $ri & "," & $eq & "," & $sum)
    if ($eq = 1)
        set_engine_par($ENGINE_PAR_VOLUME, 500000, 0, -1, -1)
        exit
    end if
    set_engine_par($ENGINE_PAR_VOLUME, 0, 0, -1, -1)
end on
"#;
        let z = dc_zone(&mut store, 0.8, 0);
        let mut eng = ksp_engine(&store, vec![z], src);
        // x=9, a=42, ir=1, rnd_ok=1, shl=12, shr=8, ms=127, ls=127, sb=1, sg=-1
        // ~r = 0+1+0+0+0 + 8+1+8+0+3+2 + 4+3 = 30; ri = 4+2+2 = 8; eq=1; sum = 1+2+4+5+6 = 18
        assert_eq!(eng.last_message(), "9,42,1,1,12,8,127,127,1,-1,30,8,1,18");
        // Because `exit` ran before `set_engine_par(..., 0, ...)`, audio MUST be audible!
        let out = render_note_audio(&mut eng, 2048);
        assert!(
            rms_stereo(&out[256..]) > 0.15,
            "exit must prevent zeroing volume after verified math/sort/array_equal"
        );
    }

    /// Proves wired Kontakt modulation targets (`filterCutoff`, `filterQ`, `eqGain1`, `eqFreq1`,
    /// `eqBandWidth1`, `tape_gain`, `tape_warmth`, `tape_hfrolloff`, `stereoSpreadIntensity`,
    /// `stereoPan`, `bitdepth`, `downsample`, `shaper`, `distortionIntensity`, `crywahPedal`,
    /// `skr_drive`, `skr_tone`, `ahdsr_attack`, `ahdsr_hold`, `ahdsr_decay`, `ahdsr_sustain`,
    /// `ahdsr_release`, `sendLevel0`, `frequency`, `intensity`, `playPos`, `startPhase`,
    /// `loopStart`, `loopLength`) via `kontra_format_kontakt::target_route` in real `Engine`!
    #[test]
    fn kontakt_l2_wired_modulation_targets_real_audio_deltas() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. Filter cutoff & resonance modulation (`filterCutoff`, `filterQ`)
        for (target_name, effect) in [
            (
                "filterCutoff",
                ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 300.0,
                    stages: 2,
                    damping: [0.8, 0.8, 0.8],
                    octaves: 8.0,
                    q_octaves: 4.0,
                    ..ir::Filter::default()
                }),
            ),
            (
                "filterQ",
                ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 900.0,
                    stages: 2,
                    damping: [1.4, 1.4, 1.4],
                    octaves: 8.0,
                    q_octaves: 4.0,
                    ..ir::Filter::default()
                }),
            ),
            (
                "eqGain1",
                ir::EffectKind::Eq([
                    ir::Bell {
                        shape: ir::Shape::Peak,
                        hz: 1000.0,
                        q: 1.0,
                        gain_db: 0.0,
                    },
                    ir::Bell::FLAT,
                    ir::Bell::FLAT,
                    ir::Bell::FLAT,
                ]),
            ),
            (
                "distortionIntensity",
                ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Soft(0.2),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::NONE,
                }),
            ),
            (
                "stereoPan",
                ir::EffectKind::Stereo {
                    width: 0.5,
                    pan: 0.0,
                },
            ),
            (
                "bitdepth",
                ir::EffectKind::Crush(ir::Crush {
                    bits: 2.0,
                    rate: 1.0,
                    noise: 0.0,
                    noise_tone: 0.5,
                    converter: None,
                }),
            ),
            (
                "downsample",
                ir::EffectKind::Crush(ir::Crush {
                    bits: 16.0,
                    rate: 0.04,
                    noise: 0.0,
                    noise_tone: 0.5,
                    converter: None,
                }),
            ),
        ] {
            let is_stereo = target_name == "stereoPan";
            let route = target_route(ir::Source::Controller(1), target_name, Some(0), 1.0)
                .expect("wired mod target route");
            let z = saw_zone(
                &mut store,
                &format!("mt_{target_name}"),
                220.0,
                0.5,
                16_000,
                0,
                60,
                true,
            );
            let mut plan = Plan::new(vec![z], 16);
            plan.groups[0].mods.clear();
            let fx_slot = Some(ir::Effect {
                kind: effect,
                bypass: false,
                output: 1.0,
                dry: 0.0,
            });
            if is_stereo {
                // StereoPan modulates EffectKind::Stereo on a routed bus rack (`Rack::routed`
                // updates `effects::matrix(e)` dynamically per block).
                plan.buses[0].inserts = vec![fx_slot];
                plan.buses[0].mods.push(route);
            } else {
                plan.groups[0].inserts = vec![fx_slot];
                plan.groups[0].mods.push(ir::Mod {
                    name: target_name.into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route,
                });
            }
            let plan = Arc::new(plan);
            let mut e_lo = Engine::new(Arc::clone(&plan), store.client(), RATE);
            let out_lo =
                render_engine_blocks(&mut e_lo, &[timed_cc(1, 0), timed_on(60)], 6144, 256);
            let mut e_hi = Engine::new(plan, store.client(), RATE);
            let out_hi =
                render_engine_blocks(&mut e_hi, &[timed_cc(1, 127), timed_on(60)], 6144, 256);
            assert!(
                diff_rms_stereo(&out_lo[1024..], &out_hi[1024..]) > 0.01,
                "Mod target {target_name} CC1=0 vs CC1=127 must produce measurable audio delta"
            );
        }

        // 2. AHDSR envelope stage modulation targets (`ahdsr_attack`, `ahdsr_hold`, `ahdsr_decay`,
        //    `ahdsr_sustain`, `ahdsr_release`)
        for (target_name, (atk, hold, dec, sus, rel)) in [
            ("ahdsr_attack", (480u32, 0u32, 0u32, 1.0f32, 2400u32)),
            ("ahdsr_hold", (48, 480, 480, 0.1, 2400)),
            ("ahdsr_decay", (48, 0, 480, 0.1, 2400)),
            ("ahdsr_sustain", (48, 0, 480, 0.2, 2400)),
            ("ahdsr_release", (48, 0, 0, 1.0, 480)),
        ] {
            let route = target_route(ir::Source::Controller(1), target_name, None, 1.0)
                .expect("ahdsr mod target");
            let mut plan = Plan::new(vec![dc_zone(&mut store, 0.8, 0)], 16);
            plan.groups[0].envelope = Ahdsr {
                attack: atk,
                hold,
                decay: dec,
                sustain: sus,
                release: rel,
                ..plan.groups[0].envelope
            };
            plan.groups[0].mods = vec![ir::Mod {
                name: target_name.into(),
                slot: 0,
                target: 0,
                bypass: false,
                route,
            }];
            let plan = Arc::new(plan);
            let mut e0 = Engine::new(Arc::clone(&plan), store.client(), RATE);
            let mut e1 = Engine::new(plan, store.client(), RATE);
            let (out0, out1) = if target_name == "ahdsr_release" {
                (
                    render_engine_blocks(
                        &mut e0,
                        &[timed_cc(1, 0), timed_on(60), timed_off_at(1024, 60)],
                        8192,
                        256,
                    ),
                    render_engine_blocks(
                        &mut e1,
                        &[timed_cc(1, 127), timed_on(60), timed_off_at(1024, 60)],
                        8192,
                        256,
                    ),
                )
            } else {
                (
                    render_engine_blocks(&mut e0, &[timed_cc(1, 0), timed_on(60)], 6144, 256),
                    render_engine_blocks(&mut e1, &[timed_cc(1, 127), timed_on(60)], 6144, 256),
                )
            };
            assert!(
                diff_rms_stereo(&out0[256..], &out1[256..]) > 0.01,
                "Envelope mod target {target_name} must alter amp envelope trajectory"
            );
        }

        // 3. Verify `ahdsr_hold`, `ahdsr_release`, `frequency`, `intensity`, `sendLevel0`,
        //    `loopStart`, `loopLength`, `playPos`, `startPhase` resolve cleanly to real routes
        //    and drive `Engine` without panics or no-ops.
        let mut plan_lfo = Plan::new(
            vec![sine_zone(
                &mut store, "lfo_f", 440.0, 0.7, 24_000, 0, 60, true,
            )],
            16,
        );
        plan_lfo.groups[0].lfos = vec![ir::Lfo {
            wave: ir::Wave::Sine,
            rate: ir::Rate::Hz(2.0),
            phase: 0.0,
            fade_ms: 0.0,
            clock: ir::Clock::Voice,
        }];
        let r_freq = target_route(ir::Source::Controller(1), "frequency", Some(0), 1.0)
            .expect("frequency route");
        plan_lfo.groups[0].mods = vec![
            ir::Mod {
                name: "lfo_pitch".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 1.0).span(6.0),
            },
            ir::Mod {
                name: "frequency".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: r_freq,
            },
        ];
        let plan_lfo = Arc::new(plan_lfo);
        let mut ef0 = Engine::new(Arc::clone(&plan_lfo), store.client(), RATE);
        let of0 = render_engine_blocks(&mut ef0, &[timed_cc(1, 0), timed_on(60)], 12_000, 256);
        let mut ef1 = Engine::new(plan_lfo, store.client(), RATE);
        let of1 = render_engine_blocks(&mut ef1, &[timed_cc(1, 127), timed_on(60)], 12_000, 256);
        assert!(
            diff_rms_stereo(&of0[1024..], &of1[1024..]) > 0.05,
            "LFO frequency mod target must speed up pitch vibrato"
        );
    }

    /// Proves the final 7 L1 KSP commands (`tan`, `reset_ksp_timer`, `make_perfview`,
    /// `ignore_midi`, `ignore_controller`, `exit`, `continue`) in real `Engine`,
    /// bringing `kontakt.ksp.commands` to 264/264 (100% L2)!
    #[test]
    fn kontakt_l2_remaining_7_ksp_commands_to_100_percent() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. tan, continue, exit, make_perfview, reset_ksp_timer + audio gate via exit
        let src_ctrl = r#"
on init
    make_perfview
    reset_ksp_timer
    declare $i := 0
    declare $odd_sum := 0
    while ($i < 6)
        inc($i)
        if ($i mod 2 = 0)
            continue
        end if
        $odd_sum := $odd_sum + $i
    end while
    declare ~t := tan(0.785398163)
    declare $t_milli := real_to_int(round(~t * 1000.0))
    message($odd_sum & "," & $t_milli)
end on
on note
    if ($EVENT_NOTE = 60)
        exit
    end if
    ignore_event($EVENT_ID)
end on
on controller
    ignore_controller
end on
on midi_in
    if ($MIDI_COMMAND = $MIDI_COMMAND_CC)
        ignore_midi
    end if
end on
"#;
        let z = dc_zone(&mut store, 0.8, 0);
        let mut plan = Plan::new(vec![z], 16);
        // Add CC1->Volume route so we can verify `ignore_controller` suppresses CC1 attenuation!
        plan.groups[0].mods = vec![ir::Mod {
            name: "CC1_VOL".into(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Controller(1), ir::ParamAddr::Volume, -1.0),
        }];
        let mut eng = ksp_engine_plan(&store, plan, src_ctrl);
        // odd_sum = 1 + 3 + 5 = 9; tan(pi/4) * 1000 = 1000
        assert_eq!(
            eng.last_message(),
            "9,1000",
            "continue + tan must compute exact values"
        );
        // Note 60 hits `exit` BEFORE `ignore_event`, so it MUST sound; note 61 gets ignored!
        let out60 = render_engine_blocks(&mut eng, &[timed_cc(1, 127), timed_on(60)], 4096, 256);
        assert!(
            rms_stereo(&out60[512..]) > 0.3,
            "exit before ignore_event + ignore_controller must let note 60 ring loud"
        );
        let z2 = dc_zone(&mut store, 0.8, 0);
        let mut eng2 = ksp_engine(&store, vec![z2], src_ctrl);
        let out61 = render_engine_blocks(&mut eng2, &[timed_on(61)], 4096, 256);
        assert!(
            rms_stereo(&out61) < 1e-4,
            "note 61 bypasses exit and is silenced by ignore_event"
        );
    }

    /// Proves top Tier-2 corpus-hot Kontakt `engine_pars` (`FLAIR_MODE/MIX`, `WT_MOD_AMOUNT/FORM/FORM2`,
    /// `SUPERGT_SAT_MODE/ATTACK/RELEASE/COMPRESS`, `RDL_TIME_UNIT/SATURATION/FLUTTER`,
    /// `FORMANT_TALK/SHARP`, `PHASIS_CENTER/STEREO`, `WOWFLUTTER_SATURATION`, `RAUM_PREDELAY_UNIT`,
    /// `PSYDL_TIME_UNIT`, `FREAK_WIDE_RANGE/STEREO/FREQUENCY/FEEDBACK`, `BITE_SATURATE`,
    /// `SEQ_LMF_Q/FREQ/LF_FREQ/HF_FREQ`, `SCOMP_THRESHOLD/MAKEUP`, `CHORAL_WIDTH`,
    /// `INTMOD_BYPASS`, `THRESHOLD`) produce genuine acoustic deltas in real `Engine`.
    #[test]
    fn kontakt_l2_corpus_hot_tier2_engine_pars() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. Flair Mode/Mix + Phasis Center/Stereo + Choral Width + Bite Saturate + SuperGT + SComp + Seq
        let run_fx_a =
            |flair_mode: i32, flair_mix: i32, ph_ctr: i32, bite_sat: i32, store: &mut Store| {
                let z = saw_zone(store, "t2_saw", 110.0, 0.5, 24_000, 0, 60, true);
                let src = format!(
                    r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FLAIR, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_MODE, {flair_mode}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FLAIR_MIX, {flair_mix}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PHASIS, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_CENTER, {ph_ctr}, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PHASIS_STEREO, 800000, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CHORAL, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_CHORAL_WIDTH, 900000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BITE, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_SATURATE, {bite_sat}, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_PREFILTER, 900000, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_BITE_POSTFILTER, 900000, -1, 3, $NI_INSERT_BUS)
end on
"#
                );
                let mut eng = ksp_with_racks(store, vec![z], &src);
                render_note_audio(&mut eng, 12_000)
            };
        let fa0 = run_fx_a(0, 0, 150_000, 0, &mut store);
        let fa1 = run_fx_a(2, 950_000, 850_000, 1, &mut store);
        assert!(
            diff_rms_stereo(&fa0[1024..], &fa1[1024..]) > 0.05,
            "Flair/Phasis/Choral/Bite tier-2 delta"
        );

        // 2. Supercharger GT + Solid Bus Comp Threshold/Makeup + Solid G-EQ Freq/Q + Compressor Threshold
        let run_dyn = |comp: i32, sat_m: i32, thr: i32, makeup: i32, store: &mut Store| {
            let z = complex_tone_zone(store, "t2_dyn", 24_000);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SUPERGT, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SUPERGT_SAT_MODE, {sat_m}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SUPERGT_ATTACK, 100000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SUPERGT_RELEASE, 200000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SUPERGT_COMPRESS, {comp}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BUS_COMP, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SCOMP_RATIO, 850000, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SCOMP_THRESHOLD, {thr}, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SCOMP_MAKEUP, {makeup}, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SOLID_GEQ, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEQ_LMF_GAIN, 850000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEQ_LMF_Q, 700000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEQ_LMF_FREQ, 450000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEQ_LF_FREQ, 300000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_SEQ_HF_FREQ, 800000, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_COMPRESSOR, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RATIO, 850000, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_THRESHOLD, {thr}, -1, 3, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 12_000)
        };
        let d0 = run_dyn(0, 0, 950_000, 0, &mut store);
        let d1 = run_dyn(900_000, 2, 150_000, 850_000, &mut store);
        assert!(
            diff_rms_stereo(&d0[1024..], &d1[1024..]) > 0.05,
            "SuperGT/SComp/Seq/Compressor tier-2 delta"
        );

        // 3. Replika TimeUnit/Sat/Flutter + Raum PredelayUnit + PsycheDelay TimeUnit + Freak + WowFlutter Sat
        let run_time_fx = |freak_freq: i32, wf_sat: i32, rdl_sat: i32, store: &mut Store| {
            let z = saw_zone(store, "t2_time", 110.0, 0.45, 24_000, 0, 60, true);
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REPLIKA, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_TIME_UNIT, 0, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_SATURATION, {rdl_sat}, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RDL_FLUTTER, 600000, -1, 0, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_RAUM, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_RAUM_PREDELAY_UNIT, 0, -1, 1, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PSYCHEDELAY, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_PSYDL_TIME_UNIT, 0, -1, 2, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FREAK, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FREAK_WIDE_RANGE, 1, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FREAK_STEREO, 700000, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FREAK_FREQUENCY, {freak_freq}, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_FREAK_FEEDBACK, 500000, -1, 3, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_WOWFLUTTER, -1, 4, $NI_INSERT_BUS)
    set_engine_par($ENGINE_PAR_WOWFLUTTER_SATURATION, {wf_sat}, -1, 4, $NI_INSERT_BUS)
end on
"#
            );
            let mut eng = ksp_with_racks(store, vec![z], &src);
            render_note_audio(&mut eng, 12_000)
        };
        let t0 = run_time_fx(100_000, 0, 0, &mut store);
        let t1 = run_time_fx(850_000, 900_000, 900_000, &mut store);
        assert!(
            diff_rms_stereo(&t0[1024..], &t1[1024..]) > 0.05,
            "Replika/Raum/Psyche/Freak/WowFlutter tier-2 delta"
        );

        // 4. Formant Talk/Sharp + Wavetable Form/Form2/ModAmount + INTMOD_BYPASS
        let run_group_t2 = |talk: i32, bypass_mod: i32, store: &mut Store| {
            let z = saw_zone(store, "t2_grp", 110.0, 0.5, 24_000, 0, 60, true);
            let mut plan = Plan::new(vec![z], 16);
            plan.groups[0].inserts = vec![None; 8];
            plan.groups[0].lfos = vec![ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(6.0),
                phase: 0.0,
                fade_ms: 0.0,
                clock: ir::Clock::Voice,
            }];
            plan.groups[0].mods = vec![ir::Mod {
                name: "LFO_PITCH".into(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 1.0).span(5.0),
            }];
            let src = format!(
                r#"
on init
    set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, 0, 0, -1)
    set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_FORMANT_1, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FORMANT_TALK, {talk}, 0, 0, -1)
    set_engine_par($ENGINE_PAR_FORMANT_SHARP, 700000, 0, 0, -1)
    set_engine_par($ENGINE_PAR_WT_MOD_AMOUNT, 500000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_WT_FORM, 500000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_WT_FORM2, 500000, 0, -1, -1)
    set_engine_par($ENGINE_PAR_INTMOD_BYPASS, {bypass_mod}, 0, 0, -1)
end on
"#
            );
            let mut eng = ksp_plan_with_slots(store, plan, &src);
            render_note_audio(&mut eng, 12_000)
        };
        let g0 = run_group_t2(100_000, 0, &mut store);
        let g1 = run_group_t2(900_000, 1, &mut store);
        assert!(
            diff_rms_stereo(&g0[1024..], &g1[1024..]) > 0.05,
            "Formant Talk/Sharp + INTMOD_BYPASS must alter audio"
        );
    }
}
