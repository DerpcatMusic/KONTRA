//! Translator from Ample Sound `*_DBConfig.cf` (+ `attack-*.dat`, sibling
//! mic perspectives, and optional `.a*state` / `.acpf` presets) into
//! [`ir::Instrument`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::path::PathBuf;

use kontra_format::Notes;
use kontra_ir as ir;

use crate::ascf::{self, BlockHeader, SAMPLE_RATE_HZ};
use crate::dbconfig::{AttackMap, CycleRecord, DbConfig, GroupRecord, SampleRecord, TuneMap};
use crate::guitar::{self, Articulation, KeyswitchSlot};
use crate::preset::{self, MAX_STRINGS, Preset, SoundMode};

/// Default per-group polyphonic headroom (dB) matching Ample Sound's engine
/// gain staging: raw `.ascf` string samples are peak-normalized near `-1.2` to
/// `-2.5 dBFS` (`0.70..0.88`), so 5–6 simultaneous chord strings clip by up to
/// `+4.8 dBFS` at unity gain.
const DEFAULT_POLY_HEADROOM_DB: f32 = -6.0;

/// Group headroom (dB) when an active AmpStack/Cabinet preset is loaded
/// (the amp's tube saturation & cabinet naturally compress peaks).
const AMP_CHAIN_HEADROOM_DB: f32 = -5.0;

/// Measured pre-attack preroll (~49 ms at 44.1 kHz) shared across Ample Sound
/// libraries (`AGM`, `AGVC`, `AMH`) when `attack-*.dat` is absent (`AGM_Library`).
const FALLBACK_PREROLL_FRAMES: u64 = 2_160;

/// Minimum sample length (200 ms @ 44.1 kHz) required before applying the
/// fallback pre-attack trim so short synthetic unit-test fixtures are untouched.
const MIN_REAL_SAMPLE_FRAMES: u64 = 8_820;

/// Musical base attenuation trims (dB) for auxiliary noise layers so `Rel`
/// release clicks and `Res` sympathetic resonance sit naturally below the
/// plucked string rather than droning at `-6 dB`.
const REL_BASE_TRIM_DB: f32 = -10.0;
const RES_BASE_TRIM_DB: f32 = -16.0;
const FA_BASE_TRIM_DB: f32 = -3.0;

/// Default envelope release (seconds) for sustaining guitar articulations when
/// `DBConfig.cf` specifies a choppy 50 ms release and no preset overrides it.
const DEFAULT_SUSTAIN_RELEASE_S: f32 = 0.200;

/// One decoded DBConfig together with its library directory, transient map, and tuning table.
#[derive(Clone, Debug)]
pub struct ConfigLayer {
    pub dir: PathBuf,
    pub config: DbConfig,
    pub attacks: AttackMap,
    pub tunes: TuneMap,
}

/// Optional translation overrides (from `LoadOptions::overrides` or callers).
#[derive(Clone, Debug, Default)]
pub struct TranslateOptions {
    /// Global semitone capo shift (applied to playable zone key ranges + root notes).
    pub capo: i8,
    /// Explicitly supplied capo override (takes precedence over preset `M-Capo`).
    pub capo_override: Option<i8>,
    /// Selected acoustic playing mode (`"fg"`, `"pk"`, or `"st"`).
    pub play_mode: Option<String>,
    /// Selected electric pickup override (`"bridge"`, `"neck"`, or `"both"`).
    pub pickup: Option<String>,
    /// Keyboard polyphonic mode (`true`, default) vs strict 1-voice-per-string Guitar mode (`false`).
    pub keyboard_mode: Option<bool>,
    /// Stereo microphone decoding mode (`MS1`, `MS2`, `AB`, `Mono`, `Stereo`).
    pub sound_mode: Option<SoundMode>,
    /// Pre-attack sample start offset in milliseconds (`0..=50`, default `35.0`).
    pub start_time_ms: Option<f32>,
    /// Pitch-bend wheel range in semitones (default `2.0`).
    pub bend_range: Option<f32>,
    /// Base vibrato depth (`0.0..=1.0`, CC1 always modulates on top).
    pub vibrato_depth: Option<f32>,
    /// Per-string detune overrides in semitones (`index 0` = String 1 .. `index 8` = String 9).
    pub string_tuners: [Option<i8>; MAX_STRINGS],
    /// Left-hand fretboard position bias (`0` = open/lowest fret, `1..=15` = prefer frets `>= fret_pos`).
    pub fret_pos: u8,
    /// Optional linear gain trim for release noise (`Rel*`).
    pub rel_gain: Option<f32>,
    /// Optional linear gain trim for sympathetic string resonance (`Res*`).
    pub res_gain: Option<f32>,
    /// Optional linear gain trim for attack noise layer (`FA*`).
    pub fa_gain: Option<f32>,
    /// Optional linear gain trim for fret noise (`FR*`).
    pub fr_gain: Option<f32>,
    /// Optional toggle for fret noise (`M-Fret Sound`).
    pub fret_sound: Option<bool>,
    /// Optional stereo width (`0.0..=1.0`, `0.5` = natural unity).
    pub stereo_width: Option<f32>,
    /// Optional preset FX/tuning to apply on top of the library.
    pub preset: Option<Preset>,
    /// When `true`, skip the initial pick transient using `attack-*.dat` as `Zone::start`.
    pub skip_attack_transient: bool,
}

fn normalize_play_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "fg" | "finger" => Some("fg"),
        "pk" | "pick" => Some("pk"),
        "st" | "strum" | "stereo" => Some("st"),
        _ => None,
    }
}

