//! Host loaders for Kontakt 8 MIDI Tools presets and Leap (`.nkl`) loop kits.
//!
//! Parses `.nkl` descriptors (JSON, XML, or NI binary container fallback) into
//! [`LeapKitDescriptor`] and installs pre-allocated RT-safe [`LeapRuntime`] and
//! [`ToolsChain`] configurations onto [`kontra_engine::Engine`].

use std::fmt;
use std::path::Path;

use kontra_engine::{
    ArpDirection, ArpTool, ChordMode, ChordsTool, Engine, LeapPerfFx, LeapRuntime, MidiToolKind,
    ToolsChain,
};

/// Default white-key trigger notes for the 16 Leap loop slots (`C3..D5`).
const WHITE_KEYS: [u8; 16] = [
    48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74,
];

/// Default black-key trigger notes for Leap performance FX (`C#3..A#4`).
const BLACK_KEYS: [u8; 10] = [49, 51, 54, 56, 58, 61, 63, 66, 68, 70];

/// Errors returned when loading a Leap `.nkl` kit or MIDI Tools preset.
#[derive(Debug)]
pub enum K8ToolsError {
    Io(std::io::Error),
    InvalidFormat(String),
}

impl fmt::Display for K8ToolsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error reading Kontakt 8 tool/Leap file: {e}"),
            Self::InvalidFormat(msg) => write!(f, "invalid Kontakt 8 tool/Leap format: {msg}"),
        }
    }
}

impl std::error::Error for K8ToolsError {}

impl From<std::io::Error> for K8ToolsError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

/// Parsed Leap loop slot descriptor from a `.nkl` kit.
#[derive(Clone, Debug, PartialEq)]
pub struct LeapSlotDescriptor {
    pub slot_index: usize,
    pub name: String,
    pub trigger_key: u8,
    pub target_note: u8,
    pub root_bpm: f32,
    pub transpose_semitones: i8,
    pub gain: f32,
    pub reverse: bool,
    pub loop_enabled: bool,
}

/// Parsed Leap performance FX key descriptor from a `.nkl` kit.
#[derive(Clone, Debug, PartialEq)]
pub struct LeapFxDescriptor {
    pub trigger_key: u8,
    pub fx: LeapPerfFx,
}

/// Complete parsed Kontakt 8 Leap (`.nkl`) kit descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct LeapKitDescriptor {
    pub name: String,
    pub root_bpm: f32,
    pub loops: Vec<LeapSlotDescriptor>,
    pub fx: Vec<LeapFxDescriptor>,
}

impl LeapKitDescriptor {
    /// Compiles this descriptor into a pre-allocated, RT-safe [`LeapRuntime`].
    #[must_use]
    pub fn compile_runtime(&self) -> LeapRuntime {
        let mut rt = LeapRuntime::new();
        rt.active = true;
        rt.kit_name.set(&self.name);
        rt.root_bpm = self.root_bpm.max(20.0);
        for desc in &self.loops {
            if let Some(slot) = rt.slots.get_mut(desc.slot_index) {
                slot.name.set(&desc.name);
                slot.trigger_key = desc.trigger_key;
                slot.target_note = desc.target_note;
                slot.root_bpm = desc.root_bpm.max(20.0);
                slot.transpose_semitones = desc.transpose_semitones;
                slot.gain = desc.gain.clamp(0.0, 2.0);
                slot.reverse = desc.reverse;
                slot.loop_enabled = desc.loop_enabled;
                slot.assigned = true;
            }
        }
        for (i, fxd) in self.fx.iter().enumerate() {
            let idx = rt
                .fx_keys
                .iter()
                .position(|k| k.trigger_key == fxd.trigger_key)
                .unwrap_or(i);
            if let Some(slot) = rt.fx_keys.get_mut(idx) {
                slot.trigger_key = fxd.trigger_key;
                slot.fx = fxd.fx;
            }
        }
        rt
    }
}

