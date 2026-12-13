//! Wave 4 UVI FX, Legacy FX, Analyzer & `<Engine>` real-engine `L2` XML + audio parity suite.
//!
//! Translates real UVI XML patches containing EVERY newly implemented UVI FX/Filter/Legacy/Analyzer
//! element plus `<Engine>` through `kontra_format_uvi::load`, asserts zero `Broken`/ignored
//! diagnostics, and processes deterministic broadband audio through `kontra_engine::Engine::new`
//! and `engine.process(...)`, verifying finite, non-trivial, parameter-responsive DSP output.
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_engine::{Engine, Event, HostNote, Plan, Region, SampleTime, Timed, Zone, ir};
use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn load_uvip_xml(xml: &str) -> ir::Instrument {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("kontra_w4_uvi_fx_{}_{n}.uvip", std::process::id()));
    std::fs::write(&path, xml).expect("write temp uvip");
    let res = kontra_format_uvi::load(&path);
    let _ = std::fs::remove_file(&path);
    res.unwrap_or_else(|e| panic!("failed to load UVI XML: {e}\n{xml}"))
}

fn broadband_zone(store: &mut Store, name: &str, frames: u64) -> Zone {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let mut bytes = Vec::with_capacity(frames as usize * 8);
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let l = 0.25 * (std::f32::consts::TAU * 160.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 880.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 4200.0 * t).sin();
        let r = 0.25 * (std::f32::consts::TAU * 220.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 1100.0 * t).sin()
            + 0.25 * (std::f32::consts::TAU * 5100.0 * t).sin();
        bytes.extend(l.to_le_bytes());
        bytes.extend(r.to_le_bytes());
    }
    let key = BlobKey {
        file: name.into(),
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
        .expect("load broadband sample");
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
    z.keys = 0..=127;
    z
}

fn render_with_effect(eff: Option<ir::Effect>, frames: usize) -> Vec<[f32; 2]> {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let zone = broadband_zone(&mut store, "uvi_fx_probe", frames as u64 + 1024);
    let mut plan = Plan::new(vec![zone], 4);
    if let Some(e) = eff {
        plan.inserts = vec![Some(e)];
    }
    let mut engine = Engine::new(Arc::new(plan), store.client(), RATE);
    let mut out = vec![[0.0f32; 2]; frames];
    let ev = Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key: 60,
                id: 1,
                clap: false,
            },
            velocity: 1.0,
            tune: 0.0,
        },
    };
    engine.process(&mut out, &[ev]);
    out
}

fn rms(buf: &[[f32; 2]]) -> f64 {
    let sum: f64 = buf
        .iter()
        .map(|s| f64::from(s[0]).powi(2) + f64::from(s[1]).powi(2))
        .sum();
    (sum / (buf.len().max(1) * 2) as f64).sqrt()
}

fn diff_rms(a: &[[f32; 2]], b: &[[f32; 2]]) -> f64 {
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(x, y)| f64::from(x[0] - y[0]).powi(2) + f64::from(x[1] - y[1]).powi(2))
        .sum();
    (sum / (a.len().max(1) * 2) as f64).sqrt()
}

fn verify_insert_xml(tag: &str, insert_xml: &str, expect_audible_change: bool) -> ir::Effect {
    let xml = format!(
        r#"<UVI4><Program Name="P" Bypass="0"><Inserts>{insert_xml}</Inserts></Program></UVI4>"#
    );
    let inst = load_uvip_xml(&xml);
    for d in &inst.diagnostics {
        assert_ne!(
            d.impact,
            ir::Impact::Broken,
            "<{tag}> produced Broken diagnostic: {d:?}"
        );
        assert!(
            !d.feature.starts_with("ignored "),
            "<{tag}> produced ignored diagnostic: {d:?}"
        );
    }
    let eff = inst
        .inserts
        .first()
        .and_then(|s| s.as_ref())
        .or_else(|| {
            inst.buses
                .iter()
                .flat_map(|b| b.inserts.iter())
                .find_map(|s| s.as_ref())
        })
        .unwrap_or_else(|| panic!("<{tag}> produced no insert effect"))
        .clone();
    assert!(
        !matches!(eff.kind, ir::EffectKind::Other | ir::EffectKind::OtherWet),
        "<{tag}> fell back to Other/OtherWet: {:?}",
        eff.kind
    );
    let dry = render_with_effect(None, 4096);
    let wet = render_with_effect(Some(eff.clone()), 4096);
    assert!(
        wet.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
        "<{tag}> produced non-finite samples"
    );
    assert!(
        rms(&wet[256..]) > 1e-4,
        "<{tag}> produced near-silent output: rms={}",
        rms(&wet[256..])
    );
    if expect_audible_change {
        assert!(
            diff_rms(&dry[256..], &wet[256..]) > 1e-3,
            "<{tag}> had no audible DSP effect vs dry (diff_rms={})",
            diff_rms(&dry[256..], &wet[256..])
        );
    }
    // Verify Lua insertEffect/addEffect registry resolves the tag cleanly too.
    assert!(
        kontra_format_uvi::build_effect_by_type(tag).is_some(),
        "build_effect_by_type(\"{tag}\") returned None"
    );
    eff
}