fn parse_override_f32(overrides: &BTreeMap<String, String>, key: &str) -> Option<f32> {
    overrides
        .get(key)
        .and_then(|s| s.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
}

impl TranslateOptions {
    /// Builds translation options from `kontra_format::LoadOptions::overrides`.
    #[must_use]
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> Self {
        let capo_override = overrides
            .get("capo")
            .and_then(|s| s.trim().parse::<i8>().ok())
            .map(|c| c.clamp(-12, 24));
        let capo = capo_override.unwrap_or(0);
        let play_mode = overrides
            .get("play_mode")
            .and_then(|s| normalize_play_mode(s))
            .map(str::to_owned);
        let pickup = overrides
            .get("pickup")
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), "bridge" | "neck" | "both"));
        let keyboard_mode = overrides
            .get("keyboard_mode")
            .or_else(|| overrides.get("play_style"))
            .map(|v| {
                let l = v.trim().to_ascii_lowercase();
                !matches!(l.as_str(), "0" | "false" | "off" | "guitar" | "instrument")
            });
        let sound_mode = overrides
            .get("sound_mode")
            .and_then(|s| SoundMode::parse(s));
        let start_time_ms =
            parse_override_f32(overrides, "start_time_ms").map(|v| v.clamp(0.0, 50.0));
        let bend_range = parse_override_f32(overrides, "bend_range").map(|v| v.clamp(1.0, 24.0));
        let vibrato_depth = parse_override_f32(overrides, "vibrato")
            .or_else(|| parse_override_f32(overrides, "vibrato_depth"))
            .map(|v| v.clamp(0.0, 1.0));
        let mut string_tuners = [None; MAX_STRINGS];
        for s in 1..=MAX_STRINGS {
            let val = overrides
                .get(&format!("str_{s}_tuner"))
                .or_else(|| overrides.get(&format!("Str {s} Tuner")))
                .and_then(|v| v.trim().parse::<i8>().ok())
                .map(|v| v.clamp(-12, 12));
            if let Some(slot) = string_tuners.get_mut(s - 1) {
                *slot = val;
            }
        }
        let fret_pos = overrides
            .get("fret_pos")
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0)
            .clamp(0, 15);
        let skip_attack_transient = overrides
            .get("sample_start_mode")
            .is_some_and(|v| v.eq_ignore_ascii_case("post_attack") || v == "1");
        let rel_gain = parse_override_f32(overrides, "rel_gain").map(|v| v.clamp(0.0, 2.0));
        let res_gain = parse_override_f32(overrides, "res_gain").map(|v| v.clamp(0.0, 2.0));
        let fa_gain = parse_override_f32(overrides, "fa_gain").map(|v| v.clamp(0.0, 2.0));
        let fr_gain = parse_override_f32(overrides, "fr_gain").map(|v| v.clamp(0.0, 2.0));
        let fret_sound = overrides.get("fret_sound").map(|v| {
            let t = v.trim();
            t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("on")
        });
        let stereo_width = parse_override_f32(overrides, "width").map(|v| {
            if v > 1.0 {
                (v / 100.0).clamp(0.0, 1.0)
            } else {
                v.clamp(0.0, 1.0)
            }
        });

        Self {
            capo,
            capo_override,
            play_mode,
            pickup,
            keyboard_mode,
            sound_mode,
            start_time_ms,
            bend_range,
            vibrato_depth,
            string_tuners,
            fret_pos,
            rel_gain,
            res_gain,
            fa_gain,
            fr_gain,
            fret_sound,
            stereo_width,
            preset: None,
            skip_attack_transient,
        }
    }
}

/// Resolved per-articulation noise/layer gain trims.
#[derive(Clone, Copy, Debug)]
struct MechanicsTrims {
    rel_gain: f32,
    res_gain: f32,
    fa_gain: f32,
    fr_gain: f32,
    fret_sound: bool,
}

impl MechanicsTrims {
    fn from_opts(opts: &TranslateOptions) -> Self {
        let p = opts.preset.as_ref();
        Self {
            rel_gain: opts
                .rel_gain
                .or_else(|| p.map(|pr| pr.release_gain))
                .unwrap_or(1.0)
                .clamp(0.0, 2.0),
            res_gain: opts
                .res_gain
                .or_else(|| p.map(|pr| pr.resonance_gain))
                .unwrap_or(1.0)
                .clamp(0.0, 2.0),
            fa_gain: opts
                .fa_gain
                .or_else(|| p.map(|pr| pr.attack_gain))
                .unwrap_or(1.0)
                .clamp(0.0, 2.0),
            fr_gain: opts
                .fr_gain
                .or_else(|| p.map(|pr| pr.fret_noise_gain))
                .unwrap_or(1.0)
                .clamp(0.0, 2.0),
            fret_sound: opts
                .fret_sound
                .or_else(|| p.map(|pr| pr.fret_sound_enabled))
                .unwrap_or(true),
        }
    }

    fn trim_for(self, art: Articulation) -> Option<f32> {
        match art {
            Articulation::ReleaseNoise => Some(self.rel_gain),
            Articulation::Resonance => Some(self.res_gain),
            Articulation::AttackLayer => Some(self.fa_gain),
            Articulation::FretNoise => Some(if self.fret_sound { self.fr_gain } else { 0.0 }),
            _ => None,
        }
    }
}