/// Parses a Kontakt 8 Leap `.nkl` kit from raw bytes (JSON, XML, or NI binary
/// container with embedded JSON/XML or loop metadata).
pub fn load_nkl_bytes(bytes: &[u8]) -> Result<LeapKitDescriptor, K8ToolsError> {
    if bytes.is_empty() {
        return Err(K8ToolsError::InvalidFormat("empty .nkl payload".into()));
    }
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();

    if trimmed.starts_with('{') {
        return parse_nkl_json(trimmed);
    }
    if trimmed.starts_with('<') {
        return parse_nkl_xml(trimmed);
    }

    // Binary NI container fallback: locate embedded JSON or XML descriptor.
    if let Some(start) = text.find("{\"")
        && let Some(end) = text.rfind('}')
        && end > start
        && let Some(slice) = text.get(start..=end)
        && let Ok(kit) = parse_nkl_json(slice)
    {
        return Ok(kit);
    }
    if let Some(start) = text.find("<LeapKit")
        && let Some(end) = text.rfind("</LeapKit>")
        && let Some(slice) = text.get(start..(end + "</LeapKit>".len()))
        && let Ok(kit) = parse_nkl_xml(slice)
    {
        return Ok(kit);
    }

    // Generic NI binary `.nkl` header (`NI` / `NKL` magic): extract loop slot names.
    if bytes.len() >= 4
        && (bytes.starts_with(b"NKL") || bytes.starts_with(b"NI") || bytes.starts_with(b"/\\"))
    {
        return parse_nkl_ni_binary(bytes);
    }

    Err(K8ToolsError::InvalidFormat(
        "unrecognized .nkl Leap container format".into(),
    ))
}

/// Reads and parses a `.nkl` Leap kit from disk.
pub fn load_nkl_file(path: &Path) -> Result<LeapKitDescriptor, K8ToolsError> {
    let bytes = std::fs::read(path)?;
    load_nkl_bytes(&bytes)
}

/// Installs a compiled Leap kit onto `engine`.
pub fn install_leap_on_engine(engine: &mut Engine, kit: &LeapKitDescriptor) {
    *engine.leap_mut() = kit.compile_runtime();
}

