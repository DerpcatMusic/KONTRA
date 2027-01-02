//! Native `.kontra` open instrument format reader, writer,
//! bundle container, unpacked creator folder, preflight linter, and IR bridge.
//!
//! Supports five interchangeable representations of the same versioned schema:
//! - **TOML** (human-readable `.kontra`, v1 through v3)
//! - **JSON** (auto-detected when the payload begins with `{`, or via [`parse_json`])
//! - **Binary envelope** (`b"KTRA\x01\x00"` + length-prefixed payload via [`to_binary`] / [`parse_bytes`])
//! - **Unpacked Creator Folder** (`*.kontra.d/` via [`folder`])
//! - **Zero-Unpack Seekable `.kontra` v2 Bundle** (`b"KTRA\x02\x00"` 4 KiB-aligned container via [`bundle`])
//!
//! Every [`kontra_ir::EffectKind`] (56/56) and [`kontra_ir::Generator`] (16/16)
//! variant, full group/bus/instrument racks, LFOs/MSEGs/shapers/blends/followers,
//! Luau/KSP scripts, convolution impulses, declarative Performance UI / Macro
//! Pages, Scala tuning metadata, and non-destructive delta presets round-trip
//! losslessly.

pub mod bundle;
pub mod effects_schema;
pub mod folder;
pub mod generators_schema;
pub mod lint;
pub mod mods_schema;
pub mod schema;
pub mod sha256;
pub mod ui_schema;

mod builder;
mod graph;

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use graph::*;
use kontra_format::builder::SamplePool;
use kontra_format::header::AudioHeader;
use kontra_format::{
    Confidence, EntryRef, Format, FormatError, FormatId, LoadCx, Notes, ProtectionStatus,
    ScanEntry, ScanSink, scan_dir,
};
use kontra_ir as ir;

use effects_schema::{map_rack, unmap_rack};
use generators_schema::{map_generator, map_wavetable, unmap_generator, unmap_wavetable};
use mods_schema::{
    map_blend, map_breakpoints, map_follower, map_lfo, map_mod, map_mod_route, map_source,
    map_transfer, unmap_blend, unmap_breakpoints, unmap_follower, unmap_lfo, unmap_mod,
    unmap_mod_route, unmap_source, unmap_transfer,
};
use schema::{
    BusSendSpec, CcLinkSpec, GlideSpec, HatControlSpec, HatCurveSpec, HeldMetaSpec,
    ImpulseCutsSpec, ImpulseSpec, KnobLinkSpec, KnobModSpec, NormalizeSpec, OutputControllersSpec,
    OutputSpec, RelayOnSpec, RelaySpec, ResponseSpec, RoutesSpec, ScriptDataSpec, ScriptSpec,
    StreamSpec, ZoneEnvelopeSpec, ZonePointSpec,
};

/// Native `.kontra` format implementation for [`kontra_format::Registry`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Native;

impl Native {
    pub const ID: FormatId = FormatId::Native;
}

pub use bundle::{
    BUNDLE_ALIGNMENT, BUNDLE_HEADER_SIZE, BundleEntry, BundleEntryKind, BundleHeader, BundleReader,
    BundleToc, LoadedBundle, load_bundle, pack_bundle, pack_folder_to_bundle,
    unpack_bundle_to_folder,
};
pub use folder::{LoadedFolder, is_kontra_folder, read_folder, write_folder};
pub use lint::{LintCode, LintIssue, LintReport, LintSeverity, lint_folder, lint_patch};
pub use schema::{
    AudioGraphSpec, BINARY_MAGIC, BUNDLE_MAGIC, BalanceSpec, BeatSliceGridSpec, BellSpec,
    BlendSpec, BreakpointSpec, BreakpointsSpec, BuilderSpec, BusSpec, ChannelLayoutSpec, ClockSpec,
    CrossfadeControlSpec, CrossfadeLawSpec, CrossfadeSpec, CurveSpec, DeltaValueSpec, DetectorSpec,
    DialectSpec, EffectKindSpec, EffectParamSpec, EffectSlotSpec, EffectSpec, EnergyChannelsSpec,
    EnvStageSpec, EnvelopeFollowerSpec, EnvelopeSpec, EqShapeSpec, Exp2Spec, FORMAT_VERSION,
    FactorSpec, GeneratorSpec, GraphEdgeSpec, GraphEffectSpec, GraphNodeSpec, GroupSpec,
    InstrumentSpec, JoinSpec, LfoParamSpec, LfoSpec, LinkedSpec, LoopSpec, ModKindSpec,
    ModRouteSpec, ModSpec, NativeUiSpec, NoteExprSpec, OscWaveSpec, ParamAddrSpec, PassSpec,
    RouteLawSpec, RrScopeSpec, ScriptSavedOverrideSpec, SliceMarkerSpec, SourceParamSpec,
    SourceSpec, StartRuleKindSpec, StartRuleSpec, StealSpec, TableValueSpec, TermSpec,
    TimeScaleSpec, TransferSpec, TriggerSpec, VoiceGroupSpec, WavetableSpec, ZoneSpec,
};
pub use ui_schema::{
    MacroBindingSpec, MacroControlSpec, MacroCurveSpec, MacroPageSpec, UI_SCHEMA_VERSION,
    UiAlignSpec, UiOrientationSpec, UiRectSpec, UiSizeSpec, UiThemeSpec, UiValidationIssue,
    UiWidgetKindSpec, UiWidgetSpec,
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("native builder: {0}")]
    Builder(String),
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
    #[error("invalid .kontra v2 bundle: {0}")]
    Bundle(String),
    #[error("unsupported .kontra format version {0} (max supported: {FORMAT_VERSION})")]
    UnsupportedVersion(u16),
    #[error("cannot losslessly export to .kontra: {0}")]
    UnsupportedExport(String),
}