/// Translates one or more [`ConfigLayer`] perspectives of an Ample Sound library
/// into a validated [`ir::Instrument`].
pub fn translate_layers(
    instrument_name: String,
    source_path: Option<PathBuf>,
    library_path: Option<PathBuf>,
    layers: &[ConfigLayer],
    opts: &TranslateOptions,
    notes: &mut Notes,
) -> ir::Instrument {
    let mut inst = ir::Instrument {
        name: instrument_name,
        source_path,
        library_path,
        voices: 64,
        steal: ir::Steal::Oldest,
        steal_released_first: true,
        steal_fade_ms: 8.0,
        ..ir::Instrument::DEFAULT
    };

    let capo = opts
        .capo_override
        .or_else(|| opts.preset.as_ref().map(|p| p.capo_semitones))
        .unwrap_or(opts.capo)
        .clamp(-12, 24);

    let mut string_tuners = opts
        .preset
        .as_ref()
        .map_or([0i8; MAX_STRINGS], |p| p.string_tuners);
    for (dst, ov) in string_tuners.iter_mut().zip(opts.string_tuners.iter()) {
        if let Some(v) = ov {
            *dst = (*v).clamp(-12, 12);
        }
    }

    let effective_play_mode = opts
        .play_mode
        .as_deref()
        .and_then(normalize_play_mode)
        .or_else(|| {
            opts.preset
                .as_ref()
                .and_then(|p| p.lib_mode.as_deref())
                .and_then(normalize_play_mode)
        })
        .or_else(|| {
            opts.preset
                .as_ref()
                .and_then(|p| p.db_name.as_deref())
                .and_then(|db| {
                    let l = db.to_ascii_lowercase();
                    if l.ends_with("fg") {
                        Some("fg")
                    } else if l.ends_with("pk") {
                        Some("pk")
                    } else if l.ends_with("st") {
                        Some("st")
                    } else {
                        None
                    }
                })
        });

    let trims = MechanicsTrims::from_opts(opts);
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum VoicePlayMode {
        Instrument,
        Keyboard,
        Solo,
    }
    let voice_play_mode = match opts.keyboard_mode {
        Some(true) => VoicePlayMode::Keyboard,
        Some(false) => VoicePlayMode::Instrument,
        None => match opts.preset.as_ref().filter(|p| p.play_mode_explicit) {
            Some(p) if p.play_mode_index == 0 => VoicePlayMode::Instrument,
            Some(p) if p.play_mode_index == 2 => VoicePlayMode::Solo,
            _ => VoicePlayMode::Keyboard,
        },
    };
    let start_time_ms = opts
        .start_time_ms
        .or_else(|| opts.preset.as_ref().map(|p| p.start_time_ms))
        .unwrap_or(35.0)
        .clamp(0.0, 50.0);
    let bend_range = opts
        .bend_range
        .or_else(|| opts.preset.as_ref().map(|p| p.bend_range_semitones))
        .unwrap_or(2.0)
        .clamp(1.0, 24.0);
    let vibrato_depth = opts
        .vibrato_depth
        .or_else(|| opts.preset.as_ref().map(|p| p.vibrato_depth))
        .unwrap_or(0.0)
        .clamp(0.0, 1.0);
    let env_spec = EnvelopeSpec {
        attack_s: opts
            .preset
            .as_ref()
            .map(|p| (p.attack_time_ms / 1000.0).clamp(0.0, 0.5)),
        decay_s: opts
            .preset
            .as_ref()
            .filter(|p| p.sustain_db < -0.05)
            .map(|p| (p.decay_time_ms / 1000.0).clamp(0.001, 10.0)),
        sustain: opts
            .preset
            .as_ref()
            .filter(|p| p.sustain_db < -0.05)
            .map(|p| kontra_format::math::db_to_gain_floor(p.sustain_db, -90.0).clamp(0.0, 1.0)),
        release_s: opts.preset.as_ref().map_or(DEFAULT_SUSTAIN_RELEASE_S, |p| {
            // Avoid choppy 50 ms default note-off cuts unless user intentionally goes ultra-short.
            (p.release_time_ms / 1000.0).clamp(0.12, 5.0)
        }),
        res_release_s: opts
            .preset
            .as_ref()
            .map_or(0.4, |p| p.res_release_s.clamp(0.05, 5.0)),
    };

    let has_active_amp = opts
        .preset
        .as_ref()
        .is_some_and(|p| p.fx_enabled && p.amp.as_ref().is_some_and(|a| a.enabled));
    let base_headroom_db = if has_active_amp {
        AMP_CHAIN_HEADROOM_DB
    } else {
        DEFAULT_POLY_HEADROOM_DB
    };

    // 1. Determine active vs mutually-exclusive playing-mode layers BEFORE scanning
    //    `.ascf` headers so muted playing-mode siblings (`AGMFg`/`AGMSt` when Pick is active)
    //    do not waste disk I/O or pin gigabytes of unreachable sample RAM.
    let mut muted_layers = resolve_muted_playing_mode_layers(layers, effective_play_mode);

    // On multi-pickup electric libraries (e.g. AGVC Bridge + Neck), pick a single active
    // pickup by default (preset `Lib` or Bridge on dry loads) so dry loads don't sum
    // Bridge + Neck into phasey dual-DI, while keeping both buses available for live blending.
    let has = |pickup| {
        layers
            .iter()
            .any(|l| guitar::pickup(&l.config.db_name) == Some(pickup))
    };
    if has("bridge") && has("neck") {
        let selected = opts
            .pickup
            .as_deref()
            .or_else(|| opts.preset.as_ref()?.lib_mode.as_deref())
            .unwrap_or("bridge")
            .trim();
        if !selected.eq_ignore_ascii_case("both") {
            let muted = if selected.eq_ignore_ascii_case("neck") {
                "bridge"
            } else {
                "neck"
            };
            for (layer, mute) in layers.iter().zip(&mut muted_layers) {
                *mute |= guitar::pickup(&layer.config.db_name) == Some(muted);
            }
        }
    }

    let skip_layer_samples: Vec<bool> = layers
        .iter()
        .enumerate()
        .map(|(idx, layer)| {
            muted_layers.get(idx).copied().unwrap_or(false)
                && guitar::is_playing_mode_layer(&layer.config.db_name)
        })
        .collect();

    // 2. Scan `.ascf` block headers lazily via `ReadAt` (only for active / non-skipped layers).
    let block_cache = scan_referenced_blocks(layers, &skip_layer_samples, notes);

    // 3. Determine pitched note bounds (accounting for capo + per-string detunes)
    //    to choose non-colliding low keyswitch octave (`24` or `12`) and high-octave FX base.
    let min_pitched_note = layers
        .iter()
        .flat_map(|l| l.config.samples.iter())
        .filter(|s| s.root_note > 0)
        .map(|s| {
            let tuner = string_tuner_for_group(&s.group_name, &string_tuners);
            shift_note(s.note_range_left.min(s.note_range_right), capo + tuner)
        })
        .min()
        .unwrap_or(40);
    let max_pitched_note = layers
        .iter()
        .flat_map(|l| l.config.samples.iter())
        .filter(|s| s.root_note > 0)
        .map(|s| {
            let tuner = string_tuner_for_group(&s.group_name, &string_tuners);
            shift_note(s.note_range_left.max(s.note_range_right), capo + tuner)
        })
        .max()
        .unwrap_or(88);
    let ks_base = guitar::keyswitch_base_note(min_pitched_note);
    let fx_base = max_pitched_note.saturating_add(1).clamp(89, 127);

    // 4. Collect distinct keyswitch slots used across all layers.
    let used_slots: BTreeSet<KeyswitchSlot> = layers
        .iter()
        .flat_map(|l| l.config.groups.iter())
        .filter_map(|g| guitar::classify_group(&g.name).articulation.keyswitch())
        .collect();
    if used_slots.contains(&KeyswitchSlot::Sustain) {
        inst.default_keyswitch = Some(ks_base + KeyswitchSlot::Sustain.offset());
    } else if let Some(&first) = used_slots.iter().next() {
        inst.default_keyswitch = Some(ks_base + first.offset());
    }

    // 5. Create per-(perspective, string) VoiceGroups + 1 shared choke group.
    //    Keyboard Mode (default) allows full chord polyphony (`voices: 12`,
    //    `per_note: true`, `per_key: Some(1)`) so chords like `C4-E4-G4` never
    //    self-steal; Guitar Mode (`keyboard_mode=0`) preserves 1-voice-per-string monophony.
    let max_string = layers
        .iter()
        .flat_map(|l| l.config.groups.iter())
        .filter_map(|g| guitar::classify_group(&g.name).string)
        .max()
        .unwrap_or(6);
    let string_stride = usize::from(max_string);
    let layer_count = layers.len().max(1);
    for layer_idx in 0..layer_count {
        for _s in 1..=max_string {
            inst.voice_groups.push(match voice_play_mode {
                VoicePlayMode::Keyboard => ir::VoiceGroup {
                    voices: 12,
                    steal: ir::Steal::Oldest,
                    prefer_released: true,
                    fade_ms: 8.0,
                    exclusive: None,
                    per_note: true,
                    legato: false,
                    returns: false,
                    per_key: Some(1),
                    quieter_only: false,
                    release: false,
                },
                VoicePlayMode::Instrument => ir::VoiceGroup {
                    voices: 1,
                    steal: ir::Steal::Oldest,
                    prefer_released: true,
                    fade_ms: 5.0,
                    exclusive: None,
                    per_note: false,
                    legato: false,
                    returns: false,
                    per_key: None,
                    quieter_only: false,
                    release: false,
                },
                VoicePlayMode::Solo => ir::VoiceGroup {
                    voices: 1,
                    steal: ir::Steal::Oldest,
                    prefer_released: true,
                    fade_ms: 5.0,
                    exclusive: u8::try_from(layer_idx + 1).ok(),
                    per_note: false,
                    legato: true,
                    returns: false,
                    per_key: None,
                    quieter_only: false,
                    release: false,
                },
            });
        }
    }
    let choke_vg_idx = inst.voice_groups.len();
    inst.voice_groups.push(ir::VoiceGroup {
        voices: 4,
        steal: ir::Steal::Oldest,
        prefer_released: true,
        fade_ms: 5.0,
        exclusive: None,
        per_note: false,
        legato: false,
        returns: false,
        per_key: None,
        quieter_only: false,
        release: false,
    });

    // 6. Build one `ir::Bus` per perspective layer, with proper Mid/Side decoding
    //    on acoustic dual-mic libraries (`AGM`: Ch0 = Mid, Ch1 = Side -> `L = M + S`, `R = M - S`)
    //    and without misrouting `AGMCm` ("Common") as Mic 1!
    let is_acoustic_ms = layers
        .iter()
        .any(|l| guitar::is_playing_mode_layer(&l.config.db_name));
    let effective_width = opts
        .stereo_width
        .or_else(|| opts.preset.as_ref().map(|p| p.stereo_width))
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let sound_mode = opts
        .sound_mode
        .or_else(|| opts.preset.as_ref().and_then(|p| p.sound_mode))
        .unwrap_or(if is_acoustic_ms {
            SoundMode::Ms1
        } else {
            SoundMode::Stereo
        });
    let mic1_gain = opts
        .preset
        .as_ref()
        .map_or(1.0, |p| p.mic1_gain)
        .clamp(0.0, 2.0);
    let mic2_gain = opts
        .preset
        .as_ref()
        .map_or(if is_acoustic_ms { 0.6 } else { 1.0 }, |p| p.mic2_gain)
        .clamp(0.0, 2.0);

    let active_pitched_perspectives = layers
        .iter()
        .enumerate()
        .filter(|&(idx, layer)| {
            !muted_layers.get(idx).copied().unwrap_or(false)
                && layer.config.groups.iter().any(|g| {
                    matches!(
                        guitar::classify_group(&g.name).articulation,
                        Articulation::Sustain
                    )
                })
        })
        .count();
    let multi_perspective_trim_db = if active_pitched_perspectives > 1 {
        -kontra_format::math::gain_to_db(active_pitched_perspectives as f32)
    } else {
        0.0
    };

    let ms_matrix = if is_acoustic_ms {
        acoustic_ms_matrix(sound_mode, mic1_gain, mic2_gain, effective_width)
    } else {
        None
    };

    for (idx, layer) in layers.iter().enumerate() {
        let label = guitar::perspective_label(&layer.config.db_name);
        let mut bus = ir::Bus::new(format!("{} ({})", label, layer.config.db_name));
        bus.muted = muted_layers.get(idx).copied().unwrap_or(false);
        if !bus.muted && !guitar::is_common_layer(&layer.config.db_name) {
            bus.volume_db = multi_perspective_trim_db;
        }
        // Apply M/S decoding matrix to every stereo acoustic bus (both Common noises and
        // Finger/Pick/Strum strings are recorded with the same Mid/Side dual-mic pair!).
        if let Some(mat) = ms_matrix {
            bus.inserts.push(Some(ir::Effect {
                kind: ir::EffectKind::Matrix(mat),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }));
        } else if let Some(p) = &opts.preset
            && !guitar::is_common_layer(&layer.config.db_name)
            && !has_active_amp
        {
            for (k, &db) in &p.mic_gains_db {
                if k.to_ascii_lowercase().contains(&label.to_ascii_lowercase()) {
                    bus.volume_db = db;
                }
            }
        }
        inst.buses.push(bus);
    }

    // 7. Deduplicate `(dir, file, offset)` into `inst.samples` and translate groups.
    let mut sample_pool = HashMap::<(PathBuf, u64), usize>::new();
    let mut next_zone_id = 0u32;

    for (bus_idx, layer) in layers.iter().enumerate() {
        if skip_layer_samples.get(bus_idx).copied().unwrap_or(false) {
            continue;
        }
        let layer_muted = muted_layers.get(bus_idx).copied().unwrap_or(false);
        translate_layer(
            layer,
            bus_idx,
            layer_muted,
            string_stride,
            ks_base,
            fx_base,
            capo,
            &string_tuners,
            opts.fret_pos,
            trims,
            choke_vg_idx,
            opts.skip_attack_transient,
            start_time_ms,
            env_spec,
            bend_range,
            vibrato_depth,
            base_headroom_db,
            &block_cache,
            &mut sample_pool,
            &mut inst,
            &mut next_zone_id,
            notes,
        );
    }

    // 8. Apply preset FX chain if supplied; always provide transparent studio Tone EQ
    //    and Stereo Width slots on dry loads so the Tone/FX strip is live immediately.
    if let Some(p) = &opts.preset {
        preset::apply_fx(p, &mut inst);
    }

    let has_eq = inst
        .inserts
        .iter()
        .flatten()
        .any(|fx| matches!(fx.kind, ir::EffectKind::Eq(_)));
    if !has_eq && opts.preset.is_none() {
        // Flat unity-gain 4-band studio Tone EQ (0.0 dB = zero coloration until adjusted).
        inst.inserts.push(Some(ir::Effect {
            kind: ir::EffectKind::Eq([
                ir::Bell {
                    shape: ir::Shape::LowShelf,
                    hz: 120.0,
                    q: 0.7,
                    gain_db: 0.0,
                },
                ir::Bell {
                    shape: ir::Shape::Peak,
                    hz: 750.0,
                    q: 1.0,
                    gain_db: 0.0,
                },
                ir::Bell {
                    shape: ir::Shape::Peak,
                    hz: 3200.0,
                    q: 1.0,
                    gain_db: 0.0,
                },
                ir::Bell {
                    shape: ir::Shape::HighShelf,
                    hz: 9500.0,
                    q: 0.7,
                    gain_db: 0.0,
                },
            ]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
    }
    let has_stereo = inst
        .inserts
        .iter()
        .flatten()
        .any(|fx| matches!(fx.kind, ir::EffectKind::Stereo { .. }));
    // `ir::EffectKind::Stereo` width is `0.0..=1.0` where `0.5` is exact unity (unchanged).
    // When M/S matrix already applies stereo width on acoustic buses, keep insert at unity `0.5`
    // so width is never applied twice!
    let insert_stereo_width = if ms_matrix.is_some() {
        0.5
    } else {
        effective_width
    };
    if !has_stereo && (opts.preset.is_none() || (insert_stereo_width - 0.5).abs() > 0.01) {
        inst.inserts.push(Some(ir::Effect {
            kind: ir::EffectKind::Stereo {
                width: insert_stereo_width,
                pan: 0.0,
            },
            bypass: false,
            output: 1.0,
            dry: 0.0,
        }));
    }

    inst
}

/// Builds the 2×2 stereo microphone imaging matrix for Ample Sound acoustic
/// dual-mic libraries (`Ch0` = Mic 1 / Neck, `Ch1` = Mic 2 / Body).
///
/// Empirical channel analysis across dual-mic acoustic recordings shows positive
/// inter-mic correlation (`~+0.66`) with Ch0 ~+3.2 dB hotter than Ch1. Forming
/// an orthogonalized Mid (`g1*ch0 + g2*ch1`) and level-matched Side
/// (`ch0 - B*ch1`) keeps L/R balanced near `0 dB` even when `M-Mic 1 Vol` and
/// `M-Mic 2 Vol` differ (e.g. `1.0` vs `0.6` in `Default.agmstate`), while
/// preserving natural stereo width and mono compatibility.
fn acoustic_ms_matrix(
    mode: SoundMode,
    mic1_gain: f32,
    mic2_gain: f32,
    width: f32,
) -> Option<[[f32; 2]; 2]> {
    // Compensate measured ~+3.2 dB Mic 1 / Mic 2 sensitivity delta so
    // `E[(ch0 + B*ch1) * (ch0 - B*ch1)] ≈ 0`.
    const MIC2_BALANCE: f32 = 1.45;
    let g1 = mic1_gain.clamp(0.0, 2.0);
    let g2 = (mic2_gain * MIC2_BALANCE).clamp(0.0, 2.5);
    let norm = 1.0 / (g1 + g2).max(1.0);
    let w_norm = (width * 2.0).clamp(0.0, 1.5);
    match mode {
        SoundMode::Ms1 => {
            let sw = (0.45 * mic2_gain.clamp(0.0, 2.0) * w_norm).clamp(0.0, 1.0);
            Some([
                [(g1 + sw) * norm, (g2 - sw * MIC2_BALANCE) * norm],
                [(g1 - sw) * norm, (g2 + sw * MIC2_BALANCE) * norm],
            ])
        }
        SoundMode::Ms2 => {
            let sw = (0.70 * mic2_gain.clamp(0.0, 2.0) * w_norm).clamp(0.0, 1.2);
            Some([
                [(g1 - sw) * norm, (g2 + sw * MIC2_BALANCE) * norm],
                [(g1 + sw) * norm, (g2 - sw * MIC2_BALANCE) * norm],
            ])
        }
        SoundMode::Ab => {
            let ab_norm = 1.0 / g1.max(g2).max(1.0);
            Some([[g1 * ab_norm, 0.0], [0.0, g2 * ab_norm]])
        }
        SoundMode::Mono => {
            let m1 = g1 * norm;
            let m2 = g2 * norm;
            Some([[m1, m2], [m1, m2]])
        }
        SoundMode::Stereo => None,
    }
}

fn string_tuner_for_group(group_name: &str, tuners: &[i8; MAX_STRINGS]) -> i8 {
    guitar::classify_group(group_name)
        .string
        .and_then(|s| tuners.get(usize::from(s.saturating_sub(1))).copied())
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug)]
struct EnvelopeSpec {
    attack_s: Option<f32>,
    decay_s: Option<f32>,
    sustain: Option<f32>,
    release_s: f32,
    res_release_s: f32,
}

#[allow(clippy::too_many_arguments)]
fn translate_layer(
    layer: &ConfigLayer,
    bus_idx: usize,
    layer_muted: bool,
    string_stride: usize,
    ks_base: u8,
    fx_base: u8,
    capo: i8,
    string_tuners: &[i8; MAX_STRINGS],
    fret_pos: u8,
    trims: MechanicsTrims,
    choke_vg_idx: usize,
    skip_attack_transient: bool,
    start_time_ms: f32,
    env_spec: EnvelopeSpec,
    bend_range: f32,
    vibrato_depth: f32,
    base_headroom_db: f32,
    block_cache: &HashMap<PathBuf, HashMap<u64, BlockHeader>>,
    sample_pool: &mut HashMap<(PathBuf, u64), usize>,
    inst: &mut ir::Instrument,
    next_zone_id: &mut u32,
    notes: &mut Notes,
) {
    let group_meta: HashMap<&str, &GroupRecord> = layer
        .config
        .groups
        .iter()
        .map(|g| (g.name.as_str(), g))
        .collect();
    let cycle_meta: HashMap<u32, &CycleRecord> = layer
        .config
        .cycles
        .iter()
        .map(|c| (c.cycle_group_id, c))
        .collect();

    // Compute per-(articulation family, MIDI note) primary string ownership,
    // honoring capo, per-string detunes, and left-hand `fret_pos` position bias.
    let string_owners = compute_string_owners(&layer.config.samples, capo, string_tuners, fret_pos);

    // Bucket samples by `(GroupName, CycleIndex)` so each RR slice becomes a Group
    // with `StartRule::RoundRobin` when `NumCycles > 1`.
    let mut buckets: BTreeMap<(String, u32, u32), Vec<&SampleRecord>> = BTreeMap::new();
    for s in &layer.config.samples {
        let num_cycles = cycle_meta
            .get(&s.cycle_group_id)
            .map_or(1, |c| c.num_cycles.max(1));
        let cyc_pos = if num_cycles > 1 {
            (s.cycle.saturating_sub(1)) % num_cycles
        } else {
            0
        };
        buckets
            .entry((s.group_name.clone(), num_cycles, cyc_pos))
            .or_default()
            .push(s);
    }

    let mut reported_cue = false;
    let mut reported_doubling = false;

    for ((group_name, num_cycles, cyc_pos), members) in buckets {
        let class = guitar::classify_group(&group_name);
        let meta = group_meta.get(group_name.as_str()).copied();
        let str_tuner = class
            .string
            .and_then(|s| string_tuners.get(usize::from(s.saturating_sub(1))).copied())
            .unwrap_or(0);

        let mut zones = Vec::with_capacity(members.len());
        for s in members {
            let file_path = layer.dir.join(&s.compact_file_name);
            let Some(block) = block_cache
                .get(&file_path)
                .and_then(|blocks| blocks.get(&s.offset))
                .copied()
            else {
                notes.add_missing(&file_path);
                continue;
            };

            if s.use_cue && !reported_cue {
                notes.add(
                    ir::Impact::Latent,
                    "ample.cue_markers",
                    format!("{group_name} sample {} declares cue markers", s.sample_id),
                );
                reported_cue = true;
            }
            if s.doubling_enabled && !reported_doubling {
                notes.add(
                    ir::Impact::Cosmetic,
                    "ample.doubling_flag",
                    format!("{group_name} marks IsDoublingEnabled"),
                );
                reported_doubling = true;
            }

            // Compute owned key spans BEFORE inserting into `inst.samples` so
            // overlapping-string samples with zero owned keys never bloat sample RAM!
            let key_spans: Vec<(u8, u8, u8)> =
                if class.articulation.is_unpitched_fx() || s.root_note == 0 {
                    let raw_lo = s.note_range_left.min(s.note_range_right);
                    let raw_hi = s.note_range_left.max(s.note_range_right);
                    if raw_lo == 0 && raw_hi == 127 {
                        let key = guitar::fx_key(&group_name, fx_base);
                        vec![(key, key, key)]
                    } else {
                        vec![(raw_lo, raw_hi, s.root_note)]
                    }
                } else {
                    // Key range moves by `capo + str_tuner`; `root` moves only by `capo`
                    // so detuning String 6 by -2 plays the recorded E2 sample at true D2.
                    let lo = shift_note(s.note_range_left, capo + str_tuner);
                    let hi = shift_note(s.note_range_right, capo + str_tuner);
                    let (lo_key, hi_key) = (lo.min(hi), lo.max(hi));
                    let root = shift_note(s.root_note, capo);
                    if let Some(string_idx) = class.string {
                        let family = guitar::group_family(&group_name);
                        if let Some(owners) = string_owners.get(family) {
                            owned_key_spans(owners, string_idx, lo_key, hi_key)
                                .into_iter()
                                .map(|(span_lo, span_hi)| (span_lo, span_hi, root))
                                .collect()
                        } else {
                            vec![(lo_key, hi_key, root)]
                        }
                    } else {
                        vec![(lo_key, hi_key, root)]
                    }
                };

            if key_spans.is_empty() {
                continue;
            }

            let sample_idx = if let Some(&idx) = sample_pool.get(&(file_path.clone(), s.offset)) {
                idx
            } else {
                let idx = inst.samples.len();
                inst.samples.push(ir::Sample {
                    name: format!("{}_{}_{}", layer.config.db_name, group_name, s.sample_id),
                    file: file_path.clone(),
                    offset: block.offset,
                    len: Some(block.total_len()),
                    channels: block.channels,
                    frames: u64::from(block.frames),
                    rate: SAMPLE_RATE_HZ,
                    keystream: None,
                    raw: None,
                });
                sample_pool.insert((file_path, s.offset), idx);
                idx
            };

            let total_frames = u64::from(block.frames);
            let attack_frame = layer.attacks.get(s).unwrap_or(0).min(total_frames);
            let start = compute_sample_start(
                class.articulation,
                s.start_sample_pos,
                attack_frame,
                total_frames,
                skip_attack_transient,
                start_time_ms,
            );
            let end = if s.end_sample_pos > start && s.end_sample_pos <= total_frames {
                s.end_sample_pos
            } else {
                total_frames
            };
            let start_mod = if !skip_attack_transient && attack_frame > start {
                attack_frame - start
            } else {
                0
            };

            let mut loops = Vec::new();
            if s.use_loop && s.loop_end_pos > s.loop_start_pos && s.loop_end_pos <= end {
                loops.push(ir::Loop {
                    start: s.loop_start_pos,
                    end: s.loop_end_pos,
                    crossfade: 0,
                    count: 0,
                    alternating: false,
                    until_release: true,
                    tune_ratio: 1.0,
                });
            }

            let (mut lo_vel, mut hi_vel) = (
                s.vel_bottom.min(s.vel_top).max(1),
                s.vel_bottom.max(s.vel_top).min(127),
            );
            // Keep `HOM` and `POM` (which share `KeyswitchSlot::LegatoMute`) strictly
            // velocity-disjoint so pressing `LegatoMute` never triggers both in the same block!
            match class.articulation {
                Articulation::HammerMute => {
                    lo_vel = lo_vel.max(65);
                    if lo_vel > hi_vel {
                        continue;
                    }
                }
                Articulation::PullMute => {
                    hi_vel = hi_vel.min(64);
                    if lo_vel > hi_vel {
                        continue;
                    }
                }
                _ => {}
            }

            let volume_db = if s.gain > 0.0 && (s.gain - 1.0).abs() > 1e-6 {
                kontra_format::math::gain_to_db(s.gain)
            } else {
                0.0
            };
            // `Tune_Default.<DBName>` supplies per-sample cent corrections (`-98..+64c`);
            // `ir::Zone::tune` is in semitones (`cents / 100.0`).
            let tune_cents = layer.tunes.get_cents(s).unwrap_or(0.0);
            let zone_tune = s.tune + tune_cents / 100.0;

            for (lo_key, hi_key, root) in key_spans {
                zones.push(ir::Zone {
                    id: *next_zone_id,
                    sample: sample_idx,
                    keys: lo_key..=hi_key,
                    velocities: lo_vel..=hi_vel,
                    velocity_fade: (0, 0),
                    key_fade: (0, 0),
                    crossfades: Vec::new(),
                    root,
                    tune: zone_tune,
                    volume_db,
                    pan: 0.0,
                    start,
                    end,
                    start_mod,
                    loops: loops.clone(),
                    one_shot: false,
                    reverse: false,
                    mix: Vec::new(),
                    slot: 0,
                    envelopes: Vec::new(),
                });
                *next_zone_id += 1;
            }
        }

        if zones.is_empty() {
            continue;
        }

        let envelope = build_group_envelope(meta, class.articulation, env_spec);
        let mut start_rules = Vec::new();
        if let Some(slot) = class.articulation.keyswitch() {
            let ks_note = ks_base + slot.offset();
            start_rules.push((
                ir::Join::And,
                ir::StartRule::Keyswitch {
                    range: ks_note..=ks_note,
                },
            ));
        }
        if num_cycles > 1 {
            let len_u8 = u8::try_from(num_cycles).unwrap_or(u8::MAX);
            let pos_u8 = u8::try_from(cyc_pos).unwrap_or(0);
            start_rules.push((
                ir::Join::And,
                ir::StartRule::RoundRobin {
                    scope: ir::RrScope::Key,
                    position: pos_u8,
                    length: len_u8,
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                },
            ));
        }

        let voice_group = if class.articulation.uses_string_voice_group() {
            class
                .string
                .map(|s| bus_idx * string_stride + usize::from(s - 1))
                .filter(|&idx| idx < choke_vg_idx)
        } else if class.articulation.is_choke_gesture() {
            Some(choke_vg_idx)
        } else {
            None
        };

        let off_by = if class.string.is_some() && class.articulation.uses_string_voice_group() {
            vec![choke_vg_idx]
        } else {
            Vec::new()
        };

        let trigger = if class.articulation.is_release_trigger() {
            ir::Trigger::Release
        } else {
            ir::Trigger::Attack
        };

        let keytrack = if class.articulation.is_unpitched_fx() {
            0.0
        } else {
            1.0
        };

        let mut mods = vec![ir::Mod {
            name: "Velocity".to_owned(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 0.75)
                .law(ir::RouteLaw::Gain(ir::GainCurve::Depth { power: 1 })),
        }];
        let mut lfos = Vec::new();
        let mut blends = Vec::new();

        // Wire standard expressive MIDI controls on pitched guitar/bass groups:
        //   - PitchBend -> Pitch (±bend_range semitones, default ±2 st)
        //   - CC1 Mod Wheel (+ preset vibrato_depth) -> Sine LFO Vibrato -> Pitch
        //   - CC11 Expression -> Volume (defaults to 127 = unity until moved)
        if !class.articulation.is_unpitched_fx() {
            mods.push(ir::Mod {
                name: "Pitch Bend".to_owned(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::PitchBend, ir::ParamAddr::Pitch, 1.0)
                    .span(bend_range),
            });

            lfos.push(ir::Lfo {
                wave: ir::Wave::Sine,
                rate: ir::Rate::Hz(5.5),
                phase: 0.0,
                fade_ms: 40.0,
                clock: ir::Clock::Voice,
            });
            let mut vib_terms = vec![ir::Term {
                input: ir::Transfer {
                    source: ir::Source::Lfo(0),
                    table: vec![-1.0, 1.0],
                    ..ir::Transfer::default()
                },
                amount: 1.0,
                factors: vec![ir::Factor {
                    input: ir::Transfer {
                        source: ir::Source::ControllerFrom { cc: 1, start: 0 },
                        table: vec![0.0, 1.0],
                        ..ir::Transfer::default()
                    },
                    depth: 1.0,
                }],
            }];
            if vibrato_depth > 0.001 {
                vib_terms.push(ir::Term {
                    input: ir::Transfer {
                        source: ir::Source::Lfo(0),
                        table: vec![-1.0, 1.0],
                        ..ir::Transfer::default()
                    },
                    amount: vibrato_depth.clamp(0.0, 1.0),
                    factors: Vec::new(),
                });
            }
            blends.push(ir::Blend {
                base: 0.0,
                terms: vib_terms,
            });
            mods.push(ir::Mod {
                name: "Vibrato (CC1)".to_owned(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Blend(0), ir::ParamAddr::Pitch, 1.0).span(0.5),
            });

            mods.push(ir::Mod {
                name: "Expression (CC11)".to_owned(),
                slot: 3,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::ControllerFrom { cc: 11, start: 127 },
                    ir::ParamAddr::Volume,
                    1.0,
                )
                .law(ir::RouteLaw::Gain(ir::GainCurve::Squared)),
            });
        }

        let label = if num_cycles > 1 {
            format!("{}:{group_name}#{}", layer.config.db_name, cyc_pos + 1)
        } else {
            format!("{}:{group_name}", layer.config.db_name)
        };

        let repeat_cuts = matches!(
            class.articulation,
            Articulation::AttackLayer | Articulation::ReleaseNoise | Articulation::Resonance
        );

        let art_base_trim_db = match class.articulation {
            Articulation::ReleaseNoise => REL_BASE_TRIM_DB,
            Articulation::Resonance => RES_BASE_TRIM_DB,
            Articulation::AttackLayer => FA_BASE_TRIM_DB,
            _ => 0.0,
        };
        let group_base_db = base_headroom_db + art_base_trim_db;
        let (group_volume_db, trim_muted) = match trims.trim_for(class.articulation) {
            Some(gain) if gain <= 1e-4 => (group_base_db, true),
            Some(gain) if (gain - 1.0).abs() > 1e-4 => (
                (group_base_db + kontra_format::math::gain_to_db(gain)).clamp(-96.0, 12.0),
                false,
            ),
            _ => (group_base_db.clamp(-96.0, 12.0), false),
        };

        inst.groups.push(ir::Group {
            name: label,
            volume_db: group_volume_db,
            keytrack,
            envelope,
            mods,
            lfos,
            blends,
            trigger,
            one_shot: matches!(
                class.articulation,
                Articulation::AttackLayer
                    | Articulation::ReleaseNoise
                    | Articulation::FretNoise
                    | Articulation::PreNoise
                    | Articulation::Scratch
                    | Articulation::Slap
                    | Articulation::BodyHit { .. }
            ),
            repeat_cuts,
            start: start_rules,
            off_by,
            bus: bus_idx,
            muted: layer_muted || trim_muted,
            voice_group,
            zones,
            ..ir::Group::DEFAULT
        });
    }
}

/// Computes `Zone::start` trimming Ample Sound's ~50 ms dead pre-attack silence
/// while preserving `FA` Finger Attack and noise layers at frame `0` so `FA`
/// aligns cleanly with the main pluck instead of flamming 50 ms early.
fn compute_sample_start(
    art: Articulation,
    sample_pos: u64,
    attack_frame: u64,
    total_frames: u64,
    skip_attack_transient: bool,
    start_time_ms: f32,
) -> u64 {
    let base_pos = sample_pos.min(total_frames);
    if !art.has_pre_attack_preroll() {
        return base_pos;
    }
    let onset_ref = if attack_frame > 0 {
        attack_frame
    } else if total_frames >= MIN_REAL_SAMPLE_FRAMES {
        FALLBACK_PREROLL_FRAMES
    } else {
        return base_pos;
    };
    let max_safe = total_frames / 2;
    if skip_attack_transient {
        return onset_ref.max(base_pos).min(max_safe);
    }
    if start_time_ms <= 0.1 {
        return base_pos;
    }
    // At default `M-Start Time = 35 ms`, keep a ~5.2 ms (~231 frame) natural
    // pick-contact ramp right before the transient onset so:
    //  - dead 50 ms latency drops to ~4–10 ms,
    //  - `FA` (Finger Attack at frame 0, peaking at 5–10 ms) lands in phase with `Sus`.
    // At `50 ms`, start right on `onset_ref`; between `0..35 ms`, interpolate linearly.
    const DEFAULT_RAMP_FRAMES: f32 = 231.0;
    let target = if start_time_ms >= 35.0 {
        let rem_frac = ((50.0 - start_time_ms) / 15.0).clamp(0.0, 1.0);
        let ramp = (DEFAULT_RAMP_FRAMES * rem_frac).round() as u64;
        onset_ref.saturating_sub(ramp)
    } else {
        let default_target = onset_ref.saturating_sub(DEFAULT_RAMP_FRAMES as u64);
        let frac = (start_time_ms / 35.0).clamp(0.0, 1.0);
        ((default_target as f32) * frac).round() as u64
    };
    target.max(base_pos).min(max_safe)
}

fn build_group_envelope(
    meta: Option<&GroupRecord>,
    art: Articulation,
    spec: EnvelopeSpec,
) -> ir::Envelope {
    let mut env = meta.map_or(ir::Envelope::GATE, group_envelope);
    if matches!(art, Articulation::Resonance) {
        env.release = spec.res_release_s.max(0.05);
        return env;
    }
    if art.uses_string_voice_group() {
        if let Some(atk) = spec.attack_s {
            env.attack = atk;
        }
        if let (Some(dec), Some(sus)) = (spec.decay_s, spec.sustain) {
            env.decay = dec;
            env.sustain = sus;
        }
        // Replace `DBConfig.cf`'s choppy 0.05 s release with `M-Release Time` (default 200 ms)
        // on sustaining pitched articulations (keeping Palm Mute crisp).
        if !matches!(
            art,
            Articulation::PalmMute | Articulation::HammerMute | Articulation::PullMute
        ) {
            env.release = spec.release_s.max(env.release);
        }
    }
    env
}

fn group_envelope(rec: &GroupRecord) -> ir::Envelope {
    let sustain = if rec.sustain_db >= 0.0 {
        1.0
    } else {
        kontra_format::math::db_to_gain_floor(rec.sustain_db, -90.0).clamp(0.0, 1.0)
    };
    ir::Envelope {
        attack: rec.attack.max(0.0),
        hold: 0.0,
        decay: rec.decay.max(0.0),
        sustain,
        release: rec.release.max(0.001),
        ..ir::Envelope::GATE
    }
}

fn shift_note(note: u8, semitones: i8) -> u8 {
    i16::from(note)
        .saturating_add(i16::from(semitones))
        .clamp(0, 127) as u8
}

/// For each pitched string-indexed articulation family (`"Sus"`, `"PM"`, `"FA"`,
/// `"Rel"`, `"Res"`, etc.), assigns every covered MIDI key `0..=127` to a single
/// physical string, biased toward left-hand fretboard position `fret_pos`.
///
/// At `fret_pos == 0` (open position), prefers the lowest fret (highest-pitched /
/// lowest-numbered string covering the key). At `fret_pos > 0`, prefers the lowest
/// fret `>= fret_pos` so chords/melodies play up the neck on warmer thicker strings.
fn compute_string_owners<'a>(
    samples: &'a [SampleRecord],
    capo: i8,
    string_tuners: &[i8; MAX_STRINGS],
    fret_pos: u8,
) -> HashMap<&'a str, [Option<u8>; 128]> {
    // 1. Infer each string's lowest shifted open pitch from its recorded samples.
    let mut open_pitch = [u8::MAX; 13];
    for s in samples {
        if s.root_note == 0 {
            continue;
        }
        let class = guitar::classify_group(&s.group_name);
        if class.articulation.is_unpitched_fx() {
            continue;
        }
        let Some(string_idx) = class.string else {
            continue;
        };
        let tuner = string_tuners
            .get(usize::from(string_idx.saturating_sub(1)))
            .copied()
            .unwrap_or(0);
        let lo = shift_note(s.note_range_left.min(s.note_range_right), capo + tuner);
        if let Some(slot) = open_pitch.get_mut(usize::from(string_idx)) {
            *slot = (*slot).min(lo);
        }
    }

    // 2. Choose the winning string for each `(family, key)`.
    let mut owners: HashMap<&'a str, [Option<u8>; 128]> = HashMap::new();
    let is_better_string = |cand: u8, existing: u8, key: u8| -> bool {
        if fret_pos == 0 {
            return cand < existing;
        }
        let cand_open = open_pitch.get(usize::from(cand)).copied().unwrap_or(key);
        let ex_open = open_pitch
            .get(usize::from(existing))
            .copied()
            .unwrap_or(key);
        let cand_fret = key.saturating_sub(cand_open);
        let ex_fret = key.saturating_sub(ex_open);
        let cand_in = cand_fret >= fret_pos;
        let ex_in = ex_fret >= fret_pos;
        match (cand_in, ex_in) {
            (true, false) => true,
            (false, true) => false,
            (true, true) => (cand_fret, cand) < (ex_fret, existing),
            (false, false) => (cand_fret, existing) > (ex_fret, cand),
        }
    };

    for s in samples {
        if s.root_note == 0 {
            continue;
        }
        let class = guitar::classify_group(&s.group_name);
        if class.articulation.is_unpitched_fx() {
            continue;
        }
        let Some(string_idx) = class.string else {
            continue;
        };
        let tuner = string_tuners
            .get(usize::from(string_idx.saturating_sub(1)))
            .copied()
            .unwrap_or(0);
        let family = guitar::group_family(&s.group_name);
        let table = owners.entry(family).or_insert([None; 128]);
        let lo = shift_note(s.note_range_left, capo + tuner);
        let hi = shift_note(s.note_range_right, capo + tuner);
        for key in lo.min(hi)..=lo.max(hi) {
            if let Some(slot) = table.get_mut(usize::from(key))
                && slot.is_none_or(|existing| is_better_string(string_idx, existing, key))
            {
                *slot = Some(string_idx);
            }
        }
    }
    owners
}

