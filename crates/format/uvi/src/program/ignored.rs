//! Node-scoped `(tag, attr)` consumption audit for UVI program XML.
//!
//! Explicit per-tag consumption tables derived from [`super::models::ALL`]
//! and the translator's per-element schemas.

use std::{collections::HashMap, sync::LazyLock};

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

use super::models;

/// Names that only describe the editor: window layout, colours, notes.
const COSMETIC: &str = "Name DisplayName Comment Color Colour Icon Image X Y Width Height Expanded Selected Collapsed Visible PanelHeight AllowStreaming ProgramPath";

/// Elements whose attributes are script state or editor-only metadata.
const SCRIPT_STATE: &[&str] = &["ScriptProcessor", "ScriptData", "Properties"];

/// XML container tags that only hold child elements.
const CONTAINERS: &str = "UVI4 Layers Keygroups Inserts Auxs Chains Oscillators ControlSignalSources Modulations Modulators EventProcessors Scripts BusRouters Connections Mappers Zones";

/// Non-container leaf elements consumed directly by their parent translator.
const KNOWN_LEAF_ELEMENTS: &[&str] = &["UserTable"];

/// Tags whose unconsumed attributes are reported as audible unmodelled gaps.
const AUDIBLE_TAGS: &str = "Additive HyperSaw BuchlaOscillator PdOscillator FmExplorerOscillator VosimOscillator PluckOscillator BowedStringOscillatorModal HarmonicResonatorsOscillator OmegaOscillator SuperVPScrub TextureOscillator Synth Part";