/// Loads a `.kontra` file (TOML, JSON, v1 binary envelope, or zero-unpack v2
/// seekable bundle) or an unpacked `*.kontra.d/` folder from disk.
pub fn load(path: &Path) -> Result<ir::Instrument, Error> {
    if is_kontra_folder(path) {
        return Ok(read_folder(path)?.instrument);
    }

    // Peek magic first so large seekable v2 bundles never read audio payloads into RAM.
    let mut head = [0u8; 6];
    let n = {
        let mut f = File::open(path)?;
        f.read(&mut head)?
    };
    if n >= BUNDLE_MAGIC.len() && head == *BUNDLE_MAGIC {
        return Ok(load_bundle(path)?.instrument);
    }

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

/// Parses `.kontra` bytes (auto-detecting v2 bundle magic, v1 binary magic,
/// JSON, or TOML) and translates them into an [`ir::Instrument`].
pub fn parse_bytes(bytes: &[u8], base: &Path) -> Result<ir::Instrument, Error> {
    let spec = decode_bytes(bytes)?;
    to_ir(&spec, base)
}

/// Decodes raw `.kontra` bytes into an [`InstrumentSpec`] without touching disk samples.
pub fn decode_bytes(bytes: &[u8]) -> Result<InstrumentSpec, Error> {
    if bytes.starts_with(BUNDLE_MAGIC) {
        return bundle::decode_bundle_manifest_bytes(bytes);
    }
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
    validate_version(spec)?;
    Ok(toml::to_string_pretty(spec)?)
}

/// Serializes an [`InstrumentSpec`] to pretty JSON.
pub fn to_json(spec: &InstrumentSpec) -> Result<String, Error> {
    validate_version(spec)?;
    Ok(serde_json::to_string_pretty(spec)?)
}

/// Serializes an [`InstrumentSpec`] into KONTRA's compact binary envelope
/// (`BINARY_MAGIC` + u32 LE payload length + compact JSON payload).
pub fn to_binary(spec: &InstrumentSpec) -> Result<Vec<u8>, Error> {
    validate_version(spec)?;
    let payload = serde_json::to_vec(spec)?;
    let len = u32::try_from(payload.len())
        .map_err(|_| Error::Binary("payload exceeds 4 GiB limit".into()))?;
    let mut out = Vec::with_capacity(BINARY_MAGIC.len() + 4 + payload.len());
    out.extend_from_slice(BINARY_MAGIC);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

pub(crate) fn validate_version(spec: &InstrumentSpec) -> Result<(), Error> {
    if spec.version == 0 || spec.version > FORMAT_VERSION {
        return Err(Error::UnsupportedVersion(spec.version));
    }
    if spec.version < 3 && spec.builder.is_some() {
        return Err(Error::Builder(
            "set version = 3 to use authoring rules".into(),
        ));
    }
    Ok(())
}

pub(crate) fn check_version(spec: InstrumentSpec) -> Result<InstrumentSpec, Error> {
    validate_version(&spec)?;
    Ok(spec)
}

/// Translates a decoded [`InstrumentSpec`] into a validated [`ir::Instrument`],
/// resolving sample paths relative to `base`.
pub fn to_ir(spec: &InstrumentSpec, base: &Path) -> Result<ir::Instrument, Error> {
    to_ir_with_sample_resolver(spec, |raw, offset, len, pool, notes| {
        let sample_path = resolve_sample_path(base, raw);
        pool.add_slice(raw.to_owned(), &sample_path, offset, len, notes)
    })
}

pub(crate) fn to_ir_with_sample_resolver<F>(
    spec: &InstrumentSpec,
    mut resolve_sample: F,
) -> Result<ir::Instrument, Error>
where
    F: for<'a> FnMut(
        &str,
        u64,
        Option<u64>,
        &'a mut SamplePool<'static>,
        &mut Notes,
    ) -> (usize, Option<&'a AudioHeader>),
{
    let resolved = builder::resolve(spec)?;
    let spec = resolved.as_ref();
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
            name: b.name.clone(),
            volume_db: b.volume_db,
            pan: b.pan.clamp(-1.0, 1.0),
            inserts: map_rack(&b.inserts, b.inserts_len, &mut notes),
            sends: b
                .sends
                .iter()
                .map(|s| ir::BusSend {
                    bus: s.bus,
                    level: s.level,
                    post_fader: s.post_fader,
                    pre_fx: s.pre_fx,
                    pan: s.pan,
                })
                .collect(),
            to_main: b.to_main,
            output: b.output,
            muted: b.muted,
            solo: b.solo,
            solo_safe: b.solo_safe,
            mods: b.mods.iter().copied().map(map_mod_route).collect(),
            blends: b.blends.iter().map(map_blend).collect(),
            lfos: b.lfos.iter().copied().map(map_lfo).collect(),
        })
        .collect();

    let mut groups = Vec::with_capacity(spec.groups.len());
    for g in &spec.groups {
        let is_synth_no_sample = g
            .generator
            .as_ref()
            .is_some_and(|gen_spec| gen_spec.is_synth_without_sample());
        let mut zones = Vec::with_capacity(g.zones.len());
        for z in &g.zones {
            let (sample_idx, total) = if is_synth_no_sample && z.sample.is_empty() {
                (0, 0)
            } else {
                let offset = z.sample_offset.unwrap_or(0);
                let (idx, hdr) =
                    resolve_sample(&z.sample, offset, z.sample_len, &mut pool, &mut notes);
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
            let envelopes = z
                .envelopes
                .iter()
                .map(|ze| ir::ZoneEnvelope {
                    slot: ze.slot,
                    points: ze
                        .points
                        .iter()
                        .map(|p| ir::ZonePoint {
                            frame: p.frame,
                            value: p.value,
                            curve: p.curve,
                        })
                        .collect(),
                    loop_range: ze.loop_range.map(|[a, b]| (a, b)),
                    speed_lock: ze.speed_lock,
                })
                .collect();
            let [klo, khi] = z.keys;
            let [vlo, vhi] = z.velocities;
            let id = z.id.unwrap_or(next_zone_id);
            next_zone_id = id.saturating_add(1).max(next_zone_id.saturating_add(1));
            zones.push(ir::Zone {
                id,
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
                one_shot: z.one_shot,
                reverse: z.reverse,
                mix: z.mix.clone(),
                slot: z.slot,
                envelopes,
            });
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
            .map(|(slot, m)| map_mod(m, slot))
            .collect();

        let generator = g.generator.as_ref().map(|gen_spec| {
            map_generator(gen_spec, &mut |sample_path| {
                resolve_sample(sample_path, 0, None, &mut pool, &mut notes).0
            })
        });

        let inserts = map_rack(&g.inserts, g.inserts_len, &mut notes);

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
                release_delay: g.envelope.release_delay.max(0.0),
                attack_shape: g.envelope.attack_shape,
                decay_shape: g.envelope.decay_shape,
                release_shape: g.envelope.release_shape,
                lag: g.envelope.lag.max(0.0),
                floor: g.envelope.floor,
                depth: g.envelope.depth,
                one_shot: g.envelope.one_shot,
            },
            mods,
            trigger: map_trigger(g.trigger),
            release_decay_db: g.release_decay_db,
            one_shot: g.one_shot,
            pressure_stop: g.pressure_stop,
            release_group: g.release_group,
            repeat_cuts: g.repeat_cuts,
            offset_limited: g.offset_limited,
            start,
            polyphony: g.polyphony,
            off_by: g.off_by.clone(),
            bus: g.bus,
            purged: g.purged,
            muted: g.muted,
            stream: g.stream.map(|s| ir::Stream {
                bytes_per_channel: s.bytes_per_channel,
                grain: s.grain,
            }),
            wavetable: g.wavetable.map(map_wavetable),
            generator,
            speed: g.speed,
            voice_group: g.voice_group,
            held: g.held.iter().map(|h| (h.slot, h.key, h.value)).collect(),
            knob_links: (g.knob_links.iter())
                .map(|l| ir::KnobLink {
                    cc: l.cc,
                    knob: map_group_knob(l.knob),
                    slot: l.slot,
                    from: l.from,
                    to: l.to,
                })
                .collect(),
            cycling: g.cycling,
            glide: g.glide.map(|gl| ir::Glide {
                scope: gl.scope,
                depth: gl.depth,
                range: gl.range,
                from_heard: gl.from_heard,
                seconds: gl.seconds,
                per_semitone: gl.per_semitone,
                legato: gl.legato,
                resume: gl.resume,
                curve: gl.curve,
            }),
            inserts,
            amp_split: g.amp_split,
            envelopes: g.envelopes.iter().map(map_breakpoints).collect(),
            lfos: g.lfos.iter().copied().map(map_lfo).collect(),
            shapers: g.shapers.iter().map(map_transfer).collect(),
            blends: g.blends.iter().map(map_blend).collect(),
            followers: g.followers.iter().copied().map(map_follower).collect(),
            routes: g
                .routes
                .iter()
                .map(|r| ir::Routes {
                    slot: r.slot,
                    name: r.name.clone(),
                    names: r.names.clone(),
                    depths: r.depths.clone(),
                })
                .collect(),
            relays: g
                .relays
                .iter()
                .map(|r| ir::Relay {
                    on: match r.on {
                        RelayOnSpec::NoteOff => ir::RelayOn::NoteOff,
                        RelayOnSpec::Aftertouch { threshold } => {
                            ir::RelayOn::Aftertouch { threshold }
                        }
                        RelayOnSpec::Cc {
                            cc,
                            low,
                            high,
                            initial,
                            group,
                        } => ir::RelayOn::Cc {
                            cc,
                            low,
                            high,
                            initial,
                            group,
                        },
                    },
                    key: r.key,
                    velocity: r.velocity,
                    velocity_scale: r.velocity_scale,
                })
                .collect(),
            zones,
        });
    }

    let impulses = spec
        .impulses
        .iter()
        .map(|imp| {
            let (sample_idx, _) = resolve_sample(&imp.sample, 0, None, &mut pool, &mut notes);
            ir::Impulse {
                sample: sample_idx,
                reverse: imp.reverse,
                normalize: imp.normalize.map(|n| ir::Normalize {
                    energy: n.energy,
                    max_gain: n.max_gain,
                    floor: n.floor,
                    channels: map_energy_channels(n.channels),
                    after_resample: n.after_resample,
                }),
                predelay_ms: imp.predelay_ms,
                cuts: imp.cuts.map(|c| ir::ImpulseCuts {
                    early: c.early,
                    late: c.late,
                    crossover: c.crossover,
                }),
                envelope: imp.envelope,
                mix: imp.mix,
                size: imp.size,
                length: imp.length,
                window_whole: imp.window_whole,
                rate_divisor: imp.rate_divisor,
                er_lr_boundary: imp.er_lr_boundary,
            }
        })
        .collect();

    let responses = spec
        .responses
        .iter()
        .map(|resp| {
            let (idx, _) = resolve_sample(&resp.sample, 0, None, &mut pool, &mut notes);
            (resp.name.clone(), idx)
        })
        .collect();

    let mut scripts = Vec::with_capacity(spec.scripts.len());
    for sc in &spec.scripts {
        let mut data = Vec::with_capacity(sc.data.len());
        for item in &sc.data {
            let bytes = sha256::from_hex(&item.data_hex).map_err(|msg| {
                Error::Binary(format!(
                    "invalid hex in script `{}` data `{}`: {msg}",
                    sc.name, item.name
                ))
            })?;
            data.push((item.name.clone(), bytes));
        }
        scripts.push(ir::Script {
            name: sc.name.clone(),
            slot: sc.slot,
            dialect: map_dialect(sc.dialect),
            source: sc.source.clone(),
            saved: sc.saved.clone(),
            data,
            links: sc
                .links
                .iter()
                .map(|l| ir::CcLink {
                    cc: l.cc,
                    control: map_linked(l.control),
                    from: l.from,
                    to: l.to,
                })
                .collect(),
            container: sc.container.as_ref().map(PathBuf::from),
            player: sc.player,
            midi_channel: sc.midi_channel,
        });
    }

    let inserts = map_rack(&spec.inserts, spec.inserts_len, &mut notes);
    let sends = map_rack(&spec.sends, spec.sends_len, &mut notes);
    let main = map_rack(&spec.main, spec.main_len, &mut notes);

    let output = ir::Output {
        volume_db: spec.output.volume_db,
        pan: spec.output.pan.clamp(-1.0, 1.0),
        balance: map_balance(spec.output.balance),
        mono: spec.output.mono.map(map_balance),
        volume_tau_ms: spec.output.volume_tau_ms,
        pan_slew_ms: spec.output.pan_slew_ms,
        controllers: spec.output.controllers.map(|c| ir::OutputControllers {
            volume: c.volume,
            pan: c.pan,
            top_db: c.top_db,
            power: c.power,
            expression: c.expression,
        }),
    };

    let knob_mods = spec
        .knob_mods
        .iter()
        .map(|km| ir::KnobMod {
            script: km.script,
            name: km.name.clone(),
            source: map_source(km.source),
            scale: km.scale,
        })
        .collect();
    let knob_blends = spec.knob_blends.iter().map(map_blend).collect();
    let knob_lfos = spec.knob_lfos.iter().copied().map(map_lfo).collect();

    let hat_control = spec.hat_control.map(|h| ir::HatControl {
        cc: h.cc,
        curve: ir::HatCurve {
            lo: h.curve.lo,
            hi: h.curve.hi,
            lim: h.curve.lim,
            gamma: h.curve.gamma,
            high_is_closed: h.curve.high_is_closed,
        },
        transmute_enabled: h.transmute_enabled,
        transmute_crossfade_ms: h.transmute_crossfade_ms,
        transmute_loss_db: h.transmute_loss_db,
        transmute_match_phase: h.transmute_match_phase,
        chick_enabled: h.chick_enabled,
        chick_key: h.chick_key,
        closed_threshold: h.closed_threshold,
        splash_enabled: h.splash_enabled,
        splash_key: h.splash_key,
        splash_sensitivity: h.splash_sensitivity,
        held_grab_threshold: h.held_grab_threshold,
    });

    let graph = spec.graph.as_ref().map(|g| map_graph(g, &mut notes));

    let name = if spec.name.is_empty() {
        spec.metadata
            .as_ref()
            .map_or_else(String::new, |m| m.name.clone())
    } else {
        spec.name.clone()
    };

    let mut instrument = ir::Instrument {
        name,
        samples: pool.into_samples(),
        groups,
        buses,
        scripts,
        voices: spec.voices,
        steal: map_steal(spec.steal),
        steal_released_first: spec.steal_released_first,
        steal_fade_ms: spec.steal_fade_ms,
        default_keyswitch: spec.default_keyswitch,
        voice_groups,
        inserts,
        sends,
        main,
        output,
        route_pitch: map_exp2(spec.route_pitch),
        steal_whole_groups: spec.steal_whole_groups,
        recalled: spec.recalled,
        impulses,
        responses,
        knob_mods,
        knob_blends,
        knob_lfos,
        graph,
        hat_control,
        diagnostics: notes.finish(),
        ..ir::Instrument::DEFAULT
    };
    let validation = ir::validate(&instrument);
    instrument.diagnostics.extend(validation);
    Ok(instrument)
}

