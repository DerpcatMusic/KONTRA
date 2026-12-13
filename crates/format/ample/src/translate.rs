//! Translator from Ample Sound `*_DBConfig.cf` (+ `attack-*.dat`, sibling
//! mic perspectives, and optional presets) into [`ir::Instrument`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::File;
use std::path::PathBuf;

use kontra_format::Notes;
use kontra_ir as ir;

use crate::ascf::{self, BlockHeader, SAMPLE_RATE_HZ};
use crate::dbconfig::{AttackMap, CycleRecord, DbConfig, GroupRecord, SampleRecord};
use crate::guitar::{self, Articulation, KeyswitchSlot};
use crate::preset::{self, Preset};

/// One decoded DBConfig together with its library directory and transient map.
#[derive(Clone, Debug)]
pub struct ConfigLayer {
    pub dir: PathBuf,
    pub config: DbConfig,
    pub attacks: AttackMap,
}

/// Optional translation overrides (from `LoadOptions::overrides` or callers).
#[derive(Clone, Debug, Default)]
pub struct TranslateOptions {
    /// Global semitone capo shift (applied to playable zone key ranges + root notes).
    pub capo: i8,
    /// Optional preset FX/tuning to apply on top of the library.
    pub preset: Option<Preset>,
    /// When `true`, skip the initial pick transient using `attack-*.dat` as `Zone::start`.
    pub skip_attack_transient: bool,
}