/// Line-delimited `Tag: Attr1 Attr2 ...` table of exact or indexed-prefix
/// attributes consumed by each UVI non-module XML element tag (in addition to
/// `models::ALL`, whose `attrs` + `"Bypass"` are registered automatically).
const TAG_ATTRS: &str = "\
Engine: Bypass GlobalTune
ParametricEQ: Bypass Enable Freq Gain Q
ThreeBandComp: Mix0 Mix1 Mix2 Solo0 Solo1 Solo2
CompExp: GateRatio GateThreshold
Redux: FilterMode FilterRes
DualDelayX: Crusher PeakGain Reflection TapeDrive
Rotary2: BoxReverb Drive ReverbGain
DelayBBD: BBDSize CompandRatio
Rotary: BoxReverb Drive
HarmonicResonators: BandEnable5 BandEnable6 KeyTracking
Program: Bypass Gain Pan Polyphony Streaming TransposeOctaves TransposeSemiTones
Layer: Bypass BypassInsertFX CustomPolyphony Gain GlideMode GlideTime LowKey HighKey LowVelocity HighVelocity Mute NotePolyphony NumVoices NumVoicesPerNote Pan PlayMode Polyphony PortamentoCurve PortamentoMode PortamentoTime Solo VelocityCurve
Keygroup: Bypass CoarseTune ExclusiveGroup FadeCurve FadeIn FadeOut FineTune Gain HighKey HighKeyFade HighVelocity HighVelocityFade LowKey LowKeyFade LowVelocity LowVelocityFade Mute Pan ReleaseTrigger TriggerMode TriggerRule TriggerSync
SamplePlayer: BaseNote Bypass CoarseTune FineTune Gain InterpolationMode LoopCrossfade LoopEnd LoopMode LoopStart NoteTracking Pan Pitch Reverse SampleEnd SamplePath SampleStart SampleStartMillisecond UseLoop
PlaybackOptions: CrossFade End LinkLoopStart LoopEnd LoopMode LoopStart PlayDirection PlayRelease Start Stop
Loop: End Start Type
CrossFade: Length
SampleMappingOscillator: BaseNote Bypass CoarseTune FineTune Gain NoteTracking Pitch SamplePath
TimeAndPitchOscillator: BaseNote Bypass CoarseTune FineTune Gain NoteTracking Pitch SamplePath SampleStart SampleStartMillisecond Speed
PhaseVocoderOscillator: BaseNote Bypass CoarseTune FineTune Gain NoteTracking Pitch SamplePath SampleStart Speed
LoopLabOscillator: BaseNote Bypass CoarseTune FineTune Gain NoteTracking Pitch SamplePath SampleStartMillisecond TempoMultiplicator
GranularOscillator: BaseNote Bypass CoarseTune Density FineTune Gain GrainSize NoteTracking Pitch Position SamplePath Speed
MultiGrainOscillator: BaseNote Bypass CoarseTune Density Detune FineTune Gain GrainSize NoteTracking Pitch Position SamplePath Speed
NewGranularOscillator: BaseNote Bypass CoarseTune Density Detune FineTune Gain GrainSize NoteTracking PanSpread Pitch Position SamplePath Speed
MinBlepGenerator: BaseNote Bypass CoarseTune FineTune Gain MultiOscSpread NoteTracking NumOscillators PhaseSpread Pitch Pwm StartPhase Stereo StereoSpread Waveform
MinBlepGeneratorStack: BaseNote Bypass CoarseTune FineTune Gain NoteTracking Octave Pan Pitch Pwm StartPhase Waveform
NoiseOscillator: BaseNote Bypass CoarseTune FineTune Gain NoiseType NoteTracking Pitch Stereo Value
WaveTableOscillator: BaseNote Bypass CoarseTune EnableFM FMDepth FMRatio FineTune Gain NoteTracking NumOscs PhaseSpread Pitch SamplePath Spread StartPhase Stereo StereoSpread WaveIndex
FmOscillator: BaseNote Bypass CoarseTune Feedback FineTune FixedFreqB FreqB Gain LevelB LevelC LevelD NoteTracking PhaseA Pitch RatioA RatioB
Organ: BaseNote Bypass CoarseTune DrawbarGain DrawbarPan FineTune Gain NoteTracking Pitch
DrumOscillator: BaseNote Bypass CoarseTune FineTune Gain Mix NoteTracking OscDecay Pitch PitchModAmount Volume Waveform
BassDrumOscillator: BaseNote Bypass CoarseTune Decay FineTune Gain Legato Mode NoteTracking Pitch Tone
Additive: BaseNote Beating Bypass CoarseTune CombDepth CombFreq Cutoff Detune Dissonance EvenOdd FilterOrder FilterType FineTune FreqShift Gain HarmShift MaxHarmonics NoteTracking NumVoices PhaseSpread Pitch Q SafeBass Slope StartPhase Stretch
HyperSaw: BaseNote Blend Bypass CoarseTune Detune DetuneCurve DetuneKeyTrack FineTune Gain ModDepth ModSpeed NoteTracking NumOscs OscMode PanSpread PhaseSpread Pitch StackMode
BuchlaOscillator: AutoGate BaseNote Bypass CoarseTune DepthMod FilterMode FineTune FreqMod Gain Gate Harmonic NoteTracking Order PhaseMod Pitch Ratio Resonance Rounding SineType Symmetry Timbre TypeMod WavMod
PdOscillator: BaseNote Bypass CoarseTune Depth FineTune Fuzz Gain Inflexion NoteTracking Oversampling Pitch Random Scale Shape Swing Symmetry
FmExplorerOscillator: Balance BaseNote Bypass CoarseTune Depth FeedbackB FeedbackC FineTune Gain Morph NoteTracking Oversampling Pitch RingMod Shape ShiftB ShiftC Transient WarpB WarpC
VosimOscillator: BaseNote Bypass CoarseTune FineTune Formant FormantShift Gain ModDepth ModRate ModType Mode MorphTime NoteTracking NumFormants Phonem Pitch PulseWidth Resonance
PluckOscillator: BaseNote Brightness Bypass CoarseTune Coupling Decay Detune ExcitationBrightness ExcitationCutoff FineTune Gain HFBridgeLoss HarmonicDamp Inharmonicity NoiseVolume NoteTracking NumStrings PickDepth PickPosition Pitch Stereo StringCoarseTune Sustained
BowedStringOscillatorModal: Absorbtion AirAbsorbtion BaseNote BowForce BowPosition BowVelocity BowVolume BridgeVolume Bypass CoarseTune Decay DynamicFriction FineTune Gain Hysteresis Inharmonicity Instrument NoteTracking Pitch StrokeFreq TensionMult
HarmonicResonatorsOscillator: AttackTime BandCoarse BandCoupling BandEnable BandFine BandGain BaseNote Bypass CoarseTune Decay DecayScaling DecayTime FineTune Gain GainNoise GainTexture GainTransient Mix NoiseCutoff NoiseOnOff NoteTracking Pitch Tilt Tone Width
OmegaOscillator: AdaptiveWindowMillis BaseNote Bypass CoarseTune FineTempoMultiplicator FineTune Gain NoteTracking Pitch SamplePath SampleStart SampleStartMillisecond TempoMultiplicator TransientSensitivity
SuperVPScrub: BaseNote Bypass CoarseTune Direction EnvelopePreservation FineTune Gain NoiseMix NoteTracking Pitch Position PreserveStereo SamplePath SinMix Speed TransientMix WindowOverlap WindowSize
TextureOscillator: BPOnOff Bandpass Bandwidth BaseNote Bypass CoarseTune FineTune Gain Gain1 Gain2 Highpass Lowpass Mix NoteTracking Pan1 Pan2 PeakFreq PeakGain PeakOnOff PeakQ Pitch Pitch1 Pitch2 RandomStartDepth SamplePath SampleStart Width
Synth: Bypass BypassInsertFX Gain Pan PanLaw
Part: Bypass BypassInsertFX CoarseTune FineTune Gain HighKey HighKeyFade HighVelocity HighVelocityFade LowKey LowKeyFade LowVelocity LowVelocityFade MidiChannel MidiMute Mute Pan PanLaw RestrictKeyRange RestrictVelocityRange Solo TransposeOctaves TransposeSemiTones
AuxEffect: Bypass Gain Mute Pan PreInsert Solo
BusRouter: Bypass Destination Gain PreFader
EffectRack: Bypass
FeedbackMachine: Bypass DelayTime Feedback Mix
Gain: Bypass Volume
DigitalEq: Bandwidth Bypass Channels Enabled Freq Gain GainScale KeyTracking OverallGain Q Slope StereoMode Transpose Type
SampledReverb: Bypass DampingHigh DampingLow Dry NormalizePower PreDelay SamplePath Time UseWindowAtOriginalSize Wet Width
Convolver: Bypass Dry NormalizePower SamplePath Wet
GainMatrix: Bypass Gain
DAHDSR: AttackCurve AttackTime Bypass DecayCurve DecayTime DelayTime HoldTime OneShot ReleaseCurve ReleaseTime Retrigger SustainLevel VelocityAmount VelocitySens
AHD: AttackCurve AttackTime Bypass DecayCurve DecayTime HoldTime OneShot Retrigger VelocityAmount VelocitySens
AttackDecayEnv: Attack Bypass DecayTime
AnalogADSR: AttackDecayMode AttackTime Bypass DecayTime DynamicRange KeyToAttack KeyToDecay ManualTrigger Punch ReleaseTime SustainLevel TriggerMode VelToAttack VelToDecay
LFO: Bipolar Bypass DelayTime Depth Freq ManualTrigger Phase Retrigger RiseTime Smooth SyncToHost WaveFormType
MultiLFO: Bipolar Bypass Depth Freq Invert ManualTrigger NoiseDepth NormalizeOutput Phase PulseWidth Retrigger RiseTime SawDepth SineDepth Smooth SquareDepth SyncToHost TriangleDepth
ParametricLFO: Bipolar Bypass Depth Freq Phase Retrigger RiseTime Shape Smooth SyncToHost
StepEnvelope: Bipolar Bypass Depth Freq InterpolationMode Level Levels ManualTrigger NumSteps Retrigger Smooth SyncToHost
Drunk: Bipolar Bypass Rate Step
StdRandom: Bipolar Bypass Depth Rate
InterpolationRandom: Bipolar Bypass Depth Rate
DataEnvelope: Bypass Depth LoopEnd LoopMode LoopStart Speed SustainIndex SustainPoint
MultiEnvelope: Bipolar Bypass LoopEnd LoopMode LoopStart Speed SustainIndex SustainPoint
VoiceModulator: Bypass Legato NumSteps
ConstantModulation: Bipolar Bypass Style Value
ScriptEventModulation: Bipolar Bypass EventId Name
SignalConnection: Bypass ConnectionMode Destination Inverted Mapper Ratio Source
ControlSignalMapper: Discrete Integer Max Min Name
Arpeggiator: Bypass GrooveAmount Hold Mode NumSteps Octave OctaveMode Path Resolution Step StepLength TriggerMode
MidiPlayer: AutoPlay BaseNote Bypass ChannelBypass File Loop Path Transpose
MidiOut: Bypass MidiChannel
MicroTuner: Bypass File Path ScalePath
Placement: HighKey HighVelocity LowKey LowVelocity
Point: Curve IsSustain Level Sustain Time X Y
Breakpoint: Curve IsSustain Level Sustain Time X Y
Zone: HighKey HighVelocity LowKey LowVelocity SamplePath";