/// Diagnostics returned by [`from_ir_with_report`] for any IR features
/// that could not be represented losslessly by [`InstrumentSpec`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ExportReport {
    /// Human-readable descriptions of modulation routes skipped during export
    /// (always empty in `.kontra` v2).
    pub dropped_mod_routes: Vec<String>,
}

/// Losslessly exports an [`ir::Instrument`] into a portable v2 [`InstrumentSpec`].
///
/// # Errors
/// Returns [`Error::UnsupportedExport`] only when the IR contains out-of-bounds
/// sample indices or prepare-only runtime graph nodes ([`ir::GraphNodeKind::InstrumentBus`]).
pub fn from_ir(instrument: &ir::Instrument, base: Option<&Path>) -> Result<InstrumentSpec, Error> {
    Ok(from_ir_with_report(instrument, base)?.0)
}

/// Losslessly exports an [`ir::Instrument`] into a portable v2 [`InstrumentSpec`]
/// alongside an [`ExportReport`].
pub fn from_ir_with_report(
    instrument: &ir::Instrument,
    base: Option<&Path>,
) -> Result<(InstrumentSpec, ExportReport), Error> {
    let report = ExportReport::default();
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
        let is_synth_no_sample = g
            .generator
            .as_ref()
            .is_some_and(ir::Generator::is_synth_without_sample);
        let mut zones = Vec::with_capacity(g.zones.len());
        for z in &g.zones {
            let sample = if is_synth_no_sample && instrument.samples.get(z.sample).is_none() {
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
                tags: Default::default(),
                id: Some(z.id),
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
                one_shot: z.one_shot,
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
                slices: None,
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
                mix: z.mix.clone(),
                slot: z.slot,
                envelopes: z
                    .envelopes
                    .iter()
                    .map(|ze| ZoneEnvelopeSpec {
                        slot: ze.slot,
                        points: ze
                            .points
                            .iter()
                            .map(|p| ZonePointSpec {
                                frame: p.frame,
                                value: p.value,
                                curve: p.curve,
                            })
                            .collect(),
                        loop_range: ze.loop_range.map(|(a, b)| [a, b]),
                        speed_lock: ze.speed_lock,
                    })
                    .collect(),
            });
        }
        let (g_inserts, g_inserts_len) = unmap_rack(&g.inserts);
        groups.push(GroupSpec {
            name: g.name.clone(),
            volume_db: g.volume_db,
            pan: g.pan,
            tune: g.tune,
            keytrack: g.keytrack,
            trigger: unmap_trigger(g.trigger),
            release_decay_db: g.release_decay_db,
            one_shot: g.one_shot,
            pressure_stop: g.pressure_stop,
            release_group: g.release_group,
            repeat_cuts: g.repeat_cuts,
            offset_limited: g.offset_limited,
            polyphony: g.polyphony,
            voice_group: g.voice_group,
            off_by: g.off_by.clone(),
            bus: g.bus,
            purged: g.purged,
            muted: g.muted,
            stream: g.stream.map(|s| StreamSpec {
                bytes_per_channel: s.bytes_per_channel,
                grain: s.grain,
            }),
            wavetable: g.wavetable.map(unmap_wavetable),
            generator,
            speed: g.speed,
            knob_links: (g.knob_links.iter())
                .map(|l| KnobLinkSpec {
                    cc: l.cc,
                    knob: unmap_group_knob(l.knob),
                    slot: l.slot,
                    from: l.from,
                    to: l.to,
                })
                .collect(),
            held: g
                .held
                .iter()
                .map(|&(slot, key, value)| HeldMetaSpec { slot, key, value })
                .collect(),
            cycling: g.cycling,
            glide: g.glide.map(|gl| GlideSpec {
                scope: gl.scope,
                depth: gl.depth,
                range: gl.range,
                from_heard: gl.from_heard,
                seconds: gl.seconds,
                per_semitone: gl.per_semitone,
                legato: gl.legato,
                resume: gl.resume,
                curve: gl.curve,
            }),
            inserts: g_inserts,
            inserts_len: g_inserts_len,
            amp_split: g.amp_split,
            envelope: EnvelopeSpec {
                delay: g.envelope.delay,
                attack: g.envelope.attack,
                hold: g.envelope.hold,
                decay: g.envelope.decay,
                sustain: g.envelope.sustain,
                release: g.envelope.release,
                release_delay: g.envelope.release_delay,
                attack_shape: g.envelope.attack_shape,
                decay_shape: g.envelope.decay_shape,
                release_shape: g.envelope.release_shape,
                lag: g.envelope.lag,
                floor: g.envelope.floor,
                depth: g.envelope.depth,
                one_shot: g.envelope.one_shot,
            },
            envelopes: g.envelopes.iter().map(unmap_breakpoints).collect(),
            lfos: g.lfos.iter().copied().map(unmap_lfo).collect(),
            shapers: g.shapers.iter().map(unmap_transfer).collect(),
            blends: g.blends.iter().map(unmap_blend).collect(),
            followers: g.followers.iter().copied().map(unmap_follower).collect(),
            routes: g
                .routes
                .iter()
                .map(|r| RoutesSpec {
                    slot: r.slot,
                    name: r.name.clone(),
                    names: r.names.clone(),
                    depths: r.depths.clone(),
                })
                .collect(),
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
            mods: g.mods.iter().map(unmap_mod).collect(),
            relays: g
                .relays
                .iter()
                .map(|r| RelaySpec {
                    on: match r.on {
                        ir::RelayOn::NoteOff => RelayOnSpec::NoteOff,
                        ir::RelayOn::Aftertouch { threshold } => {
                            RelayOnSpec::Aftertouch { threshold }
                        }
                        ir::RelayOn::Cc {
                            cc,
                            low,
                            high,
                            initial,
                            group,
                        } => RelayOnSpec::Cc {
                            cc,
                            low,
                            high,
                            initial,
                            group,
                        },
                    },
                    key: r.key,
                    velocity: r.velocity,
                    velocity_scale: r.velocity_scale,
                })
                .collect(),
            zones,
        });
    }

    let buses = instrument
        .buses
        .iter()
        .map(|b| {
            let (b_inserts, b_inserts_len) = unmap_rack(&b.inserts);
            BusSpec {
                name: b.name.clone(),
                volume_db: b.volume_db,
                pan: b.pan,
                to_main: b.to_main,
                output: b.output,
                muted: b.muted,
                solo: b.solo,
                solo_safe: b.solo_safe,
                inserts: b_inserts,
                inserts_len: b_inserts_len,
                sends: b
                    .sends
                    .iter()
                    .map(|s| BusSendSpec {
                        bus: s.bus,
                        level: s.level,
                        post_fader: s.post_fader,
                        pre_fx: s.pre_fx,
                        pan: s.pan,
                    })
                    .collect(),
                mods: b.mods.iter().copied().map(unmap_mod_route).collect(),
                blends: b.blends.iter().map(unmap_blend).collect(),
                lfos: b.lfos.iter().copied().map(unmap_lfo).collect(),
            }
        })
        .collect();

    let (inserts, inserts_len) = unmap_rack(&instrument.inserts);
    let (sends, sends_len) = unmap_rack(&instrument.sends);
    let (main, main_len) = unmap_rack(&instrument.main);

    let impulses = instrument
        .impulses
        .iter()
        .map(|imp| {
            Ok(ImpulseSpec {
                sample: sample_ref(imp.sample)?,
                reverse: imp.reverse,
                normalize: imp.normalize.map(|n| NormalizeSpec {
                    energy: n.energy,
                    max_gain: n.max_gain,
                    floor: n.floor,
                    channels: unmap_energy_channels(n.channels),
                    after_resample: n.after_resample,
                }),
                predelay_ms: imp.predelay_ms,
                cuts: imp.cuts.map(|c| ImpulseCutsSpec {
                    early: c.early,
                    late: c.late,
                    crossover: c.crossover,
                }),
                envelope: imp.envelope,
                mix: imp.mix,
                size: imp.size,
                length: imp.length,
                window_whole: imp.window_whole,
                rate_divisor: imp.rate_divisor,
                er_lr_boundary: imp.er_lr_boundary,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;

    let responses = instrument
        .responses
        .iter()
        .map(|(name, idx)| {
            Ok(ResponseSpec {
                name: name.clone(),
                sample: sample_ref(*idx)?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;

    let scripts = instrument
        .scripts
        .iter()
        .map(|sc| ScriptSpec {
            name: sc.name.clone(),
            slot: sc.slot,
            dialect: unmap_dialect(sc.dialect),
            source: sc.source.clone(),
            source_path: None,
            saved: sc.saved.clone(),
            data: sc
                .data
                .iter()
                .map(|(k, v)| ScriptDataSpec {
                    name: k.clone(),
                    data_hex: sha256::to_hex(v),
                })
                .collect(),
            links: sc
                .links
                .iter()
                .map(|l| CcLinkSpec {
                    cc: l.cc,
                    control: unmap_linked(l.control),
                    from: l.from,
                    to: l.to,
                })
                .collect(),
            container: sc
                .container
                .as_ref()
                .map(|p| p.to_string_lossy().replace('\\', "/")),
            player: sc.player,
            midi_channel: sc.midi_channel,
        })
        .collect();

    let output = OutputSpec {
        volume_db: instrument.output.volume_db,
        pan: instrument.output.pan,
        balance: unmap_balance(instrument.output.balance),
        mono: instrument.output.mono.map(unmap_balance),
        volume_tau_ms: instrument.output.volume_tau_ms,
        pan_slew_ms: instrument.output.pan_slew_ms,
        controllers: instrument
            .output
            .controllers
            .map(|c| OutputControllersSpec {
                volume: c.volume,
                pan: c.pan,
                top_db: c.top_db,
                power: c.power,
                expression: c.expression,
            }),
    };

    let knob_mods = instrument
        .knob_mods
        .iter()
        .map(|km| KnobModSpec {
            script: km.script,
            name: km.name.clone(),
            source: unmap_source(km.source),
            scale: km.scale,
        })
        .collect();
    let knob_blends = instrument.knob_blends.iter().map(unmap_blend).collect();
    let knob_lfos = instrument
        .knob_lfos
        .iter()
        .copied()
        .map(unmap_lfo)
        .collect();

    let hat_control = instrument.hat_control.map(|h| HatControlSpec {
        cc: h.cc,
        curve: HatCurveSpec {
            lo: h.curve.lo,
            hi: h.curve.hi,
            lim: h.curve.lim,
            gamma: h.curve.gamma,
            high_is_closed: h.curve.high_is_closed,
        },
        transmute_enabled: h.transmute_enabled,
        transmute_crossfade_ms: h.transmute_crossfade_ms,
        transmute_loss_db: h.transmute_loss_db,
        transmute_match_phase: h.transmute_match_phase,
        chick_enabled: h.chick_enabled,
        chick_key: h.chick_key,
        closed_threshold: h.closed_threshold,
        splash_enabled: h.splash_enabled,
        splash_key: h.splash_key,
        splash_sensitivity: h.splash_sensitivity,
        held_grab_threshold: h.held_grab_threshold,
    });

    Ok((
        InstrumentSpec {
            version: schema::DATA_VERSION,
            builder: None,
            name: instrument.name.clone(),
            metadata: None,
            ui: None,
            voices: instrument.voices,
            steal: unmap_steal(instrument.steal),
            steal_released_first: instrument.steal_released_first,
            steal_fade_ms: instrument.steal_fade_ms,
            default_keyswitch: instrument.default_keyswitch,
            steal_whole_groups: instrument.steal_whole_groups,
            recalled: instrument.recalled,
            route_pitch: unmap_exp2(instrument.route_pitch),
            output,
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
            buses,
            inserts,
            inserts_len,
            sends,
            sends_len,
            main,
            main_len,
            impulses,
            responses,
            scripts,
            knob_mods,
            knob_blends,
            knob_lfos,
            hat_control,
            graph,
            groups,
        },
        report,
    ))
}

fn resolve_sample_path(base: &Path, raw: &str) -> PathBuf {
    let normalized = raw.trim().replace('\\', "/");
    let p = Path::new(&normalized);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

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
        Error::Builder(detail) => FormatError::malformed(path, "native builder", detail),
        Error::Binary(detail) => FormatError::malformed(path, "binary", detail),
        Error::Bundle(detail) => FormatError::malformed(path, "bundle", detail),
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
        if is_kontra_folder(path) {
            return Confidence::Exact;
        }
        let ext = is_native_extension(path);
        let binary_magic = head.starts_with(BINARY_MAGIC) || head.starts_with(BUNDLE_MAGIC);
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
        if is_kontra_folder(root) {
            let name = root.file_name().map_or_else(String::new, |s| {
                let st = s.to_string_lossy();
                st.strip_suffix(".kontra.d").unwrap_or(&st).to_owned()
            });
            out.entry(ScanEntry {
                format: Self::ID,
                path: root.to_path_buf(),
                name,
                protection: ProtectionStatus::Open,
            });
            return Ok(());
        }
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
            } else if path.file_name().is_some_and(|n| n == "instrument.toml")
                && let Some(parent) = path.parent()
                && parent
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".kontra.d"))
            {
                let name = parent.file_name().map_or_else(String::new, |s| {
                    let st = s.to_string_lossy();
                    st.strip_suffix(".kontra.d").unwrap_or(&st).to_owned()
                });
                sink.entry(ScanEntry {
                    format: Self::ID,
                    path: parent.to_path_buf(),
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

// Re-export metadata & preset types at crate root.
pub use schema::{
    DeltaPresetSpec, DeltaPresetSpec as DeltaPreset, InstrumentMetadataSpec,
    InstrumentMetadataSpec as InstrumentMetadata, TuningSpec, TuningSpec as Tuning,
};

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
        let (fmt, conf) = reg.sniff(Path::new("Pad.kontra"), BUNDLE_MAGIC).unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Native, Confidence::Exact));
        let (fmt, conf) = reg.sniff(Path::new("Pad.bin"), BUNDLE_MAGIC).unwrap();
        assert_eq!((fmt.id(), conf), (FormatId::Native, Confidence::Header));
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