impl TranslateOptions {
    /// Builds translation options from `kontra_format::LoadOptions::overrides`.
    #[must_use]
    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> Self {
        let capo = overrides
            .get("capo")
            .and_then(|s| s.parse::<i8>().ok())
            .unwrap_or(0)
            .clamp(-12, 24);
        let skip_attack_transient = overrides
            .get("sample_start_mode")
            .is_some_and(|v| v.eq_ignore_ascii_case("post_attack") || v == "1");
        Self {
            capo,
            preset: None,
            skip_attack_transient,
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
        .preset
        .as_ref()
        .map_or(opts.capo, |p| p.capo_semitones)
        .clamp(-12, 24);

    // 1. Scan `.ascf` block headers lazily via `ReadAt` (cached per file).
    let block_cache = scan_referenced_blocks(layers, notes);

    // 2. Determine pitched minimum root note to choose non-colliding keyswitch octave.
    let min_pitched_root = layers
        .iter()
        .flat_map(|l| l.config.samples.iter())
        .filter(|s| s.root_note > 0)
        .map(|s| shift_note(s.root_note, capo))
        .min()
        .unwrap_or(40);
    let ks_base = guitar::keyswitch_base_note(min_pitched_root);

    // 3. Collect distinct keyswitch slots used across all layers.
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

    // 4. Create per-(perspective, string) monophonic VoiceGroups + 1 shared choke group.
    //    Each mic/pickup perspective gets its own per-string voice pool so multi-mic
    //    layers sound simultaneously without stealing one another.
    let max_string = layers
        .iter()
        .flat_map(|l| l.config.groups.iter())
        .filter_map(|g| guitar::classify_group(&g.name).string)
        .max()
        .unwrap_or(6);
    let string_stride = usize::from(max_string);
    let layer_count = layers.len().max(1);
    for _layer in 0..layer_count {
        for _s in 1..=max_string {
            inst.voice_groups.push(ir::VoiceGroup {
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

    // 5. Build one `ir::Bus` per perspective layer (defaulting to unity; preset can trim).
    for layer in layers {
        let label = guitar::perspective_label(&layer.config.db_name);
        let mut bus = ir::Bus::new(format!("{} ({})", label, layer.config.db_name));
        if let Some(p) = &opts.preset {
            for (k, &db) in &p.mic_gains_db {
                if k.to_ascii_lowercase().contains(&label.to_ascii_lowercase()) {
                    bus.volume_db = db;
                }
            }
        }
        inst.buses.push(bus);
    }

    // 6. Deduplicate `(dir, file, offset)` into `inst.samples` and translate groups.
    let mut sample_pool = HashMap::<(PathBuf, u64), usize>::new();
    let mut next_zone_id = 0u32;

    for (bus_idx, layer) in layers.iter().enumerate() {
        translate_layer(
            layer,
            bus_idx,
            string_stride,
            ks_base,
            capo,
            choke_vg_idx,
            opts.skip_attack_transient,
            &block_cache,
            &mut sample_pool,
            &mut inst,
            &mut next_zone_id,
            notes,
        );
    }

    // 7. Apply preset FX chain if supplied.
    if let Some(p) = &opts.preset {
        preset::apply_fx(p, &mut inst);
    }

    inst
}

#[allow(clippy::too_many_arguments)]
fn translate_layer(
    layer: &ConfigLayer,
    bus_idx: usize,
    string_stride: usize,
    ks_base: u8,
    capo: i8,
    choke_vg_idx: usize,
    skip_attack_transient: bool,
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
            let start = if skip_attack_transient && attack_frame > 0 {
                attack_frame
            } else {
                s.start_sample_pos.min(total_frames)
            };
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

            let (lo_key, hi_key, root) = if class.articulation.is_unpitched_fx() || s.root_note == 0
            {
                (
                    s.note_range_left.min(s.note_range_right),
                    s.note_range_left.max(s.note_range_right),
                    s.root_note,
                )
            } else {
                let lo = shift_note(s.note_range_left, capo);
                let hi = shift_note(s.note_range_right, capo);
                (lo.min(hi), lo.max(hi), shift_note(s.root_note, capo))
            };

            let lo_vel = s.vel_bottom.min(s.vel_top).max(1);
            let hi_vel = s.vel_bottom.max(s.vel_top).min(127);

            let volume_db = if s.gain > 0.0 && (s.gain - 1.0).abs() > 1e-6 {
                20.0 * s.gain.log10()
            } else {
                0.0
            };

            zones.push(ir::Zone {
                id: *next_zone_id,
                sample: sample_idx,
                keys: lo_key..=hi_key,
                velocities: lo_vel..=hi_vel,
                velocity_fade: (0, 0),
                key_fade: (0, 0),
                crossfades: Vec::new(),
                root,
                tune: s.tune,
                volume_db,
                pan: 0.0,
                start,
                end,
                start_mod,
                loops,
                one_shot: false,
                reverse: false,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            });
            *next_zone_id += 1;
        }

        if zones.is_empty() {
            continue;
        }

        let envelope = meta.map_or(ir::Envelope::GATE, group_envelope);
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
                    scope: ir::RrScope::Group,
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

        let vel_mod = ir::Mod {
            name: "Velocity".to_owned(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 0.75)
                .law(ir::RouteLaw::Gain(ir::GainCurve::Depth { power: 1 })),
        };

        let label = if num_cycles > 1 {
            format!("{}:{group_name}#{}", layer.config.db_name, cyc_pos + 1)
        } else {
            format!("{}:{group_name}", layer.config.db_name)
        };

        inst.groups.push(ir::Group {
            name: label,
            keytrack,
            envelope,
            mods: vec![vel_mod],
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
            start: start_rules,
            off_by,
            bus: bus_idx,
            voice_group,
            zones,
            ..ir::Group::DEFAULT
        });
    }
}

fn group_envelope(rec: &GroupRecord) -> ir::Envelope {
    let sustain = if rec.sustain_db <= -90.0 {
        0.0
    } else if rec.sustain_db >= 0.0 {
        1.0
    } else {
        10.0_f32.powf(rec.sustain_db / 20.0).clamp(0.0, 1.0)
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

fn shift_note(note: u8, capo: i8) -> u8 {
    i16::from(note)
        .saturating_add(i16::from(capo))
        .clamp(0, 127) as u8
}

fn scan_referenced_blocks(
    layers: &[ConfigLayer],
    notes: &mut Notes,
) -> HashMap<PathBuf, HashMap<u64, BlockHeader>> {
    let mut cache: HashMap<PathBuf, HashMap<u64, BlockHeader>> = HashMap::new();
    let mut opened_files: HashMap<PathBuf, Option<(File, u64)>> = HashMap::new();

    for layer in layers {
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