fn has_word(list: &str, needle: &str) -> bool {
    list.split(' ').any(|w| w == needle)
}

fn tag_attrs(tag: &str) -> Option<&'static str> {
    static BY_TAG: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
        TAG_ATTRS
            .lines()
            .filter_map(|line| line.split_once(": "))
            .collect()
    });
    BY_TAG.get(tag).copied()
}

fn is_known_tag(tag: &str) -> bool {
    has_word(CONTAINERS, tag)
        || SCRIPT_STATE.contains(&tag)
        || KNOWN_LEAF_ELEMENTS.contains(&tag)
        || models::by_tag(tag).is_some()
        || tag_attrs(tag).is_some()
}

/// Whether `attr` is consumed specifically on `tag` (exact match or indexed
/// prefix match such as `Gain_1_1` -> `Gain`, `Enabled1` -> `Enabled`,
/// `DrawbarGain0` -> `DrawbarGain`, `Step0State` -> `Step`).
fn attr_consumed_on(tag: &str, attr: &str) -> bool {
    let stem = attr.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
    let first_seg = attr.split('_').next().unwrap_or(attr);
    if let Some(m) = models::by_tag(tag)
        && (attr == "Bypass" || m.attrs.iter().any(|a| a.name == attr))
    {
        return true;
    }
    if let Some(allowed) = tag_attrs(tag) {
        for a in allowed.split(' ') {
            if a == attr || a == stem || a == first_seg {
                return true;
            }
            if attr.starts_with(a) && attr.as_bytes().get(a.len()).is_some_and(u8::is_ascii_digit) {
                return true;
            }
        }
    }
    false
}

