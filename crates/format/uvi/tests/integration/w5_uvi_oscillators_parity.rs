//! Wave 5 UVI Workstation 4.0.9 / Falcon 12 synthesis oscillators + `<Synth>` + `<Part>`
//! real-Engine `L2` XML + audio parity proof suite.
//!
//! Loads real UVI XML patches via `kontra_format_uvi::load`, verifies zero `Impact::Broken`
//! diagnostics, forwards every translated `ir::Generator` into `kontra_engine::Plan`, and renders
//! audio through `kontra_engine::Engine::new` + `engine.process(...)` (zero `MockHost`), proving
//! non-silent finite output, audible parameter responsiveness (`diff_rms > 0.01`), and hostile
//! extreme-parameter zero-NaN stability.
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::panic)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kontra_engine::{
    Engine, Event, Group, HostNote, Level, Plan, Region, SampleTime, Timed, Zone, ir,
};
use kontra_stream::{BlobKey, Encoding, MemSource, Sample, SampleFmt, Store, StoreConfig};

const RATE: u32 = 48_000;
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir_for(tag: &str) -> PathBuf {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("kontra_w5_osc_{tag}_{}_{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn load_uvip_xml(xml: &str) -> ir::Instrument {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("kontra_w5_uvi_osc_{}_{n}.uvip", std::process::id()));
    std::fs::write(&path, xml).expect("write temp uvip");
    let res = kontra_format_uvi::load(&path);
    let _ = std::fs::remove_file(&path);
    res.unwrap_or_else(|e| panic!("failed to load UVI XML: {e}\n{xml}"))
}

fn load_uvim_xml(xml: &str) -> ir::Instrument {
    let n = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "kontra_w5_uvi_multi_{}_{n}.uvim",
        std::process::id()
    ));
    std::fs::write(&path, xml).expect("write temp uvim");
    let res = kontra_format_uvi::load(&path);
    let _ = std::fs::remove_file(&path);
    res.unwrap_or_else(|e| panic!("failed to load UVI Multi XML: {e}\n{xml}"))
}

/// Writes a deterministic stereo 16-bit PCM WAV file whose timbre evolves across time
/// (low fundamental -> bright harmonics -> noise burst) so scrub/stretch/start tests are rich.
fn write_probe_wav(path: &std::path::Path, frames: u32) {
    let channels: u16 = 2;
    let bits: u16 = 16;
    let data_bytes = frames * u32::from(channels) * u32::from(bits / 8);
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * u32::from(channels) * u32::from(bits / 8)).to_le_bytes());
    wav.extend_from_slice(&(channels * (bits / 8)).to_le_bytes());
    wav.extend_from_slice(&bits.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for i in 0..frames {
        let t = i as f32 / RATE as f32;
        let u = i as f32 / frames.max(1) as f32;
        let f_main = 180.0 + 740.0 * u;
        let l = 0.45 * (std::f32::consts::TAU * f_main * t).sin()
            + 0.25 * (std::f32::consts::TAU * (f_main * 2.5) * t).sin() * u
            + 0.15 * (std::f32::consts::TAU * 3100.0 * t).sin() * (1.0 - u);
        let r = 0.45 * (std::f32::consts::TAU * (f_main * 1.25) * t).sin()
            + 0.25 * (std::f32::consts::TAU * (f_main * 3.0) * t).sin() * (1.0 - u)
            + 0.15 * (std::f32::consts::TAU * 2200.0 * t).sin() * u;
        let il = (l.clamp(-0.98, 0.98) * 32767.0) as i16;
        let ir_s = (r.clamp(-0.98, 0.98) * 32767.0) as i16;
        wav.extend_from_slice(&il.to_le_bytes());
        wav.extend_from_slice(&ir_s.to_le_bytes());
    }
    std::fs::write(path, wav).expect("write probe wav");
}

fn load_wav_into_store(store: &mut Store, path: &std::path::Path) -> (Arc<Sample>, u64) {
    let raw = std::fs::read(path).expect("read probe wav");
    let pcm = &raw[44..];
    let frames = (pcm.len() / 4) as u64;
    let mut f32_bytes = Vec::with_capacity(frames as usize * 8);
    for &[lo, hi] in pcm.as_chunks::<2>().0 {
        let s = i16::from_le_bytes([lo, hi]) as f32 / 32768.0;
        f32_bytes.extend_from_slice(&s.to_le_bytes());
    }
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 2,
    };
    let key = BlobKey {
        file: path.to_string_lossy().into_owned().into(),
        offset: 0,
        fmt,
    };
    let sample = store
        .load(
            &key,
            Arc::new(MemSource::new(fmt, f32_bytes)),
            frames,
            std::slice::from_ref(&(0..frames)),
        )
        .expect("load wav into store");
    (sample, frames)
}

fn sentinel_sample(store: &mut Store) -> Arc<Sample> {
    let fmt = SampleFmt {
        encoding: Encoding::F32,
        channels: 1,
    };
    let bytes: Vec<u8> = [0.0f32; 4].into_iter().flat_map(f32::to_le_bytes).collect();
    let key = BlobKey {
        file: "w5_osc_sentinel".into(),
        offset: 0,
        fmt,
    };
    store
        .load(
            &key,
            Arc::new(MemSource::new(fmt, bytes)),
            4,
            std::slice::from_ref(&(0..4)),
        )
        .expect("load sentinel")
}