#[test]
fn uvi_engine_root_element_parses_tune_and_bypass_cleanly() {
    let xml_440 = r#"<UVI4><Engine Bypass="0" GlobalTune="440"><Program Name="E"><Layers><Layer Name="L1"><Keygroups><Keygroup Name="K1" LowKey="0" HighKey="127"><Oscillators><MinBlepGenerator Waveform="1" BaseNote="60"/></Oscillators></Keygroup></Keygroups></Layer></Layers><Inserts><Tilt Bypass="0" Freq="1000" Tilt="6"/></Inserts></Program></Engine></UVI4>"#;
    let inst_440 = load_uvip_xml(xml_440);
    assert!(
        inst_440
            .diagnostics
            .iter()
            .all(|d| d.impact != ir::Impact::Broken && !d.feature.starts_with("ignored ")),
        "Engine diagnostics: {:?}",
        inst_440.diagnostics
    );
    assert!((inst_440.output.volume_db - 0.0).abs() < 1e-3);
    let base_tune = inst_440.groups[0].zones[0].tune;

    let xml_442 = r#"<UVI4><Engine Bypass="0" GlobalTune="442"><Program Name="ET"><Layers><Layer Name="L1"><Keygroups><Keygroup Name="K1" LowKey="0" HighKey="127"><Oscillators><MinBlepGenerator Waveform="1" BaseNote="60"/></Oscillators></Keygroup></Keygroups></Layer></Layers><Inserts><Tilt Bypass="0" Freq="1000" Tilt="6"/></Inserts></Program></Engine></UVI4>"#;
    let inst_442 = load_uvip_xml(xml_442);
    let expected_shift = 12.0 * (442.0_f64 / 440.0).log2();
    assert!(
        ((inst_442.groups[0].zones[0].tune - base_tune) - expected_shift).abs() < 1e-4,
        "GlobalTune=442 must shift zone.tune by {expected_shift} st, got {}",
        inst_442.groups[0].zones[0].tune - base_tune
    );

    let xml_bypass = r#"<UVI4><Engine Bypass="1" GlobalTune="442"><Program Name="EB"><Inserts><Tilt Bypass="0" Freq="1000" Tilt="6"/></Inserts></Program></Engine></UVI4>"#;
    let inst_bypass = load_uvip_xml(xml_bypass);
    assert!(inst_bypass.output.volume_db.is_infinite() && inst_bypass.output.volume_db < 0.0);
}