/// Parses a JSON Kontakt 8 MIDI Tools chain preset and compiles it into [`ToolsChain`].
pub fn load_tools_preset_json(json: &str) -> Result<ToolsChain, K8ToolsError> {
    let val: serde_json::Value = serde_json::from_str(json)
        .map_err(|e| K8ToolsError::InvalidFormat(format!("invalid tools JSON: {e}")))?;
    let slots = val
        .get("slots")
        .or_else(|| val.get("tools"))
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| K8ToolsError::InvalidFormat("tools preset missing `slots` array".into()))?;

    let mut chain = ToolsChain::new();
    for (idx, item) in slots.iter().enumerate().take(4) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let kind = obj
            .get("type")
            .or_else(|| obj.get("kind"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        match kind.as_str() {
            "chords" | "chord" => {
                let mode = match obj
                    .get("mode")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("triad")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "seventh" | "7th" => ChordMode::Seventh,
                    "ninth" | "9th" => ChordMode::Ninth,
                    "power" => ChordMode::Power,
                    "sus2" => ChordMode::Sus2,
                    "sus4" => ChordMode::Sus4,
                    _ => ChordMode::Triad,
                };
                let mut tool = ChordsTool::new(mode);
                if let Some(inv) = obj.get("inversion").and_then(serde_json::Value::as_u64) {
                    tool.inversion = inv.min(3) as u8;
                }
                if let Some(vel) = obj
                    .get("velocity_scale")
                    .and_then(serde_json::Value::as_f64)
                {
                    tool.velocity_scale = vel as f32;
                }
                if let Some(f) = obj
                    .get("follow_global_scale")
                    .and_then(serde_json::Value::as_bool)
                {
                    tool.follow_global_scale = f;
                }
                chain.set_slot(idx, MidiToolKind::Chords(tool));
            }
            "arp" | "phrases" | "phrase" => {
                let dir = match obj
                    .get("direction")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("up")
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "down" => ArpDirection::Down,
                    "updown" | "up_down" => ArpDirection::UpDown,
                    "pattern" | "phrase" => ArpDirection::Pattern,
                    _ => ArpDirection::Up,
                };
                let rate = obj
                    .get("rate_beats")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.25) as f32;
                let mut tool = ArpTool::new(dir, rate);
                if let Some(gate) = obj.get("gate").and_then(serde_json::Value::as_f64) {
                    tool.gate = gate as f32;
                }
                if let Some(oct) = obj.get("octaves").and_then(serde_json::Value::as_u64) {
                    tool.octaves = oct.clamp(1, 4) as u8;
                }
                if let Some(arr) = obj.get("pattern").and_then(serde_json::Value::as_array) {
                    let offsets: Vec<i8> = arr
                        .iter()
                        .filter_map(|v| v.as_i64().map(|n| n.clamp(-36, 36) as i8))
                        .collect();
                    if !offsets.is_empty() {
                        tool.set_phrase_pattern(&offsets);
                    }
                }
                chain.set_slot(idx, MidiToolKind::PhrasesArp(tool));
            }
            "transpose" | "quantize" | "transpose_quantize" => {
                let mut tq = kontra_engine::MidiToolKind::TransposeQuantize(Default::default());
                if let MidiToolKind::TransposeQuantize(ref mut inner) = tq {
                    if let Some(st) = obj.get("semitones").and_then(serde_json::Value::as_i64) {
                        inner.transpose_semitones = st.clamp(-48, 48) as i8;
                    }
                    if let Some(q) = obj
                        .get("quantize_to_scale")
                        .and_then(serde_json::Value::as_bool)
                    {
                        inner.quantize_to_scale = q;
                    }
                }
                chain.set_slot(idx, tq);
            }
            _ => {}
        }
    }
    Ok(chain)
}

/// Installs a compiled MIDI Tools chain onto `engine`.
pub fn install_tools_on_engine(engine: &mut Engine, chain: ToolsChain) {
    *engine.tools_chain_mut() = chain;
}

fn parse_nkl_json(text: &str) -> Result<LeapKitDescriptor, K8ToolsError> {
    let val: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| K8ToolsError::InvalidFormat(format!("invalid .nkl JSON: {e}")))?;
    let name = val
        .get("name")
        .or_else(|| val.get("kit_name"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("Leap Kit")
        .to_owned();
    let root_bpm = val
        .get("bpm")
        .or_else(|| val.get("root_bpm"))
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(120.0) as f32;

    let mut loops = Vec::new();
    if let Some(arr) = val
        .get("loops")
        .or_else(|| val.get("slots"))
        .and_then(serde_json::Value::as_array)
    {
        for (i, item) in arr.iter().enumerate().take(16) {
            let slot_index = item
                .get("slot")
                .and_then(serde_json::Value::as_u64)
                .map_or(i, |s| (s as usize).min(15));
            let default_white = WHITE_KEYS.get(slot_index).copied().unwrap_or(48);
            let trigger_key = item
                .get("key")
                .or_else(|| item.get("trigger_key"))
                .and_then(serde_json::Value::as_u64)
                .map_or(default_white, |k| (k as u8).min(127));
            let target_note = item
                .get("target_note")
                .and_then(serde_json::Value::as_u64)
                .map_or(trigger_key, |k| (k as u8).min(127));
            loops.push(LeapSlotDescriptor {
                slot_index,
                name: item
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("Loop")
                    .to_owned(),
                trigger_key,
                target_note,
                root_bpm: item
                    .get("bpm")
                    .and_then(serde_json::Value::as_f64)
                    .map_or(root_bpm, |b| b as f32),
                transpose_semitones: item
                    .get("transpose")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0)
                    .clamp(-36, 36) as i8,
                gain: item
                    .get("gain")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0) as f32,
                reverse: item
                    .get("reverse")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                loop_enabled: item
                    .get("loop")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true),
            });
        }
    }

    let mut fx = Vec::new();
    if let Some(arr) = val.get("fx").and_then(serde_json::Value::as_array) {
        for (i, item) in arr.iter().enumerate().take(BLACK_KEYS.len()) {
            let default_black = BLACK_KEYS.get(i).copied().unwrap_or(49);
            let trigger_key = item
                .get("key")
                .and_then(serde_json::Value::as_u64)
                .map_or(default_black, |k| (k as u8).min(127));
            let fx_type = item
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("none");
            let parsed = parse_fx_kind(
                fx_type,
                item.get("cutoff_hz").and_then(serde_json::Value::as_f64),
                item.get("division_beats")
                    .or_else(|| item.get("division"))
                    .and_then(serde_json::Value::as_f64),
                item.get("semitones").and_then(serde_json::Value::as_i64),
                item.get("duty").and_then(serde_json::Value::as_f64),
                item.get("rate_hz").and_then(serde_json::Value::as_f64),
            );
            fx.push(LeapFxDescriptor {
                trigger_key,
                fx: parsed,
            });
        }
    }

    Ok(LeapKitDescriptor {
        name,
        root_bpm,
        loops,
        fx,
    })
}

