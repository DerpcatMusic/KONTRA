//! Parser and IR translator for Ample Sound presets (`.aspreset`, `.amp`, `.xml`
//! — either plain UTF-8 XML or JUCE-base64 wrapped) and built-in FX rack
//! parameters (Amp, Cabinet, Compressor, EQ, Delay, Reverb, Mic Mix, Capo).

use std::collections::BTreeMap;
use std::path::Path;

use kontra_ir as ir;

use crate::juce_b64;

/// Parsed Ample Sound preset / FX state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preset {
    pub name: String,
    pub master_volume_db: f32,
    pub master_pan: f32,
    pub capo_semitones: i8,
    pub doubling_enabled: bool,
    pub doubling_width: f32,
    pub mic_gains_db: BTreeMap<String, f32>,
    pub amp: Option<AmpSettings>,
    pub cabinet: Option<CabinetSettings>,
    pub compressor: Option<CompressorSettings>,
    pub eq_bands: Vec<EqBandSettings>,
    pub delay: Option<DelaySettings>,
    pub reverb: Option<ReverbSettings>,
    pub library_hint: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AmpSettings {
    pub enabled: bool,
    pub voicing: AmpModel,
    pub gain: f32,
    pub master: f32,
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
    pub presence_db: f32,
    pub overdrive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmpModel {
    Clean,
    British,
    Modern,
    ClassA,
    Lead,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CabinetSettings {
    pub enabled: bool,
    pub model: u8,
    pub size: f32,
    pub air: f32,
    pub bass_db: f32,
    pub treble_db: f32,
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelaySettings {
    pub enabled: bool,
    pub time_ms: f32,
    pub bpm_sync: bool,
    pub beats: f32,
    pub feedback: f32,
    pub low_cut_hz: f32,
    pub high_cut_hz: f32,
    pub pan: f32,
    pub send: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbSettings {
    pub enabled: bool,
    pub seconds: f32,
    pub size: f32,
    pub predelay_ms: f32,
    pub high_cut_hz: f32,
    pub low_shelf_db: f32,
    pub send: f32,
}

/// Returns `true` if `head` looks like an Ample preset XML payload.
#[must_use]
pub fn looks_like_preset(head: &[u8]) -> bool {
    looks_like_preset_header(head, false)
}

/// Returns `true` if `head` looks like an Ample preset XML payload, optionally
/// accepting a short `<?xml` prefix when the file already carries a known
/// Ample preset extension (`.aspreset`, `.amp`, `.acpf`).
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
        "FX-Comp-",
        "FX-EQ-",
        "FX-Delay-",
        "FX-Reverb-",
        "AMP-",
        "M-Capo",
        "AmplePreset",
        "<ACPF",
    ]
    .iter()
    .any(|tok| text.contains(tok))
    {
        return true;
    }
    // `Registry::sniff_file` supplies 64 bytes; for JUCE-base64 `.acpf`/`.aspreset`/`.amp`
    // files that decodes ~39–44 bytes (`<?xml version="1.0" encoding="UTF-8"?>...`).
    with_ample_ext && text.trim_start().starts_with("<?xml")
}

/// Parses an Ample Sound preset file (`.aspreset`, `.amp`, `.xml`).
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

/// Parses an Ample Sound preset XML document into [`Preset`].
///
/// # Errors
/// Returns [`crate::dbconfig::ParseError`] if XML is malformed.
pub fn parse_xml(xml: &str) -> Result<Preset, crate::dbconfig::ParseError> {
    let doc = roxmltree::Document::parse(xml)?;
    let root = doc.root_element();
    let mut kv = BTreeMap::<String, String>::new();

    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        for attr in node.attributes() {
            kv.insert(attr.name().to_owned(), attr.value().to_owned());
        }
        if let (Some(id), Some(val)) = (
            node.attribute("id").or_else(|| node.attribute("name")),
            node.attribute("value").or_else(|| node.attribute("val")),
        ) {
            kv.insert(id.to_owned(), val.to_owned());
        }
    }

    let get_f32 = |key: &str, default: f32| -> f32 {
        kv.get(key)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(default)
    };
    let get_bool = |key: &str, default: bool| -> bool {
        kv.get(key).map_or(default, |v| {
            v == "1" || v.eq_ignore_ascii_case("true") || v.parse::<f32>().is_ok_and(|x| x >= 0.5)
        })
    };

    let mut preset = Preset {
        name: root
            .attribute("name")
            .or_else(|| root.attribute("Name"))
            .unwrap_or_default()
            .to_owned(),
        master_volume_db: get_f32("M-Master Vol", 0.0),
        master_pan: get_f32("M-Pan", 0.0).clamp(-1.0, 1.0),
        capo_semitones: get_f32("M-Capo", 0.0).round().clamp(-12.0, 24.0) as i8,
        doubling_enabled: get_bool("M-Doubling Tog", false),
        doubling_width: get_f32("M-Doubling Wid", 0.5).clamp(0.0, 1.0),
        library_hint: kv
            .get("Library")
            .or_else(|| kv.get("InstDir"))
            .or_else(|| kv.get("DBName"))
            .cloned(),
        ..Preset::default()
    };

    for (k, v) in &kv {
        if (k.starts_with("M-Mic") || k.ends_with("MicGainC"))
            && let Ok(val) = v.parse::<f32>()
            && val.is_finite()
        {
            preset.mic_gains_db.insert(k.clone(), val);
        }
    }

    if kv.keys().any(|k| k.starts_with("AMP-")) {
        let model = if kv
            .keys()
            .any(|k| k.contains("Rock800") || k.contains("Lead"))
        {
            AmpModel::British
        } else if kv
            .keys()
            .any(|k| k.contains("Double") || k.contains("Metal"))
        {
            AmpModel::Modern
        } else if kv.keys().any(|k| k.contains("57") || k.contains("Tweed")) {
            AmpModel::ClassA
        } else {
            AmpModel::Clean
        };
        preset.amp = Some(AmpSettings {
            enabled: get_bool("AMP-Enabled", true),
            voicing: model,
            gain: get_f32("AMP-Gain", 0.5).clamp(0.0, 1.0),
            master: get_f32("AMP-Master", 0.7).clamp(0.0, 1.0),
            bass_db: get_f32("AMP-Bass", 0.0),
            mid_db: get_f32("AMP-Mid", 0.0),
            treble_db: get_f32("AMP-Treble", 0.0),
            presence_db: get_f32("AMP-Presence", 0.0),
            overdrive: get_bool("AMP-PreODEnabled", false),
        });
        if kv.keys().any(|k| k.starts_with("AMP-Cabinet")) {
            preset.cabinet = Some(CabinetSettings {
                enabled: !get_bool("AMP-Cabinet Mute", false),
                model: get_f32("AMP-Cabinet Type Index", 0.0)
                    .round()
                    .clamp(0.0, 15.0) as u8,
                size: 1.0,
                air: get_f32("AMP-Cabinet Room Gain", 0.25).clamp(0.0, 1.0),
                bass_db: 0.0,
                treble_db: 0.0,
            });
        }
    }

    if kv.keys().any(|k| k.starts_with("FX-Comp-")) {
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

    if kv
        .keys()
        .any(|k| k.starts_with("FX-EQ-") || k.starts_with("EQ-Point"))
    {
        for band in 1..=8 {
            let active = get_bool(&format!("EQ-Point{band}-Activated"), false)
                || get_bool(&format!("FX-EQ-Band{band}-Enabled"), false);
            if !active && band > 1 {
                continue;
            }
            let hz = get_f32(
                &format!("EQ-Point{band}-Freq"),
                get_f32("FX-EQ-Freq", 1000.0),
            )
            .clamp(20.0, 20_000.0);
            let gain_db = get_f32(&format!("EQ-Point{band}-Gain"), get_f32("FX-EQ-Gain", 0.0))
                .clamp(-24.0, 24.0);
            let q = get_f32(&format!("EQ-Point{band}-Q"), get_f32("FX-EQ-Q", 1.0)).clamp(0.1, 20.0);
            let shape = match kv.get(&format!("EQ-Point{band}-Type")).map(String::as_str) {
                Some("LowShelf" | "Loshelf") => ir::Shape::LowShelf,
                Some("HighShelf" | "Hishelf") => ir::Shape::HighShelf,
                Some("HighPass" | "Locut") => ir::Shape::HighPass,
                Some("LowPass" | "Hicut") => ir::Shape::LowPass,
                _ => ir::Shape::Peak,
            };
            if active || gain_db.abs() > 0.01 {
                preset.eq_bands.push(EqBandSettings {
                    enabled: true,
                    shape,
                    hz,
                    q,
                    gain_db,
                });
            }
        }
    }

    if kv.keys().any(|k| k.starts_with("FX-Delay-")) {
        preset.delay = Some(DelaySettings {
            enabled: get_bool("FX-Delay-Toggle", get_bool("FX-Delay-Enabled", false)),
            time_ms: get_f32("FX-Delay-Time", 350.0).clamp(1.0, 4000.0),
            bpm_sync: get_bool("FX-Delay-BPMSync", false),
            beats: get_f32("FX-Delay-Grid", 0.5).clamp(0.0625, 8.0),
            feedback: get_f32("FX-Delay-Feedback", 0.3).clamp(0.0, 0.95),
            low_cut_hz: get_f32("FX-Delay-Lowcut-Freq", 120.0).clamp(20.0, 20_000.0),
            high_cut_hz: get_f32("FX-Delay-Highcut-Freq", 6000.0).clamp(20.0, 20_000.0),
            pan: get_f32("FX-Delay-Pan", 0.0).clamp(-1.0, 1.0),
            send: get_f32("FX-Delay-Send", 0.25).clamp(0.0, 1.0),
        });
    }

    if kv.keys().any(|k| k.starts_with("FX-Reverb-")) {
        preset.reverb = Some(ReverbSettings {
            enabled: get_bool("FX-Reverb-Enabled", true),
            seconds: get_f32("FX-Reverb-Time", 1.8).clamp(0.1, 20.0),
            size: get_f32("FX-Reverb-Size", 0.6).clamp(0.0, 1.0),
            predelay_ms: get_f32("FX-Reverb-PreDelay", 15.0).clamp(0.0, 500.0),
            high_cut_hz: get_f32("FX-Reverb-HighCut", 8000.0).clamp(200.0, 20_000.0),
            low_shelf_db: get_f32("FX-Reverb-BassGain", 0.0).clamp(-24.0, 24.0),
            send: get_f32("FX-Reverb-Send", 0.25).clamp(0.0, 1.0),
        });
    }

    Ok(preset)
}

/// Translates [`Preset`] FX settings into `ir::Instrument` inserts and sends.
pub fn apply_fx(preset: &Preset, inst: &mut ir::Instrument) {
    inst.output.volume_db = preset.master_volume_db;
    inst.output.pan = preset.master_pan;

    if let Some(amp) = &preset.amp
        && amp.enabled
    {
        if amp.overdrive {
            inst.inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Overdrive(ir::Overdrive {
                    split_hz: [250.0, 1200.0, 4500.0],
                    smooth_hz: [400.0, 2500.0, 6000.0],
                    drive: (amp.gain * 8.0).max(0.5),
                    mix: 1.0,
                    level: 1.0,
                    curve: std::borrow::Cow::Borrowed(&[]),
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
        }
        let voicing = match amp.voicing {
            AmpModel::Clean => ir::AmpVoicing::CleanCombo,
            AmpModel::British => ir::AmpVoicing::BritishHighGain,
            AmpModel::Modern => ir::AmpVoicing::ModernHighGain,
            AmpModel::ClassA => ir::AmpVoicing::ClassACombo,
            AmpModel::Lead => ir::AmpVoicing::LeadHighGain,
        };
        inst.inserts.push(Some(ir::Effect {
            kind: ir::EffectKind::AmpStack(ir::AmpStack {
                voicing,
                preamp_gain: amp.gain,
                alt_preamp_gain: amp.gain,
                drive: amp.gain,
                master: amp.master,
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
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
    }

    if let Some(cab) = &preset.cabinet
        && cab.enabled
    {
        inst.inserts.push(Some(ir::Effect {
            kind: ir::EffectKind::Cabinet(ir::Cabinet {
                model: cab.model,
                size: cab.size,
                air: cab.air,
                bass_db: cab.bass_db,
                treble_db: cab.treble_db,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
    }

    if let Some(comp) = &preset.compressor
        && comp.enabled
    {
        inst.inserts.push(Some(ir::Effect {
            kind: ir::EffectKind::Compressor(ir::Compressor {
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
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
    }

    if !preset.eq_bands.is_empty() {
        for chunk in preset.eq_bands.chunks(4) {
            let flat = ir::Bell {
                shape: ir::Shape::Peak,
                hz: 1000.0,
                q: 1.0,
                gain_db: 0.0,
            };
            let mut bands = [flat; 4];
            for (dst, src) in bands.iter_mut().zip(chunk.iter()) {
                *dst = ir::Bell {
                    shape: src.shape,
                    hz: src.hz,
                    q: src.q,
                    gain_db: src.gain_db,
                };
            }
            inst.inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Eq(bands),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
        }
    }

    let mut send_levels = [0.0f32; 8];
    let mut has_sends = false;

    if let Some(delay) = &preset.delay
        && delay.enabled
        && delay.send > 0.0
    {
        let slot = inst.sends.len();
        if slot < 8 {
            if let Some(level) = send_levels.get_mut(slot) {
                *level = delay.send;
            }
            has_sends = true;
            let time = if delay.bpm_sync {
                ir::DelayTime::Beats(delay.beats)
            } else {
                ir::DelayTime::Ms(delay.time_ms)
            };
            let fb = delay.feedback;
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
                output: 1.0,
                dry: 0.0,
            }));
        }
    }

    if let Some(rev) = &preset.reverb
        && rev.enabled
        && rev.send > 0.0
    {
        let slot = inst.sends.len();
        if slot < 8 {
            if let Some(level) = send_levels.get_mut(slot) {
                *level = rev.send;
            }
            has_sends = true;
            inst.sends.push(Some(ir::Effect {
                kind: ir::EffectKind::Reverb(ir::Reverb {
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
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
        }
    }

    if has_sends {
        inst.inserts.push(Some(ir::Effect {
            kind: ir::EffectKind::Sends(send_levels),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
    }
}
