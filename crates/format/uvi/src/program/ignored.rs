//! Node-scoped `(tag, attr)` consumption audit for UVI program XML.
//!
//! Replaces the old global `include_str!` substring scan (where quoting an
//! attribute name anywhere in the crate hid unconsumed attributes of the same
//! name on unrelated tags) with explicit per-tag consumption tables derived
//! from [`super::models::ALL`] and the translator's per-element schemas.

use kontra_format::Notes;
use roxmltree::Node;

use super::models;

/// Names that only describe the editor: window layout, colours, notes.
const COSMETIC: &[&str] = &[
    "Name",
    "DisplayName",
    "Comment",
    "Color",
    "Colour",
    "Icon",
    "Image",
    "X",
    "Y",
    "Width",
    "Height",
    "Expanded",
    "Selected",
    "Collapsed",
    "Visible",
    "PanelHeight",
    // `Streaming` on the program decides streaming; the player's flag repeats it.
    "AllowStreaming",
    // Where the program was loaded from.
    "ProgramPath",
];

/// Elements whose attributes are script state (the saved values the script
/// reads by name) or the editor's own, not something to translate.
const SCRIPT_STATE: &[&str] = &["ScriptProcessor", "ScriptData", "Properties"];

/// XML container tags that only hold child elements.
const CONTAINERS: &[&str] = &[
    "UVI4",
    "Layers",
    "Keygroups",
    "Inserts",
    "Auxs",
    "Chains",
    "Oscillators",
    "ControlSignalSources",
    "Modulations",
    "Modulators",
    "EventProcessors",
    "Scripts",
    "BusRouters",
    "Connections",
    "Mappers",
    "Zones",
];