#[test]
fn uvi_filters_and_eqs_all_28_render_audibly_through_engine() {
    let cases: &[(&str, &str)] = &[
        (
            "ARP4023",
            r#"<ARP4023 Bypass="0" Freq="700" Q="0.6" HighPassCutoff="120" OPA_Saturation="0.4" OTA_Saturation="0.3" VoltageReference="1.0" Oversampling="1" AltOutput="0" KeyTracking="0"/>"#,
        ),
        (
            "BigMuffTone",
            r#"<BigMuffTone Bypass="0" Gain="0" Tone="0.85"/>"#,
        ),
        (
            "BrickwallFilter",
            r#"<BrickwallFilter Bypass="0" Freq="900" Slope="1" SoftBypass="0"/>"#,
        ),
        (
            "CrossOverFilter",
            r#"<CrossOverFilter Bypass="0" LowFrequency="350" HighFrequency="2200"/>"#,
        ),
        (
            "DigitalFilter",
            r#"<DigitalFilter Bypass="0" Freq="800" Q="2.0" Gain="0" Slope="2" Bandwidth="1.0" Spread="0" KeyTracking="0"/>"#,
        ),
        (
            "FormantCrusher",
            r#"<FormantCrusher Bypass="0" FilterA="0" FilterB="3" Formant="0.6" Morph="0.5" Q="2.5" Bite="0.4" Mix="1.0"/>"#,
        ),
        (
            "HighpassFilterRL",
            r#"<HighpassFilterRL Bypass="0" HighPass="600" Drive="0.5" Inductor="0.3" InputGain="1.2" OutputGain="1.0" Model="1"/>"#,
        ),
        (
            "IIRLFOFilter",
            r#"<IIRLFOFilter Bypass="0" Freq="650" Q="2.2" KeyTracking="0"/>"#,
        ),
        (
            "LowpassGateFX",
            r#"<LowpassGateFX Bypass="0" AutoGate="0.7" FilterMode="0" Gate="0.25" Resonance="0.5" Sensitivity="0.6" VelocityToGate="0.2"/>"#,
        ),
        (
            "MS20Dual",
            r#"<MS20Dual Bypass="0" Freq="1100" Q="0.5" FreqHP="300" Q_HP="0.3" ReferenceVoltage="1.0" ResonanceTrim="1.0" KeyTracking="0"/>"#,
        ),
        (
            "MoogFilter",
            r#"<MoogFilter Bypass="0" Freq="700" Q="0.5" KeyTracking="0"/>"#,
        ),
        (
            "MoogLadder",
            r#"<MoogLadder Bypass="0" Freq="750" Q="0.55" Algorithm="0" GainCompensation="1" Oversampling="1" OversamplingType="0" ResonanceTrim="1.0" VoltageRef="1.0" KeyTracking="0"/>"#,
        ),
        (
            "PhasorFilter",
            r#"<PhasorFilter Bypass="0" Freq="900" CutoffMode="0" Depth="1.0" Spread="0.8" Feedback="0.5" Order="4" KeyTracking="0"/>"#,
        ),
        (
            "Pultec",
            r#"<Pultec Bypass="0" LowFreq="80" BoostLow="8" CutLow="3" HiBoostFreq="4000" HiBoostQ="0.5" BoostHi="6" HiCutFreq="10000" CutHi="4"/>"#,
        ),
        (
            "SKF",
            r#"<SKF Bypass="0" Freq="850" Q="0.5" Output="0" SaturationBias="0.2" SaturationRange="0.6" KeyTracking="0"/>"#,
        ),
        (
            "SVF",
            r#"<SVF Bypass="0" Freq="750" Q="1.8" DriveMode="0" FilterMode="0" KeyTracking="0"/>"#,
        ),
        (
            "Steiner",
            r#"<Steiner Bypass="0" Freq="900" Q="1.6" Gain="0" Coupling="0.5" Mode="0" Model="0" Morph="0.3" MorphBP="0.2" MorphHP="0.1" MorphLP="0.7" NotchOffset="0" SaturationBias="0" SaturationRange="0.5" Solver="0" KeyTracking="0"/>"#,
        ),
        ("Tilt", r#"<Tilt Bypass="0" Freq="1000" Tilt="9.0"/>"#),
        (
            "ToneStack",
            r#"<ToneStack Bypass="0" Bass="0.8" Mid="0.2" Treble="0.85" Gain="0" Model="1"/>"#,
        ),
        (
            "UviFilter",
            r#"<UviFilter Bypass="0" Cutoff="750" MappingMode="0" Q="0.45"/>"#,
        ),
        (
            "VowelFilter",
            r#"<VowelFilter Bypass="0" FilterA="0" FilterB="3" Formant="0.5" Mode="0" Morph="0.4" NumFormants="3" Q="2.2"/>"#,
        ),
        (
            "Vowels",
            r#"<Vowels Bypass="0" Formant="0.5" Mode="0" MorphX="0.35" MorphY="0.7" NumFormants="3"/>"#,
        ),
        (
            "WahWah",
            r#"<WahWah Bypass="0" Drive="0.4" Master="1.0" Model="1" Wah="0.45"/>"#,
        ),
        (
            "FxFilter",
            r#"<FxFilter Bypass="0" LowFreq="400" LowQ="1.2" HighFreq="2000" HighQ="1.2"/>"#,
        ),
        (
            "ParametricEQ",
            r#"<ParametricEQ Bypass="0" Enable1="1" Freq1="200" Gain1="8" Q1="1.2" Enable2="1" Freq2="900" Gain2="-10" Q2="2.0" Enable3="1" Freq3="4200" Gain3="6" Q3="1.0" Enable4="0" Enable5="0" Enable6="0" Enable7="0" Enable8="0"/>"#,
        ),
        (
            "ThreeBandEq",
            r#"<ThreeBandEq Bypass="0" LowGain="7" MidFreq="900" MidGain="-8" MidQ="1.5" HighGain="6"/>"#,
        ),
        (
            "TwoBandEq",
            r#"<TwoBandEq Bypass="0" LowFreq="250" LowGain="7" HighFreq="3000" HighGain="-7"/>"#,
        ),
        (
            "BiquadFilter",
            r#"<BiquadFilter Bypass="0" Freq="700" Q="1.8" Mode="0" KeyTracking="0"/>"#,
        ),
    ];
    for &(tag, xml) in cases {
        verify_insert_xml(tag, xml, true);
    }
    // Parameter-responsiveness proof on Pultec & MoogLadder
    let p_lo = render_with_effect(
        Some(verify_insert_xml(
            "Pultec",
            r#"<Pultec Bypass="0" LowFreq="100" BoostLow="0" CutLow="0" HiBoostFreq="4000" HiBoostQ="0.5" BoostHi="0" HiCutFreq="10000" CutHi="0"/>"#,
            false,
        )),
        4096,
    );
    let p_hi = render_with_effect(
        Some(verify_insert_xml(
            "Pultec",
            r#"<Pultec Bypass="0" LowFreq="100" BoostLow="12" CutLow="0" HiBoostFreq="4000" HiBoostQ="0.5" BoostHi="10" HiCutFreq="10000" CutHi="0"/>"#,
            true,
        )),
        4096,
    );
    assert!(diff_rms(&p_lo[256..], &p_hi[256..]) > 0.05);
}

#[test]
fn uvi_dynamics_mastering_and_analyzers_all_17_render_through_engine() {
    let active_cases: &[(&str, &str)] = &[
        (
            "FETCompressor",
            r#"<FETCompressor Bypass="0" InputGain="6" OutputGain="0" Ratio="8" Attack="0.0005" Release="0.08" Drive="0.6" Mix="1.0"/>"#,
        ),
        (
            "FeedbackCompressor",
            r#"<FeedbackCompressor Bypass="0" Threshold="-24" Ratio="6" Knee="2" Attack="0.003" Release="0.08" InputGain="0" Makeup="0" OutputGain="0" DynamicRange="60" Mix="1.0"/>"#,
        ),
        (
            "FeedforwardCompressor",
            r#"<FeedforwardCompressor Bypass="0" Attack="0.003" Release="0.08" AutoMakeup="0" DetectionMode="0" DownwardMode="1" DownwardThreshold="-24" DownwardRatio="6" DownwardKnee="2" UpwardMode="0" UpwardThreshold="-40" UpwardRatio="1" UpwardKnee="2" Mix="1.0"/>"#,
        ),
        (
            "Gate",
            r#"<Gate Bypass="0" Threshold="-1" Attack="0.001" Release="0.05" Mix="1.0"/>"#,
        ),
        (
            "LA2A",
            r#"<LA2A Bypass="0" Compression="0.7" InputGain="4" Makeup="0.2" MakeupDrive="0.3" Tube="0.6" Limiter="0" LinkMode="1" OptoType="0" Presence="0.3" Responsiveness="0.6" Treble="0.2" External="0" VU="0" Mix="1.0"/>"#,
        ),
        (
            "BrickwallLimiter",
            r#"<BrickwallLimiter Bypass="0" Threshold="-12" Margin="-3" Release="0.05" Mix="1.0"/>"#,
        ),
        (
            "ThreeBandComp",
            r#"<ThreeBandComp Bypass="0" LowMidFreq="300" MidHighFreq="2500" GainIn="0" GainOut="0" GlobalMix="1" Threshold0="-24" Threshold1="-24" Threshold2="-24" Ratio0="6" Ratio1="6" Ratio2="6" Attack0="0.005" Attack1="0.005" Attack2="0.005" Release0="0.08" Release1="0.08" Release2="0.08" Makeup0="0" Makeup1="0" Makeup2="0" Mix0="1" Mix1="1" Mix2="1" AutoMakeup0="0" AutoMakeup1="0" AutoMakeup2="0" Solo0="0" Solo1="0" Solo2="0"/>"#,
        ),
        (
            "ThreeBandLimiter",
            r#"<ThreeBandLimiter Bypass="0" LowMidFreq="300" MidHighFreq="2500" Threshold0="-16" Threshold1="-16" Threshold2="-16" Margin0="-3" Margin1="-3" Margin2="-3" Release0="0.05" Release1="0.05" Release2="0.05" Mix0="1" Mix1="1" Mix2="1"/>"#,
        ),
        (
            "Limiter",
            r#"<Limiter Bypass="0" Threshold="-12" Ceiling="-3" Gain="4" Release="0.05" Mix="1.0"/>"#,
        ),
        (
            "UVIMastering",
            r#"<UVIMastering Bypass="0" LowMidFreq="300" MidHighFreq="2500" CompAttack="0.005" CompThres="-22" LimiterThres="-4" LowVolume="2" MediumVolume="-2" HighVolume="3" TubeAmount="0.5"/>"#,
        ),
        (
            "Compressor",
            r#"<Compressor Bypass="0" Threshold="-24" Ratio="6" Attack="0.003" Release="0.08" MakeUp="0" Mix="1.0"/>"#,
        ),
        (
            "CompExp",
            r#"<CompExp Bypass="0" CompThreshold="-24" CompRatio="6" CompAttack="0.003" CompRelease="0.08" MakeUpGain="0" AutoMakeUp="0" Mix="1.0" GateRatio="1" GateThreshold="-100"/>"#,
        ),
    ];
    for &(tag, xml) in active_cases {
        verify_insert_xml(tag, xml, true);
    }

    // Analyzers: unity-gain transparent pass-through with zero diagnostics
    let dry = render_with_effect(None, 2048);
    let analyzer_cases: &[(&str, &str)] = &[
        ("LoudnessMeter", r#"<LoudnessMeter Bypass="0"/>"#),
        (
            "PhaseMeter",
            r#"<PhaseMeter Bypass="0" AmpMode="0" Decay="0.5" RefreshRate="30"/>"#,
        ),
        (
            "SpectrumAnalyzer",
            r#"<SpectrumAnalyzer Bypass="0" GraphType="0" LogFFTSize="11" MaxDecibels="0" RangeDecibels="96" RefreshRate="30" WindowType="0" XScaleType="0"/>"#,
        ),
        (
            "SpectrogramAnalyzer",
            r#"<SpectrogramAnalyzer Bypass="0" ColorMap="0" Duration="4" Freeze="0" LogFFTSize="11" MaxDecibels="0" RangeDecibels="96" RefreshRate="30" WindowType="0"/>"#,
        ),
        (
            "Tuner",
            r#"<Tuner Bypass="0" FreqMax="4000" FreqMin="40" RefreshRate="30"/>"#,
        ),
    ];
    for &(tag, xml) in analyzer_cases {
        let eff = verify_insert_xml(tag, xml, false);
        let wet = render_with_effect(Some(eff), 2048);
        assert!(
            diff_rms(&dry[128..], &wet[128..]) < 1e-5,
            "analyzer <{tag}> colored audio"
        );
    }
}

#[test]
fn uvi_drives_amps_and_lofi_all_16_render_audibly_through_engine() {
    let cases: &[(&str, &str)] = &[
        (
            "BoxModeler",
            r#"<BoxModeler Bypass="0" Model="2" MicType="1" Separation="0.6" Spread="0.4" Mix="1.0"/>"#,
        ),
        (
            "Exciter",
            r#"<Exciter Bypass="0" Amount="0.7" Mode="2" InputGain="2" OutputGain="0" Oversampling="1" Mix="0.8"/>"#,
        ),
        (
            "GarageFuzz",
            r#"<GarageFuzz Bypass="0" Overdrive="0.75" Trash="0.4" InputGain="2" OutputGain="0" Oversampling="1" Mix="1.0"/>"#,
        ),
        (
            "JCMAmp",
            r#"<JCMAmp Bypass="0" Drive="0.7" InputVoltage="1.2" Bass="0.6" Middle="0.5" Treble="0.7" OutputGain="0"/>"#,
        ),
        (
            "Redux2",
            r#"<Redux2 Bypass="0" Frequency="6000" Bits="6" Jitter="0.2" Dither="0.1" BandLimitFreq="8000" FilterFreq="7000" FilterMode="0" FilterPosition="0" FilterRes="0.7" QuantizeLaw="0" Antialiasing="0" Mix="1.0"/>"#,
        ),
        (
            "Retro",
            r#"<Retro Bypass="0" Freq="850" Q="0.5" Mode="0" KeyTracking="0"/>"#,
        ),
        (
            "SmoothOverdrive",
            r#"<SmoothOverdrive Bypass="0" Overdrive="0.7" Trash="0.3" InputGain="2" OutputGain="0" Oversampling="1" Mix="1.0"/>"#,
        ),
        (
            "StraightFuzz",
            r#"<StraightFuzz Bypass="0" Overdrive="0.75" Trash="0.3" InputGain="2" OutputGain="0" Oversampling="1" Mix="1.0"/>"#,
        ),
        (
            "TSDrive",
            r#"<TSDrive Bypass="0" Drive="0.75" InputVoltage="1.0" LowFreq="350" HighFreq="3200" Asymmetry="0.4" OutputGain="0"/>"#,
        ),
        (
            "Vinyl",
            r#"<Vinyl Bypass="0" Wear="0.7" Year="1955" DustAmount="0.5" DustGain="0.5" ElectricalNoiseGain="0.2" MechanicalNoiseGain="0.2" ScratchAmount="0.3" ScratchGain="0.5" RPMType="1" MixToMono="1"/>"#,
        ),
        (
            "WavefolderFX",
            r#"<WavefolderFX Bypass="0" Timbre="0.8" Symmetry="0.3"/>"#,
        ),
        (
            "DoubleDrive",
            r#"<DoubleDrive Bypass="0" PreDrive="0.7" PostDrive="0.6" LowFreq="250" HighFreq="4000" Gain="0"/>"#,
        ),
        (
            "UviDrive",
            r#"<UviDrive Bypass="0" Drive="0.75" Cutoff="2500" Q="0.7" Gain="0"/>"#,
        ),
        (
            "BitCrusher",
            r#"<BitCrusher Bypass="0" EffectiveSampleRate="5000" BitSize="6" Cutoff="6000" Drive="0.4" Mix="1.0"/>"#,
        ),
        (
            "Buzz",
            r#"<Buzz Bypass="0" Delay="0.04" Feedback="0.5" Wet="0.8" Dry="0.5" Spread="0.3" Trash="0.4" DistortionMode="1" InterpolationTime="0.01" SyncToHost="0"/>"#,
        ),
        (
            "Redux",
            r#"<Redux Bypass="0" Frequency="5500" Bits="6" Mix="1.0" Dither="0.1" Jitter="0.2" Antialiasing="0" FilterFreq="6000" FilterMode="0" FilterRes="0.7" QuantizeLaw="0"/>"#,
        ),
    ];
    for &(tag, xml) in cases {
        verify_insert_xml(tag, xml, true);
    }
}

#[test]
fn uvi_delays_reverbs_modulation_and_spatial_all_32_render_audibly_through_engine() {
    let cases: &[(&str, &str)] = &[
        (
            "AnalogFlanger",
            r#"<AnalogFlanger Bypass="0" Speed="1.2" Intensity="0.75" Width="0.8" TransientEnhancement="0.2"/>"#,
        ),
        (
            "Autopan",
            r#"<Autopan Bypass="0" Depth="0.9" Speed="4.0" Mode="0" SyncToHost="0"/>"#,
        ),
        (
            "Bloom",
            r#"<Bloom Bypass="0" DecayTime="2.5" DecayLow="1.0" DecayHigh="0.7" FreqLow="250" FreqHigh="7000" Diffusion="0.8" RoomSize="25" PreDelay="0.01" Rise="0.2" Rolloff="12000" ModRate="1.0" ModDepth="1.5" Width="1.0" ReverbGain="1.0" Shape="0" StructuralMode="0" TapAmount="0" TapoutMode="0" Freeze="0" SyncToHost="0" Mix="0.7"/>"#,
        ),
        (
            "ChorusBBD",
            r#"<ChorusBBD Bypass="0" Speed="1.0" Delay="0.01" Depth="0.7" Cross="0.2" CompandRatio="0.5" Emphasis="0.2" Noise="0" Quality="1" Reactivity="0.5" Rejection="0.5" Mix="0.7"/>"#,
        ),
        (
            "DiffuseDelay",
            r#"<DiffuseDelay Bypass="0" DelayTime="0.04" Feedback="0.5" Diffusion="0.7" TimeSpread="0.3" CrossTalk="0.2" Damp="0.4" ModRate="0.8" ModDepth="0.2" Randomness="0.1" SyncToHost="0" Mix="0.7"/>"#,
        ),
        (
            "DiffuseDelayNested",
            r#"<DiffuseDelayNested Bypass="0" DelayTime="0.04" Diffusion="0.75" TimeSpread="0.3" Shape="0.4" ShapeCurve="0.5" Seed="1" SyncToHost="0" Mix="0.7"/>"#,
        ),
        (
            "Dispersor",
            r#"<Dispersor Bypass="0" Freq="600" Order="2" Spread="0.8" Stages="8"/>"#,
        ),
        (
            "DualDelayX",
            r#"<DualDelayX Bypass="0" DelayTime="0.04" DelayRatio="1.2" Feedback="0.5" LowCut="120" HighCut="6000" Diffusion="1" DiffusionAmount="0.6" DiffusionSpread="0.5" Dispersion="0" Modulation="1" ModRate="0.8" ModDepth="0.2" ModChannelOffset="0.25" InputRotation="0.2" OutputRotation="0.1" Rotation="15" DuckerBypass="1" DuckerAttenuation="0" DuckerDecay="0.2" DuckerThreshold="-24" Crusher="0" PeakGain="0" Reflection="0" TapeDrive="0" TapeSaturation="0.1" SyncToHost="0" Mix="0.7"/>"#,
        ),
        (
            "Ensemble",
            r#"<Ensemble Bypass="0" Mode="1" Tone="0.6" Mix="0.7"/>"#,
        ),
        (
            "Rotary2",
            r#"<Rotary2 Bypass="0" SpeedMode="1" ChoraleSpeed="0.8" TremoloSpeed="6.5" HornVolume="0.6" DrumVolume="0.5" HornAccelerationTime="0.5" DrumAccelerationTime="0.8" DrumFilter="800" EnableCrossover="1" MicDistance="0.5" OutputGain="0" BoxReverb="0" Drive="0" ReverbGain="0"/>"#,
        ),
        (
            "TapeEcho",
            r#"<TapeEcho Bypass="0" Delay1="0.04" Delay2="0.08" Delay3="0" Feedback="0.5" Speed="1.0" Bass="0.5" Treble="0.5" NoiseLevel="0.02" Mode="1" ReverbGain="0" TapeStop="0" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "Tremolo",
            r#"<Tremolo Bypass="0" Depth="0.85" Freq="6.0" SyncToHost="0"/>"#,
        ),
        (
            "Widener",
            r#"<Widener Bypass="0" Width="0.95" Delay="0.015" HighShelfFreqSide="2000" HighSelfGainSide="4"/>"#,
        ),
        (
            "CrossPhaser",
            r#"<CrossPhaser Bypass="0" Depth="0.85" Feedback="0.5" MinFreq="250" MaxFreq="3200" Speed="1.2" SyncToHost="0"/>"#,
        ),
        (
            "DelayedReverb",
            r#"<DelayedReverb Bypass="0" DecayTime="1.8" HighDamp="0.4" PreDelay="0.02" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "FatDelay",
            r#"<FatDelay Bypass="0" DelayTime="0.04" Feedback="0.5" Diffusion="0.5" Cutoff="6000" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "FilteredReverb",
            r#"<FilteredReverb Bypass="0" DecayTime="1.8" HighDamp="0.4" Cutoff="3500" Mix="0.6"/>"#,
        ),
        (
            "FxDelay",
            r#"<FxDelay Bypass="0" DelayTime="0.04" Feedback="0.5" Cutoff="6000" Speed="1.0" BypassDrive="0" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "GateReverb",
            r#"<GateReverb Bypass="0" DecayTime="2.0" GateTime="0.2" HighDamp="0.3" PreDelay="0.01" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "OneWayRotarySpeaker",
            r#"<OneWayRotarySpeaker Bypass="0" Depth="0.8" Speed="4.0" MicDistance="0.5" Mix="1.0"/>"#,
        ),
        (
            "Phaser",
            r#"<Phaser Bypass="0" Depth="0.85" Feedback="0.5" MinFreq="250" MaxFreq="3200" Speed="1.2" SyncToHost="0"/>"#,
        ),
        (
            "PingPongDelay",
            r#"<PingPongDelay Bypass="0" DelayTime="0.04" Feedback="0.5" Cutoff="8000" Spread="0.6" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "PlainReverb",
            r#"<PlainReverb Bypass="0" DecayTime="1.8" HighDamp="0.3" Mix="0.6"/>"#,
        ),
        (
            "StereoDelay",
            r#"<StereoDelay Bypass="0" LeftDelayTime="0.03" RightDelayTime="0.05" Feedback="0.5" Cutoff="8000" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "TwoWayRotarySpeaker",
            r#"<TwoWayRotarySpeaker Bypass="0" Depth="0.85" CrossFrequency="800" HighSpeed="6.0" LowSpeed="1.2" MicDistance="0.5"/>"#,
        ),
        (
            "Diffusion",
            r#"<Diffusion Bypass="0" Diffusion="0.7" DiffusionStart="6" Mix="0.7"/>"#,
        ),
        (
            "AnalogChorus",
            r#"<AnalogChorus Bypass="0" Speed="1.0" Intensity="0.7" Width="0.9" TransientEnhancement="0"/>"#,
        ),
        (
            "Chorus",
            r#"<Chorus Bypass="0" Speed="1.0" Depth="0.7" DelayTime="0.012" Mix="0.6" SyncToHost="0"/>"#,
        ),
        (
            "DelayBBD",
            r#"<DelayBBD Bypass="0" Delay="0.04" Feedback="0.45" FilterCutoff="5000" Noise="0.01" Drive="0.0" Q="0.8" Blend="0.5" BBDSize="0" CompandRatio="0" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "Rotary",
            r#"<Rotary Bypass="0" SpeedMode="1" ChoraleSpeed="0.8" TremoloSpeed="6.0" HornVolume="0.6" DrumVolume="0.5" DrumCrossover="800" MicDistance="0.5" BoxReverb="0" Drive="0"/>"#,
        ),
        (
            "SimpleDelay",
            r#"<SimpleDelay Bypass="0" DelayTime="0.04" Feedback="0.45" Cutoff="8000" SyncToHost="0" Mix="0.6"/>"#,
        ),
        (
            "WhiteChorus",
            r#"<WhiteChorus Bypass="0" Speed="1.0" Depth="0.7" Mix="0.6" Tone="0.5" LowGain="0" Crossover="200" NumVoices="5" Edge="0.2" Mode="0" Trim="0"/>"#,
        ),
    ];
    for &(tag, xml) in cases {
        verify_insert_xml(tag, xml, true);
    }
}

#[test]
fn uvi_pitch_spectral_and_creative_all_9_render_audibly_through_engine() {
    let cases: &[(&str, &str)] = &[
        (
            "FreqShifter",
            r#"<FreqShifter Bypass="0" CoarseFreq="140" FineFreq="5" ChannelSpread="0.3" CrossoverEnabled="0" CrossoverFreq="200" Mirror="0" PreHighPassEnabled="1" PreHighPassFreq="60" WetGain="0" Mix="0.8"/>"#,
        ),
        (
            "Granulizer",
            r#"<Granulizer Bypass="0" CoarseTune="7" FineTune="0" Delay="0.05" DelaySpread="0.1" Density="1.5" DensityCompensation="0" DetuneSpread="0.1" Direction="1" Feedback="0.2" Jitter="0.1" Period="0.05" Mix="0.8"/>"#,
        ),
        (
            "HarmonicResonators",
            r#"<HarmonicResonators Bypass="0" Note="60" Decay="0.7" Tone="0.6" Gain="0" ModDepth="0.1" KeyTracking="0" BandEnable1="1" BandCoarse1="0" BandFine1="0" BandGain1="1" BandEnable2="1" BandCoarse2="7" BandFine2="0" BandGain2="0.8" BandEnable3="1" BandCoarse3="12" BandFine3="0" BandGain3="0.6" BandEnable4="0" BandCoarse4="19" BandFine4="0" BandGain4="0.5" BandEnable5="0" BandEnable6="0" Mix="0.75"/>"#,
        ),
        (
            "Harmonizer",
            r#"<Harmonizer Bypass="0" GrainSize="0.035" Enabled0="1" Detune0="7" Gain0="0.8" Enabled1="0" Detune1="4" Gain1="0.5" Enabled2="0" Detune2="12" Gain2="0.5" Enabled3="0" Detune3="-5" Gain3="0.5" Enabled4="0" Detune4="-12" Gain4="0.5"/>"#,
        ),
        (
            "Rez",
            r#"<Rez Bypass="0" Freq="850" Q="4.5" Mode="0" KeyTracking="0"/>"#,
        ),
        (
            "Shifter",
            r#"<Shifter Bypass="0" Detune="7" FineTune="0" GrainSize="0.035" QuantizeTune="0" Mix="0.8"/>"#,
        ),
        (
            "BeatRepeat",
            r#"<BeatRepeat Bypass="0" Active="1" Time="0.125" FadeTime="0.05" SyncToHost="0" Mix="0.8"/>"#,
        ),
        (
            "Robotizer",
            r#"<Robotizer Bypass="0" Freq="180" Cutoff="80" Depth="0.8" FM="0.5" Mix="0.8"/>"#,
        ),
        (
            "TalkBox",
            r#"<TalkBox Bypass="0" Freq="900" Q="3.0" FilterMode="0" VowelMode="2"/>"#,
        ),
    ];
    for &(tag, xml) in cases {
        verify_insert_xml(tag, xml, true);
    }
}

#[test]
fn uvi_family_model_attr_index_for_blocks_discriminator_overwrite_and_morphing() {
    let (mut eff, model) =
        kontra_format_uvi::build_effect_by_type("MoogFilter").expect("MoogFilter");
    let model = model.expect("MoogFilter knob model");
    // Sibling MoogLadder has "Algorithm" at index 3, which is MoogFilter's discriminator slot!
    assert_eq!(
        kontra_format_uvi::attr_index_for(&model, "Algorithm"),
        None,
        "sibling attr must never resolve to FamilyModel discriminator slot"
    );
    let freq_idx = kontra_format_uvi::attr_index_for(&model, "Freq").expect("Freq");
    assert!(freq_idx < model.knobs.len());
    let mut saved = model.saved.to_vec();
    saved[freq_idx] = 250.0;
    eff = ir::model(model.id)
        .expect("registered")
        .build_effect(&saved, &eff)
        .expect("rebuilt");
    assert!(matches!(eff.kind, ir::EffectKind::Filter(f) if (f.hz - 250.0).abs() < 1.0));

    // All 5 large UVI modules fit cleanly within KnobModel::MAX (zero live truncation).
    for tag in [
        "ParametricEQ",
        "ThreeBandComp",
        "DualDelayX",
        "Rotary2",
        "HarmonicResonators",
    ] {
        let (_, km) = kontra_format_uvi::build_effect_by_type(tag).expect(tag);
        let km = km.expect(tag);
        assert!(
            km.saved.len() <= ir::KnobModel::MAX,
            "{tag} saved len {} exceeds KnobModel::MAX {}",
            km.saved.len(),
            ir::KnobModel::MAX
        );
        assert_eq!(km.knobs.len(), km.saved.len(), "{tag} knobs == saved");
    }
}

#[test]
fn uvi_parameter_responsiveness_and_hostile_talkbox_zero_nan() {
    // 1. MoogLadder cutoff responsiveness
    let m_lo = render_with_effect(
        Some(verify_insert_xml(
            "MoogLadder",
            r#"<MoogLadder Bypass="0" Freq="250" Q="0.6" Algorithm="0"/>"#,
            true,
        )),
        4096,
    );
    let m_hi = render_with_effect(
        Some(verify_insert_xml(
            "MoogLadder",
            r#"<MoogLadder Bypass="0" Freq="9000" Q="0.1" Algorithm="0"/>"#,
            false,
        )),
        4096,
    );
    assert!(diff_rms(&m_lo[256..], &m_hi[256..]) > 0.05);

    // 2. LA2A compression responsiveness
    let c_lo = render_with_effect(
        Some(verify_insert_xml(
            "LA2A",
            r#"<LA2A Bypass="0" Compression="0.0" InputGain="0" Makeup="0" Mix="1"/>"#,
            false,
        )),
        4096,
    );
    let c_hi = render_with_effect(
        Some(verify_insert_xml(
            "LA2A",
            r#"<LA2A Bypass="0" Compression="0.95" InputGain="12" Makeup="0" Mix="1"/>"#,
            true,
        )),
        4096,
    );
    assert!(diff_rms(&c_lo[256..], &c_hi[256..]) > 0.03);

    // 3. TSDrive drive responsiveness
    let d_lo = render_with_effect(
        Some(verify_insert_xml(
            "TSDrive",
            r#"<TSDrive Bypass="0" Drive="0.0" InputVoltage="0.5" OutputGain="0"/>"#,
            false,
        )),
        4096,
    );
    let d_hi = render_with_effect(
        Some(verify_insert_xml(
            "TSDrive",
            r#"<TSDrive Bypass="0" Drive="1.0" InputVoltage="2.0" OutputGain="0"/>"#,
            true,
        )),
        4096,
    );
    assert!(diff_rms(&d_lo[256..], &d_hi[256..]) > 0.03);

    // 4. TapeEcho delay mix responsiveness
    let t_lo = render_with_effect(
        Some(verify_insert_xml(
            "TapeEcho",
            r#"<TapeEcho Bypass="0" Delay1="0.02" Feedback="0.7" Mix="0.0"/>"#,
            false,
        )),
        4096,
    );
    let t_hi = render_with_effect(
        Some(verify_insert_xml(
            "TapeEcho",
            r#"<TapeEcho Bypass="0" Delay1="0.02" Feedback="0.7" Mix="0.9"/>"#,
            true,
        )),
        4096,
    );
    assert!(diff_rms(&t_lo[256..], &t_hi[256..]) > 0.05);

    // 5. TalkBox hostile Freq=0 and Freq=-50 must never produce NaN/Inf
    for bad_freq in ["0", "-50"] {
        let xml = format!(
            r#"<TalkBox Bypass="0" Freq="{bad_freq}" Q="3.0" FilterMode="0" VowelMode="2"/>"#
        );
        let eff = verify_insert_xml("TalkBox", &xml, true);
        let out = render_with_effect(Some(eff), 1024);
        assert!(
            out.iter().all(|s| s[0].is_finite() && s[1].is_finite()),
            "TalkBox Freq={bad_freq} produced non-finite samples"
        );
    }

    // 6. Unmodelled attributes (e.g. Rotary2 BoxReverb) emit honest Impact::Audible diagnostics
    let rotary_xml = r#"<UVI4><Program Name="RotaryHonest" Bypass="0"><Inserts><Rotary2 Bypass="0" BoxReverb="0.5"/></Inserts></Program></UVI4>"#;
    let inst = load_uvip_xml(rotary_xml);
    assert!(
        inst.diagnostics
            .iter()
            .any(|d| { d.impact == ir::Impact::Audible && d.feature.contains("Rotary2") }),
        "Rotary2 BoxReverb=0.5 must emit an honest Impact::Audible diagnostic, got: {:?}",
        inst.diagnostics
    );
}
