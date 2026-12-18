//! Native `.kontra` instrument format reader, writer, and IR bridge
//! (IR vNext Phase 2).
//!
//! Supports three interchangeable encodings of the same versioned schema:
//! - **TOML** (default human-readable `.kontra`)
//! - **JSON** (auto-detected when the payload begins with `{`, or via [`parse_json`])
//! - **Binary envelope** (`b"KTRA\x01\x00"` + length-prefixed payload via [`to_binary`] / [`parse_bytes`])
//!
//! Sample paths resolve relative to the `.kontra` file's directory and are
//! deduplicated and probed with [`kontra_format::builder::SamplePool`]. Every
//! translated instrument is checked with [`kontra_ir::validate`].

pub mod schema;

use std::path::Path;

use schema::{RelayOnSpec, RelaySpec};

use kontra_format::builder::SamplePool;
use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;

/// Native `.kontra` format implementation for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Native;

impl Native {
    pub const ID: FormatId = FormatId::Native;
}

pub use schema::{
    AudioGraphSpec, BINARY_MAGIC, BellSpec, BusSpec, ChannelLayoutSpec, CrossfadeControlSpec,
    CrossfadeLawSpec, CrossfadeSpec, CurveSpec, DetectorSpec, EnvelopeSpec, EqShapeSpec,
    FORMAT_VERSION, GeneratorSpec, GraphEdgeSpec, GraphEffectSpec, GraphNodeSpec, GroupSpec,
    InstrumentSpec, JoinSpec, LoopSpec, ModKindSpec, ModSpec, NoteExprSpec, OscWaveSpec, PassSpec,
    RrScopeSpec, SourceSpec, StartRuleKindSpec, StartRuleSpec, StealSpec, TimeScaleSpec,
    TriggerSpec, VoiceGroupSpec, ZoneSpec,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read native instrument: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid TOML in .kontra instrument: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("could not serialize .kontra TOML: {0}")]
    TomlWrite(#[from] toml::ser::Error),
    #[error("invalid JSON in .kontra instrument: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid binary .kontra envelope: {0}")]
    Binary(String),
    #[error("unsupported .kontra format version {0} (max supported: {FORMAT_VERSION})")]
    UnsupportedVersion(u16),
    #[error("cannot losslessly export to .kontra: {0}")]
    UnsupportedExport(String),
}

/// Loads a `.kontra` file from disk (TOML, JSON, or binary envelope), resolving
/// sample paths relative to the file's parent directory.
pub fn load(path: &Path) -> Result<ir::Instrument, Error> {
    let bytes = std::fs::read(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new(""));
    let mut inst = parse_bytes(&bytes, base)?;
    if inst.name.is_empty()
        && let Some(stem) = path.file_stem()
    {
        inst.name = stem.to_string_lossy().into_owned();
    }
    inst.source_path = Some(path.to_path_buf());
    Ok(inst)
}

/// Parses `.kontra` bytes (auto-detecting binary magic, JSON, or TOML) and
/// translates them into an [`ir::Instrument`].
pub fn parse_bytes(bytes: &[u8], base: &Path) -> Result<ir::Instrument, Error> {
    let spec = decode_bytes(bytes)?;
    to_ir(&spec, base)
}

/// Decodes raw `.kontra` bytes into an [`InstrumentSpec`] without touching disk samples.
pub fn decode_bytes(bytes: &[u8]) -> Result<InstrumentSpec, Error> {
    if let Some(rest) = bytes.strip_prefix(BINARY_MAGIC) {
        let len_bytes: [u8; 4] = rest
            .get(..4)
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| Error::Binary("truncated length header".into()))?;
        let payload_len = u32::from_le_bytes(len_bytes) as usize;
        let payload = rest
            .get(4..4 + payload_len)
            .ok_or_else(|| Error::Binary("truncated payload".into()))?;
        let spec: InstrumentSpec = serde_json::from_slice(payload)?;
        return check_version(spec);
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|e| Error::Binary(format!("non-UTF-8 text payload: {e}")))?;
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.starts_with('{') {
        check_version(serde_json::from_str(trimmed)?)
    } else {
        check_version(toml::from_str(trimmed)?)
    }
}

