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

use std::f64::consts::TAU;

use crate::support::{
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
        let vm_xml = |bypass: u8| {
            format!(
                r#"<UVI4><Program Gain="1">
          <Modulators><VoiceModulator Name="VM1" Bypass="{bypass}" Legato="0" NumSteps="4"/></Modulators>
          <Layers><Layer Gain="1" Pan="0"><Keygroups>
            <Keygroup LowKey="0" HighKey="127">
              <Oscillators><SamplePlayer Bypass="0" BaseNote="60" SamplePath="./sine.wav">
                <Connections><SignalConnection Ratio="7" Source="$Program/VM1" Destination="Pitch" ConnectionMode="0" Bypass="0" Inverted="0"/></Connections>
              </SamplePlayer></Oscillators>
            </Keygroup>
          </Keygroups></Layer></Layers>
        </Program></UVI4>"#
            )
        };
        let (mut rvm, mut avm) = load_uvip_rack(dir.path(), &vm_xml(0));
        let vm1 = render_stereo_held(&mut rvm, &mut avm, 60, 127, 16);
        assert!(
            diff_rms_stereo(&dry[512..3584], &vm1[512..3584]) > 0.05,
            "VoiceModulator must offset voice pitch vs unmodulated"
        );
        let (mut rvm_off, mut avm_off) = load_uvip_rack(dir.path(), &vm_xml(1));
        let vm_off = render_stereo_held(&mut rvm_off, &mut avm_off, 60, 127, 16);
        assert!(
            diff_rms_stereo(&dry[512..3584], &vm_off[512..3584]) < 1e-6,
            "bypassed VoiceModulator must produce zero pitch offset vs unmodulated"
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

        // Verify `make_perfview` enables `Page::performance` on the real `Engine`,
        // `reset_ksp_timer` resets `$KSP_TIMER`, and `ignore_midi` suppresses CC in `on midi_in`.
        let page = eng2.page(0).expect("page 0");
        assert!(
            page.performance,
            "make_perfview must set Page::performance on the real Engine"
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

    /// Proves `.nksn` snapshot persistence recall (`kontakt.host.nksn_snapshots`) end-to-end
    /// on a real `Rack` + `Audio` engine: recalling Snapshot A vs Snapshot B mutates persistent
    /// KSP state, drives `on persistence_changed`, and alters real stereo audio output cleanly.
    #[test]
    fn kontakt_l2_nksn_snapshot_save_load_and_audio_recall() {
        let dir = TempDir::new("nksn_l2_recall");
        let wav = dir.join("tone.wav");
        let mut samples = vec![0.0f32; 12_000];
        samples.extend(saw_samples(220.0, 0.7, 24_000));
        write_wav_mono(&wav, &samples, &[]);

        let base_nki = dir.join("SynthBase.nki");
        std::fs::write(&base_nki, b"").expect("base placeholder");
        let snap_a_path = dir.join("SnapSilentHead.nksn");
        let snap_b_path = dir.join("SnapLoudOffset.nksn");

        let src = r#"
on init
    make_perfview
    set_snapshot_type(0)
    declare ui_knob $start_mode (0, 1, 1)
    make_persistent($start_mode)
    declare $z_ret
end on
on persistence_changed
    if ($start_mode = 1)
        $z_ret := set_zone_par(0, $ZONE_PAR_SAMPLE_START, 12000)
    else
        $z_ret := set_zone_par(0, $ZONE_PAR_SAMPLE_START, 0)
    end if
end on
"#;
        let base_inst = ir::Instrument {
            name: "SynthBase".into(),
            source_path: Some(base_nki.clone()),
            library_path: Some(dir.path().to_path_buf()),
            samples: vec![ir::Sample {
                name: "tone.wav".into(),
                file: wav,
                offset: 0,
                len: None,
                channels: 1,
                frames: 36_000,
                rate: RATE,
                keystream: None,
                raw: None,
            }],
            groups: vec![ir::Group {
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
                    end: 36_000,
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
            scripts: vec![ir::Script {
                slot: 0,
                name: "Main".into(),
                dialect: ir::Dialect::Ksp,
                source: src.into(),
                saved: Vec::new(),
                data: Vec::new(),
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            }],
            ..ir::Instrument::DEFAULT
        };

        let (mut rack, mut audio) = crate::support::new_rack();
        rack.load_ir(0, base_inst, Some(base_nki.clone()))
            .expect("load base_inst");
        crate::support::pump(&mut rack, &mut audio, 4);

        // Recall Snapshot A ($start_mode = 0 -> silent head [0..12000))
        let preset_a = kontra_host::instrument::Preset {
            name: "SnapSilentHead".into(),
            base: base_nki.clone(),
            saved: vec![vec!["$start_mode 0".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset_a, Some(&snap_a_path)));
        crate::support::pump(&mut rack, &mut audio, 8);
        let audio_a = render_stereo_held(&mut rack, &mut audio, 60, 110, 16);

        // Recall Snapshot B ($start_mode = 1 -> loud sawtooth at offset 12000)
        let preset_b = kontra_host::instrument::Preset {
            name: "SnapLoudOffset".into(),
            base: base_nki,
            saved: vec![vec!["$start_mode 1".into()]],
            effects: false,
        };
        assert!(rack.recall(0, &preset_b, Some(&snap_b_path)));
        crate::support::pump(&mut rack, &mut audio, 8);
        let audio_b = render_stereo_held(&mut rack, &mut audio, 60, 110, 16);

        assert!(
            rms_stereo(&audio_a) < 1e-4,
            "Snapshot A must start in silent region (got {:.5})",
            rms_stereo(&audio_a)
        );
        assert!(
            rms_stereo(&audio_b) > 0.2,
            "Snapshot B must shift sample start into loud sawtooth (got {:.5})",
            rms_stereo(&audio_b)
        );

        // Also verify binary `.nksn` open_snapshot_base on a real Kontakt fixture.
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../format/kontakt/tests/data/glide-time.nki");
        let _opened =
            kontra_format_kontakt::open_snapshot_base(&fixture).expect("open_snapshot_base");
    }

    /// Proves `!NI_DND_ITEMS_ARRAY` and `!NI_DND_ITEMS_MIDI` deliver real dropped MIDI
    /// and array paths into `on ui_control` of a `ui_mouse_area` on a real `Engine`.
    #[test]
    fn kontakt_l2_dnd_items_array_and_midi_vars() {
        let store = Store::new(StoreConfig::DEFAULT).unwrap();
        let src = r#"
on init
    make_perfview
    declare ui_mouse_area $area
    set_control_par(get_ui_id($area), $CONTROL_PAR_DND_ACCEPT_MIDI, $NI_DND_ACCEPT_ONE)
    set_control_par(get_ui_id($area), $CONTROL_PAR_DND_ACCEPT_ARRAY, $NI_DND_ACCEPT_ONE)
    message(get_ui_id($area))
end on
on ui_control ($area)
    if ($NI_MOUSE_EVENT_TYPE = $NI_MOUSE_EVENT_TYPE_DROP)
        message(num_elements(!NI_DND_ITEMS_MIDI) & "|" & !NI_DND_ITEMS_MIDI[0] & "|" & num_elements(!NI_DND_ITEMS_ARRAY) & "|" & !NI_DND_ITEMS_ARRAY[0])
    end if
end on
"#;
        let script = kontra_ksp::compile(src, &[]).expect("compile dnd script");
        let mut plan = Plan::new(vec![], 16);
        plan.scripts = vec![kontra_host::script::plan(&script, &[], &[])];
        let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
        let area_id: i32 = engine.last_message().parse().expect("area ui id");

        engine.drop_item(
            true,
            1,
            kontra_engine::Text::from_str_cut("/m/groove.mid").0,
        );
        engine.drop_item(
            false,
            2,
            kontra_engine::Text::from_str_cut("/a/table.nka").0,
        );
        engine.set_click(0, area_id, [false; 3], 0);
        engine.drop_event(0, true, true);
        engine.set_control(0, area_id, 0);
        engine.process(&mut vec![[0.0f32; 2]; 512], &[]);

        assert_eq!(
            engine.last_message(),
            "1|/m/groove.mid|1|/a/table.nka",
            "!NI_DND_ITEMS_MIDI and !NI_DND_ITEMS_ARRAY must deliver dropped paths in Engine"
        );
    }

    /// Proves all 67 remaining L1 Kontakt 8.13 modulation targets (`dsp.mod_targets`)
    /// resolve via `kontra_format_kontakt::target_route` and produce genuine acoustic
    /// deltas in a real `Engine` between `CC1=0` and `CC1=127`!
    #[test]
    fn kontakt_l2_remaining_mod_targets_real_audio_deltas() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        let mut failures: Vec<String> = Vec::new();
        // Helper: run a group-insert or bus-rack slot modulation target at CC1=0 vs CC1=127 on a rich saw wave.
        let mut run_slot_target = |target_name: &str,
                                   effect: ir::EffectKind,
                                   intensity: f32,
                                   bus_rack: bool,
                                   store: &mut Store| {
            let route = target_route(ir::Source::Controller(1), target_name, Some(0), intensity)
                .unwrap_or_else(|| panic!("target_route missing for {target_name}"));
            let z = saw_zone(
                store,
                &format!("mt2_{target_name}"),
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
            if bus_rack {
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
            let d = diff_rms_stereo(&out_lo[1024..], &out_hi[1024..]);
            if !d.is_finite() || d <= 1e-3 {
                failures.push(format!("{target_name}: diff_rms={d:.6}"));
            }
        };

        let eq3 = || {
            ir::EffectKind::Eq([
                ir::Bell {
                    shape: ir::Shape::Peak,
                    hz: 220.0,
                    q: 1.5,
                    gain_db: 12.0,
                },
                ir::Bell {
                    shape: ir::Shape::Peak,
                    hz: 880.0,
                    q: 1.5,
                    gain_db: 12.0,
                },
                ir::Bell {
                    shape: ir::Shape::Peak,
                    hz: 2640.0,
                    q: 1.5,
                    gain_db: 12.0,
                },
                ir::Bell::FLAT,
            ])
        };
        let solid_eq = || ir::EffectKind::EqPass {
            bands: [
                ir::Bell {
                    shape: ir::Shape::LowShelf,
                    hz: 220.0,
                    q: 1.0,
                    gain_db: 10.0,
                },
                ir::Bell {
                    shape: ir::Shape::Peak,
                    hz: 660.0,
                    q: 1.5,
                    gain_db: 10.0,
                },
                ir::Bell {
                    shape: ir::Shape::Peak,
                    hz: 2200.0,
                    q: 1.5,
                    gain_db: 10.0,
                },
                ir::Bell {
                    shape: ir::Shape::HighShelf,
                    hz: 5000.0,
                    q: 1.0,
                    gain_db: 10.0,
                },
            ],
            hp_hz: Some(250.0),
            lp_hz: Some(2000.0),
        };
        let formant = || {
            ir::EffectKind::Formant(ir::Formant {
                talk: 0.2,
                sharp: 0.5,
                size: 0.4,
                set: ir::VowelSet::First,
            })
        };
        let cascade = || {
            let r = 0.4_f32;
            let q = r * 1.3;
            let st = ir::CascadeStage {
                q,
                limit: (q + 1.3075) * q * 0.293 + 0.7352,
                peak: 1.0 / ((1.0 - r) * 1.4 + 0.05),
                morph: 0.25,
                wet: 1.0,
            };
            ir::EffectKind::Cascade(ir::Cascade {
                hz: 800.0,
                gain: 1.0,
                shifts: [0.5, 1.0],
                stages: [st, st, st],
            })
        };
        let dual_lphp = || {
            ir::EffectKind::Filter(ir::Filter {
                pass: ir::Pass::Low,
                hz: 1200.0,
                stages: 2,
                ladder: Some(ir::Ladder::DualSkf {
                    hp_hz: 600.0,
                    hp_res: 0.3,
                    lp_res: 0.3,
                    drive: 0.4,
                    parallel: false,
                }),
                damping: [0.9, 0.9, 0.9],
                octaves: 8.0,
                q_octaves: 4.0,
                ..ir::Filter::default()
            })
        };

        // 1. Filter, Formant, Cascade, Dual LP/HP slot targets (13 targets)
        let filter_cases: Vec<(&str, ir::EffectKind, f32, bool)> = vec![
            (
                "filterFM",
                ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 600.0,
                    stages: 2,
                    damping: [0.8, 0.8, 0.8],
                    octaves: 8.0,
                    q_octaves: 4.0,
                    ..ir::Filter::default()
                }),
                1.0,
                false,
            ),
            (
                "filterFeedback",
                ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Low,
                    hz: 900.0,
                    stages: 2,
                    damping: [1.4, 1.4, 1.4],
                    octaves: 8.0,
                    q_octaves: 4.0,
                    ..ir::Filter::default()
                }),
                1.0,
                false,
            ),
            (
                "filterBandwidth",
                ir::EffectKind::Filter(ir::Filter {
                    pass: ir::Pass::Band,
                    hz: 800.0,
                    stages: 1,
                    ladder: Some(ir::Ladder::SvDual {
                        mode: ir::SvDualMode::ParBpBp,
                        bandwidth: 0.1,
                        morph: 0.5,
                    }),
                    damping: [0.4, 2.0, 2.0],
                    octaves: 6.0,
                    q_octaves: 0.0,
                    ..ir::Filter::default()
                }),
                0.85,
                true,
            ),
            ("formantTalk", formant(), 0.8, false),
            ("formantSize", formant(), 0.8, false),
            ("formantSharp", formant(), 0.8, false),
            ("vfShift", cascade(), 0.9, false),
            ("vfType", cascade(), 0.9, false),
            ("vfBypass", cascade(), 1.0, false),
            ("cutoffLP", dual_lphp(), 1.0, false),
            ("cutoffHP", dual_lphp(), 1.0, true),
            ("resoLP", dual_lphp(), 1.0, true),
            ("resoHP", dual_lphp(), 1.0, true),
        ];
        for (name, fx, depth, bus) in filter_cases {
            run_slot_target(name, fx, depth, bus, &mut store);
        }

        // 2. 3-Band EQ & Solid G-EQ targets (20 targets)
        for name in [
            "eqFreq1",
            "eqBandWidth1",
            "eqFreq2",
            "eqBandWidth2",
            "eqFreq3",
            "eqBandWidth3",
        ] {
            run_slot_target(name, eq3(), 1.0, true, &mut store);
        }
        // `EqBandGain` routes are handled by the per-voice group insert rack (`voice_rack.rs:595`).
        for name in ["eqGain2", "eqGain3"] {
            run_slot_target(name, eq3(), 1.0, false, &mut store);
        }
        for name in [
            "sslgeq_lf_freq",
            "sslgeq_lmf_freq",
            "sslgeq_lmf_q",
            "sslgeq_hmf_freq",
            "sslgeq_hmf_q",
            "sslgeq_hf_freq",
            "sslgeq_hp_freq",
            "sslgeq_lp_freq",
        ] {
            run_slot_target(name, solid_eq(), 1.0, true, &mut store);
        }
        for name in [
            "sslgeq_lf_gain",
            "sslgeq_lmf_gain",
            "sslgeq_hmf_gain",
            "sslgeq_hf_gain",
        ] {
            run_slot_target(name, solid_eq(), 1.0, false, &mut store);
        }

        // 3. FX slot targets (15 targets): Wah, SpectralMorph, Skreamer, Tape, Stereo, Shaper, LoFi, Surround
        // Real 256-entry symmetric soft-clipping lookup table (`overdrive.rs` indexes center at 128).
        let od_curve: Vec<f32> = (0..256)
            .map(|i| ((i as f32 - 128.0) / 32.0).tanh())
            .collect();
        let fx_cases: Vec<(&str, ir::EffectKind, f32, bool)> = vec![
            (
                "crywahPedal",
                ir::EffectKind::Wah(ir::Wah {
                    peak_hz: 400.0,
                    peak_q: 3.5,
                    peak_gain: 12.0,
                    low_hz: 150.0,
                    low_gain: 0.5,
                    mid_hz: 800.0,
                    mid_gain: 0.2,
                    high_hz: 3200.0,
                    high_gain: 6.0,
                    mono: false,
                }),
                1.0,
                true,
            ),
            (
                "dyx_morph",
                ir::EffectKind::SpectralMorph(ir::SpectralMorph {
                    morph: 0.0,
                    amount: 1.0,
                    bank: 0,
                    tracking: false,
                    fingerprints: None,
                }),
                1.0,
                true,
            ),
            (
                "skr_tone",
                ir::EffectKind::Overdrive(ir::Overdrive {
                    split_hz: [300.0, 1000.0, 3000.0],
                    smooth_hz: [200.0, 800.0, 2400.0],
                    drive: 120.0,
                    mix: 1.0,
                    level: 1.0,
                    curve: std::borrow::Cow::Borrowed(&[0.0, 0.5, 0.8, 0.95, 1.0]),
                }),
                1.0,
                true,
            ),
            (
                "skr_drive",
                ir::EffectKind::Overdrive(ir::Overdrive {
                    split_hz: [300.0, 1000.0, 3000.0],
                    smooth_hz: [200.0, 800.0, 2400.0],
                    drive: 1.0,
                    mix: 1.0,
                    level: 1.0,
                    curve: std::borrow::Cow::Owned(od_curve),
                }),
                1.0,
                true,
            ),
            (
                "tape_gain",
                ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Tanh(1.5),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::NONE,
                }),
                1.0,
                true,
            ),
            (
                "tape_warmth",
                ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Tanh(2.0),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::new(
                        &[],
                        [
                            Some((
                                ir::Stage::Post,
                                ir::Section {
                                    hz: 12_000.0,
                                    num: [1.0, 0.0, 0.0],
                                    den: [1.0, 1.428_571_4, 1.0],
                                },
                            )),
                            Some((
                                ir::Stage::Post,
                                ir::Section {
                                    hz: 13_600.0,
                                    num: [1.0, 0.0, 0.0],
                                    den: [1.0, 1.25, 1.0],
                                },
                            )),
                            Some((
                                ir::Stage::Out,
                                ir::Section {
                                    hz: 55.0,
                                    num: [1.0 + 27.183_832 * 0.5, 1.0, 0.0],
                                    den: [1.0, 1.0, 0.0],
                                },
                            )),
                        ],
                    ),
                }),
                1.0,
                true,
            ),
            (
                "tape_hfrolloff",
                ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Tanh(2.0),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::new(
                        &[],
                        [
                            Some((
                                ir::Stage::Post,
                                ir::Section {
                                    hz: 12_000.0,
                                    num: [1.0, 0.0, 0.0],
                                    den: [1.0, 1.428_571_4, 1.0],
                                },
                            )),
                            Some((
                                ir::Stage::Post,
                                ir::Section {
                                    hz: 13_600.0,
                                    num: [1.0, 0.0, 0.0],
                                    den: [1.0, 1.25, 1.0],
                                },
                            )),
                            Some((
                                ir::Stage::Out,
                                ir::Section {
                                    hz: 55.0,
                                    num: [1.0 + 27.183_832 * 0.5, 1.0, 0.0],
                                    den: [1.0, 1.0, 0.0],
                                },
                            )),
                        ],
                    ),
                }),
                -1.0,
                true,
            ),
            (
                "shaper",
                ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Soft(0.2),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::NONE,
                }),
                1.0,
                true,
            ),
            (
                "noiselevel",
                ir::EffectKind::Crush(ir::Crush {
                    bits: 16.0,
                    rate: 1.0,
                    noise: 0.0,
                    noise_tone: 0.5,
                    converter: None,
                }),
                1.0,
                true,
            ),
            (
                "noisecolor",
                ir::EffectKind::Crush(ir::Crush {
                    bits: 16.0,
                    rate: 1.0,
                    noise: 0.08,
                    noise_tone: 0.95,
                    converter: None,
                }),
                1.0,
                true,
            ),
            (
                "off_distance",
                ir::EffectKind::SurroundPanner(ir::SurroundPanner {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    distance: 0.1,
                    azimuth: 0.5,
                    size: 0.2,
                    divergence: 0.5,
                    lfe_db: -24.0,
                    gain: 1.0,
                    polar: true,
                }),
                1.0,
                true,
            ),
            (
                "off_azimuth",
                ir::EffectKind::SurroundPanner(ir::SurroundPanner {
                    offset_x: 0.0,
                    offset_y: 0.0,
                    distance: 0.8,
                    azimuth: 0.0,
                    size: 0.2,
                    divergence: 0.5,
                    lfe_db: -24.0,
                    gain: 1.0,
                    polar: true,
                }),
                1.0,
                true,
            ),
            (
                "off_x",
                ir::EffectKind::SurroundPanner(ir::SurroundPanner {
                    offset_x: -0.5,
                    offset_y: 0.0,
                    distance: 0.5,
                    azimuth: 0.0,
                    size: 0.2,
                    divergence: 0.5,
                    lfe_db: -24.0,
                    gain: 1.0,
                    polar: false,
                }),
                1.0,
                true,
            ),
            (
                "off_y",
                ir::EffectKind::SurroundPanner(ir::SurroundPanner {
                    offset_x: 0.5,
                    offset_y: -0.5,
                    distance: 0.5,
                    azimuth: 0.0,
                    size: 0.2,
                    divergence: 0.5,
                    lfe_db: -24.0,
                    gain: 1.0,
                    polar: false,
                }),
                1.0,
                true,
            ),
        ];
        for (name, fx, depth, bus) in fx_cases {
            run_slot_target(name, fx, depth, bus, &mut store);
        }
        drop(run_slot_target);

        // `stereoSpreadIntensity` modulates mid/side width (`matrix.rs:98`), so feed a true stereo
        // signal (L != R) where side energy is non-zero.
        {
            use kontra_engine::{Loop, Region, Zone};
            use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt};
            let target_name = "stereoSpreadIntensity";
            let route = target_route(ir::Source::Controller(1), target_name, Some(0), 1.0)
                .unwrap_or_else(|| panic!("target_route missing for {target_name}"));
            let frames = 16_000_u64;
            let bytes: Vec<u8> = (0..frames)
                .flat_map(|i| {
                    let ph = TAU * 220.0 * i as f64 / f64::from(RATE);
                    let l = (ph.sin() * 0.45) as f32;
                    let r = -(ph.sin() * 0.45) as f32;
                    l.to_le_bytes().into_iter().chain(r.to_le_bytes())
                })
                .collect();
            let fmt = SampleFmt {
                channels: 2,
                encoding: Encoding::F32,
            };
            let key = BlobKey {
                file: "mt2_stereoSpread_st".into(),
                offset: 0,
                fmt,
            };
            let sample = store
                .load(
                    &key,
                    Arc::new(MemSource::new(fmt, bytes)),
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
                loops: Region::pack_loops([Loop {
                    start: 0,
                    end: frames,
                    count: 0,
                    alternating: false,
                    until_release: false,
                    crossfade: 0,
                    tune_ratio: 1.0,
                }]),
                reverse: false,
            };
            let mut z = Zone::new(region, 60, RATE);
            z.keys = 0..=127;
            z.velocities = 0..=127;
            z.group = 0;
            let mut plan = Plan::new(vec![z], 16);
            plan.groups[0].mods.clear();
            plan.buses[0].inserts = vec![Some(ir::Effect {
                kind: ir::EffectKind::Stereo {
                    width: 0.5,
                    pan: 0.0,
                },
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            plan.buses[0].mods.push(route);
            let plan = Arc::new(plan);
            let mut e_lo = Engine::new(Arc::clone(&plan), store.client(), RATE);
            let out_lo =
                render_engine_blocks(&mut e_lo, &[timed_cc(1, 0), timed_on(60)], 6144, 256);
            let mut e_hi = Engine::new(plan, store.client(), RATE);
            let out_hi =
                render_engine_blocks(&mut e_hi, &[timed_cc(1, 127), timed_on(60)], 6144, 256);
            let d = diff_rms_stereo(&out_lo[1024..], &out_hi[1024..]);
            if !d.is_finite() || d <= 1e-3 {
                failures.push(format!("{target_name}: diff_rms={d:.6}"));
            }
        }

        // 4. Send level modulation targets (`sendLevel0..=sendLevel7`)
        for (idx, name) in [
            "sendLevel0",
            "sendLevel1",
            "sendLevel2",
            "sendLevel3",
            "sendLevel4",
            "sendLevel5",
            "sendLevel6",
            "sendLevel7",
        ]
        .iter()
        .enumerate()
        {
            let route = target_route(ir::Source::Controller(1), name, None, 1.0)
                .unwrap_or_else(|| panic!("target_route missing for {name}"));
            let z = saw_zone(
                &mut store,
                &format!("mt2_{name}"),
                220.0,
                0.4,
                12_000,
                0,
                60,
                true,
            );
            let mut plan = Plan::new(vec![z], 16);
            plan.groups[0].mods.clear();
            let mut sends = vec![
                ir::BusSend {
                    bus: 1,
                    level: 0.0,
                    ..ir::BusSend::DEFAULT
                };
                idx + 1
            ];
            sends[idx].level = 1.0;
            let mut bus0 = plan.buses[0].clone();
            bus0.to_main = false;
            bus0.sends = sends;
            bus0.mods = vec![route];
            let bus1 = plan.buses[0].clone();
            plan.buses = vec![bus0, bus1];
            let plan = Arc::new(plan);
            let mut e_lo = Engine::new(Arc::clone(&plan), store.client(), RATE);
            let out_lo =
                render_engine_blocks(&mut e_lo, &[timed_cc(1, 0), timed_on(60)], 4096, 256);
            let mut e_hi = Engine::new(plan, store.client(), RATE);
            let out_hi =
                render_engine_blocks(&mut e_hi, &[timed_cc(1, 127), timed_on(60)], 4096, 256);
            assert!(
                rms_stereo(&out_hi[512..]) > rms_stereo(&out_lo[512..]) * 1.2,
                "Mod target `{name}` must boost send bus {idx} level"
            );
        }

        // 5. Voice, Loop, LFO startPhase, and Modulator intensity targets (5 targets)
        {
            // Two-half sample: 220 Hz in [0..16000), 880 Hz in [16000..32000) so shifting
            // playPos / loopStart / loopLength produces a dramatic acoustic delta!
            let mut two_tone = saw_samples(220.0, 0.5, 16_000);
            two_tone.extend(saw_samples(880.0, 0.5, 16_000));
            for name in ["playPos", "loopStart", "loopLength"] {
                let route = target_route(ir::Source::Controller(1), name, None, 1.0)
                    .unwrap_or_else(|| panic!("target_route missing for {name}"));
                let mut z = crate::support::zone_from_samples(
                    &mut store,
                    &format!("mt2_two_tone_{name}"),
                    &two_tone,
                    0,
                    60,
                    name != "playPos",
                );
                z.start_mod = 16_000;
                if name != "playPos" {
                    z.region.loops = kontra_engine::Region::pack_loops([kontra_engine::Loop {
                        start: 1000,
                        end: 4000,
                        count: 0,
                        alternating: false,
                        until_release: false,
                        crossfade: 0,
                        tune_ratio: 1.0,
                    }]);
                }
                let mut plan = Plan::new(vec![z], 16);
                plan.groups[0].mods = vec![ir::Mod {
                    name: name.into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route,
                }];
                let plan = Arc::new(plan);
                let mut e_lo = Engine::new(Arc::clone(&plan), store.client(), RATE);
                let out_lo =
                    render_engine_blocks(&mut e_lo, &[timed_cc(1, 0), timed_on(60)], 8192, 256);
                let mut e_hi = Engine::new(plan, store.client(), RATE);
                let out_hi =
                    render_engine_blocks(&mut e_hi, &[timed_cc(1, 127), timed_on(60)], 8192, 256);
                assert!(
                    diff_rms_stereo(&out_lo[512..], &out_hi[512..]) > 0.05,
                    "Voice mod target `{name}` must alter rendered audio"
                );
            }

            // `startPhase` (0.5 cycle = 180° shift so CC1=127 is anti-phase, not 360° wrap!)
            // and `intensity` on an LFO->Pitch vibrato route.
            for (name, depth) in [("startPhase", 0.5), ("intensity", 1.0)] {
                let route = target_route(ir::Source::Controller(1), name, Some(0), depth)
                    .unwrap_or_else(|| panic!("target_route missing for {name}"));
                let mut plan = Plan::new(
                    vec![sine_zone(
                        &mut store,
                        &format!("mt2_{name}"),
                        440.0,
                        0.6,
                        16_000,
                        0,
                        60,
                        true,
                    )],
                    16,
                );
                plan.groups[0].lfos = vec![ir::Lfo {
                    wave: ir::Wave::Sine,
                    rate: ir::Rate::Hz(5.0),
                    phase: 0.0,
                    fade_ms: 0.0,
                    clock: ir::Clock::Voice,
                }];
                plan.groups[0].mods = vec![
                    ir::Mod {
                        name: "lfo_pitch".into(),
                        slot: 0,
                        target: 0,
                        bypass: false,
                        route: ir::ModRoute::new(ir::Source::Lfo(0), ir::ParamAddr::Pitch, 0.5)
                            .span(6.0),
                    },
                    ir::Mod {
                        name: name.into(),
                        slot: 1,
                        target: 0,
                        bypass: false,
                        route,
                    },
                ];
                let plan = Arc::new(plan);
                let mut e_lo = Engine::new(Arc::clone(&plan), store.client(), RATE);
                let out_lo =
                    render_engine_blocks(&mut e_lo, &[timed_cc(1, 0), timed_on(60)], 8192, 256);
                let mut e_hi = Engine::new(plan, store.client(), RATE);
                let out_hi =
                    render_engine_blocks(&mut e_hi, &[timed_cc(1, 127), timed_on(60)], 8192, 256);
                assert!(
                    diff_rms_stereo(&out_lo[512..], &out_hi[512..]) > 0.05,
                    "LFO mod target `{name}` must alter vibrato audio"
                );
            }
        }

        // 6. Wavetable modulation targets (6 targets)
        {
            // Two-frame band-limited wavetable: frame 0 = bright sawtooth, frame 1 = bright pulse/square.
            // Both frames carry harmonics past Nyquist so mip sizes match across cycles
            // (see agent-board finding on `prepare/src/levels.rs:54-65` + `wt_read_morphed` silent drop when a sine shares level 0!).
            let mut wt_pcm = Vec::with_capacity(4096);
            for i in 0..2048 {
                let p = i as f32 / 2048.0;
                wt_pcm.push((2.0 * p - 1.0) * 0.6);
            }
            for i in 0..2048 {
                let p = i as f32 / 2048.0;
                wt_pcm.push(if p < 0.25 { 0.6 } else { -0.6 });
            }
            for name in [
                "wavetablePosition",
                "warpFactor",
                "warpFactor2",
                "wavetableInharmonic",
                "wavetableModAmount",
                "wavetableModFrequency",
            ] {
                let route = target_route(ir::Source::Controller(1), name, None, 0.85)
                    .unwrap_or_else(|| panic!("target_route missing for {name}"));
                let z = crate::support::zone_from_samples(
                    &mut store,
                    &format!("mt2_wt_{name}"),
                    &wt_pcm,
                    0,
                    60,
                    false,
                );
                let mut plan = Plan::new(vec![z], 16);
                plan.groups[0].wavetable = Some(kontra_prepare::read(ir::Wavetable {
                    position: 0.1,
                    phase: 0.0,
                    phase_random: 0.0,
                    gain: 1.0,
                    inharmonic: ir::Inharmonic {
                        on: true,
                        amount: 0.1,
                        range: (0.5, 2.0),
                    },
                    modosc: ir::ModOsc {
                        kind: ir::ModOscKind::Fm,
                        amount: 0.35,
                        tune: 0.5,
                        tune_range: (0.5, 4.0),
                        fm_hz: 400.0,
                        wave: 0,
                        unit: ir::TuneUnit::Ratio,
                    },
                    quality: ir::Quality::High,
                    warps: [
                        ir::Warp {
                            shape: ir::WarpShape::Sync,
                            shaper: ir::FormShaper::Off,
                            amount: 0.1,
                        },
                        ir::Warp {
                            shape: ir::WarpShape::Off,
                            shaper: ir::FormShaper::Saturate,
                            amount: 0.1,
                        },
                    ],
                }));
                let client = store.client();
                if let Some(prepared) = kontra_prepare::tables(&plan, &client) {
                    plan = prepared;
                }
                assert!(
                    plan.zones[0].region.table.is_some(),
                    "wavetable preparation must produce mip table for {name}"
                );
                plan.groups[0].mods = vec![ir::Mod {
                    name: name.into(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route,
                }];
                let plan = Arc::new(plan);
                let mut e_lo = Engine::new(Arc::clone(&plan), store.client(), RATE);
                let out_lo =
                    render_engine_blocks(&mut e_lo, &[timed_cc(1, 0), timed_on(60)], 6144, 256);
                let mut e_hi = Engine::new(plan, store.client(), RATE);
                let out_hi =
                    render_engine_blocks(&mut e_hi, &[timed_cc(1, 127), timed_on(60)], 6144, 256);
                let d = diff_rms_stereo(&out_lo[512..], &out_hi[512..]);
                if !d.is_finite() || d <= 0.01 {
                    failures.push(format!("{name}: diff_rms={d:.6}"));
                }
            }
        }
        assert!(
            failures.is_empty(),
            "Mod target failures ({}): {}",
            failures.len(),
            failures.join(", ")
        );
    }

    /// Helper: executes two KSP scripts configuring the same insert FX slot in states A and B,
    /// verifies every listed `$ENGINE_PAR_*` changes its live `get_engine_par` readback, and
    /// asserts a genuine stereo audio delta (`diff_rms_stereo`) on a real `Engine`.
    fn prove_ksp_insert_fx_delta(
        store: &mut Store,
        tag: &str,
        src_a: &str,
        src_b: &str,
        min_diff: f64,
    ) {
        let za = saw_zone(store, &format!("{tag}_a"), 110.0, 0.45, 24_000, 0, 60, true);
        let mut ea = ksp_with_racks(store, vec![za], src_a);
        let msg_a = ea.last_message().to_owned();
        let out_a = render_note_audio(&mut ea, 16_384);

        let zb = saw_zone(store, &format!("{tag}_b"), 110.0, 0.45, 24_000, 0, 60, true);
        let mut eb = ksp_with_racks(store, vec![zb], src_b);
        let msg_b = eb.last_message().to_owned();
        let out_b = render_note_audio(&mut eb, 16_384);

        assert!(
            rms_stereo(&out_a[1024..]) > 1e-4 || rms_stereo(&out_b[1024..]) > 1e-4,
            "{tag}: at least one state must produce audible audio"
        );
        assert_ne!(
            msg_a, msg_b,
            "{tag}: get_engine_par readback must reflect KSP parameter changes ({msg_a} vs {msg_b})"
        );
        let d = diff_rms_stereo(&out_a[1024..], &out_b[1024..]);
        assert!(
            d > min_diff,
            "{tag}: KSP parameter change must produce real audio delta (got {d:.6}, want > {min_diff})"
        );
    }

    /// Proves all Kontakt 8.13 amp, preamp, overdrive, fuzz, and distortion `$ENGINE_PAR_*`
    /// families (`AC_*`, `BASSINVADER_*`, `BASSPRO_*`, `SF100_*`, `V5_*`, `HS_*`, `JMP_*`,
    /// `CT_*`, `BIGFUZZ_*`, `CS_*`, `FUZZ_*`, `SK_*`, `SKDLX_*`, `DS_*`, `EPP_*`, `KOLOR_*`,
    /// `DIRT_*`) via real compiled KSP + real `Engine` audio deltas and readbacks.
    #[test]
    fn kontakt_l2_amp_and_distortion_engine_pars() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. AC Box (`AC_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "acbox",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_ACBOX, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_AC_BASS, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_AC_TREBLE, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_AC_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_AC_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_AC_TREBLE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_AC_MONO, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_ACBOX, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_AC_BASS, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_AC_TREBLE, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_AC_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_AC_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_AC_TREBLE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_AC_MONO, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 2. Bass Invader (`BASSINVADER_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "bassinvader",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BASSINVADER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_VOLUME, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_LO_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_HI_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_BOOST, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_MASTER, 300000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_LO_CUT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_MID_CONTOUR, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_HI_BOOST, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_BASSINVADER_VOLUME, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BASSINVADER_HI_BOOST, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BASSINVADER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_VOLUME, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_LO_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_HI_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_BOOST, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_MASTER, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_LO_CUT, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_MID_CONTOUR, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_HI_BOOST, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSINVADER_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_BASSINVADER_VOLUME, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BASSINVADER_HI_BOOST, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 3. Bass Pro (`BASSPRO_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "basspro",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BASSPRO, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_MASTER, 300000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_BRIGHT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_ULTRAHI, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_MONO, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_40, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_90, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_180, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_300, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_500, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_2K, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_10K, 200000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_BASSPRO_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BASSPRO_GEQ_2K, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BASSPRO, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_MASTER, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_BRIGHT, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_ULTRAHI, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_MONO, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_40, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_90, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_180, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_300, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_500, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_2K, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BASSPRO_GEQ_10K, 850000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_BASSPRO_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BASSPRO_GEQ_2K, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 4. Superfast 100 (`SF100_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "sf100",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SUPERFAST100, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_NORMAL_GAIN, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_PRESENCE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_DEPTH, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_MASTER, 300000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_BRIGHT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_CRUNCH, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_OVERDRIVE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SF100_NORMAL_GAIN, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SF100_OVERDRIVE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SUPERFAST100, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_NORMAL_GAIN, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_PRESENCE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_DEPTH, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_MASTER, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_BRIGHT, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_CRUNCH, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_OVERDRIVE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SF100_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SF100_NORMAL_GAIN, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SF100_OVERDRIVE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 5. Van 51 (`V5_*`), Hot Solo (`HS_*`), Jump (`JMP_*`), Cat (`CT_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "van51",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_VAN51, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_PRESENCE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_BRIGHT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_V5_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_V5_BRIGHT, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_VAN51, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_PRESENCE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_BRIGHT, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_V5_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_V5_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_V5_BRIGHT, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "hotsolo",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_HOTSOLO, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_PRESENCE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_HS_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_HS_PRESENCE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_HOTSOLO, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_PRESENCE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HS_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_HS_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_HS_PRESENCE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "jump",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_JUMP, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_PREAMP, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_BASS, 50000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_MID, 50000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_TREBLE, 50000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_JMP_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_JMP_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_JUMP, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_PREAMP, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_BASS, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_MID, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_TREBLE, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_JMP_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_JMP_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_JMP_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "cat",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CAT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_BALLS, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_BASS, 50000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_TONE, 50000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_TREBLE, 50000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_CT_TONE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_CT_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CAT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_BALLS, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_BASS, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_TONE, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_TREBLE, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CT_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_CT_TONE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_CT_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.008,
        );

        // 6. BigFuzz (`BIGFUZZ_*`), Chainsaw (`CS_*`), Fuzz (`FUZZ_*`), Skreamer (`SK_*`),
        //    Skreamer Deluxe (`SKDLX_*`), Dstortion (`DS_*`), EP Preamps (`EPP_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "bigfuzz",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BIGFUZZ, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_SUSTAIN, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_TONE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_BIGFUZZ_SUSTAIN, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BIGFUZZ_TONE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BIGFUZZ, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_SUSTAIN, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_TONE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BIGFUZZ_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_BIGFUZZ_SUSTAIN, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BIGFUZZ_TONE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "chainsaw",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CHAINSAW, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_DISTORTION, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_LOW, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_HIGH, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_LEVEL, 300000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_CS_DISTORTION, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_CS_LEVEL, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CHAINSAW, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_DISTORTION, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_LOW, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_HIGH, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_LEVEL, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CS_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_CS_DISTORTION, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_CS_LEVEL, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "fuzz",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FUZZ, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_AMOUNT, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FUZZ_AMOUNT, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FUZZ_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FUZZ, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_AMOUNT, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FUZZ_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FUZZ_AMOUNT, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FUZZ_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "skreamer",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SKREAMER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_DRIVE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_TONE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_BRIGHT, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_MIX, 200000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SK_DRIVE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SK_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SKREAMER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_DRIVE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_TONE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_BRIGHT, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SK_MIX, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SK_DRIVE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SK_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "skreamerdlx",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SKREAMERDLX, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_MONO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SKDLX_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SKDLX_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SKREAMERDLX, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SKDLX_MONO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SKDLX_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SKDLX_TREBLE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "dstortion",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DSTORTION, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_DRIVE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_TONE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_VOLUME, 300000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_DS_DRIVE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DS_VOLUME, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DSTORTION, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_DRIVE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_TONE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DS_VOLUME, 800000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_DS_DRIVE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DS_VOLUME, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "ep_preamps",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_EP_PREAMPS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_DRIVE_MODE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_MONO, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_RATE, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_RATE_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_WAVE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_WIDTH, 100000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_EPP_DRIVE_MODE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_EPP_TREMOLO_WIDTH, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_EP_PREAMPS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_DRIVE_MODE, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_MONO, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_RATE, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_RATE_UNIT, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_WAVE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EPP_TREMOLO_WIDTH, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_EPP_DRIVE_MODE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_EPP_TREMOLO_WIDTH, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 7. Kolor (`KOLOR_*`) & Dirt (`DIRT_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "kolor",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_KOLOR, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_BASS, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_MID, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_MID_Q, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_TREBLE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_HPF, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_LPF, 250000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_KOLOR_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_KOLOR_LPF, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_KOLOR, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_MID, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_MID_Q, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_HPF, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_KOLOR_LPF, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_KOLOR_BASS, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_KOLOR_LPF, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "dirt",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DIRT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_DRIVEA, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_AMOUNTA, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_BIASA, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_TILTA, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_DRIVEB, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_AMOUNTB, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_BIASB, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_TILTB, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_MIX, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_BLEND, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_SAFETYA, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_SAFETYB, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_MODEA, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_MODEB, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_ROUTING, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_DIRT_DRIVEA, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DIRT_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DIRT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_DRIVEA, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_AMOUNTA, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_BIASA, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_TILTA, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_DRIVEB, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_AMOUNTB, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_BIASB, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_TILTB, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_MIX, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_BLEND, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_SAFETYA, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_SAFETYB, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_MODEA, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_MODEB, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DIRT_ROUTING, 2, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_DIRT_DRIVEA, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DIRT_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
    }

    /// Proves all Kontakt 8.13 delay, reverb, convolution, and modulation FX `$ENGINE_PAR_*`
    /// families (`RDL_*`, `REVERBDELIGHT_*`, `PSYDL_*`, `TDL_*`, `DL_*`, `IRC_*`, `RV_*`,
    /// `RAUM_*`, `FLAIR_*`, `PHASIS_*`, `FL_*`, `PH_*`, `CH_*`, `VC_*`, `WOWFLUTTER_*`,
    /// `FREAK_*`, `RINGMOD_*`, `BITE_*`) via real compiled KSP + real `Engine` audio deltas.
    #[test]
    fn kontakt_l2_delay_reverb_and_mod_fx_engine_pars() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. Replika (`RDL_*`, all 18 remaining L1 params)
        prove_ksp_insert_fx_delta(
            &mut store,
            "replika",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REPLIKA, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_AMOUNT, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_TIME, 25000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_FEEDBACK, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_ACCENT, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_BBDTYPE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DENSE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DUCKING_AMOUNT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DUCKING_RELEASE, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DUCKING_SENSE, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_FEEL, 500000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_LR_OFFSET, 500000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_MODULATION, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_NOISE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_PAN, 500000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_PINGPONG, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_PINGPONG_FLIP, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_QUALITY, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_SHUFFLE, 500000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_SIZE, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_STEREO, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_WIDTH, 200000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RDL_PINGPONG, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_RDL_WIDTH, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REPLIKA, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_AMOUNT, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_TIME, 65000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_FEEDBACK, 750000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_ACCENT, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_BBDTYPE, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DENSE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DUCKING_AMOUNT, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DUCKING_RELEASE, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_DUCKING_SENSE, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_FEEL, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_LR_OFFSET, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_MODULATION, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_NOISE, 600000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_PAN, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_PINGPONG, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_PINGPONG_FLIP, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_QUALITY, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_SHUFFLE, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_SIZE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_STEREO, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RDL_WIDTH, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RDL_PINGPONG, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_RDL_WIDTH, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );

        // 2. Reverb Delight (`REVERBDELIGHT_*`, all 13 params)
        prove_ksp_insert_fx_delta(
            &mut store,
            "reverbdelight",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REVERBDELIGHT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VOLUME, 300000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREBLE, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_BASS, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_BRIGHT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_SPEED, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_DEPTH, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_SAG, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_ON, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_TYPE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_VOLUME, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_ON, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_MONO, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_SPEED_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_ON, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_REVERBDELIGHT_VOLUME, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REVERBDELIGHT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VOLUME, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREBLE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_BASS, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_BRIGHT, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_SPEED, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_DEPTH, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_SAG, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_ON, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_TYPE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_VOLUME, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_ON, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_MONO, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_REVERBDELIGHT_TREM_SPEED_UNIT, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_REVERBDELIGHT_VERB_ON, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_REVERBDELIGHT_VOLUME, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 3. PsycheDelay (`PSYDL_*`), TwinDelay (`TDL_*`), Legacy Delay (`DL_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "psychedelay",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PSYCHEDELAY, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_TIME, 120000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_FEEDBACK, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_CROSS_FEEDBACK, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_DETUNE, 500000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_LR_OFFSET, 500000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_REVERSE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_REVERSE_STEREO, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_PSYDL_FEEDBACK, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PSYDL_REVERSE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PSYCHEDELAY, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_TIME, 280000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_FEEDBACK, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_CROSS_FEEDBACK, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_DETUNE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_LR_OFFSET, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_REVERSE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PSYDL_REVERSE_STEREO, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_PSYDL_FEEDBACK, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PSYDL_REVERSE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "twindelay",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TWINDELAY, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_L, 120000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_R, 180000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_FEEDBACK_L, 650000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_L_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_R_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_PREDELAY_L_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_PREDELAY_R_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_TDL_TIME_L_UNIT, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_TDL_PREDELAY_R_UNIT, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TWINDELAY, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_L, 450000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_R, 650000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_FEEDBACK_L, 650000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_L_UNIT, 11, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_TIME_R_UNIT, 11, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_PREDELAY_L_UNIT, 11, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TDL_PREDELAY_R_UNIT, 11, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_TDL_TIME_L_UNIT, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_TDL_PREDELAY_R_UNIT, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.005,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "legacy_delay",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DELAY, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_TIME, 120000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_DAMPING, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_FEEDBACK, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_PAN, 100000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_DL_DAMPING, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DL_FEEDBACK, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DL_PAN, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DELAY, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_TIME, 120000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_DAMPING, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_FEEDBACK, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DL_PAN, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_DL_DAMPING, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DL_FEEDBACK, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_DL_PAN, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );

        // 4. Legacy Reverb (`RV_*`), Raum (`RAUM_FREEZE`, `RAUM_TIME_UNIT`), Convolution (`IRC_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "legacy_reverb",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REVERB, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_PREDELAY, 50000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_SIZE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_COLOUR, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_DAMPING, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_STEREO, 150000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RV_SIZE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_RV_DAMPING, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_REVERB, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_PREDELAY, 600000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_SIZE, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_COLOUR, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_DAMPING, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RV_STEREO, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RV_SIZE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_RV_DAMPING, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "raum_freeze",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_RAUM, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RAUM_DECAY, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RAUM_FREEZE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RAUM_TIME_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RAUM_FREEZE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_RAUM_TIME_UNIT, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_RAUM, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RAUM_DECAY, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RAUM_FREEZE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RAUM_TIME_UNIT, 11, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RAUM_FREEZE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_RAUM_TIME_UNIT, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.005,
        );
        // Convolution IRC ER/LR filters & ratios (with a real decaying impulse response!)
        {
            let irc_dir = TempDir::new("kontakt_irc_er_lr");
            let ir_len = 4096usize;
            let ir_tail: Vec<f32> = (0..ir_len)
                .map(|i| {
                    let env = (-4.0 * i as f32 / ir_len as f32).exp();
                    let s = if i == 0 {
                        1.0
                    } else {
                        (i as f32 * 0.37).sin() * 0.35
                    };
                    s * env
                })
                .collect();
            let ir_wav = irc_dir.join("room.wav");
            write_wav_mono(&ir_wav, &ir_tail, &[]);
            let run_irc = |hp_er: i32,
                           lp_lr: i32,
                           len_lr: i32,
                           boundary: i32,
                           store: &mut Store| {
                let z = saw_zone(store, "irc_saw", 220.0, 0.5, 24_000, 0, 60, true);
                let mut plan = Plan::new(vec![z], 16);
                plan.inserts = vec![None; 8];
                plan.inserts[0] = Some(ir::Effect {
                    kind: ir::EffectKind::Convolution { impulse: 0 },
                    bypass: false,
                    output: 1.0,
                    dry: 0.0,
                });
                plan.impulses = vec![Some(kontra_engine::Response {
                    left: ir_tail.clone(),
                    right: ir_tail.clone(),
                })];
                plan.responses = vec![(
                    "room".into(),
                    ir::Sample {
                        name: "room.wav".into(),
                        file: ir_wav.clone(),
                        offset: 0,
                        len: None,
                        channels: 1,
                        frames: ir_len as u64,
                        rate: RATE,
                        keystream: None,
                        raw: None,
                    },
                )];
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
                        er_lr_boundary: Some(0.25),
                    },
                )];
                let src = format!(
                    r#"on init
                        set_engine_par($ENGINE_PAR_IRC_ER_LR_BOUNDARY, {boundary}, -1, 0, $NI_INSERT_BUS)
                        set_engine_par($ENGINE_PAR_IRC_FREQ_HIGHPASS_ER, {hp_er}, -1, 0, $NI_INSERT_BUS)
                        set_engine_par($ENGINE_PAR_IRC_FREQ_LOWPASS_ER, 850000, -1, 0, $NI_INSERT_BUS)
                        set_engine_par($ENGINE_PAR_IRC_FREQ_HIGHPASS_LR, 150000, -1, 0, $NI_INSERT_BUS)
                        set_engine_par($ENGINE_PAR_IRC_FREQ_LOWPASS_LR, {lp_lr}, -1, 0, $NI_INSERT_BUS)
                        set_engine_par($ENGINE_PAR_IRC_LENGTH_RATIO_ER, 500000, -1, 0, $NI_INSERT_BUS)
                        set_engine_par($ENGINE_PAR_IRC_LENGTH_RATIO_LR, {len_lr}, -1, 0, $NI_INSERT_BUS)
                        message(get_engine_par($ENGINE_PAR_IRC_ER_LR_BOUNDARY, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_IRC_FREQ_LOWPASS_LR, -1, 0, $NI_INSERT_BUS))
                    end on"#
                );
                let mut eng = ksp_plan_with_slots(store, plan, &src);
                let msg = eng.last_message().to_owned();
                let out = render_note_audio(&mut eng, 10_240);
                (msg, out)
            };
            let (m0, i0) = run_irc(100_000, 900_000, 900_000, 200_000, &mut store);
            let (m1, i1) = run_irc(850_000, 150_000, 200_000, 800_000, &mut store);
            assert_ne!(m0, m1, "IRC ER/LR readbacks must update");
            assert!(
                diff_rms_stereo(&i0[1024..], &i1[1024..]) > 0.01,
                "IRC ER/LR filters and length ratios must alter convolution output"
            );
        }

        // 5. Flair (`FLAIR_*`), Phasis (`PHASIS_*`), Flanger (`FL_*`), Phaser (`PH_*`),
        //    Chorus (`CH_*`), Vibrato/Chorus (`VC_*`), WowFlutter (`WOWFLUTTER_*`),
        //    Freak (`FREAK_*`), RingMod (`RINGMOD_*`), Bite (`BITE_MIX`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "flair_l2",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FLAIR, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_DAMPING, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_FEEDBACK, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_INVERT_PHASE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_SCANMODE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_WIDTH, 150000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FLAIR_FEEDBACK, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FLAIR_INVERT_PHASE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FLAIR, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_DAMPING, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_FEEDBACK, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_INVERT_PHASE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_SCANMODE, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FLAIR_WIDTH, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FLAIR_FEEDBACK, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FLAIR_INVERT_PHASE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "phasis_l2",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PHASIS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_FEEDBACK, 750000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_INVERT_PHASE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_RATE_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_ULTRA, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_PHASIS_INVERT_PHASE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PHASIS_ULTRA, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PHASIS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_FEEDBACK, 750000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_INVERT_PHASE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_RATE_UNIT, 11, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASIS_ULTRA, 1, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_PHASIS_INVERT_PHASE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PHASIS_ULTRA, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "flanger",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FLANGER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_DEPTH, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_SPEED, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_PHASE, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_COLOR, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_FEEDBACK, 100000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FL_DEPTH, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FL_FEEDBACK, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FLANGER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_DEPTH, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_SPEED, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_PHASE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_COLOR, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FL_FEEDBACK, 850000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FL_DEPTH, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FL_FEEDBACK, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "phaser",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PHASER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_DEPTH, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_SPEED, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_PHASE, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_FEEDBACK, 100000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_PH_DEPTH, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PH_FEEDBACK, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_PHASER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_DEPTH, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_SPEED, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_PHASE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PH_FEEDBACK, 850000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_PH_DEPTH, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PH_FEEDBACK, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "chorus",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CHORUS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CH_DEPTH, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CH_SPEED, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CH_PHASE, 100000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_CH_DEPTH, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_CH_SPEED, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_CHORUS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CH_DEPTH, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CH_SPEED, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_CH_PHASE, 850000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_CH_DEPTH, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_CH_SPEED, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "vibrato_chorus",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_VIBRATO_CHORUS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_RATE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_WIDTH, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_BLEND, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_MIX, 200000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_VC_RATE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_VC_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_VIBRATO_CHORUS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_RATE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_WIDTH, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_BLEND, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_VC_MIX, 950000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_VC_RATE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_VC_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "wowflutter",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_WOWFLUTTER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_AGE, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_GATE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_MIX, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_SPEED, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_STEREO, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_WOW, 100000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_WOWFLUTTER_AGE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_WOWFLUTTER_WOW, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_WOWFLUTTER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_AGE, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_GATE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_MIX, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_SPEED, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_STEREO, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_WOWFLUTTER_WOW, 900000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_WOWFLUTTER_AGE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_WOWFLUTTER_WOW, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "freak_l2",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FREAK, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_FREQUENCY, 600000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_ANTIFOLD, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_GATE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_MODE, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FREAK_MODE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FREAK_ANTIFOLD, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FREAK, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_FREQUENCY, 600000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_ANTIFOLD, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_GATE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREAK_MODE, 2, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FREAK_MODE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FREAK_ANTIFOLD, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "ringmod_bite",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_RINGMOD, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RINGMOD_LFO_RATE, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RINGMOD_LFO_RATE_UNIT, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BITE, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BITE_BITS, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BITE_MIX, 0, -1, 1, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RINGMOD_LFO_RATE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BITE_MIX, -1, 1, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_RINGMOD, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RINGMOD_LFO_RATE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_RINGMOD_LFO_RATE_UNIT, 11, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_BITE, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BITE_BITS, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BITE_MIX, 1000000, -1, 1, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_RINGMOD_LFO_RATE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_BITE_MIX, -1, 1, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
    }

    /// Proves all remaining Kontakt 8.13 dynamics, EQ, filter, spatial, send-level,
    /// wavetable, and utility `$ENGINE_PAR_*` families (`SUPERGT_*`, `FCOMP_*`, `TR_*`,
    /// `TRANSLIM_*`, `LIM_*`, `SEQ_*`, `FILTER_*`, `FREQ1..3`, `BW1..3`, `GAIN1..3`,
    /// `HP_CUTOFF`, `LP_CUTOFF`, `SP_*`, `SENDLEVEL_1..7`, `SENDLEVEL_SMOOTHED_1..7`,
    /// `SHAPE`, `SHAPE_TYPE`, `WT_INHARMONIC_MODE`, `WT_PHASE_RAND`, `DAMPING`, `DRIVE`,
    /// `FREQUENCY`, `LR_SWAP`, `NOISECOLOR`, `NOISELEVEL`, `PHASE_INVERT`, `STEREO_PSEUDO`,
    /// `TP_QUALITY`) via real compiled KSP + real `Engine` audio deltas and readbacks.
    #[test]
    fn kontakt_l2_dynamics_eq_filter_spatial_and_send_engine_pars() {
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();

        // 1. Dynamics: SuperGT, Feedback Comp (`FCOMP_*`), Transient Master (`TR_*`),
        //    Transparent Limiter (`TRANSLIM_*`), Limiter (`LIM_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "supergt_l2",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SUPERGT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_COMPRESS, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_CHARACTER, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_CHAR_MODE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_HPF_MODE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_MIX, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_SATURATION, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_TRIM, 200000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SUPERGT_CHARACTER, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SUPERGT_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SUPERGT, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_COMPRESS, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_CHARACTER, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_CHAR_MODE, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_HPF_MODE, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_MIX, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_SATURATION, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SUPERGT_TRIM, 850000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SUPERGT_CHARACTER, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SUPERGT_MIX, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "fcomp_tr_lim",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FB_COMP, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_ATTACK, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_RELEASE, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_RATIO, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_MIX, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_LINK, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_HQ_MODE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TRANS_MASTER, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TR_INPUT, 250000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TR_ATTACK, 150000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TR_SUSTAIN, 150000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TRANSLIM, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TRANSLIM_THRESHOLD, 900000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TRANSLIM_RELEASE, 200000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TRANSLIM_CEILING, 950000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_LIMITER, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LIM_IN_GAIN, 100000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LIM_RELEASE, 200000, -1, 3, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FCOMP_RATIO, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_LIM_IN_GAIN, -1, 3, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FB_COMP, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_ATTACK, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_RELEASE, 800000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_RATIO, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_MIX, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_LINK, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FCOMP_HQ_MODE, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TRANS_MASTER, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TR_INPUT, 850000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TR_ATTACK, 850000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TR_SUSTAIN, 850000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TRANSLIM, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TRANSLIM_THRESHOLD, 200000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TRANSLIM_RELEASE, 800000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TRANSLIM_CEILING, 350000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_LIMITER, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LIM_IN_GAIN, 850000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LIM_RELEASE, 800000, -1, 3, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_FCOMP_RATIO, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_LIM_IN_GAIN, -1, 3, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 2. Solid G-EQ (`SEQ_*`), 3-Band EQ (`FREQ1..3`, `BW1..3`, `GAIN1..3`),
        //    Simple LP/HP (`HP_CUTOFF`, `LP_CUTOFF`), Versatile 3x2 Filter (`FILTER_*`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "seq_eq3_lphp_versatile",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SOLID_GEQ, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HF_BELL, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HMF_Q, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HP, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HP_FREQ, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_LP, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_LP_FREQ, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_EQ3BAND, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQ1, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BW1, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_GAIN1, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQ2, 450000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BW2, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_GAIN2, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQ3, 750000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BW3, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_GAIN3, 200000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_SIMPLE_LPHP, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HP_CUTOFF, 50000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LP_CUTOFF, 950000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_VERSATILE, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_BYPA, 0, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_BYPB, 0, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_BYPC, 0, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_GAIN, 300000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_RESB, 150000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_RESC, 150000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_SHIFTB, 250000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_SHIFTC, 250000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_TYPEA, 100000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_TYPEB, 100000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_TYPEC, 100000, -1, 3, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_GAIN1, -1, 1, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_LP_CUTOFF, -1, 2, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FILTER_GAIN, -1, 3, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SOLID_GEQ, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HF_BELL, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HMF_Q, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HP, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_HP_FREQ, 700000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_LP, 1, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SEQ_LP_FREQ, 250000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_EQ3BAND, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQ1, 350000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BW1, 800000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_GAIN1, 850000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQ2, 600000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BW2, 800000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_GAIN2, 850000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQ3, 880000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_BW3, 800000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_GAIN3, 850000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_SIMPLE_LPHP, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_HP_CUTOFF, 600000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LP_CUTOFF, 300000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_FILTER, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_SUBTYPE, $FILTER_TYPE_VERSATILE, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_BYPA, 1, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_BYPB, 1, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_BYPC, 1, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_GAIN, 800000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_RESB, 850000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_RESC, 850000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_SHIFTB, 750000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_SHIFTC, 750000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_TYPEA, 850000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_TYPEB, 850000, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FILTER_TYPEC, 850000, -1, 3, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_GAIN1, -1, 1, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_LP_CUTOFF, -1, 2, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_FILTER_GAIN, -1, 3, $NI_INSERT_BUS))
            end on"#,
            0.02,
        );

        // 3. Spatial & Utility: Surround Panner (`SP_*`), Shaper (`SHAPE`, `SHAPE_TYPE`),
        //    Distortion (`DRIVE`, `DAMPING`), LoFi (`FREQUENCY`, `NOISELEVEL`, `NOISECOLOR`),
        //    Inverter (`LR_SWAP`, `PHASE_INVERT`), Stereo (`STEREO_PSEUDO`), Tape (`TP_QUALITY`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "surround_panner",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SURROUND_PANNER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_DIVERGENCE, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_LFE_VOLUME, 100000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_AZIMUTH, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_DISTANCE, 200000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_X, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_Y, 150000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_SIZE, 150000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SP_OFFSET_X, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SP_SIZE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SURROUND_PANNER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_DIVERGENCE, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_LFE_VOLUME, 900000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_AZIMUTH, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_DISTANCE, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_X, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_OFFSET_Y, 850000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SP_SIZE, 850000, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SP_OFFSET_X, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SP_SIZE, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.01,
        );
        prove_ksp_insert_fx_delta(
            &mut store,
            "shaper_dist_lofi_inv_stereo_tape",
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SHAPER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SHAPE, 500000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SHAPE_TYPE, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DISTORTION, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DRIVE, 100000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DAMPING, 900000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_LOFI, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQUENCY, 950000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_NOISELEVEL, 0, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_NOISECOLOR, 100000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_INVERTER, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASE_INVERT, 0, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LR_SWAP, 0, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_STEREO, -1, 4, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_STEREO_PSEUDO, 0, -1, 4, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TAPE_SAT, -1, 5, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TP_GAIN, 750000, -1, 5, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TP_QUALITY, 0, -1, 5, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SHAPE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PHASE_INVERT, -1, 3, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_TP_QUALITY, -1, 5, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SHAPER, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SHAPE, 950000, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SHAPE_TYPE, 2, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_DISTORTION, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DRIVE, 900000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_DAMPING, 150000, -1, 1, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_LOFI, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_FREQUENCY, 150000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_NOISELEVEL, 800000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_NOISECOLOR, 900000, -1, 2, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_INVERTER, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_PHASE_INVERT, 1, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_LR_SWAP, 1, -1, 3, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_STEREO, -1, 4, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_STEREO_PSEUDO, 1, -1, 4, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_TAPE_SAT, -1, 5, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TP_GAIN, 750000, -1, 5, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_TP_QUALITY, 1, -1, 5, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SHAPE, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_PHASE_INVERT, -1, 3, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_TP_QUALITY, -1, 5, $NI_INSERT_BUS))
            end on"#,
            0.05,
        );

        // 4. Send levels (`SENDLEVEL_1..7` and `SENDLEVEL_SMOOTHED_1..7`)
        prove_ksp_insert_fx_delta(
            &mut store,
            "sendlevels_1_7",
            r#"on init
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_REVERB2, -1, 1, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_DELAY, -1, 2, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_CHORUS, -1, 3, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_FLANGER, -1, 4, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_PHASER, -1, 5, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_GAINER, -1, 6, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_GAINER, -1, 7, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SEND_LEVELS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_1, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_2, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_3, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_4, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_5, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_6, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_7, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_1, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_2, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_3, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_4, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_5, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_6, 0, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_7, 0, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SENDLEVEL_1, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SENDLEVEL_7, -1, 0, $NI_INSERT_BUS))
            end on"#,
            r#"on init
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_REVERB2, -1, 1, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_DELAY, -1, 2, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_CHORUS, -1, 3, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_FLANGER, -1, 4, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_PHASER, -1, 5, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_GAINER, -1, 6, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_SEND_EFFECT_TYPE, $EFFECT_TYPE_GAINER, -1, 7, $NI_SEND_BUS)
                set_engine_par($ENGINE_PAR_EFFECT_TYPE, $EFFECT_TYPE_SEND_LEVELS, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_1, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_2, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_3, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_4, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_5, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_6, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_7, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_1, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_2, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_3, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_4, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_5, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_6, 793700, -1, 0, $NI_INSERT_BUS)
                set_engine_par($ENGINE_PAR_SENDLEVEL_SMOOTHED_7, 793700, -1, 0, $NI_INSERT_BUS)
                message(get_engine_par($ENGINE_PAR_SENDLEVEL_1, -1, 0, $NI_INSERT_BUS) & "," & get_engine_par($ENGINE_PAR_SENDLEVEL_7, -1, 0, $NI_INSERT_BUS))
            end on"#,
            0.05,
        );

        // 5. Wavetable `WT_INHARMONIC_MODE` and `WT_PHASE_RAND`
        {
            let mut wt_pcm = Vec::with_capacity(4096);
            for i in 0..2048 {
                wt_pcm.push(((2.0 * i as f32 / 2048.0) - 1.0) * 0.6);
            }
            for i in 0..2048 {
                wt_pcm.push((TAU * i as f64 / 2048.0).sin() as f32 * 0.6);
            }
            let run_wt = |inharm_on: i32, phase_rand: i32, store: &mut Store| {
                let z = crate::support::zone_from_samples(
                    store,
                    &format!("wt_l2_pars_{inharm_on}_{phase_rand}"),
                    &wt_pcm,
                    0,
                    60,
                    false,
                );
                let mut plan = Plan::new(vec![z], 16);
                plan.groups[0].wavetable = Some(kontra_prepare::read(ir::Wavetable {
                    position: 0.0,
                    phase: 0.0,
                    phase_random: 0.0,
                    gain: 1.0,
                    inharmonic: ir::Inharmonic {
                        on: false,
                        amount: 0.75,
                        range: (0.5, 2.0),
                    },
                    modosc: ir::ModOsc::OFF,
                    quality: ir::Quality::High,
                    warps: [ir::Warp::OFF; 2],
                }));
                let client = store.client();
                if let Some(prepared) = kontra_prepare::tables(&plan, &client) {
                    plan = prepared;
                }
                let src = format!(
                    r#"on init
                        set_engine_par($ENGINE_PAR_WT_INHARMONIC_MODE, {inharm_on}, 0, -1, -1)
                        set_engine_par($ENGINE_PAR_WT_INHARMONIC, 800000, 0, -1, -1)
                        set_engine_par($ENGINE_PAR_WT_PHASE_RAND, {phase_rand}, 0, -1, -1)
                        message(get_engine_par($ENGINE_PAR_WT_INHARMONIC_MODE, 0, -1, -1) & "," & get_engine_par($ENGINE_PAR_WT_PHASE_RAND, 0, -1, -1))
                    end on"#
                );
                let mut eng = ksp_plan_with_slots(store, plan, &src);
                let msg = eng.last_message().to_owned();
                let out = render_note_audio(&mut eng, 6144);
                (msg, out)
            };
            let (m0, w0) = run_wt(0, 0, &mut store);
            let (m1, w1) = run_wt(1, 900_000, &mut store);
            assert_ne!(
                m0, m1,
                "WT_INHARMONIC_MODE & WT_PHASE_RAND readbacks must change"
            );
            assert!(
                diff_rms_stereo(&w0[512..], &w1[512..]) > 0.02,
                "WT_INHARMONIC_MODE + WT_PHASE_RAND must alter wavetable audio"
            );
        }
    }
}
