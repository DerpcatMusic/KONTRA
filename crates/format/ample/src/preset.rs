//! Parser and IR translator for Ample Sound presets (`.agmstate`, `.agvcstate`,
//! `.amhstate`, `*.a*state`, `.aspreset`, `.amp`, `.acpf`, `.xml` — either plain
//! UTF-8 XML or JUCE-base64 wrapped) and built-in FX rack parameters (Amp,
//! Pedals, Cabinet, Compressor, 8-Band EQ, 6-Tap Delay, Reverb, Mic Mix,
//! Per-String Tuning, Capo, Guitar Mechanics, and `<Chords>` voicings).

use std::collections::BTreeMap;
use std::path::Path;

use kontra_ir as ir;

use crate::juce_b64;

/// Maximum supported physical strings on Ample Sound instruments (up to 9-string AMH).
pub const MAX_STRINGS: usize = 9;

/// Acoustic / electric stereo microphone decoding mode (`Sound Mode` parameter).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundMode {
    /// Mid/Side decoding mode 1 (`L = M + S`, `R = M - S`) — default for acoustic dual-mic libraries.
    #[default]
    Ms1,
    /// Mid/Side decoding mode 2 (inverted/wider side perspective: `L = M - S`, `R = M + S`).
    Ms2,
    /// True A/B stereo pass-through (`Ch0 -> L`, `Ch1 -> R`).
    Ab,
    /// Mono fold-down (`Mid` / sum to both channels).
    Mono,
    /// Standard direct stereo (default for electric guitars).
    Stereo,
}

impl SoundMode {
    /// Parses a `Sound Mode` parameter string (`MS1`, `MS2`, `AB`, `Mono`, `Stereo`).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ms1" | "ms" => Some(Self::Ms1),
            "ms2" => Some(Self::Ms2),
            "ab" => Some(Self::Ab),
            "mono" => Some(Self::Mono),
            "stereo" => Some(Self::Stereo),
            _ => None,
        }
    }

    /// Canonical display/override string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ms1 => "ms1",
            Self::Ms2 => "ms2",
            Self::Ab => "ab",
            Self::Mono => "mono",
            Self::Stereo => "stereo",
        }
    }
}

/// Parsed Ample Sound preset / FX / guitar mechanics state.
#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub author: String,
    pub category: String,
    pub preset_type: String,
    pub db_name: Option<String>,
    pub lib_mode: Option<String>,
    pub master_volume_db: f32,
    pub master_pan: f32,
    pub stereo_width: f32,
    pub capo_semitones: i8,
    pub doubling_enabled: bool,
    pub doubling_width: f32,
    pub mic_gains_db: BTreeMap<String, f32>,
    pub mic1_gain: f32,
    pub mic2_gain: f32,
    /// Stereo microphone decoding mode (`Sound Mode`: `MS1`, `MS2`, `AB`, `Mono`, `Stereo`).
    pub sound_mode: Option<SoundMode>,
    /// Ample playing mode (`Play Mode`: `0` = Instrument, `1` = Keyboard, `2` = Solo).
    pub play_mode_index: u8,
    /// Whether the preset XML explicitly declared a `Play Mode` parameter.
    pub play_mode_explicit: bool,
    /// Sample pre-attack start offset in milliseconds (`M-Start Time`, default `35.0` ms).
    pub start_time_ms: f32,
    /// Envelope attack time in milliseconds (`M-Attack Time`, default `1.0` ms).
    pub attack_time_ms: f32,
    /// Envelope decay time in milliseconds (`M-Decay Time`, default `500.0` ms).
    pub decay_time_ms: f32,
    /// Envelope sustain level in dB (`M-Sustain DB`, default `0.0` dB).
    pub sustain_db: f32,
    /// Envelope release time in milliseconds (`M-Release Time`, default `200.0` ms).
    pub release_time_ms: f32,
    /// Sympathetic resonance release time in seconds (`M-Res Release`, default `0.4` s).
    pub res_release_s: f32,
    /// Pitch-bend wheel range in semitones (`Bend Range`, default `2.0` st).
    pub bend_range_semitones: f32,
    /// Per-string detune in semitones (`index 0` = String 1 .. `index 8` = String 9).
    pub string_tuners: [i8; MAX_STRINGS],
    /// Open-string allow flags (`Open String 1..9`).
    pub open_strings: [bool; MAX_STRINGS],
    /// Linear gain trim for note-off release noise (`M-Rel Gain`).
    pub release_gain: f32,
    /// Linear gain trim for sympathetic resonance (`M-Res Gain`).
    pub resonance_gain: f32,
    /// Linear gain trim for finger/pick attack layer (`M-FA Gain`).
    pub attack_gain: f32,
    /// Linear gain trim for fret noise (`M-FR Gain`).
    pub fret_noise_gain: f32,
    /// Master fret-sound toggle (`M-Fret Sound`).
    pub fret_sound_enabled: bool,
    /// Auto/manual vibrato depth (`M-Vibrato`).
    pub vibrato_depth: f32,
    /// Strummer toggle (`S-Strum Toggle`).
    pub strum_enabled: bool,
    /// Strum time in ms (`S-Strum Time`).
    pub strum_time_ms: f32,
    /// Strum stroke volume linear gain (`S-Stroke Vol`).
    pub stroke_vol: f32,
    /// Parsed `<Chords>` voicings.
    pub chords: Vec<ChordVoicing>,
    /// Global FX rack enable (`FX-Bypassed`: `1` = active, `-1` = bypassed).
    pub fx_enabled: bool,
    pub amp: Option<AmpSettings>,
    pub cabinet: Option<CabinetSettings>,
    pub compressor: Option<CompressorSettings>,
    pub eq_enabled: bool,
    pub eq_bands: Vec<EqBandSettings>,
    pub delay: Option<DelaySettings>,
    pub reverb: Option<ReverbSettings>,
    pub library_hint: Option<String>,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: String::new(),
            author: String::new(),
            category: String::new(),
            preset_type: String::new(),
            db_name: None,
            lib_mode: None,
            master_volume_db: 0.0,
            master_pan: 0.0,
            stereo_width: 0.5,
            capo_semitones: 0,
            doubling_enabled: false,
            doubling_width: 0.5,
            mic_gains_db: BTreeMap::new(),
            mic1_gain: 1.0,
            mic2_gain: 1.0,
            sound_mode: None,
            play_mode_index: 0,
            play_mode_explicit: false,
            start_time_ms: 35.0,
            attack_time_ms: 1.0,
            decay_time_ms: 500.0,
            sustain_db: 0.0,
            release_time_ms: 200.0,
            res_release_s: 0.4,
            bend_range_semitones: 2.0,
            string_tuners: [0; MAX_STRINGS],
            open_strings: [true; MAX_STRINGS],
            release_gain: 1.0,
            resonance_gain: 1.0,
            attack_gain: 1.0,
            fret_noise_gain: 1.0,
            fret_sound_enabled: true,
            vibrato_depth: 0.0,
            strum_enabled: false,
            strum_time_ms: 29.0,
            stroke_vol: 1.0,
            chords: Vec::new(),
            fx_enabled: true,
            amp: None,
            cabinet: None,
            compressor: None,
            eq_enabled: false,
            eq_bands: Vec::new(),
            delay: None,
            reverb: None,
            library_hint: None,
        }
    }
}

/// One chord voicing from `<Chords><Chord ...><String ID="..." Fret="..."/></Chord></Chords>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChordVoicing {
    pub id: u8,
    pub root: String,
    pub chord_type: String,
    pub pos: u8,
    /// Per-string fret (`index 0` = String 1 .. `index 8` = String 9; `-1` = muted).
    pub frets: [i8; MAX_STRINGS],
}