/// Returns the contiguous sub-ranges inside `lo..=hi` owned by `string_idx`.
fn owned_key_spans(owners: &[Option<u8>; 128], string_idx: u8, lo: u8, hi: u8) -> Vec<(u8, u8)> {
    let mut spans = Vec::new();
    let mut run_start: Option<u8> = None;
    for key in lo..=hi {
        let is_owner = owners.get(usize::from(key)).copied().flatten() == Some(string_idx);
        match (run_start, is_owner) {
            (None, true) => run_start = Some(key),
            (Some(start), false) => {
                spans.push((start, key.saturating_sub(1)));
                run_start = None;
            }
            _ => {}
        }
    }
    if let Some(start) = run_start {
        spans.push((start, hi));
    }
    spans
}

/// When loading a directory containing multiple mutually-exclusive acoustic
/// playing-mode libraries (`Fg`, `Pk`, `St` — e.g. `AGM_Library`), keeps the
/// requested `play_mode` (`"fg"` / `"pk"` / `"st"`) active (or `Pk` preferred,
/// else `Fg`, else first) and mutes sibling playing-mode layers.
fn resolve_muted_playing_mode_layers(layers: &[ConfigLayer], play_mode: Option<&str>) -> Vec<bool> {
    let mode_indices: Vec<usize> = layers
        .iter()
        .enumerate()
        .filter(|(_, l)| guitar::is_playing_mode_layer(&l.config.db_name))
        .map(|(idx, _)| idx)
        .collect();
    if mode_indices.len() <= 1 {
        return vec![false; layers.len()];
    }
    let find_suffix = |suffix: &str| {
        mode_indices.iter().copied().find(|&idx| {
            layers
                .get(idx)
                .is_some_and(|l| l.config.db_name.to_ascii_lowercase().ends_with(suffix))
        })
    };
    let active_idx = play_mode
        .and_then(find_suffix)
        .or_else(|| find_suffix("pk"))
        .or_else(|| find_suffix("fg"))
        .or_else(|| mode_indices.first().copied());
    let mut muted = vec![false; layers.len()];
    for idx in mode_indices {
        if Some(idx) != active_idx
            && let Some(slot) = muted.get_mut(idx)
        {
            *slot = true;
        }
    }
    muted
}