fn parse_nkl_xml(text: &str) -> Result<LeapKitDescriptor, K8ToolsError> {
    let name = xml_attr(text, "LeapKit", "name").unwrap_or_else(|| "Leap XML Kit".to_owned());
    let root_bpm = xml_attr(text, "LeapKit", "bpm")
        .and_then(|s| s.parse::<f32>().ok())
        .unwrap_or(120.0);
    let mut loops = Vec::new();
    let mut fx = Vec::new();

    for (i, tag) in xml_elements(text, "Loop").into_iter().enumerate().take(16) {
        let slot_index = attr_in_tag(&tag, "slot")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(i)
            .min(15);
        let default_white = WHITE_KEYS.get(slot_index).copied().unwrap_or(48);
        let trigger_key = attr_in_tag(&tag, "key")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(default_white)
            .min(127);
        let target_note = attr_in_tag(&tag, "target_note")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(trigger_key)
            .min(127);
        loops.push(LeapSlotDescriptor {
            slot_index,
            name: attr_in_tag(&tag, "name").unwrap_or_else(|| format!("Loop {}", slot_index + 1)),
            trigger_key,
            target_note,
            root_bpm: attr_in_tag(&tag, "bpm")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(root_bpm),
            transpose_semitones: attr_in_tag(&tag, "transpose")
                .and_then(|s| s.parse::<i8>().ok())
                .unwrap_or(0),
            gain: attr_in_tag(&tag, "gain")
                .and_then(|s| s.parse::<f32>().ok())
                .unwrap_or(1.0),
            reverse: attr_in_tag(&tag, "reverse").is_some_and(|v| v == "true" || v == "1"),
            loop_enabled: !attr_in_tag(&tag, "loop").is_some_and(|v| v == "false" || v == "0"),
        });
    }

    for (i, tag) in xml_elements(text, "PerfFx")
        .into_iter()
        .enumerate()
        .take(BLACK_KEYS.len())
    {
        let default_black = BLACK_KEYS.get(i).copied().unwrap_or(49);
        let trigger_key = attr_in_tag(&tag, "key")
            .and_then(|s| s.parse::<u8>().ok())
            .unwrap_or(default_black)
            .min(127);
        let kind = attr_in_tag(&tag, "type").unwrap_or_default();
        let parsed = parse_fx_kind(
            &kind,
            attr_in_tag(&tag, "cutoff_hz").and_then(|s| s.parse::<f64>().ok()),
            attr_in_tag(&tag, "division").and_then(|s| s.parse::<f64>().ok()),
            attr_in_tag(&tag, "semitones").and_then(|s| s.parse::<i64>().ok()),
            attr_in_tag(&tag, "duty").and_then(|s| s.parse::<f64>().ok()),
            attr_in_tag(&tag, "rate_hz").and_then(|s| s.parse::<f64>().ok()),
        );
        fx.push(LeapFxDescriptor {
            trigger_key,
            fx: parsed,
        });
    }

    Ok(LeapKitDescriptor {
        name,
        root_bpm,
        loops,
        fx,
    })
}