/// Parses a TOML `.kontra` string into an [`ir::Instrument`].
pub fn parse_toml(text: &str, base: &Path) -> Result<ir::Instrument, Error> {
    let spec = check_version(toml::from_str(text)?)?;
    to_ir(&spec, base)
}

/// Parses a JSON `.kontra` string into an [`ir::Instrument`].
pub fn parse_json(text: &str, base: &Path) -> Result<ir::Instrument, Error> {
    let spec = check_version(serde_json::from_str(text)?)?;
    to_ir(&spec, base)
}

/// Serializes an [`InstrumentSpec`] to pretty TOML.
pub fn to_toml(spec: &InstrumentSpec) -> Result<String, Error> {
    Ok(toml::to_string_pretty(spec)?)
}

/// Serializes an [`InstrumentSpec`] to pretty JSON.
pub fn to_json(spec: &InstrumentSpec) -> Result<String, Error> {
    Ok(serde_json::to_string_pretty(spec)?)
}

/// Serializes an [`InstrumentSpec`] into KONTRA's compact binary envelope
/// (`BINARY_MAGIC` + u32 LE payload length + compact payload).
pub fn to_binary(spec: &InstrumentSpec) -> Result<Vec<u8>, Error> {
    let payload = serde_json::to_vec(spec)?;
    let len = u32::try_from(payload.len())
        .map_err(|_| Error::Binary("payload exceeds 4 GiB limit".into()))?;
    let mut out = Vec::with_capacity(BINARY_MAGIC.len() + 4 + payload.len());
    out.extend_from_slice(BINARY_MAGIC);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

fn check_version(spec: InstrumentSpec) -> Result<InstrumentSpec, Error> {
    if spec.version == 0 || spec.version > FORMAT_VERSION {
        return Err(Error::UnsupportedVersion(spec.version));
    }
    Ok(spec)
}

/// Translates a decoded [`InstrumentSpec`] into a validated [`ir::Instrument`].
pub fn to_ir(spec: &InstrumentSpec, base: &Path) -> Result<ir::Instrument, Error> {
    if spec.version == 0 || spec.version > FORMAT_VERSION {
        return Err(Error::UnsupportedVersion(spec.version));
    }
    let mut pool = SamplePool::new();
    let mut notes = Notes::default();
    let mut next_zone_id = 0u32;

    let voice_groups = spec
        .voice_groups
        .iter()
        .map(|vg| ir::VoiceGroup {
            voices: vg.voices,
            steal: map_steal(vg.steal),
            prefer_released: vg.prefer_released,
            fade_ms: vg.fade_ms,
            exclusive: vg.exclusive,
            per_note: vg.per_note,
            legato: vg.legato,
            returns: vg.returns,
            per_key: vg.per_key,
            quieter_only: vg.quieter_only,
            release: vg.release,
        })
        .collect();

    let buses = spec
        .buses
        .iter()
        .map(|b| ir::Bus {
            volume_db: b.volume_db,
            pan: b.pan.clamp(-1.0, 1.0),
            to_main: b.to_main,
            output: b.output,
            ..ir::Bus::new(b.name.clone())
        })
        .collect();

    let mut groups = Vec::with_capacity(spec.groups.len());
    for g in &spec.groups {
        let is_osc = matches!(g.generator, Some(GeneratorSpec::Oscillator { .. }));
        let mut zones = Vec::with_capacity(g.zones.len());
        for z in &g.zones {
            let (sample_idx, total) = if is_osc && z.sample.is_empty() {
                (0, 0)
            } else {
                let sample_path = resolve_sample_path(base, &z.sample);
                let (idx, hdr) = pool.add(z.sample.clone(), &sample_path, &mut notes);
                (idx, hdr.map_or(0, |h| h.frames))
            };
            let end = z.end.unwrap_or(total);
            let loops = z
                .loops
                .iter()
                .map(|l| ir::Loop {
                    start: l.start,
                    end: l.end,
                    crossfade: l.crossfade,
                    count: l.count,
                    alternating: l.alternating,
                    until_release: l.until_release,
                    tune_ratio: l.tune_ratio,
                })
                .collect();
            let crossfades = z
                .crossfades
                .iter()
                .map(|xf| ir::Crossfade {
                    control: map_xfade_ctrl(xf.control),
                    fade_in: xf.fade_in.map(|[a, b]| (a, b)),
                    fade_out: xf.fade_out.map(|[a, b]| (a, b)),
                    law: map_xfade_law(xf.law),
                })
                .collect();
            let [klo, khi] = z.keys;
            let [vlo, vhi] = z.velocities;
            zones.push(ir::Zone {
                id: next_zone_id,
                sample: sample_idx,
                keys: klo.min(khi)..=klo.max(khi),
                velocities: vlo.min(vhi)..=vlo.max(vhi),
                velocity_fade: z.velocity_fade.map_or((0, 0), |[a, b]| (a, b)),
                key_fade: z.key_fade.map_or((0, 0), |[a, b]| (a, b)),
                crossfades,
                root: z.root.min(127),
                tune: z.tune,
                volume_db: z.volume_db,
                pan: z.pan.clamp(-1.0, 1.0),
                start: z.start.min(end),
                end,
                start_mod: z.start_mod,
                loops,
                one_shot: false,
                reverse: z.reverse,
                mix: Vec::new(),
                slot: 0,
                envelopes: Vec::new(),
            });
            next_zone_id = next_zone_id.saturating_add(1);
        }

        let start = g
            .start
            .iter()
            .map(|r| {
                let join = map_join(r.join);
                let rule = match r.rule {
                    StartRuleKindSpec::Keyswitch { range: [a, b] } => ir::StartRule::Keyswitch {
                        range: a.min(b)..=a.max(b),
                    },
                    StartRuleKindSpec::Controller { cc, range: [a, b] } => {
                        ir::StartRule::Controller {
                            cc,
                            range: a.min(b)..=a.max(b),
                        }
                    }
                    StartRuleKindSpec::RoundRobin {
                        scope,
                        position,
                        length,
                        random,
                        no_repeat,
                        release_redraws,
                    } => ir::StartRule::RoundRobin {
                        scope: map_rr_scope(scope),
                        position,
                        length,
                        random,
                        no_repeat,
                        release_redraws,
                    },
                    StartRuleKindSpec::Cycle { random } => ir::StartRule::Cycle { random },
                    StartRuleKindSpec::Random { lo, hi } => ir::StartRule::Random { lo, hi },
                    StartRuleKindSpec::Recent { group, ms } => ir::StartRule::Recent { group, ms },
                };
                (join, rule)
            })
            .collect();

        let mods = g
            .mods
            .iter()
            .enumerate()
            .map(|(slot, m)| ir::Mod {
                name: m.name.clone(),
                slot: u16::try_from(slot).unwrap_or(u16::MAX),
                target: 0,
                bypass: m.bypass,
                route: match m.kind {
                    ModKindSpec::Volume {
                        source,
                        intensity,
                        curve,
                        tau_ms,
                    } => ir::ModRoute::new(map_source(source), ir::ParamAddr::Volume, intensity)
                        .law(ir::RouteLaw::Gain(map_curve(curve)))
                        .smooth(tau_ms),
                    ModKindSpec::Pitch {
                        source,
                        semitones,
                        depth,
                        tau_ms,
                    } => ir::ModRoute::new(map_source(source), ir::ParamAddr::Pitch, depth)
                        .span(semitones)
                        .smooth(tau_ms),
                    ModKindSpec::Pan { source, amount } => {
                        ir::ModRoute::new(map_source(source), ir::ParamAddr::Pan, amount)
                    }
                    ModKindSpec::SampleStart { source, depth } => {
                        ir::ModRoute::new(map_source(source), ir::ParamAddr::SampleStart, depth)
                    }
                    ModKindSpec::Release {
                        source,
                        intensity,
                        scale,
                    } => ir::ModRoute::new(
                        map_source(source),
                        ir::ParamAddr::EnvelopeStage {
                            envelope: None,
                            stage: ir::EnvStage::Release,
                        },
                        intensity,
                    )
                    .law(ir::RouteLaw::Time(map_time_scale(scale))),
                },
            })
            .collect();

        groups.push(ir::Group {
            name: g.name.clone(),
            volume_db: g.volume_db,
            pan: g.pan.clamp(-1.0, 1.0),
            tune: g.tune,
            keytrack: g.keytrack,
            envelope: ir::Envelope {
                delay: g.envelope.delay.max(0.0),
                attack: g.envelope.attack.max(0.0),
                hold: g.envelope.hold.max(0.0),
                decay: g.envelope.decay.max(0.0),
                sustain: g.envelope.sustain.clamp(0.0, 1.0),
                release: g.envelope.release.max(0.0),
                release_delay: 0.0,
                attack_shape: g.envelope.attack_shape,
                decay_shape: g.envelope.decay_shape,
                release_shape: g.envelope.release_shape,
                lag: 0.0,
                floor: 0.0,
                depth: 1.0,
                one_shot: g.envelope.one_shot,
            },
            mods,
            trigger: map_trigger(g.trigger),
            one_shot: g.one_shot,
            pressure_stop: g.pressure_stop,
            release_group: g.release_group,
            start,
            polyphony: g.polyphony,
            voice_group: g.voice_group,
            off_by: g.off_by.clone(),
            bus: g.bus,
            generator: g
                .generator
                .as_ref()
                .map(|gen_spec| map_generator(gen_spec, base, &mut pool, &mut notes)),
            relays: g
                .relays
                .iter()
                .map(|r| ir::Relay {
                    on: match r.on {
                        RelayOnSpec::NoteOff => ir::RelayOn::NoteOff,
                        RelayOnSpec::Aftertouch { threshold } => {
                            ir::RelayOn::Aftertouch { threshold }
                        }
                    },
                    key: r.key,
                    velocity: r.velocity,
                    velocity_scale: r.velocity_scale,
                })
                .collect(),
            zones,
            ..ir::Group::DEFAULT
        });
    }

    let mut instrument = ir::Instrument {
        name: spec.name.clone(),
        samples: pool.into_samples(),
        groups,
        buses,
        voices: spec.voices,
        steal: map_steal(spec.steal),
        steal_released_first: spec.steal_released_first,
        steal_fade_ms: spec.steal_fade_ms,
        voice_groups,
        graph: spec.graph.as_ref().map(map_graph),
        diagnostics: notes.finish(),
        ..ir::Instrument::DEFAULT
    };
    let validation = ir::validate(&instrument);
    instrument.diagnostics.extend(validation);
    Ok(instrument)
}

/// Exports an [`ir::Instrument`] into a portable [`InstrumentSpec`] (for
/// saving as `.kontra` TOML/JSON/binary or debugging translated instruments).
///
/// # Errors
/// Returns [`Error::UnsupportedExport`] if the instrument contains a generator
/// or audio-graph effect that cannot be represented losslessly by the `.kontra`
/// schema.
/// Diagnostics returned by [`from_ir_with_report`] for any IR features
/// that could not be represented losslessly by [`InstrumentSpec`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExportReport {
    /// Human-readable descriptions of modulation routes skipped during export.
    pub dropped_mod_routes: Vec<String>,
}