fn scan_referenced_blocks(
    layers: &[ConfigLayer],
    skip_layers: &[bool],
    notes: &mut Notes,
) -> HashMap<PathBuf, HashMap<u64, BlockHeader>> {
    let mut cache: HashMap<PathBuf, HashMap<u64, BlockHeader>> = HashMap::new();
    let mut opened_files: HashMap<PathBuf, Option<(File, u64)>> = HashMap::new();

    for (idx, layer) in layers.iter().enumerate() {
        if skip_layers.get(idx).copied().unwrap_or(false) {
            continue;
        }
        for s in &layer.config.samples {
            let path = layer.dir.join(&s.compact_file_name);
            let blocks = cache.entry(path.clone()).or_default();
            if blocks.contains_key(&s.offset) {
                continue;
            }
            let file_entry =
                opened_files
                    .entry(path.clone())
                    .or_insert_with(|| match File::open(&path) {
                        Ok(f) => {
                            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
                            Some((f, len))
                        }
                        Err(_) => {
                            notes.add_missing(&path);
                            None
                        }
                    });
            let Some((file, file_len)) = file_entry else {
                continue;
            };
            if s.offset + ascf::HEADER_LEN > *file_len {
                notes.add(
                    ir::Impact::Broken,
                    "ample.truncated_block",
                    format!(
                        "{} offset {} exceeds file size {}",
                        path.display(),
                        s.offset,
                        file_len
                    ),
                );
                continue;
            }
            match ascf::read_header_at(file, s.offset) {
                Ok(hdr) if hdr.next_offset() <= *file_len => {
                    blocks.insert(s.offset, hdr);
                }
                Ok(hdr) => {
                    notes.add(
                        ir::Impact::Broken,
                        "ample.truncated_block",
                        format!(
                            "{} block at {} needs byte {}, file len {}",
                            path.display(),
                            s.offset,
                            hdr.next_offset(),
                            file_len
                        ),
                    );
                }
                Err(err) => {
                    notes.add(
                        ir::Impact::Broken,
                        "ample.invalid_aswv_block",
                        format!("{} at {}: {err}", path.display(), s.offset),
                    );
                }
            }
        }
    }
    cache
}