fn db_to_lin(db: f32) -> f32 {
    if db <= -150.0 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

fn render_instrument(inst: &ir::Instrument, key: u8, frames: usize) -> Vec<[f32; 2]> {
    render_instrument_at_rate(inst, key, frames, RATE)
}

fn render_instrument_at_rate(
    inst: &ir::Instrument,
    key: u8,
    frames: usize,
    out_rate: u32,
) -> Vec<[f32; 2]> {
    let mut store = Store::new(StoreConfig::DEFAULT).expect("store");
    let sentinel = sentinel_sample(&mut store);
    let mut loaded_samples: Vec<Option<(Arc<Sample>, u64)>> =
        Vec::with_capacity(inst.samples.len());
    for s in &inst.samples {
        if s.file.exists() {
            loaded_samples.push(Some(load_wav_into_store(&mut store, &s.file)));
        } else {
            loaded_samples.push(None);
        }
    }

    let mut zones = Vec::new();
    let mut groups = Vec::with_capacity(inst.groups.len());
    for (gi, g) in inst.groups.iter().enumerate() {
        let mut pg = Group::standard();
        pg.name = g.name.clone();
        pg.level = Level {
            gain: if g.muted { 0.0 } else { db_to_lin(g.volume_db) },
            pan: g.pan,
            tune: g.tune,
        };
        pg.keytrack = g.keytrack;
        pg.bus = g.bus;
        pg.inserts = g.inserts.clone();
        let osc_tune = g
            .generator
            .as_ref()
            .and_then(|gen_spec| pg.apply_ir_generator(gen_spec));
        let sample_idx = g.generator.as_ref().and_then(ir::Generator::sample_index);
        for z in &g.zones {
            let (sample, end, root, rate, tune) = if let Some(tune_off) = osc_tune {
                (
                    Arc::clone(&sentinel),
                    4,
                    Group::OSC_PITCH.0,
                    Group::OSC_PITCH.1,
                    z.tune + tune_off,
                )
            } else if let Some((s, fr)) = sample_idx
                .and_then(|idx| loaded_samples.get(idx))
                .and_then(|opt| opt.as_ref())
            {
                (Arc::clone(s), *fr, z.root, RATE, z.tune)
            } else {
                (Arc::clone(&sentinel), 4, z.root, RATE, z.tune)
            };
            let region = Region {
                mix: None,
                table: None,
                sample,
                start: 0,
                end,
                loops: Default::default(),
                reverse: false,
            };
            let mut pz = Zone::new(region, root, rate);
            pz.group = gi as u32;
            pz.keys = z.keys.clone();
            pz.velocities = z.velocities.clone();
            pz.tune = tune;
            pz.gain = db_to_lin(z.volume_db);
            pz.pan = z.pan;
            zones.push(pz);
        }
        groups.push(pg);
    }

    let mut plan = Plan::new(zones, 16);
    plan.groups = groups;
    for bus in inst.buses.iter().skip(1) {
        plan.buses.push(kontra_engine::Bus {
            name: bus.name.clone(),
            gain: db_to_lin(bus.volume_db),
            pan: bus.pan,
            inserts: bus.inserts.clone(),
            sends: bus.sends.clone(),
            to_main: bus.to_main,
            ..plan.buses[0].clone()
        });
    }
    plan.inserts = inst.inserts.clone();
    let mut engine = Engine::new(Arc::new(plan), store.client(), out_rate);
    let mut out = vec![[0.0f32; 2]; frames];
    let ev = Timed {
        at: SampleTime(0),
        body: Event::NoteOn {
            note: HostNote {
                port: 0,
                channel: 0,
                key,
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

fn assert_clean_and_finite(label: &str, inst: &ir::Instrument, buf: &[[f32; 2]]) {
    let broken: Vec<_> = inst
        .diagnostics
        .iter()
        .filter(|d| d.impact == ir::Impact::Broken)
        .collect();
    assert!(
        broken.is_empty(),
        "{label}: unexpected Impact::Broken diagnostics: {broken:?}"
    );
    assert!(
        buf.iter().all(|f| f[0].is_finite()
            && f[1].is_finite()
            && f[0].abs() <= 4.0
            && f[1].abs() <= 4.0),
        "{label}: non-finite or unbounded audio sample"
    );
}

fn wrap_osc_xml(osc_xml: &str) -> String {
    format!(
        r#"<UVI4><Program Name="W5Osc" Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators>{osc_xml}</Oscillators></Keygroup></Keygroups></Layer></Layers></Program></UVI4>"#
    )
}

fn verify_osc_pair(name: &str, xml_a: &str, xml_b: &str) {
    let inst_a = load_uvip_xml(&wrap_osc_xml(xml_a));
    let inst_b = load_uvip_xml(&wrap_osc_xml(xml_b));
    let out_a = render_instrument(&inst_a, 60, 8192);
    let out_b = render_instrument(&inst_b, 60, 8192);
    assert_clean_and_finite(name, &inst_a, &out_a);
    assert_clean_and_finite(name, &inst_b, &out_b);
    let ra = rms(&out_a);
    let rb = rms(&out_b);
    let d = diff_rms(&out_a, &out_b);
    assert!(ra > 1e-3, "{name}: variant A silent (rms={ra})");
    assert!(rb > 1e-3, "{name}: variant B silent (rms={rb})");
    assert!(
        d > 0.01,
        "{name}: parameter change had insufficient audible effect (diff_rms={d:.5}, ra={ra:.5}, rb={rb:.5})"
    );
}

#[test]
fn uvi_additive_hyper_saw_buchla_pd_fm_vosim_l2_audio_parity() {
    verify_osc_pair(
        "Additive",
        r#"<Additive Bypass="0" MaxHarmonics="32" EvenOdd="-0.9" Cutoff="600" FilterOrder="2" FilterType="0" Dissonance="0.05" Beating="0.1" CombDepth="0.2" CombFreq="0.5" Gain="1"/>"#,
        r#"<Additive Bypass="0" MaxHarmonics="32" EvenOdd="0.9" Cutoff="14000" FilterOrder="2" FilterType="0" Dissonance="0.45" Beating="0.6" CombDepth="0.7" CombFreq="0.25" Gain="1"/>"#,
    );
    verify_osc_pair(
        "HyperSaw",
        r#"<HyperSaw Bypass="0" NumOscs="7" Detune="0.02" DetuneCurve="0.2" Blend="0.8" PanSpread="0.1" PhaseSpread="0.2" ModDepth="0.0" ModSpeed="1.0" Gain="1"/>"#,
        r#"<HyperSaw Bypass="0" NumOscs="7" Detune="0.92" DetuneCurve="0.8" Blend="0.9" PanSpread="1.0" PhaseSpread="0.9" ModDepth="0.6" ModSpeed="4.0" Gain="1"/>"#,
    );
    verify_osc_pair(
        "BuchlaOscillator",
        r#"<BuchlaOscillator Bypass="0" Harmonic="0.05" Timbre="0.1" FreqMod="1.0" DepthMod="0.0" FilterMode="0" Gate="0.95" AutoGate="0" Resonance="0.1" Order="3" Gain="1"/>"#,
        r#"<BuchlaOscillator Bypass="0" Harmonic="0.95" Timbre="0.85" FreqMod="3.0" DepthMod="0.7" FilterMode="0" Gate="0.35" AutoGate="1" Resonance="0.6" Order="4" Gain="1"/>"#,
    );
    verify_osc_pair(
        "PdOscillator",
        r#"<PdOscillator Bypass="0" Depth="0.08" Inflexion="0.5" Shape="0" Fuzz="0.0" Random="0.0" Oversampling="2" Gain="1"/>"#,
        r#"<PdOscillator Bypass="0" Depth="0.92" Inflexion="0.15" Shape="4" Fuzz="0.75" Random="0.2" Oversampling="4" Scale="4.0" Gain="1"/>"#,
    );
    verify_osc_pair(
        "FmExplorerOscillator",
        r#"<FmExplorerOscillator Bypass="0" Morph="0.1" Depth="0.05" Balance="0.2" FeedbackB="0.0" FeedbackC="0.0" Oversampling="2" Gain="1"/>"#,
        r#"<FmExplorerOscillator Bypass="0" Morph="0.9" Depth="0.95" Balance="0.8" FeedbackB="0.7" FeedbackC="0.6" Oversampling="2" RingMod="0.35" Gain="1"/>"#,
    );
    verify_osc_pair(
        "VosimOscillator",
        r#"<VosimOscillator Bypass="0" Formant="450" FormantShift="0.0" Mode="0" NumFormants="3" ModType="0" ModDepth="0.0" ModRate="2.0" MorphTime="0.02" PulseWidth="0.8" Resonance="0.4" Gain="1"/>"#,
        r#"<VosimOscillator Bypass="0" Formant="3400" FormantShift="0.6" Mode="1" Phonem="0.75" NumFormants="5" ModType="1" ModDepth="0.5" ModRate="6.0" MorphTime="0.05" PulseWidth="0.5" Resonance="0.8" Gain="1"/>"#,
    );
}

#[test]
fn uvi_pluck_bowed_harmonic_resonators_l2_audio_parity() {
    verify_osc_pair(
        "PluckOscillator",
        r#"<PluckOscillator Bypass="0" Decay="0.18" Brightness="0.2" ExcitationBrightness="0.3" NoiseVolume="0.9" PickPosition="0.12" PickDepth="0.8" Coupling="0.0" Detune="0.0" NumStrings="1" Gain="1"/>"#,
        r#"<PluckOscillator Bypass="0" Decay="0.95" Brightness="0.95" ExcitationBrightness="0.95" NoiseVolume="0.85" PickPosition="0.45" PickDepth="0.2" Coupling="0.6" Detune="0.2" NumStrings="2" Sustained="1" Gain="1"/>"#,
    );
    verify_osc_pair(
        "BowedStringOscillatorModal",
        r#"<BowedStringOscillatorModal Bypass="0" BowForce="0.22" BowVelocity="0.35" BowPosition="0.10" BowVolume="0.2" BridgeVolume="0.9" Absorbtion="0.35" AirAbsorbtion="0.3" Decay="0.7" DynamicFriction="0.4" Gain="1"/>"#,
        r#"<BowedStringOscillatorModal Bypass="0" BowForce="0.95" BowVelocity="0.92" BowPosition="0.40" BowVolume="0.6" BridgeVolume="0.95" Absorbtion="0.05" AirAbsorbtion="0.05" Decay="0.9" DynamicFriction="0.85" Instrument="2" Gain="1"/>"#,
    );
    verify_osc_pair(
        "HarmonicResonatorsOscillator",
        r#"<HarmonicResonatorsOscillator Bypass="0" BandCoarse1="0" BandGain1="1.0" BandCoupling1="0.8" BandEnable1="1" BandCoarse2="7" BandGain2="0.8" BandCoupling2="0.7" BandEnable2="1" BandEnable3="0" BandEnable4="0" BandEnable5="0" BandEnable6="0" AttackTime="0.005" DecayTime="1.2" GainTransient="1.0" GainNoise="0.5" NoiseOnOff="1" Mix="0.95" Gain="1"/>"#,
        r#"<HarmonicResonatorsOscillator Bypass="0" BandCoarse1="19" BandGain1="1.0" BandCoupling1="0.9" BandEnable1="1" BandCoarse2="24" BandGain2="1.2" BandCoupling2="0.8" BandEnable2="1" BandCoarse3="31" BandGain3="0.9" BandEnable3="1" BandEnable4="0" BandEnable5="0" BandEnable6="0" AttackTime="0.005" DecayTime="1.5" GainTransient="1.0" GainNoise="0.5" NoiseOnOff="1" Mix="0.95" Gain="1"/>"#,
    );
}

#[test]
fn uvi_omega_supervp_scrub_texture_l2_audio_parity_with_and_without_samples() {
    // 1. Sample-less XML proof (built-in procedural fallback)
    verify_osc_pair(
        "OmegaOscillator(virtual)",
        r#"<OmegaOscillator Bypass="0" Pitch="0" SampleStart="0.0" SampleStartMillisecond="0" AdaptiveWindowMillis="16" FineTempoMultiplicator="1.0" Legato="0" Gain="1"/>"#,
        r#"<OmegaOscillator Bypass="0" Pitch="12" SampleStart="0.4" SampleStartMillisecond="15" AdaptiveWindowMillis="80" FineTempoMultiplicator="1.5" Legato="1" Gain="1"/>"#,
    );
    verify_osc_pair(
        "SuperVPScrub(virtual)",
        r#"<SuperVPScrub Bypass="0" Position="0.1" Direction="1" Pitch="0" NoiseMix="0.05" EnvelopePreservation="0.8" PreserveStereo="1" Gain="1"/>"#,
        r#"<SuperVPScrub Bypass="0" Position="0.85" Direction="-1" Pitch="7" NoiseMix="0.75" EnvelopePreservation="0.15" PreserveStereo="0" Gain="1"/>"#,
    );
    verify_osc_pair(
        "TextureOscillator(virtual)",
        r#"<TextureOscillator Bypass="0" Gain1="1.0" Gain2="0.2" Highpass="40" Bandpass="320" Bandwidth="2.0" BPOnOff="1" Legato="0" Gain="1"/>"#,
        r#"<TextureOscillator Bypass="0" Gain1="0.2" Gain2="1.0" Highpass="600" Bandpass="4800" Bandwidth="1.5" BPOnOff="1" Legato="1" Gain="1"/>"#,
    );

    // 2. Real WAV-backed sample proof on disk for OmegaOscillator, SuperVPScrub, TextureOscillator
    let dir = temp_dir_for("samples");
    let wav_path = dir.join("probe.wav");
    write_probe_wav(&wav_path, RATE);

    let load_with_wav = |name: &str, osc_xml: &str| {
        let uvip = dir.join(format!("{name}.uvip"));
        std::fs::write(&uvip, wrap_osc_xml(osc_xml)).expect("write uvip");
        kontra_format_uvi::load(&uvip).expect("load sample-backed uvip")
    };

    for (label, a_xml, b_xml) in [
        (
            "OmegaOscillator(wav)",
            r#"<OmegaOscillator Bypass="0" SamplePath="probe.wav" Pitch="0" SampleStart="0.0" AdaptiveWindowMillis="24" FineTempoMultiplicator="1.0" Gain="1"/>"#,
            r#"<OmegaOscillator Bypass="0" SamplePath="probe.wav" Pitch="9" SampleStart="0.5" AdaptiveWindowMillis="72" FineTempoMultiplicator="1.8" Gain="1"/>"#,
        ),
        (
            "SuperVPScrub(wav)",
            r#"<SuperVPScrub Bypass="0" SamplePath="probe.wav" Position="0.1" Direction="1" Pitch="0" NoiseMix="0.0" EnvelopePreservation="0.8" PreserveStereo="1" Gain="1"/>"#,
            r#"<SuperVPScrub Bypass="0" SamplePath="probe.wav" Position="0.8" Direction="-1" Pitch="5" NoiseMix="0.6" EnvelopePreservation="0.2" PreserveStereo="1" Gain="1"/>"#,
        ),
        (
            "TextureOscillator(wav)",
            r#"<TextureOscillator Bypass="0" SamplePath="probe.wav" Gain1="1.0" Gain2="0.4" Highpass="30" Bandpass="350" Bandwidth="2.0" BPOnOff="1" Gain="1"/>"#,
            r#"<TextureOscillator Bypass="0" SamplePath="probe.wav" Gain1="0.4" Gain2="1.0" Highpass="500" Bandpass="3600" Bandwidth="1.5" BPOnOff="1" Gain="1"/>"#,
        ),
    ] {
        let inst_a = load_with_wav(&format!("{label}_a"), a_xml);
        let inst_b = load_with_wav(&format!("{label}_b"), b_xml);
        assert!(
            !inst_a.samples.is_empty(),
            "{label}: expected WAV sample loaded"
        );
        let out_a = render_instrument(&inst_a, 60, 8192);
        let out_b = render_instrument(&inst_b, 60, 8192);
        assert_clean_and_finite(label, &inst_a, &out_a);
        assert_clean_and_finite(label, &inst_b, &out_b);
        assert!(rms(&out_a) > 1e-3, "{label}: sample A silent");
        assert!(rms(&out_b) > 1e-3, "{label}: sample B silent");
        let d = diff_rms(&out_a, &out_b);
        assert!(d > 0.01, "{label}: sample param diff too small ({d:.5})");
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn analog_stack_waveforms_share_the_layer_fader_and_play_settings() {
    let load = |gain: f32| {
        load_uvip_xml(&format!(
            r#"<UVI4><Program><Layers>
              <Layer Gain="{gain}" CustomPolyphony="2" PlayMode="1" PortamentoTime="0.125" VelocityCurve="1">
                <Keygroups><Keygroup><Oscillators>
                  <MinBlepGeneratorStack Waveform1="0" Gain1="1" Waveform2="3" Gain2="1" Octave2="1"/>
                </Oscillators></Keygroup></Keygroups>
              </Layer>
            </Layers></Program></UVI4>"#
        ))
    };
    let loud = load(1.0);
    let quiet = load(0.25);
    let full = render_instrument(&loud, 60, 4096);
    let reduced = render_instrument(&quiet, 60, 4096);
    assert!(rms(&full) > 1e-3);
    let ratio = rms(&reduced) / rms(&full);
    assert!((ratio - 0.25).abs() < 1e-4, "layer gain ratio {ratio}");

    let [first, second] = loud.groups.as_slice() else {
        panic!("the two waveforms must produce separate groups");
    };
    assert_ne!(first.bus, 0);
    assert_eq!(second.bus, first.bus);
    assert!(first.voice_group.is_some() && first.glide.is_some());
    assert_eq!(second.voice_group, first.voice_group);
    assert_eq!(second.glide, first.glide);
    assert_eq!(first.shapers[0].source, ir::Source::Velocity);
    assert_eq!(second.shapers, first.shapers);
    assert!(!first.mods.is_empty());
    assert_eq!(second.mods, first.mods);
}

#[test]
fn uvi_synth_and_part_containers_l2_audio_parity() {
    // <Synth> Gain, Pan, PanLaw, Bypass, BypassInsertFX
    let synth_loud = load_uvip_xml(
        r#"<UVI4><Program Name="S1" Gain="1"><Inserts><Drive Bypass="0" Drive="0.9" Mix="1.0"/></Inserts><Synth Gain="1.0" Pan="0.0" PanLaw="0" Bypass="0" BypassInsertFX="0"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators><HyperSaw Bypass="0" NumOscs="5" Detune="0.3" Gain="1"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Synth></Program></UVI4>"#,
    );
    let synth_quiet_bypass_fx = load_uvip_xml(
        r#"<UVI4><Program Name="S2" Gain="1"><Inserts><Drive Bypass="0" Drive="0.9" Mix="1.0"/></Inserts><Synth Gain="0.3" Pan="0.6" PanLaw="1" Bypass="0" BypassInsertFX="1"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators><HyperSaw Bypass="0" NumOscs="5" Detune="0.3" Gain="1"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Synth></Program></UVI4>"#,
    );
    let synth_bypassed = load_uvip_xml(
        r#"<UVI4><Program Name="S3" Gain="1"><Synth Gain="1.0" Pan="0.0" PanLaw="0" Bypass="1" BypassInsertFX="0"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators><HyperSaw Bypass="0" NumOscs="5" Detune="0.3" Gain="1"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Synth></Program></UVI4>"#,
    );
    assert!(
        !synth_loud.inserts.is_empty(),
        "expected program insert present"
    );
    assert!(
        synth_quiet_bypass_fx.inserts.is_empty(),
        "Synth BypassInsertFX=1 must bypass program inserts"
    );
    let out_loud = render_instrument(&synth_loud, 60, 4096);
    let out_quiet = render_instrument(&synth_quiet_bypass_fx, 60, 4096);
    let out_byp = render_instrument(&synth_bypassed, 60, 4096);
    assert_clean_and_finite("Synth loud", &synth_loud, &out_loud);
    assert_clean_and_finite("Synth quiet", &synth_quiet_bypass_fx, &out_quiet);
    assert_clean_and_finite("Synth bypassed", &synth_bypassed, &out_byp);
    assert!(rms(&out_loud) > rms(&out_quiet) * 1.5);
    assert!(diff_rms(&out_loud, &out_quiet) > 0.05);
    assert!(rms(&out_byp) < 1e-4, "Synth Bypass=1 should be silent");

    // <Part> inside <Multi><Parts>
    let multi = load_uvim_xml(
        r#"<UVI4><Multi Name="SplitMulti"><Parts>
          <Part Name="LowPart" LowKey="0" HighKey="59" Gain="1.0" Pan="-0.7" TransposeSemiTones="0" Mute="0" Bypass="0">
            <Program Name="LowP" Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators><PdOscillator Bypass="0" Depth="0.8" Inflexion="0.3" Gain="1"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>
          </Part>
          <Part Name="HighPart" LowKey="60" HighKey="127" Gain="0.45" Pan="0.7" TransposeSemiTones="7" Mute="0" Bypass="0">
            <Program Name="HighP" Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators><VosimOscillator Bypass="0" Formant="1400" Gain="1"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>
          </Part>
          <Part Name="MutedPart" LowKey="0" HighKey="127" Gain="1.0" Mute="1">
            <Program Name="MuteP" Gain="1"><Layers><Layer Gain="1" Pan="0"><Keygroups><Keygroup LowKey="0" HighKey="127"><Oscillators><Additive Bypass="0" Gain="1"/></Oscillators></Keygroup></Keygroups></Layer></Layers></Program>
          </Part>
        </Parts></Multi></UVI4>"#,
    );
    let out_lo = render_instrument(&multi, 48, 4096);
    let out_hi = render_instrument(&multi, 72, 4096);
    assert_clean_and_finite("Part low", &multi, &out_lo);
    assert_clean_and_finite("Part high", &multi, &out_hi);
    assert!(rms(&out_lo) > 1e-3, "LowPart silent");
    assert!(rms(&out_hi) > 1e-3, "HighPart silent");
    assert!(
        diff_rms(&out_lo, &out_hi) > 0.05,
        "Part split must differ audibly"
    );
}

#[test]
fn uvi_oscillators_hostile_extreme_params_zero_nan_and_honest_unmodelled_diagnostics() {
    let hostile_tags = [
        r#"<Additive Bypass="0" MaxHarmonics="999" EvenOdd="-99" Slope="-50" Dissonance="99" Beating="99" CombFreq="0" CombDepth="99" Cutoff="0" Q="99" FilterType="9" FilterOrder="99" HarmShift="-99" FreqShift="99999" Stretch="99" Detune="99" Gain="1"/>"#,
        r#"<HyperSaw Bypass="0" NumOscs="99" Detune="99" DetuneCurve="-5" DetuneKeyTrack="99" Blend="-9" PanSpread="99" PhaseSpread="99" ModDepth="99" ModSpeed="9999" OscMode="9" StackMode="9" Gain="1"/>"#,
        r#"<BuchlaOscillator Bypass="0" Harmonic="99" Timbre="99" Symmetry="99" Rounding="99" Order="99" FreqMod="999" DepthMod="99" Ratio="0" FilterMode="0" Gate="0" AutoGate="1" Resonance="99" Gain="1"/>"#,
        r#"<PdOscillator Bypass="0" Depth="99" Inflexion="0" Shape="9" Symmetry="0" Swing="99" Scale="99" Fuzz="99" Random="99" Oversampling="99" Gain="1"/>"#,
        r#"<FmExplorerOscillator Bypass="0" Morph="99" Depth="99" Balance="99" FeedbackB="99" FeedbackC="99" ShiftB="99" ShiftC="-99" WarpB="99" WarpC="99" RingMod="99" Transient="99" Oversampling="99" Gain="1"/>"#,
        r#"<VosimOscillator Bypass="0" Formant="99999" FormantShift="99" NumFormants="99" PulseWidth="0" Resonance="99" Mode="9" Phonem="99" ModDepth="99" ModRate="9999" MorphTime="0" Gain="1"/>"#,
        r#"<PluckOscillator Bypass="0" Decay="99" Brightness="99" ExcitationBrightness="-9" ExcitationCutoff="0" NoiseVolume="99" PickPosition="0" PickDepth="99" Coupling="99" Detune="99" NumStrings="99" Inharmonicity="99" HFBridgeLoss="99" Sustained="1" Gain="1"/>"#,
        r#"<BowedStringOscillatorModal Bypass="0" BowForce="99" BowVelocity="99" BowPosition="0" BowVolume="99" BridgeVolume="99" Absorbtion="99" AirAbsorbtion="99" Decay="99" DynamicFriction="99" Hysteresis="99" Inharmonicity="99" TensionMult="99" StrokeFreq="999" Gain="1"/>"#,
        r#"<HarmonicResonatorsOscillator Bypass="0" BandCoarse1="99" BandGain1="99" BandCoupling1="99" BandEnable1="1" AttackTime="0" DecayTime="0" DecayScaling="99" GainNoise="99" GainTransient="99" NoiseCutoff="0" Tone="99" Tilt="99" Mix="99" Width="99" Gain="1"/>"#,
        r#"<OmegaOscillator Bypass="0" Pitch="99" SampleStart="99" SampleStartMillisecond="999999" AdaptiveWindowMillis="0" TempoMultiplicator="0" FineTempoMultiplicator="99" TransientSensitivity="99" Gain="1"/>"#,
        r#"<SuperVPScrub Bypass="0" Position="99" Direction="-99" Speed="99" Pitch="-99" NoiseMix="99" SinMix="99" TransientMix="99" EnvelopePreservation="99" WindowSize="0" WindowOverlap="99" Gain="1"/>"#,
        r#"<TextureOscillator Bypass="0" Gain1="99" Gain2="99" Pan1="99" Pan2="-99" Pitch1="99" Pitch2="-99" Highpass="99999" Lowpass="0" Bandpass="99999" Bandwidth="0" BPOnOff="1" PeakOnOff="1" PeakFreq="0" PeakGain="99" PeakQ="0" Mix="99" Width="99" Gain="1"/>"#,
    ];
    for (idx, tag_xml) in hostile_tags.iter().enumerate() {
        let inst = load_uvip_xml(&wrap_osc_xml(tag_xml));
        let out = render_instrument(&inst, 60, 2048);
        assert_clean_and_finite(&format!("hostile[{idx}]"), &inst, &out);
    }

    // Honest diagnostic check: unmodelled ABI attribute `DynamicRange` on `PluckOscillator` must emit Impact::Audible
    let unmodelled = load_uvip_xml(&wrap_osc_xml(
        r#"<PluckOscillator Bypass="0" Decay="0.7" DynamicRange="0.5" Gain="1"/>"#,
    ));
    assert!(
        unmodelled.diagnostics.iter().any(|d| {
            d.impact == ir::Impact::Audible
                && (d.feature.contains("DynamicRange") || d.detail.contains("DynamicRange"))
        }),
        "expected honest Impact::Audible for unmodelled PluckOscillator.DynamicRange: {:?}",
        unmodelled.diagnostics
    );
}

#[test]
fn w5_jester1_regressions_all_seven_fixes_hold() {
    // 1. DualTexture SVF stability when Bandpass/PeakFreq exceeds Nyquist at 22_050 Hz
    let dt_inst = load_uvip_xml(&wrap_osc_xml(
        r#"<TextureOscillator Bypass="0" Gain1="1.0" Gain2="0.8" Bandpass="14000" Bandwidth="1.5" BPOnOff="1" PeakOnOff="1" PeakFreq="15000" PeakGain="6" Gain="1"/>"#,
    ));
    let all_frames = render_instrument_at_rate(&dt_inst, 60, 2048, 22_050);
    assert!(
        all_frames
            .iter()
            .all(|f| f[0].is_finite() && f[1].is_finite())
    );
    let tail_rms = rms(&all_frames[1024..]);
    assert!(
        tail_rms > 1e-3,
        "DualTexture SVF blew up / silenced at sr=22050: tail_rms={tail_rms}"
    );

    // 2. PluckOscillator A4 pitch accuracy (default + dark brightness=0.05) within +/-5 cents
    for (label, bright) in [("default", "0.7"), ("dark", "0.05")] {
        let pluck_xml = format!(
            r#"<PluckOscillator Bypass="0" Decay="0.95" Brightness="{bright}" ExcitationBrightness="0.75" ExcitationCutoff="8000" NoiseVolume="0.85" PickPosition="0.25" PickDepth="0.65" NumStrings="1" Coupling="0.0" Inharmonicity="0.0" HarmonicDamp="0.15" HFBridgeLoss="0.15" Gain="1"/>"#
        );
        let inst = load_uvip_xml(&wrap_osc_xml(&pluck_xml));
        let out = render_instrument(&inst, 69, 16_384); // A4 = 440 Hz
        let raw: Vec<f64> = out[1024..13_312]
            .iter()
            .map(|f| 0.5 * (f64::from(f[0]) + f64::from(f[1])))
            .collect();
        let mean = raw.iter().sum::<f64>() / raw.len() as f64;
        let n_f = raw.len() as f64;
        let windowed: Vec<f64> = raw
            .iter()
            .enumerate()
            .map(|(i, &x)| {
                let w = 0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / n_f).cos();
                (x - mean) * w
            })
            .collect();
        // Fine Hann-windowed DFT peak search around A4 (420..460 Hz at 0.25 Hz step)
        let mut best_hz = 440.0f64;
        let mut best_mag = -1.0f64;
        for step in 0..=160 {
            let f = 420.0 + step as f64 * 0.25;
            let w = std::f64::consts::TAU * f / f64::from(RATE);
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for (i, &s) in windowed.iter().enumerate() {
                let (sn, cs) = (w * i as f64).sin_cos();
                re += s * cs;
                im += s * sn;
            }
            let mag = re * re + im * im;
            if mag > best_mag {
                best_mag = mag;
                best_hz = f;
            }
        }
        let cents = 1200.0 * (best_hz / 440.0).log2();
        assert!(
            cents.abs() < 5.0,
            "PluckOscillator ({label}) A4 pitch drifted: {best_hz:.2} Hz ({cents:+.1} cents)"
        );
    }

    // 3. ir::validate catches non-finite params on new Generator variants
    let mut bad = load_uvip_xml(&wrap_osc_xml(
        r#"<Additive Bypass="0" MaxHarmonics="16" Gain="1"/>"#,
    ));
    if let Some(ir::Generator::Additive { even_odd, .. }) = bad.groups[0].generator.as_mut() {
        *even_odd = f32::NAN;
    }
    let val_diags = ir::validate(&bad);
    assert!(
        val_diags
            .iter()
            .any(|d| d.feature == "ir.generator.non_finite_param"),
        "expected ir.generator.non_finite_param diagnostic, got {val_diags:?}"
    );

    // 4. OmegaOscillator & SuperVPScrub do not double-pitch (Pitch goes to zone.tune only)
    let om = load_uvip_xml(&wrap_osc_xml(
        r#"<OmegaOscillator Bypass="0" Pitch="12" Gain="1"/>"#,
    ));
    assert_eq!(om.groups[0].zones[0].tune, 12.0);
    if let Some(ir::Generator::AdaptiveStretch {
        pitch_semitones, ..
    }) = om.groups[0].generator
    {
        assert_eq!(
            pitch_semitones, 0.0,
            "OmegaOscillator must not double-apply Pitch"
        );
    } else {
        panic!("expected AdaptiveStretch generator");
    }

    // 5. <Part> unmodelled attributes emit Impact::Audible diagnostics (no silent bypass)
    let uvim = r#"<UVI4><Multi Name="DiagMulti"><Synth Gain="1"><Parts>
        <Part Name="P1" ExclusiveGroup="2" MidiInput="3" Streaming="1">
            <Program Name="Prog1"><Layers><Layer><Keygroups><Keygroup>
                <Oscillators><HyperSaw Bypass="0" Gain="1"/></Oscillators>
            </Keygroup></Keygroups></Layer></Layers></Program>
        </Part>
    </Parts></Synth></Multi></UVI4>"#;
    let m_inst = load_uvim_xml(uvim);
    for attr in ["ExclusiveGroup", "MidiInput", "Streaming"] {
        assert!(
            m_inst.diagnostics.iter().any(|d| {
                d.impact == ir::Impact::Audible && d.feature.contains(&format!("Part.{attr}"))
            }),
            "expected Impact::Audible for Part.{attr}, got {:?}",
            m_inst.diagnostics
        );
    }

    // 6. multi::merge_parts rebases Generator sample indices across parts
    let dir = temp_dir_for("multi_rebase");
    write_probe_wav(&dir.join("a.wav"), 1024);
    write_probe_wav(&dir.join("b.wav"), 1024);
    let multi_path = dir.join("two_parts.uvim");
    let multi_xml = r#"<UVI4><Multi Name="RebaseMulti"><Synth Gain="1"><Parts>
        <Part Name="P1"><Program Name="Prog1"><Layers><Layer><Keygroups><Keygroup>
            <Oscillators><OmegaOscillator Bypass="0" SamplePath="a.wav" Gain="1"/></Oscillators>
        </Keygroup></Keygroups></Layer></Layers></Program></Part>
        <Part Name="P2"><Program Name="Prog2"><Layers><Layer><Keygroups><Keygroup>
            <Oscillators><OmegaOscillator Bypass="0" SamplePath="b.wav" Gain="1"/></Oscillators>
        </Keygroup></Keygroups></Layer></Layers></Program></Part>
    </Parts></Synth></Multi></UVI4>"#;
    std::fs::write(&multi_path, multi_xml).expect("write multi");
    let rebased = kontra_format_uvi::load(&multi_path).expect("load multi");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(rebased.groups.len(), 2);
    assert_eq!(
        rebased.groups[0]
            .generator
            .as_ref()
            .and_then(ir::Generator::sample_index),
        Some(0)
    );
    assert_eq!(
        rebased.groups[1]
            .generator
            .as_ref()
            .and_then(ir::Generator::sample_index),
        Some(1)
    );

    // 7. Multi-oscillator Keygroup does NOT clobber first oscillator when second is WAV-backed
    let dir2 = temp_dir_for("multi_osc_kg");
    write_probe_wav(&dir2.join("layer.wav"), 1024);
    let kg_path = dir2.join("layered.uvip");
    let kg_xml = r#"<UVI4><Program Name="Layered"><Layers><Layer><Keygroups><Keygroup>
        <Oscillators>
            <HyperSaw Bypass="0" Gain="1"/>
            <OmegaOscillator Bypass="0" SamplePath="layer.wav" Gain="1"/>
        </Oscillators>
    </Keygroup></Keygroups></Layer></Layers></Program></UVI4>"#;
    std::fs::write(&kg_path, kg_xml).expect("write layered uvip");
    let layered = kontra_format_uvi::load(&kg_path).expect("load layered uvip");
    let _ = std::fs::remove_dir_all(&dir2);
    assert_eq!(
        layered.groups.len(),
        2,
        "second WAV-backed oscillator must split into extra group instead of clobbering HyperSaw"
    );
    assert!(matches!(
        layered.groups[0].generator,
        Some(ir::Generator::UnisonSaw { .. })
    ));
    assert!(matches!(
        layered.groups[1].generator,
        Some(ir::Generator::AdaptiveStretch {
            sample: Some(0),
            ..
        })
    ));
}