/// Pre-amp overdrive / distortion pedal settings (`Pedal-{808,Delux,Champ,HM2,MT2}-*`).
#[derive(Clone, Debug, PartialEq)]
pub struct PedalSettings {
    pub kind: String,
    pub drive: f32,
    pub level: f32,
    pub tone: f32,
    pub bass_db: f32,
    pub mid_db: f32,
    pub mid_freq_hz: f32,
    pub treble_db: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AmpSettings {
    pub enabled: bool,
    pub voicing: AmpModel,
    pub model_name: String,
    pub channel: u8,
    pub gain: f32,
    pub master: f32,
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
    pub presence_db: f32,
    pub overdrive: bool,
    pub pedal: Option<PedalSettings>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmpModel {
    Clean,
    British,
    Modern,
    ClassA,
    Lead,
}

/// One microphone / room / DI strip in the Ample cabinet section.
#[derive(Clone, Debug, PartialEq)]
pub struct CabinetChannel {
    pub model_name: String,
    pub gain: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub inverted: bool,
}

impl Default for CabinetChannel {
    fn default() -> Self {
        Self {
            model_name: String::new(),
            gain: 1.0,
            pan: 0.0,
            mute: false,
            solo: false,
            inverted: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CabinetSettings {
    pub enabled: bool,
    pub model: u8,
    pub model_name: String,
    pub size: f32,
    pub air: f32,
    pub bass_db: f32,
    pub treble_db: f32,
    pub master: f32,
    pub pan: f32,
    pub mic1: CabinetChannel,
    pub mic2: CabinetChannel,
    pub room: CabinetChannel,
    pub di: CabinetChannel,
    pub di_delay_ms: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompressorSettings {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ratio: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    pub soft_knee: bool,
    pub auto_release: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EqBandSettings {
    pub enabled: bool,
    pub shape: ir::Shape,
    pub hz: f32,
    pub q: f32,
    pub gain_db: f32,
}

/// One tap of Ample's 6-tap stereo delay (`FX-Delay-{Time,Feedback,Pan,VolumeGain}1..6`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelayTap {
    pub enabled: bool,
    pub time_steps: f32,
    pub feedback: f32,
    pub pan: f32,
    pub volume_db: f32,
    pub low_cut_hz: f32,
    pub high_cut_hz: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DelaySettings {
    pub enabled: bool,
    pub time_ms: f32,
    pub bpm_sync: bool,
    pub beats: f32,
    pub bpm: f32,
    pub grid: u8,
    pub feedback: f32,
    pub low_cut_hz: f32,
    pub high_cut_hz: f32,
    pub pan: f32,
    pub send: f32,
    pub send_db: f32,
    pub taps: Vec<DelayTap>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbSettings {
    pub enabled: bool,
    pub seconds: f32,
    pub size: f32,
    pub predelay_ms: f32,
    pub high_cut_hz: f32,
    pub low_shelf_db: f32,
    pub treble_db: f32,
    pub ir_type: u8,
    pub send: f32,
    pub send_db: f32,
}

/// Returns `true` if `head` looks like an Ample preset XML payload.
#[must_use]
pub fn looks_like_preset(head: &[u8]) -> bool {
    looks_like_preset_header(head, false)
}

/// Returns `true` if `head` looks like an Ample preset XML payload, optionally
/// accepting a short `<?xml` prefix when the file already carries a known
/// Ample preset extension (`.a*state`, `.aspreset`, `.amp`, `.acpf`).
#[must_use]
pub fn looks_like_preset_header(head: &[u8], with_ample_ext: bool) -> bool {
    let probe;
    let text_bytes = if juce_b64::looks_like_juce_b64(head) {
        let Some(dec) = juce_b64::decode_prefix(head, 256) else {
            return false;
        };
        probe = dec;
        probe.as_slice()
    } else {
        head
    };
    let text = kontra_format::head_text(text_bytes);
    if text.contains("<DBConfigs") {
        return false;
    }
    if [
        "<AAG_STATE",
        "<AEG_STATE",
        "<AMG_STATE",
        "<ABG_STATE",
        "<ABJ_STATE",
        "<ABP_STATE",
        "<ABU_STATE",
        "<ABY_STATE",
        "<ACP_STATE",
        "<AGM_STATE",
        "<AGVC_STATE",
        "<AMH_STATE",
        "_STATE ",
        "_STATE>",
        "FX-Comp-",
        "FX-EQ-",
        "FX-Delay-",
        "FX-Reverb-",
        "AMP-",
        "M-Capo",
        "M-Master Vol",
        "AmplePreset",
        "<ACPF",
    ]
    .iter()
    .any(|tok| text.contains(tok))
    {
        return true;
    }
    // `Registry::sniff_file` supplies 64 bytes; for JUCE-base64 or XML headers on
    // known Ample preset extensions that decodes `<?xml version="1.0"...`.
    with_ample_ext && text.trim_start().starts_with("<?xml")
}

/// Parses an Ample Sound preset file (`.a*state`, `.aspreset`, `.amp`, `.acpf`, `.xml`).
///
/// # Errors
/// Returns [`crate::dbconfig::ParseError`] on I/O, base64, UTF-8, or XML errors.
pub fn load_file(path: &Path) -> Result<Preset, crate::dbconfig::ParseError> {
    let raw = std::fs::read(path)?;
    let mut preset = parse_bytes(&raw)?;
    if preset.name.is_empty() {
        preset.name = path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    }
    Ok(preset)
}

/// Parses preset bytes (plain UTF-8 XML or JUCE-base64 encoded XML).
///
/// # Errors
/// Returns [`crate::dbconfig::ParseError`] on decode or XML failure.
pub fn parse_bytes(raw: &[u8]) -> Result<Preset, crate::dbconfig::ParseError> {
    let decoded;
    let trimmed = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    let xml_bytes = if trimmed.iter().any(|b| !b.is_ascii_whitespace())
        && trimmed.iter().find(|b| !b.is_ascii_whitespace()).copied() == Some(b'<')
    {
        trimmed
    } else {
        decoded = juce_b64::decode(trimmed)?;
        decoded.as_slice()
    };
    let text = std::str::from_utf8(xml_bytes)?;
    parse_xml(text)
}

/// Converts a linear gain (`0..1+`) into dB (clamped to `-96.0 dB` at silence).
fn linear_to_db(gain: f32) -> f32 {
    if !gain.is_finite() || gain <= 1e-4 {
        -96.0
    } else {
        kontra_format::math::gain_to_db(gain).clamp(-96.0, 24.0)
    }
}

/// Converts a send level (dB when negative or on `*_STATE` docs, or 0..1 linear on legacy)
/// into `(linear_send, send_db)`.
fn parse_send_level(raw: f32, is_state_doc: bool) -> (f32, f32) {
    if !raw.is_finite() {
        return (0.0, -96.0);
    }
    if raw < 0.0 || (is_state_doc && raw == 0.0) {
        let db = raw.clamp(-96.0, 6.0);
        let lin = kontra_format::math::db_to_gain_floor(db, -90.0).clamp(0.0, 1.0);
        (lin, db)
    } else {
        let lin = raw.clamp(0.0, 1.0);
        (lin, linear_to_db(lin))
    }
}

/// Case-insensitive attribute lookup on an XML element.
fn attr_ci<'a>(node: roxmltree::Node<'a, '_>, target: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name().eq_ignore_ascii_case(target))
        .map(|a| a.value())
}

/// Maps a 0..10 amp tone knob into centered dB (`5.0` -> `0.0 dB`, `0..10` -> `-12..+12 dB`).
fn tone_knob_to_db(val: f32) -> f32 {
    ((val - 5.0) * 2.4).clamp(-12.0, 12.0)
}

/// Maps a cabinet model string (e.g. `"4x12-60B"`, `"4x12-Ri"`) or numeric string to a cabinet ID.
fn cabinet_model_id(raw: &str) -> u8 {
    if let Ok(num) = raw.trim().parse::<f32>()
        && num.is_finite()
    {
        return num.round().clamp(0.0, 15.0) as u8;
    }
    match raw.trim().to_ascii_lowercase().as_str() {
        "1x12-57d" | "57d" => 0,
        "2x12-65t" | "65t" => 1,
        "2x12-jc" | "jc120" => 2,
        "4x12-60a" => 3,
        "4x12-60b" => 4,
        "4x12-ri" => 5,
        "4x12-ro" => 6,
        _ => 4,
    }
}

/// Parses an Ample Sound preset XML document into [`Preset`].
///
/// Supports real Ample `.a*state` (`<AAG_STATE>`, `<AEG_STATE>`, `<AMG_STATE>`, ...)
/// with case-insensitive `<Parameter Name="..." Value="..."/>` elements, as well as
/// legacy `<AmplePreset>` / `<ACPF>` files.
///
/// # Errors
/// Returns [`crate::dbconfig::ParseError`] if XML is malformed.
pub fn parse_xml(xml: &str) -> Result<Preset, crate::dbconfig::ParseError> {
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    let root_tag = root.tag_name().name();
    let mut saw_parameter_elem = false;

    // Lowercase key -> (original key, value) for case-insensitive lookups while preserving names.
    let mut kv = BTreeMap::<String, (String, String)>::new();
    let mut insert_kv = |k: &str, v: &str| {
        kv.insert(k.to_ascii_lowercase(), (k.to_owned(), v.to_owned()));
    };

    for attr in root.attributes() {
        insert_kv(attr.name(), attr.value());
    }

    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        if node == root {
            continue;
        }
        let tag = node.tag_name().name();
        if tag.eq_ignore_ascii_case("parameter")
            || tag.eq_ignore_ascii_case("param")
            || tag.eq_ignore_ascii_case("value")
        {
            if tag.eq_ignore_ascii_case("parameter") {
                saw_parameter_elem = true;
            }
            if let (Some(k), Some(v)) = (
                attr_ci(node, "name").or_else(|| attr_ci(node, "id")),
                attr_ci(node, "value").or_else(|| attr_ci(node, "val")),
            ) {
                insert_kv(k, v);
            }
            continue;
        }
        // Preserve non-structural attribute key-values on legacy XML nodes.
        if !tag.eq_ignore_ascii_case("chord")
            && !tag.eq_ignore_ascii_case("chords")
            && !tag.eq_ignore_ascii_case("string")
            && !tag.eq_ignore_ascii_case("pattern")
            && !tag.eq_ignore_ascii_case("seq")
            && !tag.eq_ignore_ascii_case("note")
            && !tag.eq_ignore_ascii_case("riff")
        {
            for attr in node.attributes() {
                if !attr.name().eq_ignore_ascii_case("name")
                    && !attr.name().eq_ignore_ascii_case("value")
                    && !attr.name().eq_ignore_ascii_case("id")
                    && !attr.name().eq_ignore_ascii_case("val")
                {
                    insert_kv(attr.name(), attr.value());
                }
            }
            if let (Some(k), Some(v)) = (
                attr_ci(node, "id").or_else(|| attr_ci(node, "name")),
                attr_ci(node, "value").or_else(|| attr_ci(node, "val")),
            ) {
                insert_kv(k, v);
            }
        }
    }

    let is_state_doc = root_tag.to_ascii_uppercase().ends_with("_STATE") || saw_parameter_elem;

    let get_str =
        |key: &str| -> Option<&str> { kv.get(&key.to_ascii_lowercase()).map(|(_, v)| v.as_str()) };
    let get_f32_opt = |key: &str| -> Option<f32> {
        get_str(key)
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| v.is_finite())
    };
    let get_f32 = |key: &str, default: f32| -> f32 { get_f32_opt(key).unwrap_or(default) };
    let get_bool_opt = |key: &str| -> Option<bool> {
        get_str(key).map(|v| {
            let trimmed = v.trim();
            trimmed == "1"
                || trimmed.eq_ignore_ascii_case("true")
                || trimmed.parse::<f32>().is_ok_and(|x| x >= 0.5)
        })
    };
    let get_bool = |key: &str, default: bool| -> bool { get_bool_opt(key).unwrap_or(default) };
    let has_prefix = |prefix: &str| -> bool {
        let lower = prefix.to_ascii_lowercase();
        kv.keys().any(|k| k.starts_with(&lower))
    };

    // Master volume: linear gain (0..1+) in real `.a*state` files; legacy `<AmplePreset>` may supply negative dB.
    let master_volume_db = match get_f32_opt("M-Master Vol") {
        Some(raw) if is_state_doc || raw > 0.0 => linear_to_db(raw),
        Some(raw) => raw.clamp(-96.0, 24.0),
        None => 0.0,
    };

    // Master pan: -100..+100 percentage in `.a*state`, or -1..+1 in legacy files.
    let raw_pan = get_f32("M-Pan", 0.0);
    let master_pan = if is_state_doc || raw_pan.abs() > 1.0 {
        (raw_pan / 100.0).clamp(-1.0, 1.0)
    } else {
        raw_pan.clamp(-1.0, 1.0)
    };

    // Stereo width (`M-Width` 0..100 -> 0..1) and doubling width (`M-Doubling Wid` 0..50 -> 0..1).
    let raw_width = get_f32("M-Width", if is_state_doc { 50.0 } else { 0.5 });
    let stereo_width = if raw_width > 1.0 {
        (raw_width / 100.0).clamp(0.0, 1.0)
    } else {
        raw_width.clamp(0.0, 1.0)
    };
    let raw_dbl_wid = get_f32("M-Doubling Wid", if is_state_doc { 15.0 } else { 0.5 });
    let doubling_width = if raw_dbl_wid > 1.0 {
        (raw_dbl_wid / 50.0).clamp(0.0, 1.0)
    } else {
        raw_dbl_wid.clamp(0.0, 1.0)
    };

    let db_name = get_str("DBName").map(str::to_owned);
    let lib_mode = attr_ci(root, "Lib")
        .or_else(|| get_str("Lib"))
        .map(str::to_owned);
    let library_hint = get_str("Library")
        .or_else(|| get_str("InstDir"))
        .or_else(|| get_str("DBName"))
        .or(lib_mode.as_deref())
        .map(str::to_owned);

    // Per-string tuners (`Str 1..9 Tuner`) & open-string flags (`Open String 1..9`).
    let mut string_tuners = [0i8; MAX_STRINGS];
    let mut open_strings = [true; MAX_STRINGS];
    for s in 1..=MAX_STRINGS {
        if let Some(t) = get_f32_opt(&format!("Str {s} Tuner"))
            && let Some(slot) = string_tuners.get_mut(s - 1)
        {
            *slot = t.round().clamp(-12.0, 12.0) as i8;
        }
        if let Some(open) = get_bool_opt(&format!("Open String {s}"))
            && let Some(slot) = open_strings.get_mut(s - 1)
        {
            *slot = open;
        }
    }

    // Mic volumes (`M-Mic 1 Vol`, `M-Mic 2 Vol`) are linear gain (0..1+) on real presets.
    let mic1_gain = get_f32("M-Mic 1 Vol", 1.0).max(0.0);
    let mic2_gain = get_f32("M-Mic 2 Vol", 1.0).max(0.0);
    let mut mic_gains_db = BTreeMap::new();
    for (orig_k, v) in kv.values() {
        let kl = orig_k.to_ascii_lowercase();
        if (kl.starts_with("m-mic") || kl.ends_with("micgainc"))
            && let Ok(val) = v.trim().parse::<f32>()
            && val.is_finite()
        {
            let db = if is_state_doc || val >= 0.0 {
                linear_to_db(val)
            } else {
                val.clamp(-96.0, 24.0)
            };
            mic_gains_db.insert(orig_k.clone(), db);
        }
    }

    // `<Chords>` voicings.
    let chords = parse_chords(doc.root_element());

    // Global FX rack enable (`FX-Bypassed`: 1 = active, -1 = bypassed).
    let fx_enabled = get_bool("FX-Bypassed", true);

    let sound_mode = get_str("Sound Mode").and_then(SoundMode::parse);
    let play_mode_opt = get_f32_opt("Play Mode");
    let play_mode_explicit = play_mode_opt.is_some();
    let play_mode_index = play_mode_opt.unwrap_or(0.0).round().clamp(0.0, 2.0) as u8;
    let start_time_ms = get_f32("M-Start Time", 35.0).clamp(0.0, 50.0);
    let attack_time_ms = get_f32("M-Attack Time", 1.0).clamp(0.0, 500.0);
    let decay_time_ms = get_f32("M-Decay Time", 500.0).clamp(1.0, 10_000.0);
    let sustain_db = get_f32("M-Sustain DB", 0.0).clamp(-96.0, 0.0);
    let release_time_ms = get_f32("M-Release Time", 200.0).clamp(5.0, 5000.0);
    let res_release_s = get_f32("M-Res Release", 0.4).clamp(0.02, 5.0);
    let bend_range_semitones = get_f32("Bend Range", 2.0).clamp(1.0, 24.0);

    let mut preset = Preset {
        name: attr_ci(root, "Name").unwrap_or_default().to_owned(),
        author: attr_ci(root, "Author").unwrap_or_default().to_owned(),
        category: attr_ci(root, "Category").unwrap_or_default().to_owned(),
        preset_type: attr_ci(root, "Type").unwrap_or_default().to_owned(),
        db_name,
        lib_mode,
        master_volume_db,
        master_pan,
        stereo_width,
        capo_semitones: get_f32("M-Capo", 0.0).round().clamp(-12.0, 24.0) as i8,
        doubling_enabled: get_bool("M-Doubling Tog", false),
        doubling_width,
        mic_gains_db,
        mic1_gain,
        mic2_gain,
        sound_mode,
        play_mode_index,
        play_mode_explicit,
        start_time_ms,
        attack_time_ms,
        decay_time_ms,
        sustain_db,
        release_time_ms,
        res_release_s,
        bend_range_semitones,
        string_tuners,
        open_strings,
        release_gain: get_f32("M-Rel Gain", 1.0).max(0.0),
        resonance_gain: get_f32("M-Res Gain", 1.0).max(0.0),
        attack_gain: get_f32("M-FA Gain", 1.0).max(0.0),
        fret_noise_gain: get_f32("M-FR Gain", 1.0).max(0.0),
        fret_sound_enabled: get_bool("M-Fret Sound", true),
        vibrato_depth: get_f32("M-Vibrato", 0.0).clamp(0.0, 1.0),
        strum_enabled: get_bool("S-Strum Toggle", false),
        strum_time_ms: get_f32("S-Strum Time", 29.0).clamp(1.0, 500.0),
        stroke_vol: get_f32("S-Stroke Vol", 1.0).max(0.0),
        chords,
        fx_enabled,
        library_hint,
        ..Preset::default()
    };

    // Active Amp head + PreOD pedal + Cabinet.
    if has_prefix("AMP-") {
        preset.amp = Some(parse_amp(&get_str, &get_f32_opt, &get_bool, &kv));
        if has_prefix("AMP-Cabinet") {
            preset.cabinet = Some(parse_cabinet(&get_str, &get_f32, &get_bool));
        }
    }

    // Compressor.
    if has_prefix("FX-Comp-") {
        preset.compressor = Some(CompressorSettings {
            enabled: get_bool("FX-Comp-Toggle", true),
            threshold_db: get_f32("FX-Comp-Thres", -18.0),
            ratio: get_f32("FX-Comp-Ratio", 4.0).max(1.0),
            attack_ms: get_f32("FX-Comp-AttackTime", 10.0).max(0.1),
            release_ms: get_f32("FX-Comp-ReleaseTime", 100.0).max(1.0),
            makeup_db: get_f32("FX-Comp-MakeupGain", 0.0),
            soft_knee: get_bool("FX-Comp-SoftKnee", true),
            auto_release: get_bool("FX-Comp-AutoRelease", false),
        });
    }

    // 8-band EQ (`FX-EQ-*` real `.a*state` schema + legacy `EQ-Point*` fallback).
    if has_prefix("FX-EQ-") || has_prefix("EQ-Point") {
        let eq_toggle = get_bool("FX-EQ-Toggle", true);
        preset.eq_enabled = eq_toggle;
        for band in 1..=8usize {
            let state_act = get_bool_opt(&format!("FX-EQ-Activated{band}"));
            let state_en = get_bool_opt(&format!("FX-EQ-Enabled{band}"));
            let legacy_act = get_bool_opt(&format!("EQ-Point{band}-Activated"))
                .or_else(|| get_bool_opt(&format!("FX-EQ-Band{band}-Enabled")));
            let active = match (state_act, state_en, legacy_act) {
                (Some(a), Some(e), _) => a && e,
                (Some(a), None, _) => a,
                (None, Some(e), _) => e,
                (None, None, Some(l)) => l,
                (None, None, None) => false,
            };
            if !active {
                continue;
            }
            let hz = get_f32_opt(&format!("FX-EQ-Freq{band}"))
                .or_else(|| get_f32_opt(&format!("EQ-Point{band}-Freq")))
                .or_else(|| get_f32_opt("FX-EQ-Freq"))
                .unwrap_or(1000.0)
                .clamp(20.0, 20_000.0);
            let gain_db = get_f32_opt(&format!("FX-EQ-Gain{band}"))
                .or_else(|| get_f32_opt(&format!("EQ-Point{band}-Gain")))
                .or_else(|| get_f32_opt("FX-EQ-Gain"))
                .unwrap_or(0.0)
                .clamp(-24.0, 24.0);
            let q = get_f32_opt(&format!("FX-EQ-Q{band}"))
                .or_else(|| get_f32_opt(&format!("EQ-Point{band}-Q")))
                .or_else(|| get_f32_opt("FX-EQ-Q"))
                .unwrap_or(1.0)
                .clamp(0.1, 20.0);
            let shape = parse_eq_shape(
                get_str(&format!("FX-EQ-FilterType{band}"))
                    .or_else(|| get_str(&format!("EQ-Point{band}-Type"))),
            );
            preset.eq_bands.push(EqBandSettings {
                enabled: true,
                shape,
                hz,
                q,
                gain_db,
            });
        }
    }

    // 6-tap Delay (`FX-Delay-*`).
    if has_prefix("FX-Delay-") {
        preset.delay = Some(parse_delay(
            &get_f32_opt,
            &get_f32,
            &get_bool_opt,
            &get_bool,
            is_state_doc,
        ));
    }

    // Reverb (`FX-Reverb-*`).
    if has_prefix("FX-Reverb-") {
        preset.reverb = Some(parse_reverb(
            &get_f32_opt,
            &get_f32,
            &get_bool,
            is_state_doc,
        ));
    }

    Ok(preset)
}

fn parse_chords(root: roxmltree::Node<'_, '_>) -> Vec<ChordVoicing> {
    let mut out = Vec::new();
    for chords_node in root
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("chords"))
    {
        for chord in chords_node
            .children()
            .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("chord"))
        {
            let id = attr_ci(chord, "ID")
                .and_then(|v| v.trim().parse::<u8>().ok())
                .unwrap_or(0);
            let pos = attr_ci(chord, "Pos")
                .and_then(|v| v.trim().parse::<u8>().ok())
                .unwrap_or(0);
            let mut frets = [-1i8; MAX_STRINGS];
            for st in chord
                .children()
                .filter(|n| n.is_element() && n.tag_name().name().eq_ignore_ascii_case("string"))
            {
                if let (Some(sid), Some(fret)) = (
                    attr_ci(st, "ID").and_then(|v| v.trim().parse::<usize>().ok()),
                    attr_ci(st, "Fret").and_then(|v| v.trim().parse::<i8>().ok()),
                ) && (1..=MAX_STRINGS).contains(&sid)
                    && let Some(slot) = frets.get_mut(sid - 1)
                {
                    *slot = fret;
                }
            }
            out.push(ChordVoicing {
                id,
                root: attr_ci(chord, "Root").unwrap_or_default().to_owned(),
                chord_type: attr_ci(chord, "Type").unwrap_or_default().to_owned(),
                pos,
                frets,
            });
        }
    }
    out
}

fn parse_eq_shape(raw: Option<&str>) -> ir::Shape {
    match raw.map(str::trim) {
        Some("0" | "HighPass" | "Locut" | "LowCut") => ir::Shape::HighPass,
        Some("1" | "LowShelf" | "Loshelf") => ir::Shape::LowShelf,
        Some("3" | "HighShelf" | "Hishelf") => ir::Shape::HighShelf,
        Some("4" | "LowPass" | "Hicut" | "HighCut") => ir::Shape::LowPass,
        _ => ir::Shape::Peak,
    }
}

fn parse_amp<'a>(
    get_str: &dyn Fn(&str) -> Option<&'a str>,
    get_f32_opt: &dyn Fn(&str) -> Option<f32>,
    get_bool: &dyn Fn(&str, bool) -> bool,
    kv: &BTreeMap<String, (String, String)>,
) -> AmpSettings {
    let type_str = get_str("AMP-Type-Index").unwrap_or_default().trim();
    let type_lower = type_str.to_ascii_lowercase();

    let (voicing, head_tag, model_name): (AmpModel, &'static str, String) =
        if !type_lower.is_empty() {
            if type_lower.contains("800") || type_lower.contains("lead") {
                (AmpModel::British, "Rock800", type_str.to_owned())
            } else if type_lower.contains("double") {
                (AmpModel::Modern, "Double", type_str.to_owned())
            } else if type_lower.contains("treble") || type_lower.contains("triple") {
                (AmpModel::Lead, "Triple", type_str.to_owned())
            } else if type_lower.contains("jazz") || type_lower.contains("jc120") {
                (AmpModel::Clean, "JC120", type_str.to_owned())
            } else if type_lower.contains("57") {
                (AmpModel::ClassA, "57D", type_str.to_owned())
            } else if type_lower.contains("65delux") {
                (AmpModel::ClassA, "65Delux", type_str.to_owned())
            } else if type_lower.contains("65") || type_lower.contains("twang") {
                (AmpModel::ClassA, "65T", type_str.to_owned())
            } else {
                (AmpModel::Clean, "Generic", type_str.to_owned())
            }
        } else if kv
            .keys()
            .any(|k| k.contains("rock800") || k.contains("lead"))
        {
            (AmpModel::British, "Rock800", "Lead 800".to_owned())
        } else if kv
            .keys()
            .any(|k| k.contains("double") || k.contains("metal"))
        {
            (AmpModel::Modern, "Double", "Metal Double".to_owned())
        } else if kv.keys().any(|k| k.contains("triple")) {
            (AmpModel::Lead, "Triple", "Metal Treble".to_owned())
        } else if kv.keys().any(|k| k.contains("57") || k.contains("tweed")) {
            (AmpModel::ClassA, "57D", "57D".to_owned())
        } else if kv.keys().any(|k| k.contains("65t")) {
            (AmpModel::ClassA, "65T", "65T".to_owned())
        } else {
            (AmpModel::Clean, "Generic", "Clean".to_owned())
        };

    let norm_10 = |v: f32| {
        if v > 1.0 {
            (v / 10.0).clamp(0.0, 1.0)
        } else {
            v.clamp(0.0, 1.0)
        }
    };

    let (channel, gain, master, bass_db, mid_db, treble_db, presence_db, overdrive, pedal_type) =
        match head_tag {
            "Rock800" => {
                let g = get_f32_opt("AMP-Rock800-Preamp")
                    .or_else(|| get_f32_opt("AMP-Gain"))
                    .map_or(0.5, norm_10);
                let m = get_f32_opt("AMP-Rock800-Master")
                    .or_else(|| get_f32_opt("AMP-Master"))
                    .map_or(0.7, norm_10);
                let b = get_f32_opt("AMP-Rock800-Bass")
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Bass"))
                    .unwrap_or(0.0);
                let mid = get_f32_opt("AMP-Rock800-Mid")
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Mid"))
                    .unwrap_or(0.0);
                let tr = get_f32_opt("AMP-Rock800-Treble")
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Treble"))
                    .unwrap_or(0.0);
                let pr = get_f32_opt("AMP-Rock800-Presence")
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Presence"))
                    .unwrap_or(0.0);
                let od = get_bool(
                    "AMP-Rock800-PreODEnabled",
                    get_bool("AMP-PreODEnabled", false),
                );
                let pt = get_str("AMP-Rock800-PreODType");
                (0u8, g, m, b, mid, tr, pr, od, pt)
            }
            "Double" | "Triple" => {
                let ch_idx = get_f32_opt(&format!("AMP-{head_tag}-ChannelIndex"))
                    .map_or(0u8, |v| v.round().clamp(0.0, 2.0) as u8);
                let ch = ch_idx + 1;
                let pfx = format!("AMP-{head_tag}-Ch{ch}");
                let g = get_f32_opt(&format!("{pfx}-Gain"))
                    .or_else(|| get_f32_opt("AMP-Gain"))
                    .map_or(0.5, norm_10);
                let m = get_f32_opt(&format!("{pfx}-Master"))
                    .or_else(|| get_f32_opt("AMP-Master"))
                    .map_or(0.7, norm_10);
                let b = get_f32_opt(&format!("{pfx}-Bass"))
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Bass"))
                    .unwrap_or(0.0);
                let mid = get_f32_opt(&format!("{pfx}-Mid"))
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Mid"))
                    .unwrap_or(0.0);
                let tr = get_f32_opt(&format!("{pfx}-Treble"))
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Treble"))
                    .unwrap_or(0.0);
                let pr = get_f32_opt(&format!("{pfx}-Presence"))
                    .map(tone_knob_to_db)
                    .or_else(|| get_f32_opt("AMP-Presence"))
                    .unwrap_or(0.0);
                let od = get_bool(
                    &format!("AMP-{head_tag}-PreODEnabled"),
                    get_bool("AMP-PreODEnabled", false),
                );
                let pt = get_str(&format!("AMP-{head_tag}-PreODType"));
                (ch_idx, g, m, b, mid, tr, pr, od, pt)
            }
            "JC120" => {
                let g = get_f32_opt("AMP-JC120-Distortion")
                    .or_else(|| get_f32_opt("AMP-JC120-Volume"))
                    .map_or(0.3, norm_10);
                let m = get_f32_opt("AMP-JC120-Master").map_or(0.7, norm_10);
                let b = get_f32_opt("AMP-JC120-Bass")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let mid = get_f32_opt("AMP-JC120-Mid")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let tr = get_f32_opt("AMP-JC120-Treble")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let od = get_bool("AMP-JC120-PreODEnabled", false);
                let pt = get_str("AMP-JC120-PreODType");
                (0, g, m, b, mid, tr, 0.0, od, pt)
            }
            "57D" => {
                let g = get_f32_opt("AMP-57D-Gain").map_or(0.4, |v| (v / 12.0).clamp(0.0, 1.0));
                let m = get_f32_opt("AMP-57D-Master").map_or(0.7, norm_10);
                let tone = get_f32_opt("AMP-57D-Tone")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let od = get_bool("AMP-57D-PreODEnabled", false);
                let pt = get_str("AMP-57D-PreODType");
                (0, g, m, 0.0, 0.0, tone, 0.0, od, pt)
            }
            "65T" => {
                let g = get_f32_opt("AMP-65T-Volume").map_or(0.5, norm_10);
                let m = get_f32_opt("AMP-65T-Master").map_or(0.7, norm_10);
                let b = get_f32_opt("AMP-65T-Bass")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let mid = get_f32_opt("AMP-65T-Mid")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let tr = get_f32_opt("AMP-65T-Treble")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let od = get_bool("AMP-65T-PreODEnabled", false);
                let pt = get_str("AMP-65T-PreODType");
                (0, g, m, b, mid, tr, 0.0, od, pt)
            }
            "65Delux" => {
                let g = get_f32_opt("AMP-65Delux-Volume").map_or(0.4, norm_10);
                let b = get_f32_opt("AMP-65Delux_Bass")
                    .or_else(|| get_f32_opt("AMP-65Delux-Bass"))
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let mid = get_f32_opt("AMP-65Delux-Mid")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let tr = get_f32_opt("AMP-65Delux-Treble")
                    .map(tone_knob_to_db)
                    .unwrap_or(0.0);
                let od = get_bool("AMP-65Delux-PreODEnabled", false);
                let pt = get_str("AMP-65Delux-PreODType");
                (0, g, 0.7, b, mid, tr, 0.0, od, pt)
            }
            _ => (
                0,
                get_f32_opt("AMP-Gain").map_or(0.5, norm_10),
                get_f32_opt("AMP-Master").map_or(0.7, norm_10),
                get_f32_opt("AMP-Bass").unwrap_or(0.0),
                get_f32_opt("AMP-Mid").unwrap_or(0.0),
                get_f32_opt("AMP-Treble").unwrap_or(0.0),
                get_f32_opt("AMP-Presence").unwrap_or(0.0),
                get_bool("AMP-PreODEnabled", false),
                None,
            ),
        };

    let pedal = parse_active_pedal(pedal_type, get_f32_opt);

    AmpSettings {
        enabled: get_bool("AMP-Enabled", true),
        voicing,
        model_name,
        channel,
        gain,
        master,
        bass_db,
        mid_db,
        treble_db,
        presence_db,
        overdrive,
        pedal,
    }
}

fn parse_active_pedal(
    pedal_type: Option<&str>,
    get_f32_opt: &dyn Fn(&str) -> Option<f32>,
) -> Option<PedalSettings> {
    let raw = pedal_type?.trim();
    let lower = raw.to_ascii_lowercase();
    let (prefix, kind) = match lower.as_str() {
        "delux" | "0" => ("Pedal-Delux", "Delux"),
        "champ" | "1" => ("Pedal-Champ", "Champ"),
        "ts808" | "808" | "2" => ("Pedal-808", "808"),
        "bosshm2" | "hm2" => ("Pedal-HM2", "HM2"),
        "mt2" | "bossmt2" | "3" => ("Pedal-MT2", "MT2"),
        _ => return None,
    };
    let drive_raw = get_f32_opt(&format!("{prefix}-Drive"))
        .or_else(|| get_f32_opt(&format!("{prefix}-Dist")))?;
    let level_raw = get_f32_opt(&format!("{prefix}-Level")).unwrap_or(5.0);
    let tone_raw = get_f32_opt(&format!("{prefix}-Tone")).unwrap_or(5.0);
    Some(PedalSettings {
        kind: kind.to_owned(),
        drive: (drive_raw / 10.0).clamp(0.0, 1.0),
        level: (level_raw / 10.0).clamp(0.0, 1.0),
        tone: (tone_raw / 10.0).clamp(0.0, 1.0),
        bass_db: get_f32_opt(&format!("{prefix}-Bass")).unwrap_or(0.0),
        mid_db: get_f32_opt(&format!("{prefix}-Mid")).unwrap_or(0.0),
        mid_freq_hz: get_f32_opt(&format!("{prefix}-MidFreq")).unwrap_or(600.0),
        treble_db: get_f32_opt(&format!("{prefix}-Treble")).unwrap_or(0.0),
    })
}

fn parse_cabinet<'a>(
    get_str: &dyn Fn(&str) -> Option<&'a str>,
    get_f32: &dyn Fn(&str, f32) -> f32,
    get_bool: &dyn Fn(&str, bool) -> bool,
) -> CabinetSettings {
    let parse_chan = |slot: &str, default_gain: f32, default_mute: bool| -> CabinetChannel {
        let pan_raw = get_f32(&format!("AMP-Cabinet {slot} Pan"), 0.0);
        let pan = if pan_raw.abs() > 1.0 {
            (pan_raw / 100.0).clamp(-1.0, 1.0)
        } else {
            pan_raw.clamp(-1.0, 1.0)
        };
        CabinetChannel {
            model_name: get_str(&format!("AMP-Cabinet {slot} Index"))
                .unwrap_or_default()
                .to_owned(),
            gain: get_f32(&format!("AMP-Cabinet {slot} Gain"), default_gain).clamp(0.0, 2.0),
            pan,
            mute: get_bool(&format!("AMP-Cabinet {slot} Mute"), default_mute),
            solo: get_bool(&format!("AMP-Cabinet {slot} Solo"), false),
            inverted: get_bool(&format!("AMP-Cabinet {slot} Inverted"), false),
        }
    };

    let mic1 = parse_chan("Mic1", 1.0, false);
    let mic2 = parse_chan("Mic2", 0.5, false);
    let room = parse_chan("Room", 0.25, false);
    let di = parse_chan("DI", 0.0, true);

    let raw_model = get_str("AMP-Cabinet Type Index").unwrap_or("4x12-60B");
    let model = cabinet_model_id(raw_model);
    let pan_raw = get_f32("AMP-Cabinet Pan", 0.0);
    let pan = if pan_raw.abs() > 1.0 {
        (pan_raw / 100.0).clamp(-1.0, 1.0)
    } else {
        pan_raw.clamp(-1.0, 1.0)
    };
    let air = if room.mute && !room.solo {
        0.0
    } else {
        room.gain.clamp(0.0, 1.0)
    };

    CabinetSettings {
        enabled: !get_bool("AMP-Cabinet Mute", false),
        model,
        model_name: raw_model.to_owned(),
        size: 1.0,
        air,
        bass_db: 0.0,
        treble_db: 0.0,
        master: get_f32("AMP-Cabinet Master", 0.8).clamp(0.0, 2.0),
        pan,
        mic1,
        mic2,
        room,
        di,
        di_delay_ms: get_f32("AMP-Cabinet DI Delay", 0.0).clamp(0.0, 50.0),
    }
}

fn parse_delay(
    get_f32_opt: &dyn Fn(&str) -> Option<f32>,
    get_f32: &dyn Fn(&str, f32) -> f32,
    get_bool_opt: &dyn Fn(&str) -> Option<bool>,
    get_bool: &dyn Fn(&str, bool) -> bool,
    is_state_doc: bool,
) -> DelaySettings {
    let enabled = get_bool("FX-Delay-Toggle", get_bool("FX-Delay-Enabled", false));
    let bpm_sync = get_bool("FX-Delay-BPMSync", false);
    let bpm = get_f32("FX-Delay-BPM", 120.0).clamp(30.0, 300.0);
    let raw_grid = get_f32("FX-Delay-Grid", if is_state_doc { 4.0 } else { 0.5 });
    let grid = raw_grid.round().clamp(1.0, 16.0) as u8;

    let mut taps = Vec::new();
    for tap in 1..=6usize {
        let act = get_bool_opt(&format!("FX-Delay-Activated{tap}"));
        let en = get_bool_opt(&format!("FX-Delay-Enabled{tap}"));
        let tap_enabled = match (act, en) {
            (Some(a), Some(e)) => a && e,
            (Some(a), None) => a,
            (None, Some(e)) => e,
            (None, None) => false,
        };
        let Some(time_steps) = get_f32_opt(&format!("FX-Delay-Time{tap}")) else {
            continue;
        };
        let fb_raw = get_f32(&format!("FX-Delay-Feedback{tap}"), 30.0);
        let feedback = if fb_raw > 1.0 {
            (fb_raw / 100.0).clamp(0.0, 0.95)
        } else {
            fb_raw.clamp(0.0, 0.95)
        };
        let pan_raw = get_f32(&format!("FX-Delay-Pan{tap}"), 0.0);
        let pan = if pan_raw.abs() > 1.0 {
            (pan_raw / 100.0).clamp(-1.0, 1.0)
        } else {
            pan_raw.clamp(-1.0, 1.0)
        };
        let low_cut_hz =
            get_f32(&format!("FX-Delay-Lowcut-Freq{tap}"), 120.0).clamp(20.0, 20_000.0);
        let high_cut_hz =
            get_f32(&format!("FX-Delay-Highcut-Freq{tap}"), 6000.0).clamp(20.0, 20_000.0);
        let volume_db = get_f32(&format!("FX-Delay-VolumeGain{tap}"), 0.0).clamp(-36.0, 12.0);
        taps.push(DelayTap {
            enabled: tap_enabled,
            time_steps: time_steps.max(0.25),
            feedback,
            pan,
            volume_db,
            low_cut_hz,
            high_cut_hz,
        });
    }

    let primary_tap = taps.iter().find(|t| t.enabled).or_else(|| taps.first());

    let (beats, time_ms, feedback, low_cut_hz, high_cut_hz, pan) = if let Some(tap) = primary_tap {
        // Ample Grid=3 => triplet eighth (3 per beat), Grid=4 => sixteenth (4 per beat).
        let steps_per_beat = f32::from(grid.max(1));
        let b = (tap.time_steps / steps_per_beat).clamp(0.0625, 8.0);
        let ms = ((60_000.0 / bpm) * b).clamp(1.0, 4000.0);
        (
            b,
            ms,
            tap.feedback,
            tap.low_cut_hz,
            tap.high_cut_hz,
            tap.pan,
        )
    } else {
        let b = raw_grid.clamp(0.0625, 8.0);
        let ms = get_f32("FX-Delay-Time", 350.0).clamp(1.0, 4000.0);
        let fb_raw = get_f32("FX-Delay-Feedback", 0.3);
        let fb = if fb_raw > 1.0 {
            (fb_raw / 100.0).clamp(0.0, 0.95)
        } else {
            fb_raw.clamp(0.0, 0.95)
        };
        let lc = get_f32("FX-Delay-Lowcut-Freq", 120.0).clamp(20.0, 20_000.0);
        let hc = get_f32("FX-Delay-Highcut-Freq", 6000.0).clamp(20.0, 20_000.0);
        let p = get_f32("FX-Delay-Pan", 0.0).clamp(-1.0, 1.0);
        (b, ms, fb, lc, hc, p)
    };

    let (send, send_db) = parse_send_level(
        get_f32("FX-Delay-Send", if is_state_doc { -18.0 } else { 0.25 }),
        is_state_doc,
    );

    DelaySettings {
        enabled,
        time_ms,
        bpm_sync,
        beats,
        bpm,
        grid,
        feedback,
        low_cut_hz,
        high_cut_hz,
        pan,
        send,
        send_db,
        taps,
    }
}

fn parse_reverb(
    get_f32_opt: &dyn Fn(&str) -> Option<f32>,
    get_f32: &dyn Fn(&str, f32) -> f32,
    get_bool: &dyn Fn(&str, bool) -> bool,
    is_state_doc: bool,
) -> ReverbSettings {
    let enabled = get_bool("FX-Reverb-Toggle", get_bool("FX-Reverb-Enabled", true));
    let raw_size = get_f32("FX-Reverb-Size", if is_state_doc { 100.0 } else { 0.6 });
    let size = if raw_size > 1.0 {
        (raw_size / 100.0).clamp(0.0, 1.0)
    } else {
        raw_size.clamp(0.0, 1.0)
    };
    let ir_type = get_f32("FX-Reverb-IRType", 2.0).round().clamp(0.0, 7.0) as u8;
    let default_seconds = match ir_type {
        0 => 1.1,
        1 => 1.6,
        2 => 2.2,
        _ => 3.0,
    } * (0.5 + 0.5 * size);
    let seconds = get_f32_opt("FX-Reverb-Time")
        .unwrap_or(default_seconds)
        .clamp(0.1, 20.0);
    let (send, send_db) = parse_send_level(
        get_f32("FX-Reverb-Send", if is_state_doc { -15.0 } else { 0.25 }),
        is_state_doc,
    );

    ReverbSettings {
        enabled,
        seconds,
        size,
        predelay_ms: get_f32("FX-Reverb-PreDelay", 0.0).clamp(0.0, 500.0),
        high_cut_hz: get_f32("FX-Reverb-HighCut", 8000.0).clamp(200.0, 20_000.0),
        low_shelf_db: get_f32("FX-Reverb-BassGain", 0.0).clamp(-24.0, 24.0),
        treble_db: get_f32("FX-Reverb-TrebleGain", 0.0).clamp(-24.0, 24.0),
        ir_type,
        send,
        send_db,
    }
}

fn inline_fx(kind: ir::EffectKind) -> Option<ir::Effect> {
    Some(ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    })
}

fn tap_delay_time(delay: &DelaySettings, tap: &DelayTap) -> ir::DelayTime {
    let steps_per_beat = f32::from(delay.grid.max(1));
    let beats = (tap.time_steps / steps_per_beat).clamp(0.0625, 8.0);
    if delay.bpm_sync {
        ir::DelayTime::Beats(beats)
    } else {
        ir::DelayTime::Ms(((60_000.0 / delay.bpm) * beats).clamp(1.0, 4000.0))
    }
}

/// Translates [`Preset`] FX settings into `ir::Instrument` inserts and sends.
pub fn apply_fx(preset: &Preset, inst: &mut ir::Instrument) {
    inst.output.volume_db = preset.master_volume_db;
    inst.output.pan = preset.master_pan;

    if !preset.fx_enabled {
        return;
    }

    if let Some(amp) = &preset.amp
        && amp.enabled
    {
        if amp.overdrive {
            let (drive, level, tone) = amp.pedal.as_ref().map_or_else(
                || ((amp.gain * 6.0).max(0.8), 1.0, 0.5),
                |p| {
                    (
                        (p.drive * 6.0).max(0.8),
                        (0.75 + p.level * 0.6).clamp(0.5, 1.5),
                        p.tone.clamp(0.0, 1.0),
                    )
                },
            );
            inst.inserts
                .push(inline_fx(ir::EffectKind::Overdrive(ir::Overdrive {
                    split_hz: [250.0, 1200.0, 4500.0],
                    smooth_hz: [350.0, 1400.0 + tone * 2200.0, 2200.0 + tone * 7600.0],
                    drive,
                    mix: 1.0,
                    level,
                    curve: std::borrow::Cow::Borrowed(&[]),
                })));
            if let Some(p) = &amp.pedal
                && (p.bass_db.abs() > 0.1 || p.mid_db.abs() > 0.1 || p.treble_db.abs() > 0.1)
            {
                let mut bands = [ir::Bell::FLAT; 4];
                if p.bass_db.abs() > 0.1 {
                    bands[0] = ir::Bell {
                        shape: ir::Shape::LowShelf,
                        hz: 120.0,
                        q: 0.7,
                        gain_db: p.bass_db,
                    };
                }
                if p.mid_db.abs() > 0.1 {
                    bands[1] = ir::Bell {
                        shape: ir::Shape::Peak,
                        hz: p.mid_freq_hz.clamp(200.0, 5000.0),
                        q: 1.2,
                        gain_db: p.mid_db,
                    };
                }
                if p.treble_db.abs() > 0.1 {
                    bands[2] = ir::Bell {
                        shape: ir::Shape::HighShelf,
                        hz: 4000.0,
                        q: 0.7,
                        gain_db: p.treble_db,
                    };
                }
                inst.inserts.push(inline_fx(ir::EffectKind::Eq(bands)));
            }
        }
        // Calibrate normalized 0..1 Ample amp knobs onto `ir::AmpStack`'s real
        // preamp/master gain domain (matching `kontakt-effects/src/amps.rs`),
        // so high-gain metal/rock amps drive authentically and sit in a healthy
        // -8..-2 dBFS window rather than starving at -25..-35 dBFS.
        let (voicing, preamp_gain, master) = match amp.voicing {
            AmpModel::Clean => (
                ir::AmpVoicing::CleanCombo,
                1.4 * 6.0_f32.powf(amp.gain - 0.5),
                (0.75 + amp.master * 0.75).clamp(0.4, 1.6),
            ),
            AmpModel::ClassA => (
                ir::AmpVoicing::ClassACombo,
                1.8 * 8.0_f32.powf(amp.gain - 0.5),
                (0.75 + amp.master * 0.75).clamp(0.4, 1.6),
            ),
            AmpModel::British => (
                ir::AmpVoicing::BritishHighGain,
                3.5 * 8.0_f32.powf(amp.gain - 0.5),
                (0.8 + amp.master * 0.8).clamp(0.45, 1.7),
            ),
            AmpModel::Lead => (
                ir::AmpVoicing::LeadHighGain,
                6.0 * 6.0_f32.powf(amp.gain - 0.5),
                (0.85 + amp.master * 0.85).clamp(0.5, 1.8),
            ),
            AmpModel::Modern => (
                ir::AmpVoicing::ModernHighGain,
                12.0 * 6.0_f32.powf(amp.gain - 0.5),
                (0.85 + amp.master * 0.85).clamp(0.5, 1.8),
            ),
        };
        inst.inserts
            .push(inline_fx(ir::EffectKind::AmpStack(ir::AmpStack {
                voicing,
                preamp_gain,
                alt_preamp_gain: preamp_gain,
                drive: amp.gain,
                master,
                bass_db: amp.bass_db,
                mid_db: amp.mid_db,
                mid_hz: 750.0,
                treble_db: amp.treble_db,
                presence_db: amp.presence_db,
                resonance_db: 0.0,
                tone_cut_hz: 10_000.0,
                tremolo_hz: 0.0,
                tremolo_depth: 0.0,
                geq_gain_db: 0.0,
                high_gain: matches!(amp.voicing, AmpModel::Modern | AmpModel::Lead),
                bright: false,
                low_boost: false,
                high_boost: false,
                geq_enabled: false,
                mono: false,
                geq_db: [0.0; 9],
            })));
    }

    if let Some(cab) = &preset.cabinet
        && cab.enabled
    {
        // Compensate cabinet IR spectral attenuation so amp+cab chains match dry level cleanly.
        let cab_out = (cab.master * 1.45).clamp(0.2, 2.0);
        inst.inserts.push(Some(ir::Effect {
            kind: ir::EffectKind::Cabinet(ir::Cabinet {
                model: cab.model,
                size: cab.size,
                air: cab.air,
                bass_db: cab.bass_db,
                treble_db: cab.treble_db,
            }),
            bypass: false,
            output: cab_out,
            dry: 0.0,
        }));
    }

    if let Some(comp) = &preset.compressor
        && comp.enabled
    {
        inst.inserts
            .push(inline_fx(ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: comp.threshold_db,
                ratio: comp.ratio,
                knee_db: if comp.soft_knee { 6.0 } else { 0.0 },
                attack_ms: comp.attack_ms,
                release_ms: comp.release_ms,
                makeup_db: comp.makeup_db,
                makeup_slope: 0.0,
                mix: 1.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                detector: if comp.auto_release {
                    ir::Detector::Bus { auto_release: true }
                } else {
                    ir::Detector::Input
                },
                sidechain_hz: None,
                sidechain_bus: None,
            })));
    }

    if preset.eq_enabled && !preset.eq_bands.is_empty() {
        for chunk in preset.eq_bands.chunks(4) {
            let mut bands = [ir::Bell::FLAT; 4];
            for (dst, src) in bands.iter_mut().zip(chunk.iter()) {
                *dst = ir::Bell {
                    shape: src.shape,
                    hz: src.hz,
                    q: src.q,
                    gain_db: src.gain_db,
                };
            }
            inst.inserts.push(inline_fx(ir::EffectKind::Eq(bands)));
        }
    }

    let mut send_levels = [0.0f32; 8];
    let mut has_sends = false;

    if let Some(delay) = &preset.delay
        && delay.enabled
        && delay.send > 0.001
    {
        let slot = inst.sends.len();
        if slot < 8 {
            if let Some(level) = send_levels.get_mut(slot) {
                *level = delay.send;
            }
            has_sends = true;
            let active_taps: Vec<&DelayTap> = delay.taps.iter().filter(|t| t.enabled).collect();
            if let [t0, t1, ..] = active_taps.as_slice() {
                let (tap_l, tap_r) = if t0.pan <= t1.pan {
                    (*t0, *t1)
                } else {
                    (*t1, *t0)
                };
                inst.sends
                    .push(inline_fx(ir::EffectKind::DualDelay(ir::DualDelay {
                        predelay_l: ir::DelayTime::Ms(0.0),
                        predelay_r: ir::DelayTime::Ms(0.0),
                        time_l: tap_delay_time(delay, tap_l),
                        time_r: tap_delay_time(delay, tap_r),
                        feedback_l: tap_l.feedback,
                        feedback_r: tap_r.feedback,
                        cross_feedback: 0.0,
                        level_l: kontra_format::math::db_to_gain(tap_l.volume_db).clamp(0.0, 2.0),
                        level_r: kontra_format::math::db_to_gain(tap_r.volume_db).clamp(0.0, 2.0),
                        width: (tap_r.pan - tap_l.pan).abs().clamp(0.25, 1.0),
                    })));
            } else {
                let time = if delay.bpm_sync {
                    ir::DelayTime::Beats(delay.beats)
                } else {
                    ir::DelayTime::Ms(delay.time_ms)
                };
                let fb = delay.feedback;
                let tap_gain = active_taps.first().map_or(1.0, |t| {
                    kontra_format::math::db_to_gain(t.volume_db).clamp(0.0, 2.0)
                });
                inst.sends.push(Some(ir::Effect {
                    kind: ir::EffectKind::Delay(ir::Delay {
                        time,
                        depth_ms: 0.0,
                        second_head: false,
                        input: ir::IDENTITY,
                        feedback: [[fb, 0.0], [0.0, fb]],
                        output: [
                            [1.0 - delay.pan.max(0.0), 0.0],
                            [0.0, 1.0 + delay.pan.min(0.0)],
                        ],
                        damping_hz: delay.high_cut_hz,
                        low_cut_hz: delay.low_cut_hz,
                        steep_low_cut: false,
                        body: std::borrow::Cow::Borrowed(&[]),
                        triangle_s: None,
                        shape: std::borrow::Cow::Borrowed(&[]),
                        noise: [0.0, 0.0],
                        high_shelf: None,
                        spread_ms: 0.0,
                        rate: ir::Rate::Hz(0.5),
                        phase: 0.0,
                        direct: 0.0,
                    }),
                    bypass: false,
                    output: tap_gain,
                    dry: 0.0,
                }));
            }
        }
    }

    if let Some(rev) = &preset.reverb
        && rev.enabled
        && rev.send > 0.001
    {
        let slot = inst.sends.len();
        if slot < 8 {
            if let Some(level) = send_levels.get_mut(slot) {
                *level = rev.send;
            }
            has_sends = true;
            inst.sends
                .push(inline_fx(ir::EffectKind::Reverb(ir::Reverb {
                    seconds: rev.seconds,
                    size: rev.size,
                    network: None,
                    damping: 0.4,
                    diffusion: 0.7,
                    predelay_ms: rev.predelay_ms,
                    high_cut_hz: rev.high_cut_hz,
                    low_shelf_db: rev.low_shelf_db,
                    stereo: 1.0,
                    modulation_ms: 0.0,
                    modulation_hz: 0.5,
                })));
        }
    }

    if has_sends {
        inst.inserts
            .push(inline_fx(ir::EffectKind::Sends(send_levels)));
    }
}