/// Exports an [`ir::Instrument`] into a portable [`InstrumentSpec`], discarding
/// non-fatal export diagnostics. Use [`from_ir_with_report`] when auditing
/// lossless round-trips.
///
/// # Errors
/// Returns [`Error::UnsupportedExport`] if the instrument contains a generator
/// or audio-graph effect that cannot be represented losslessly by the `.kontra`
/// schema.
pub fn from_ir(instrument: &ir::Instrument, base: Option<&Path>) -> Result<InstrumentSpec, Error> {
    Ok(from_ir_with_report(instrument, base)?.0)
}

/// Exports an [`ir::Instrument`] into a portable [`InstrumentSpec`] alongside
/// an [`ExportReport`] listing any modulation routes not representable in the
/// `.kontra` schema (instead of dropping them silently).
///
/// # Errors
/// Returns [`Error::UnsupportedExport`] if the instrument contains a generator
/// or audio-graph effect that cannot be represented losslessly by the `.kontra`
/// schema.
pub fn from_ir_with_report(
    instrument: &ir::Instrument,
    base: Option<&Path>,
) -> Result<(InstrumentSpec, ExportReport), Error> {
    let mut report = ExportReport::default();
    let sample_ref = |idx: usize| -> Result<String, Error> {
        let Some(s) = instrument.samples.get(idx) else {
            return Err(Error::UnsupportedExport(format!(
                "sample index {idx} out of bounds (samples: {})",
                instrument.samples.len()
            )));
        };
        if let Some(root) = base
            && let Ok(rel) = s.file.strip_prefix(root)
        {
            return Ok(rel.to_string_lossy().replace('\\', "/"));
        }
        Ok(s.file.to_string_lossy().replace('\\', "/"))
    };

    let graph = instrument.graph.as_ref().map(unmap_graph).transpose()?;

    let mut groups = Vec::with_capacity(instrument.groups.len());
    for g in &instrument.groups {
        let generator = g
            .generator
            .as_ref()
            .map(|gen_| unmap_generator(gen_, &sample_ref))
            .transpose()?;
        let is_osc = matches!(g.generator, Some(ir::Generator::Oscillator { .. }));
        let mut zones = Vec::with_capacity(g.zones.len());
        for z in &g.zones {
            let sample = if is_osc && instrument.samples.get(z.sample).is_none() {
                String::new()
            } else {
                sample_ref(z.sample)?
            };
            let (sample_offset, sample_len) = instrument
                .samples
                .get(z.sample)
                .map(|s| ((s.offset > 0).then_some(s.offset), s.len))
                .unwrap_or((None, None));
            zones.push(ZoneSpec {
                sample,
                sample_offset,
                sample_len,
                keys: [*z.keys.start(), *z.keys.end()],
                velocities: [*z.velocities.start(), *z.velocities.end()],
                root: z.root,
                tune: z.tune,
                volume_db: z.volume_db,
                pan: z.pan,
                start: z.start,
                end: Some(z.end),
                start_mod: z.start_mod,
                reverse: z.reverse,
                velocity_fade: (z.velocity_fade != (0, 0))
                    .then_some([z.velocity_fade.0, z.velocity_fade.1]),
                key_fade: (z.key_fade != (0, 0)).then_some([z.key_fade.0, z.key_fade.1]),
                loops: z
                    .loops
                    .iter()
                    .map(|l| LoopSpec {
                        start: l.start,
                        end: l.end,
                        crossfade: l.crossfade,
                        count: l.count,
                        alternating: l.alternating,
                        until_release: l.until_release,
                        tune_ratio: l.tune_ratio,
                    })
                    .collect(),
                crossfades: z
                    .crossfades
                    .iter()
                    .map(|xf| CrossfadeSpec {
                        control: unmap_xfade_ctrl(xf.control),
                        fade_in: xf.fade_in.map(|(a, b)| [a, b]),
                        fade_out: xf.fade_out.map(|(a, b)| [a, b]),
                        law: unmap_xfade_law(xf.law),
                    })
                    .collect(),
            });
        }
        groups.push(GroupSpec {
            name: g.name.clone(),
            volume_db: g.volume_db,
            pan: g.pan,
            tune: g.tune,
            keytrack: g.keytrack,
            trigger: unmap_trigger(g.trigger),
            one_shot: g.one_shot,
            pressure_stop: g.pressure_stop,
            release_group: g.release_group,
            relays: g
                .relays
                .iter()
                .map(|r| RelaySpec {
                    on: match r.on {
                        ir::RelayOn::NoteOff => RelayOnSpec::NoteOff,
                        ir::RelayOn::Aftertouch { threshold } => {
                            RelayOnSpec::Aftertouch { threshold }
                        }
                    },
                    key: r.key,
                    velocity: r.velocity,
                    velocity_scale: r.velocity_scale,
                })
                .collect(),
            polyphony: g.polyphony,
            voice_group: g.voice_group,
            off_by: g.off_by.clone(),
            bus: g.bus,
            generator,
            envelope: EnvelopeSpec {
                delay: g.envelope.delay,
                attack: g.envelope.attack,
                hold: g.envelope.hold,
                decay: g.envelope.decay,
                sustain: g.envelope.sustain,
                release: g.envelope.release,
                attack_shape: g.envelope.attack_shape,
                decay_shape: g.envelope.decay_shape,
                release_shape: g.envelope.release_shape,
                one_shot: g.envelope.one_shot,
            },
            start: g
                .start
                .iter()
                .map(|(join, rule)| StartRuleSpec {
                    join: unmap_join(*join),
                    rule: match rule {
                        ir::StartRule::Keyswitch { range } => StartRuleKindSpec::Keyswitch {
                            range: [*range.start(), *range.end()],
                        },
                        ir::StartRule::Controller { cc, range } => StartRuleKindSpec::Controller {
                            cc: *cc,
                            range: [*range.start(), *range.end()],
                        },
                        ir::StartRule::RoundRobin {
                            scope,
                            position,
                            length,
                            random,
                            no_repeat,
                            release_redraws,
                        } => StartRuleKindSpec::RoundRobin {
                            scope: unmap_rr_scope(*scope),
                            position: *position,
                            length: *length,
                            random: *random,
                            no_repeat: *no_repeat,
                            release_redraws: *release_redraws,
                        },
                        ir::StartRule::Cycle { random } => {
                            StartRuleKindSpec::Cycle { random: *random }
                        }
                        ir::StartRule::Random { lo, hi } => {
                            StartRuleKindSpec::Random { lo: *lo, hi: *hi }
                        }
                        ir::StartRule::Recent { group, ms } => StartRuleKindSpec::Recent {
                            group: *group,
                            ms: *ms,
                        },
                    },
                })
                .collect(),
            mods: g
                .mods
                .iter()
                .filter_map(|m| {
                    let kind = match m.route {
                        ir::ModRoute {
                            target: ir::ParamAddr::Volume,
                            source,
                            depth: intensity,
                            smooth_ms: tau_ms,
                            law: ir::RouteLaw::Gain(curve),
                            ..
                        } => ModKindSpec::Volume {
                            source: unmap_source(source)?,
                            intensity,
                            curve: unmap_curve(curve),
                            tau_ms,
                        },
                        ir::ModRoute {
                            target: ir::ParamAddr::Pitch,
                            source,
                            span: semitones,
                            depth,
                            smooth_ms: tau_ms,
                            ..
                        } => ModKindSpec::Pitch {
                            source: unmap_source(source)?,
                            semitones,
                            depth,
                            tau_ms,
                        },
                        ir::ModRoute {
                            target: ir::ParamAddr::Pan,
                            source,
                            depth: amount,
                            ..
                        } => ModKindSpec::Pan {
                            source: unmap_source(source)?,
                            amount,
                        },
                        ir::ModRoute {
                            target: ir::ParamAddr::SampleStart,
                            source,
                            depth,
                            ..
                        } => ModKindSpec::SampleStart {
                            source: unmap_source(source)?,
                            depth,
                        },
                        ir::ModRoute {
                            target:
                                ir::ParamAddr::EnvelopeStage {
                                    stage: ir::EnvStage::Release,
                                    envelope: None,
                                },
                            source,
                            depth: intensity,
                            law: ir::RouteLaw::Time(scale),
                            ..
                        } => ModKindSpec::Release {
                            source: unmap_source(source)?,
                            intensity,
                            scale: unmap_time_scale(scale),
                        },
                        other => {
                            report.dropped_mod_routes.push(format!(
                                "group `{}` mod `{}` target {:?}",
                                g.name, m.name, other.target
                            ));
                            return None;
                        }
                    };
                    Some(ModSpec {
                        name: m.name.clone(),
                        bypass: m.bypass,
                        kind,
                    })
                })
                .collect(),
            zones,
        });
    }

    Ok((
        InstrumentSpec {
            version: FORMAT_VERSION,
            name: instrument.name.clone(),
            voices: instrument.voices,
            steal: unmap_steal(instrument.steal),
            steal_released_first: instrument.steal_released_first,
            steal_fade_ms: instrument.steal_fade_ms,
            voice_groups: instrument
                .voice_groups
                .iter()
                .map(|vg| VoiceGroupSpec {
                    voices: vg.voices,
                    steal: unmap_steal(vg.steal),
                    prefer_released: vg.prefer_released,
                    fade_ms: vg.fade_ms,
                    exclusive: vg.exclusive,
                    per_note: vg.per_note,
                    legato: vg.legato,
                    returns: vg.returns,
                    per_key: vg.per_key,
                    quieter_only: vg.quieter_only,
                    release: vg.release,
                })
                .collect(),
            buses: instrument
                .buses
                .iter()
                .map(|b| BusSpec {
                    name: b.name.clone(),
                    volume_db: b.volume_db,
                    pan: b.pan,
                    to_main: b.to_main,
                    output: b.output,
                })
                .collect(),
            graph,
            groups,
        },
        report,
    ))
}