fn parse_nkl_ni_binary(bytes: &[u8]) -> Result<LeapKitDescriptor, K8ToolsError> {
    // Extract printable ASCII strings (length >= 3) from the binary NI container as loop names.
    let mut strings = Vec::new();
    let mut cur = String::new();
    for &b in bytes {
        if (0x20..=0x7E).contains(&b) {
            cur.push(b as char);
        } else {
            if cur.len() >= 3 && cur != "NKL" && cur != "NKI" {
                strings.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= 3 {
        strings.push(cur);
    }
    let name = strings
        .first()
        .cloned()
        .unwrap_or_else(|| "NI Leap Kit".to_owned());
    let mut loops = Vec::new();
    for (i, label) in strings.iter().skip(1).take(16).enumerate() {
        let key = WHITE_KEYS.get(i).copied().unwrap_or(48);
        loops.push(LeapSlotDescriptor {
            slot_index: i,
            name: label.clone(),
            trigger_key: key,
            target_note: key,
            root_bpm: 120.0,
            transpose_semitones: 0,
            gain: 1.0,
            reverse: false,
            loop_enabled: true,
        });
    }
    Ok(LeapKitDescriptor {
        name,
        root_bpm: 120.0,
        loops,
        fx: Vec::new(),
    })
}

fn parse_fx_kind(
    kind: &str,
    cutoff_hz: Option<f64>,
    division: Option<f64>,
    semitones: Option<i64>,
    duty: Option<f64>,
    rate_hz: Option<f64>,
) -> LeapPerfFx {
    match kind.to_ascii_lowercase().as_str() {
        "reverse" => LeapPerfFx::Reverse,
        "half_speed" | "halfspeed" => LeapPerfFx::HalfSpeed,
        "double_speed" | "doublespeed" => LeapPerfFx::DoubleSpeed,
        "pitch" | "pitch_shift" | "pitch_up" | "pitch_down" => LeapPerfFx::PitchShift {
            semitones: semitones.unwrap_or(7).clamp(-24, 24) as i8,
        },
        "filter" | "filter_sweep" | "lowpass" => LeapPerfFx::FilterSweep {
            cutoff_hz: cutoff_hz.unwrap_or(600.0) as f32,
        },
        "stutter" | "repeat" => LeapPerfFx::Stutter {
            division_beats: division.unwrap_or(0.25) as f32,
        },
        "gate" | "trance_gate" => LeapPerfFx::Gate {
            duty: duty.unwrap_or(0.35) as f32,
            rate_hz: rate_hz.unwrap_or(8.0) as f32,
        },
        _ => LeapPerfFx::None,
    }
}

fn xml_elements(xml: &str, tag: &str) -> Vec<String> {
    let needle = format!("<{tag}");
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(rel) = xml.get(cursor..).and_then(|s| s.find(&needle)) {
        let start = cursor + rel;
        let Some(end_rel) = xml.get(start..).and_then(|s| s.find('>')) else {
            break;
        };
        if let Some(el) = xml.get(start..=(start + end_rel)) {
            out.push(el.to_owned());
        }
        cursor = start + end_rel + 1;
    }
    out
}

fn xml_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let el = xml_elements(xml, tag).into_iter().next()?;
    attr_in_tag(&el, attr)
}

fn attr_in_tag(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = tag.get(start..)?;
    let end = rest.find('"')?;
    rest.get(..end).map(str::to_owned)
}