/// Exact or indexed-prefix attributes consumed by each UVI XML element tag
/// (in addition to `models::ALL` modules, whose `attrs` + `"Bypass"` are
/// registered automatically).
const TAG_ATTRS: &[(&str, &[&str])] = &[
    (
        "Program",
        &[
            "Bypass",
            "Gain",
            "Pan",
            "Polyphony",
            "Streaming",
            "TransposeOctaves",
            "TransposeSemiTones",
        ],
    ),
    (
        "Layer",
        &[
            "Bypass",
            "BypassInsertFX",
            "CustomPolyphony",
            "Gain",
            "GlideMode",
            "GlideTime",
            "LowKey",
            "HighKey",
            "LowVelocity",
            "HighVelocity",
            "Mute",
            "NotePolyphony",
            "NumVoices",
            "Pan",
            "PlayMode",
            "Polyphony",
            "PortamentoCurve",
            "PortamentoMode",
            "PortamentoTime",
            "Solo",
            "VelocityCurve",
        ],
    ),
    (
        "Keygroup",
        &[
            "Bypass",
            "CoarseTune",
            "ExclusiveGroup",
            "FadeCurve",
            "FadeIn",
            "FadeInCurve",
            "FadeOut",
            "FadeOutCurve",
            "FineTune",
            "Gain",
            "HighKey",
            "HighKeyFade",
            "HighVelocity",
            "HighVelocityFade",
            "Latch",
            "LowKey",
            "LowKeyFade",
            "LowVelocity",
            "LowVelocityFade",
            "Mute",
            "Pan",
            "ReleaseTrigger",
            "TriggerMode",
            "TriggerRule",
            "TriggerSync",
            "Tune",
        ],
    ),
    (
        "SamplePlayer",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FadeIn",
            "FadeOut",
            "FineTune",
            "Gain",
            "InterpolationMode",
            "LoopCrossfade",
            "LoopEnd",
            "LoopMode",
            "LoopStart",
            "NoteTracking",
            "Pan",
            "Pitch",
            "Reverse",
            "SampleEnd",
            "SamplePath",
            "SampleStart",
            "SampleStartMillisecond",
            "Start",
            "UseLoop",
        ],
    ),
    (
        "SampleMappingOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FineTune",
            "Gain",
            "NoteTracking",
            "Pitch",
            "SamplePath",
        ],
    ),
    (
        "TimeAndPitchOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FineTune",
            "Gain",
            "NoteTracking",
            "Pitch",
            "SamplePath",
            "SampleStart",
            "SampleStartMillisecond",
            "Speed",
        ],
    ),
    (
        "PhaseVocoderOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FineTune",
            "Gain",
            "NoteTracking",
            "Pitch",
            "SamplePath",
            "SampleStart",
            "Speed",
        ],
    ),
    (
        "LoopLabOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FineTune",
            "Gain",
            "NoteTracking",
            "Pitch",
            "SamplePath",
            "SampleStartMillisecond",
            "TempoMultiplicator",
        ],
    ),
    (
        "GranularOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "Density",
            "FineTune",
            "Gain",
            "GrainSize",
            "NoteTracking",
            "Pitch",
            "Position",
            "SamplePath",
            "Speed",
        ],
    ),
    (
        "MultiGrainOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "Density",
            "Detune",
            "FineTune",
            "Gain",
            "GrainSize",
            "NoteTracking",
            "Pitch",
            "Position",
            "PositionSpread",
            "SamplePath",
            "Speed",
        ],
    ),
    (
        "NewGranularOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "Density",
            "Detune",
            "FineTune",
            "Gain",
            "GrainSize",
            "NoteTracking",
            "PanSpread",
            "Pitch",
            "Position",
            "PositionSpread",
            "SamplePath",
            "Speed",
        ],
    ),
    (
        "MinBlepGenerator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FineTune",
            "Gain",
            "MultiOscSpread",
            "NoteTracking",
            "NumOscillators",
            "PhaseSpread",
            "Pitch",
            "Pwm",
            "StartPhase",
            "Stereo",
            "StereoSpread",
            "Waveform",
        ],
    ),
    (
        "MinBlepGeneratorStack",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FineTune",
            "Gain",
            "NoteTracking",
            "Octave",
            "Pan",
            "Pitch",
            "Pwm",
            "StartPhase",
            "Waveform",
        ],
    ),
    (
        "NoiseOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "FineTune",
            "Gain",
            "NoiseType",
            "NoteTracking",
            "Pitch",
            "Stereo",
            "Value",
        ],
    ),
    (
        "WaveTableOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "EnableFM",
            "FMDepth",
            "FMFreq",
            "FMRatio",
            "FineTune",
            "Gain",
            "NoteTracking",
            "NumOscs",
            "PhaseSpread",
            "Pitch",
            "SamplePath",
            "Spread",
            "StartPhase",
            "Stereo",
            "StereoSpread",
            "WaveIndex",
        ],
    ),
    (
        "FmOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "Feedback",
            "FineTune",
            "FixedFreqA",
            "FixedFreqB",
            "FixedFreqC",
            "FixedFreqD",
            "FreqA",
            "FreqB",
            "FreqC",
            "FreqD",
            "FreqMultiplierA",
            "FreqMultiplierB",
            "FreqMultiplierC",
            "FreqMultiplierD",
            "Gain",
            "LevelA",
            "LevelB",
            "LevelC",
            "LevelD",
            "NoteTracking",
            "PhaseA",
            "PhaseB",
            "PhaseC",
            "PhaseD",
            "Pitch",
            "RatioA",
            "RatioB",
            "RatioC",
            "RatioD",
            "Topology",
        ],
    ),
    (
        "Organ",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "DrawbarGain",
            "DrawbarPan",
            "FastPercussion",
            "FineTune",
            "Gain",
            "NoteTracking",
            "Percussion",
            "PercussionHarmonic",
            "Pitch",
        ],
    ),
    (
        "DrumOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "Distortion",
            "EqFreq",
            "EqGain",
            "FineTune",
            "Gain",
            "Mix",
            "NoiseAttack",
            "NoiseDecay",
            "NoteTracking",
            "OscAttack",
            "OscDecay",
            "OscFreq",
            "Pitch",
            "PitchModAmount",
            "PitchModRate",
            "Volume",
            "Waveform",
        ],
    ),
    (
        "BassDrumOscillator",
        &[
            "BaseNote",
            "Bypass",
            "CoarseTune",
            "Decay",
            "FineTune",
            "Gain",
            "Legato",
            "Mode",
            "NoteTracking",
            "Pitch",
            "Play",
            "Tone",
        ],
    ),
    (
        "AuxEffect",
        &["Bypass", "Gain", "Mute", "Pan", "PreInsert", "Solo"],
    ),
    ("BusRouter", &["Bypass", "Destination", "Gain", "PreFader"]),
    ("EffectRack", &["Bypass"]),
    (
        "FeedbackMachine",
        &["Bypass", "DelayTime", "Feedback", "Mix"],
    ),
    ("Gain", &["Bypass", "Volume"]),
    (
        "DigitalEq",
        &[
            "Bandwidth",
            "Bypass",
            "Channels",
            "Enabled",
            "Freq",
            "Gain",
            "GainScale",
            "KeyTracking",
            "OverallGain",
            "Slope",
            "StereoMode",
            "Transpose",
            "Type",
        ],
    ),
    (
        "SampledReverb",
        &[
            "Bypass",
            "DampingHigh",
            "DampingLow",
            "Dry",
            "NormalizePower",
            "PreDelay",
            "SamplePath",
            "Time",
            "UseWindowAtOriginalSize",
            "Wet",
            "Width",
        ],
    ),
    (
        "Convolver",
        &["Bypass", "Dry", "NormalizePower", "SamplePath", "Wet"],
    ),
    ("GainMatrix", &["Bypass", "Gain"]),
    (
        "DAHDSR",
        &[
            "AttackCurve",
            "AttackTime",
            "Bypass",
            "DecayCurve",
            "DecayTime",
            "DelayTime",
            "HoldTime",
            "NoteOffRetrigger",
            "OneShot",
            "ReleaseCurve",
            "ReleaseTime",
            "Retrigger",
            "SustainLevel",
            "VelocityAmount",
            "VelocitySens",
        ],
    ),
    (
        "AHD",
        &[
            "AttackCurve",
            "AttackTime",
            "Bypass",
            "DecayCurve",
            "DecayTime",
            "HoldTime",
            "NoteOffRetrigger",
            "OneShot",
            "Retrigger",
            "VelocityAmount",
            "VelocitySens",
        ],
    ),
    ("AttackDecayEnv", &["Attack", "Bypass", "DecayTime"]),
    (
        "AnalogADSR",
        &[
            "AttackDecayMode",
            "AttackTime",
            "Bypass",
            "DecayTime",
            "DynamicRange",
            "InvertVelocity",
            "KeyToAttack",
            "KeyToDecay",
            "ManualTrigger",
            "Punch",
            "ReleaseTime",
            "SustainLevel",
            "TriggerMode",
            "VelToAttack",
            "VelToDecay",
        ],
    ),
    (
        "LFO",
        &[
            "Bipolar",
            "Bypass",
            "DelayTime",
            "Depth",
            "Freq",
            "ManualTrigger",
            "Phase",
            "Retrigger",
            "RiseTime",
            "Smooth",
            "SyncToHost",
            "WaveFormType",
        ],
    ),
    (
        "MultiLFO",
        &[
            "Bipolar",
            "Bypass",
            "Depth",
            "Freq",
            "Invert",
            "ManualTrigger",
            "NoiseDepth",
            "NormalizeOutput",
            "Phase",
            "PulseWidth",
            "Retrigger",
            "RiseTime",
            "SawDepth",
            "SineDepth",
            "Smooth",
            "SquareDepth",
            "SyncToHost",
            "TriangleDepth",
        ],
    ),
    (
        "ParametricLFO",
        &[
            "Bipolar",
            "Bypass",
            "Depth",
            "Freq",
            "Phase",
            "Retrigger",
            "RiseTime",
            "Shape",
            "Smooth",
            "SyncToHost",
        ],
    ),
    (
        "StepEnvelope",
        &[
            "Bipolar",
            "Bypass",
            "Depth",
            "Freq",
            "InterpolationMode",
            "Level",
            "ManualTrigger",
            "NumSteps",
            "Retrigger",
            "Smooth",
            "SyncToHost",
        ],
    ),
    (
        "Drunk",
        &[
            "Bias",
            "Bipolar",
            "Bypass",
            "InitialValue",
            "Rate",
            "Step",
            "TriggerMode",
        ],
    ),
    (
        "StdRandom",
        &[
            "Bipolar",
            "Bypass",
            "Depth",
            "RandomStart",
            "Rate",
            "TriggerMode",
        ],
    ),
    (
        "InterpolationRandom",
        &[
            "Bipolar",
            "Bypass",
            "Depth",
            "RandomStart",
            "Rate",
            "TriggerMode",
        ],
    ),
    (
        "DataEnvelope",
        &[
            "Bypass",
            "Depth",
            "LoopEnd",
            "LoopMode",
            "LoopStart",
            "Range",
            "SmoothTime",
            "Speed",
        ],
    ),
    (
        "MultiEnvelope",
        &[
            "Bipolar",
            "Bypass",
            "NoteOffRetrigger",
            "NumSteps",
            "Retrigger",
            "Smooth",
            "Speed",
            "SyncToHost",
            "VelocityAmount",
            "VelocitySens",
        ],
    ),
    ("VoiceModulator", &["Bypass", "Legato", "NumSteps"]),
    (
        "ConstantModulation",
        &["Bipolar", "Bypass", "Style", "Value"],
    ),
    (
        "ScriptEventModulation",
        &["Bipolar", "Bypass", "EventId", "Name", "SmoothTime"],
    ),
    (
        "SignalConnection",
        &[
            "Bypass",
            "ConnectionMode",
            "Destination",
            "Inverted",
            "Mapper",
            "Offset",
            "Ratio",
            "Source",
        ],
    ),
    (
        "ControlSignalMapper",
        &["Discrete", "Integer", "Max", "Min", "Name"],
    ),
    (
        "Arpeggiator",
        &[
            "ArpVelocityBlend",
            "Bypass",
            "GrooveAmount",
            "Hold",
            "Mode",
            "NumSteps",
            "NumStrike",
            "Octave",
            "OctaveMode",
            "Record",
            "RecordIndex",
            "RepeatBottomNote",
            "RepeatTopNote",
            "Resolution",
            "Step",
            "StepCCId",
            "StepLength",
            "TriggerMode",
        ],
    ),
    (
        "MidiPlayer",
        &[
            "AutoPlay",
            "BaseNote",
            "Bypass",
            "ChannelBypass",
            "File",
            "Loop",
            "MidiPath",
            "Transpose",
        ],
    ),
    ("MidiOut", &["Bypass", "MidiChannel"]),
    ("MicroTuner", &["Bypass", "File", "Path", "ScalePath"]),
    (
        "Placement",
        &["HighKey", "HighVelocity", "LowKey", "LowVelocity"],
    ),
    ("Point", &["Curve", "Level", "Time", "X", "Y"]),
    ("Breakpoint", &["Curve", "Level", "Time", "X", "Y"]),
    (
        "Zone",
        &[
            "HighKey",
            "HighVelocity",
            "LowKey",
            "LowVelocity",
            "SamplePath",
        ],
    ),
];