fn resolve_sample_path(base: &Path, raw: &str) -> std::path::PathBuf {
    let normalized = raw.trim().replace('\\', "/");
    let p = Path::new(&normalized);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

fn map_generator(
    g: &GeneratorSpec,
    base: &Path,
    pool: &mut SamplePool,
    notes: &mut Notes,
) -> ir::Generator {
    match g {
        GeneratorSpec::Pcm {
            sample,
            start,
            end,
            reverse,
        } => {
            let sample_path = resolve_sample_path(base, sample);
            let (idx, _) = pool.add(sample.clone(), &sample_path, notes);
            ir::Generator::Pcm {
                sample: idx,
                start: *start,
                end: *end,
                reverse: *reverse,
            }
        }
        GeneratorSpec::Oscillator {
            wave,
            tune_semitones,
            phase,
        } => ir::Generator::Oscillator {
            wave: map_osc_wave(*wave),
            tune_semitones: *tune_semitones,
            phase: *phase,
        },
        GeneratorSpec::Granular {
            sample,
            grain_ms,
            density,
            position,
            pitch_semitones,
            spread,
        } => {
            let sample_path = resolve_sample_path(base, sample);
            let (idx, _) = pool.add(sample.clone(), &sample_path, notes);
            ir::Generator::Granular {
                sample: idx,
                grain_ms: *grain_ms,
                density: *density,
                position: *position,
                pitch_semitones: *pitch_semitones,
                spread: *spread,
            }
        }
    }
}

fn unmap_generator(
    g: &ir::Generator,
    sample_ref: &impl Fn(usize) -> Result<String, Error>,
) -> Result<GeneratorSpec, Error> {
    match *g {
        ir::Generator::Pcm {
            sample,
            start,
            end,
            reverse,
        } => Ok(GeneratorSpec::Pcm {
            sample: sample_ref(sample)?,
            start,
            end,
            reverse,
        }),
        ir::Generator::Oscillator {
            wave,
            tune_semitones,
            phase,
        } => {
            let wave = unmap_osc_wave(wave).ok_or_else(|| {
                Error::UnsupportedExport(format!(
                    "oscillator waveform {wave:?} is not supported in .kontra"
                ))
            })?;
            Ok(GeneratorSpec::Oscillator {
                wave,
                tune_semitones,
                phase,
            })
        }
        ir::Generator::Granular {
            sample,
            grain_ms,
            density,
            position,
            pitch_semitones,
            spread,
        } => Ok(GeneratorSpec::Granular {
            sample: sample_ref(sample)?,
            grain_ms,
            density,
            position,
            pitch_semitones,
            spread,
        }),
        ir::Generator::Wavetable(_) => Err(Error::UnsupportedExport(
            "wavetable generator export is not supported in .kontra".into(),
        )),
        ref other => Err(Error::UnsupportedExport(format!(
            "synthesis generator {:?} export is not supported in .kontra",
            std::mem::discriminant(other)
        ))),
    }
}

mod graph;
use graph::*;

fn is_native_extension(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("kontra"))
}