/// Reports unconsumed attributes on a single XML element (used for `<Synth>`
/// and `<Part>` wrappers outside `<Program>` subtrees).
pub(crate) fn report_element(node: Node, notes: &mut Notes) {
    let tag = node.tag_name().name();
    for a in node.attributes() {
        let (name, value) = (a.name(), a.value().trim());
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
        let quiet = has_word(COSMETIC, stem)
            || SCRIPT_STATE.contains(&tag)
            || name.ends_with("Version")
            || matches!(value, "" | "0")
            || attr_consumed_on(tag, name);
        if !quiet {
            if has_word(AUDIBLE_TAGS, tag) {
                notes.add(
                    ir::Impact::Audible,
                    &format!("unmodelled {tag}.{name}"),
                    value,
                );
            } else {
                notes.ignored(&format!("{tag}.{name}"), value);
            }
        }
    }
}

/// Reports each unconsumed XML element and node-scoped `(tag, attr)` under
/// `program`.
pub(super) fn report(program: Node, notes: &mut Notes) {
    for node in program.descendants().filter(Node::is_element) {
        let tag = node.tag_name().name();
        let listed = node.parent().is_some_and(|p| {
            has_word(CONTAINERS, p.tag_name().name())
                || (p.has_tag_name("ScriptProcessor") && matches!(tag, "script" | "state"))
        });
        if !node.children().any(|c| c.is_element()) && !listed && !is_known_tag(tag) {
            notes.ignored(
                &format!("element {tag}"),
                node.attribute("Name").unwrap_or(""),
            );
        }
        report_element(node, notes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_scoped_tracking_does_not_leak_attrs_across_tags() {
        assert!(attr_consumed_on("Buzz", "Delay"));
        assert!(!attr_consumed_on("Chorus", "Delay"));
        assert!(attr_consumed_on("Chorus", "DelayTime"));
        assert!(attr_consumed_on("Drunk", "Rate"));
        assert!(!attr_consumed_on("AnalogChorus", "Rate"));
        assert!(attr_consumed_on("AnalogChorus", "Speed"));
        let xml =
            r#"<Program><Inserts><Chorus Bypass="0" Delay="0.5" Speed="1"/></Inserts></Program>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let mut notes = Notes::default();
        report(doc.root_element(), &mut notes);
        let diags = notes.finish();
        assert!(
            diags.iter().any(|d| d.feature == "ignored Chorus.Delay"),
            "expected Chorus.Delay to be flagged as ignored, got {diags:?}"
        );
    }
}