fn is_known_tag(tag: &str) -> bool {
    CONTAINERS.contains(&tag)
        || SCRIPT_STATE.contains(&tag)
        || models::by_tag(tag).is_some()
        || TAG_ATTRS.iter().any(|&(t, _)| t == tag)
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
    if let Some(&(_, allowed)) = TAG_ATTRS.iter().find(|&&(t, _)| t == tag) {
        for &a in allowed {
            if a == attr || a == stem || a == first_seg {
                return true;
            }
            // Indexed prefix with trailing suffix (e.g. `Step0State`, `Step12Level`).
            if attr.starts_with(a) && attr.as_bytes().get(a.len()).is_some_and(u8::is_ascii_digit) {
                return true;
            }
        }
    }
    false
}

/// Reports each unconsumed XML element and node-scoped `(tag, attr)` under
/// `program`.
pub(super) fn report(program: Node, notes: &mut Notes) {
    for node in program.descendants().filter(Node::is_element) {
        let tag = node.tag_name().name();
        let listed = node
            .parent()
            .is_some_and(|p| CONTAINERS.contains(&p.tag_name().name()));
        if !node.children().any(|c| c.is_element()) && !listed && !is_known_tag(tag) {
            notes.ignored(
                &format!("element {tag}"),
                node.attribute("Name").unwrap_or(""),
            );
        }
        for a in node.attributes() {
            let (name, value) = (a.name(), a.value().trim());
            let stem = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_');
            let quiet = COSMETIC.contains(&stem)
                || SCRIPT_STATE.contains(&tag)
                || name.ends_with("Version")
                || matches!(value, "" | "0")
                || attr_consumed_on(tag, name);
            if !quiet {
                notes.ignored(&format!("{tag}.{name}"), value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_scoped_tracking_does_not_leak_attrs_across_tags() {
        // `Delay` is consumed on `Buzz`, NOT on `Chorus` (which uses `DelayTime`).
        assert!(attr_consumed_on("Buzz", "Delay"));
        assert!(!attr_consumed_on("Chorus", "Delay"));
        assert!(attr_consumed_on("Chorus", "DelayTime"));
        // `Rate` is consumed on `Drunk`, NOT on `AnalogChorus` (which uses `Speed`).
        assert!(attr_consumed_on("Drunk", "Rate"));
        assert!(!attr_consumed_on("AnalogChorus", "Rate"));
        assert!(attr_consumed_on("AnalogChorus", "Speed"));
        // Reporting on a program with a bogus attr on Chorus flags `Chorus.Delay`.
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