fn to_format_error(path: &Path, err: Error) -> FormatError {
    match err {
        Error::Io(source) => {
            if source.kind() == std::io::ErrorKind::NotFound {
                FormatError::not_found(path, source.to_string())
            } else {
                FormatError::io(path, source)
            }
        }
        Error::Toml(e) => FormatError::malformed(path, "toml", e.to_string()),
        Error::TomlWrite(e) => FormatError::malformed(path, "toml", e.to_string()),
        Error::Json(e) => FormatError::malformed(path, "json", e.to_string()),
        Error::Binary(detail) => FormatError::malformed(path, "binary", detail),
        Error::UnsupportedVersion(ver) => FormatError::unsupported(
            path,
            format!("unsupported .kontra format version {ver} (max supported: {FORMAT_VERSION})"),
        ),
        Error::UnsupportedExport(detail) => FormatError::unsupported(path, detail),
    }
}

impl Format for Native {
    fn id(&self) -> FormatId {
        Self::ID
    }

    fn sniff(&self, path: &Path, head: &[u8]) -> Confidence {
        let ext = is_native_extension(path);
        let binary_magic = head.starts_with(BINARY_MAGIC);
        if binary_magic {
            return if ext {
                Confidence::Exact
            } else {
                Confidence::Header
            };
        }
        if ext {
            let text = std::str::from_utf8(head)
                .map(|s| s.trim_start_matches('\u{feff}').trim_start())
                .unwrap_or_default();
            if text.starts_with('{') || text.starts_with("version") {
                return Confidence::Exact;
            }
            return Confidence::Extension;
        }
        Confidence::None
    }

    fn scan(&self, root: &Path, out: &mut dyn ScanSink) -> Result<(), FormatError> {
        scan_dir(root, out, |path, sink| {
            if is_native_extension(path) {
                let name = path
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                sink.entry(ScanEntry {
                    format: Self::ID,
                    path: path.to_path_buf(),
                    name,
                    protection: ProtectionStatus::Open,
                });
            }
        })
    }

    fn load(&self, entry: &EntryRef, cx: &mut LoadCx<'_>) -> Result<ir::Instrument, FormatError> {
        let path = entry.full_path();
        let inst = load(&path).map_err(|err| to_format_error(&path, err))?;
        cx.diag.record_diagnostics(&inst.diagnostics);
        Ok(inst)
    }
}

#[cfg(test)]
mod format_tests {
    use super::*;
    use kontra_format::{LoadOptions, Notes, Registry, ScanCollector};

    #[test]
    fn native_format_sniffs_scans_and_loads_via_registry() {
        let mut reg = Registry::new();
        reg.register(Native);

        let (fmt, conf) = reg.sniff(Path::new("Pad.kontra"), BINARY_MAGIC).unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Native, Confidence::Exact));
        let (fmt, conf) = reg.sniff(Path::new("Pad.bin"), BINARY_MAGIC).unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Native, Confidence::Header));
        let (fmt, conf) = reg
            .sniff(Path::new("Pad.kontra"), b"version = 1\nname = \"Pad\"\n")
            .unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Native, Confidence::Exact));
        let (fmt, conf) = reg.sniff(Path::new("Pad.kontra"), b"").unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Native, Confidence::Extension));
        assert!(
            reg.sniff(Path::new("Other.toml"), b"version = 1\n")
                .is_none()
        );

        let root = std::env::temp_dir().join(format!("kontra-native-fmt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);

        let mut collector = ScanCollector::default();
        let err = reg.scan(&root.join("missing"), &mut collector).unwrap_err();
        assert!(matches!(err, FormatError::NotFound { .. }));

        std::fs::create_dir_all(&root).unwrap();
        let patch = root.join("Pad.kontra");
        std::fs::write(
            &patch,
            r#"version = 1
name = "Pad"
[[groups]]
name = "Main"
[[groups.zones]]
sample = "missing.wav"
keys = [60, 60]
"#,
        )
        .unwrap();

        reg.scan(&root, &mut collector).unwrap();
        assert_eq!(collector.entries.len(), 1);
        assert_eq!(collector.entries[0].path, patch);
        assert_eq!(collector.entries[0].format, FormatId::Native);

        let mut notes = Notes::default();
        let opts = LoadOptions::default();
        let mut cx = LoadCx::new(&mut notes, &opts);
        let inst = reg.load(&patch, &mut cx).unwrap();
        assert_eq!(inst.name, "Pad");
        let diags = notes.finish();
        assert!(
            diags.iter().any(|d| d.feature == "samples not found"),
            "missing sample diagnostic should be forwarded to cx.diag: {diags:?}"
        );

        std::fs::remove_dir_all(&root).unwrap();
    }
}
