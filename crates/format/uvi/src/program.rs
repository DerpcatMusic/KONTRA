//! A UVI program as the instrument model. Layers and keygroups become groups,
//! each enabled oscillator a zone. A bundle (a `SamplePath` with `*` names)
//! becomes a zone per member, its channels mixed by the keygroup's
//! GainMatrix. Scripts run on the engine; the samples they load as the
//! program loads are put on their oscillators here (see [`load`]).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;

use kontra_format::Notes;
use kontra_ir as ir;
use roxmltree::Node;

mod blend;
mod digital_eq;
mod event_proc;
mod fade;
pub(crate) mod files;
mod filters;
mod gains;
pub(crate) mod ignored;
mod lfo_routes;
mod load;
pub(crate) mod matrix;
pub(crate) mod models;
mod modulation;
mod multi_peak;
mod oscillators;
mod provenance;
mod report;
mod routing;
mod tree;
mod values;
pub use load::Swap;
use values::{db, flag, midi_or, num};

/// A sample and the loops its own file declares.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sampled {
    pub(crate) sample: ir::Sample,
    pub(crate) loops: Vec<ir::Loop>,
}

/// The samples a program names, looked up in the bank it came from.
pub(crate) trait Library {
    /// The sample `reference` names, relative to the program's folder `program_dir`.
    fn sample(&self, program_dir: &str, reference: &str) -> Result<Sampled, String>;
    /// Every Lua member of the bank, by its path: what `require` may load.
    fn modules(&self) -> Vec<(String, Vec<u8>)>;
    /// Members a script may read as data after it loads, by path
    /// ([`files::may_be_data`], at most [`files::FILE_LIMIT`] each); no
    /// bytes for one the bank's budget left out.
    fn data(&self) -> Vec<(String, Option<Vec<u8>>)> {
        Vec::new()
    }
    /// One processor sidecar, resolved at translation time only.
    fn processor_file(&self, _program_dir: &str, _path: &str) -> Option<Vec<u8>> {
        None
    }
    /// The member path of the sample `reference` names.
    fn path_of(&self, _program_dir: &str, _reference: &str) -> Option<String> {
        None
    }
    /// Every audio member under `folder` (a member path's folder, any
    /// depth), by member path.
    fn audio_under(&self, _folder: &str) -> Vec<String> {
        Vec::new()
    }
    /// Reads a UTF-8 text resource (such as an external `ScriptPath` `.lua` file).
    fn text_resource(&self, _program_dir: &str, _reference: &str) -> Option<String> {
        None
    }
}

/// Kontakt's streamed head per channel and its grain, the law the other
/// formats use for streamed zones. ponytail: UVI's own preload is not decoded
/// yet; this is the head a streamed UVI group keeps resident.
const PRELOAD_BYTES: u32 = 61_440;
const GRAIN_BYTES: u32 = 6144;

#[cfg(test)]
pub(crate) fn translate(
    program: Node,
    program_dir: &str,
    library: &impl Library,
    swaps: &dyn Fn(&ir::Script) -> Vec<Swap>,
) -> Result<ir::Instrument, String> {
    Ok(unfinished(program, program_dir, library)?.finish(swaps))
}

/// The program translated up to its scripts' load pass, which
/// [`Unfinished::finish`] runs once the caller has dropped the document.
pub(crate) fn unfinished<'a, L: Library>(
    program: Node,
    program_dir: &'a str,
    library: &'a L,
) -> Result<load::Unfinished<'a, L>, String> {
    let mut t = Translator {
        program,
        program_dir,
        library,
        out: ir::Instrument {
            name: program
                .attribute("DisplayName")
                .or_else(|| program.attribute("Name"))
                .unwrap_or_default()
                .into(),
            voices: routing::voices(program)?,
            steal_whole_groups: true,
            output: ir::Output {
                controllers: Some(routing::PART_CONTROLLERS),
                balance: routing::PART_BALANCE,
                mono: Some(routing::PART_MONO),
                ..ir::Output::UNITY
            },
            ..ir::Instrument::DEFAULT
        },
        notes: Notes::default(),
        samples: HashMap::new(),
        lookups: HashMap::new(),
        made: HashMap::new(),
        bus_of: HashMap::new(),
        fx_of: HashMap::new(),
        knobs_of: HashMap::new(),
        routed_knobs: HashMap::new(),
        knob_sets: Vec::new(),
        script_words: HashSet::new(),
        dry_of: HashMap::new(),
        rack_mix_of: HashMap::new(),
        entry: HashMap::new(),
        script_dirs: Vec::new(),
        playback_overrides: HashSet::new(),
        empty_players: HashMap::new(),
        carried: HashSet::new(),
        routed: HashMap::new(),
        units: HashMap::new(),
        glide_scopes: 0,
        lines: HashMap::new(),
        slots: HashMap::new(),
        base: Base {
            volume_db: db(num(program, "Gain", 1.0)?),
            pan: num(program, "Pan", 0.0)?.clamp(-1.0, 1.0) as f32,
            tune: num(program, "TransposeOctaves", 0.0)? * 12.0
                + num(program, "TransposeSemiTones", 0.0)?,
            streaming: flag(program, "Streaming"),
        },
    };
    models::register_all();
    t.event_processors();
    t.script_words = quoted_words(&t.out.scripts);
    t.effects();
    t.buses()?;
    if let Some(synth) = program.descendants().find(|n| n.has_tag_name("Synth")) {
        if flag(synth, "Bypass") {
            t.base.volume_db = SILENT_OSC_DB;
        } else {
            t.base.volume_db += db(num(synth, "Gain", 1.0)?);
            t.base.pan = (t.base.pan + num(synth, "Pan", 0.0)? as f32).clamp(-1.0, 1.0);
            t.base.volume_db += match num(synth, "PanLaw", 0.0)? as i32 {
                1 => -3.0,
                2 => -4.5,
                3 => -6.0,
                _ => 0.0,
            };
        }
        if flag(synth, "BypassInsertFX") {
            t.out.inserts.clear();
            if let Some(pb) = t.out.buses.iter_mut().find(|b| b.name == "ProgramInserts") {
                pb.inserts.clear();
            }
        }
    }
    for layer in program.descendants().filter(|n| n.has_tag_name("Layer")) {
        t.layer(layer)?;
    }
    t.script_routes();
    event_proc::apply_tuners(&mut t);
    // After the layers: they mark the matrix connections they carry.
    t.connections();
    t.responses();
    ignored::report(program, &mut t.notes);
    if !t.out.scripts.is_empty() {
        let tree = t.tree();
        for script in &mut t.out.scripts {
            script
                .data
                .push(("__program.lua".into(), tree.clone().into_bytes()));
        }
    }
    Ok(load::Unfinished {
        program_dir,
        library,
        out: t.out,
        notes: t.notes,
        samples: t.samples,
        lookups: t.lookups,
        script_dirs: t.script_dirs,
        playback_overrides: t.playback_overrides,
        empty_players: t.empty_players,
    })
}

/// The sample `path` names, one bank read per reference.
fn lookup(
    lookups: &mut HashMap<String, Result<Sampled, String>>,
    library: &impl Library,
    program_dir: &str,
    path: &str,
) -> Result<Sampled, String> {
    lookups
        .entry(path.into())
        .or_insert_with(|| library.sample(program_dir, path))
        .clone()
}

/// `sample`'s index in `out`, one entry per file and offset.
fn sample_entry(
    index: &mut HashMap<(PathBuf, u64), usize>,
    out: &mut Vec<ir::Sample>,
    sample: ir::Sample,
) -> usize {
    *index
        .entry((sample.file.clone(), sample.offset))
        .or_insert_with(|| {
            out.push(sample);
            out.len() - 1
        })
}

/// What a program sets for every group.
struct Base {
    volume_db: f32,
    pan: f32,
    tune: f64,
    streaming: bool,
}

struct Translator<'a, 'input, L> {
    program: Node<'a, 'input>,
    program_dir: &'a str,
    library: &'a L,
    out: ir::Instrument,
    notes: Notes,
    /// Each sample file and offset to its index in `out.samples`.
    samples: HashMap<(PathBuf, u64), usize>,
    /// Each sample reference to what the bank made of it: one header read
    /// per file, however many zones share it.
    lookups: HashMap<String, Result<Sampled, String>>,
    base: Base,
    /// The contiguous range of engine groups produced by each keygroup.
    made: HashMap<roxmltree::NodeId, Range<usize>>,
    /// Each layer's and aux's fader bus (routing.rs).
    bus_of: HashMap<roxmltree::NodeId, usize>,
    /// Each insert's effect slot, for scripts (routing.rs).
    fx_of: HashMap<roxmltree::NodeId, routing::Fx>,
    /// What each insert's numbers move, for scripts (routing.rs).
    knobs_of: HashMap<roxmltree::NodeId, usize>,
    /// A routed EQ's bus and the (slot, knob set) pairs for its band chunks.
    routed_knobs: HashMap<roxmltree::NodeId, routing::RoutedKnobs>,
    /// The distinct attribute-to-knob-index maps that [`Self::knobs_of`] index.
    knob_sets: Vec<routing::KnobMap>,
    /// Every name the program's scripts quote: only those numbers can be
    /// set by name, so only those are mapped (routing.rs).
    script_words: HashSet<String>,
    /// Each effect rack's dry bus, open while it is bypassed (routing.rs).
    dry_of: HashMap<roxmltree::NodeId, usize>,
    /// The chain and direct gain buses of a script-addressable feedback rack.
    rack_mix_of: HashMap<roxmltree::NodeId, (usize, usize)>,
    /// Each layer's first bus, where its voices play.
    entry: HashMap<roxmltree::NodeId, usize>,
    /// Each script's folder in the bank, relative to the program's.
    script_dirs: Vec<String>,
    playback_overrides: HashSet<(usize, u16)>,
    empty_players: HashMap<usize, HashMap<u16, ir::Zone>>,
    /// Matrix cell connections carried, held or live (matrix.rs).
    carried: HashSet<roxmltree::NodeId>,
    /// Each connection a route carries, to the route's key, for scripts.
    routed: HashMap<roxmltree::NodeId, usize>,
    /// Each route key's amount per unit of ratio.
    units: HashMap<usize, f32>,
    /// Glide scopes handed out: one per gliding layer.
    glide_scopes: u16,
    /// Each layer a script may switch (`PlayMode`, `Portamento*`): its
    /// voice group, glide scope and own note limit, for the tree.
    lines: HashMap<roxmltree::NodeId, (usize, u16, u16)>,
    /// Each modulator's copy on a group: `(group, node, kind)` to its index
    /// in the group's envelopes or LFOs ([`modulation::Slots`]). Keyed by
    /// identity, not value: two alike modulators a script may set apart
    /// get a slot each.
    slots: modulation::Slots,
}

/// Silenced bus/group volume matching `prelude.lua` `-200 dB` mute sentinel.
const SILENT_DB: f32 = -200.0;
/// Finite dB floor whose `DB_GAIN` evaluates to exact `0.0f32`, so
/// `OscParamKind::Bypass` (`if z.gain == 0.0 { z.gain = 1.0 }`) restores full
/// gain when a script unbypasses an initially bypassed `SamplePlayer`.
const SILENT_OSC_DB: f32 = -1000.0;

struct PlaybackSpec {
    start: u64,
    start_ms: f64,
    end: Option<u64>,
    reverse: bool,
    loop_crossfade: u64,
    link_loop_start: bool,
    loops: LoopSpec,
}

enum LoopSpec {
    PreserveFile,
    Disabled,
    Authored(ir::Loop),
}

fn parse_playback_options(player: Node) -> Result<PlaybackSpec, String> {
    let mut start = num(player, "SampleStart", 0.0)?.max(0.0).round() as u64;
    let start_ms = num(player, "SampleStartMillisecond", 0.0)?.max(0.0);
    let direct_end = num(player, "SampleEnd", 0.0)?.max(0.0).round() as u64;
    let mut end = (direct_end > 0).then_some(direct_end);
    let mut reverse = flag(player, "Reverse");
    let loop_crossfade = num(player, "LoopCrossfade", 0.0)?.max(0.0).round() as u64;
    let mut link_loop_start = false;
    let mut loops = LoopSpec::PreserveFile;
    let mut opts_set_loop = false;

    if let Some(opts) = player
        .children()
        .find(|n| n.has_tag_name("PlaybackOptions"))
    {
        if let Some(v) = opts.attribute("Start").filter(|s| !s.trim().is_empty()) {
            let parsed = v
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| format!("Start={v:?} is not a number"))?;
            let frames = parsed.max(0.0).round() as u64;
            if frames > 0 {
                start = frames;
            }
        }
        if let Some(v) = opts
            .attribute("Stop")
            .or_else(|| opts.attribute("End"))
            .filter(|s| !s.trim().is_empty())
        {
            let parsed = v
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite())
                .ok_or_else(|| format!("Stop={v:?} is not a number"))?;
            let frames = parsed.max(0.0).round() as u64;
            if frames > 0 {
                end = Some(frames);
            }
        }
        if num(opts, "PlayDirection", 0.0)? != 0.0 {
            reverse = true;
        }
        // UVI Workstation defaults PlayRelease to 1 (play past loop end on release).
        let until_release = opts
            .attribute("PlayRelease")
            .is_none_or(|_| flag(opts, "PlayRelease"));

        if let Some(loop_node) = opts.children().find(|n| n.has_tag_name("Loop")) {
            let l_start = num(loop_node, "Start", 0.0)?.max(0.0).round() as u64;
            let l_end = num(loop_node, "End", 0.0)?.max(0.0).round() as u64;
            let l_type = num(loop_node, "Type", 0.0)? as i32;
            let crossfade = loop_node
                .children()
                .find(|n| n.has_tag_name("CrossFade"))
                .map(|cf| num(cf, "Length", 0.0))
                .transpose()?
                .unwrap_or(0.0)
                .max(0.0)
                .round() as u64;
            loops = LoopSpec::Authored(ir::Loop {
                start: l_start,
                end: l_end,
                crossfade: if crossfade > 0 {
                    crossfade
                } else {
                    loop_crossfade
                },
                count: 0,
                alternating: l_type == 1,
                until_release,
                tune_ratio: 1.0,
            });
            opts_set_loop = true;
        } else if opts.attribute("LoopMode").is_some()
            || opts.attribute("LoopStart").is_some()
            || opts.attribute("LoopEnd").is_some()
        {
            let mode = num(opts, "LoopMode", 1.0)? as i32;
            if mode == 0 {
                loops = LoopSpec::Disabled;
            } else {
                let mut l_start = num(opts, "LoopStart", 0.0)?.max(0.0).round() as u64;
                link_loop_start = flag(opts, "LinkLoopStart");
                if link_loop_start && l_start < start {
                    l_start = start;
                }
                let l_end = num(opts, "LoopEnd", 0.0)?.max(0.0).round() as u64;
                let crossfade = num(opts, "CrossFade", 0.0)?.max(0.0).round() as u64;
                loops = LoopSpec::Authored(ir::Loop {
                    start: l_start,
                    end: l_end,
                    crossfade: if crossfade > 0 {
                        crossfade
                    } else {
                        loop_crossfade
                    },
                    count: 0,
                    alternating: mode == 2,
                    until_release,
                    tune_ratio: 1.0,
                });
            }
            opts_set_loop = true;
        }
    }
    if !opts_set_loop {
        if player.attribute("UseLoop").is_some() && !flag(player, "UseLoop") {
            loops = LoopSpec::Disabled;
        } else if player.attribute("LoopMode").is_some()
            || player.attribute("LoopStart").is_some()
            || player.attribute("LoopEnd").is_some()
        {
            let mode = num(player, "LoopMode", 1.0)? as i32;
            if mode == 0 && !flag(player, "UseLoop") {
                loops = LoopSpec::Disabled;
            } else {
                loops = LoopSpec::Authored(ir::Loop {
                    start: num(player, "LoopStart", 0.0)?.max(0.0).round() as u64,
                    end: num(player, "LoopEnd", 0.0)?.max(0.0).round() as u64,
                    crossfade: loop_crossfade,
                    count: 0,
                    alternating: mode == 2,
                    until_release: true,
                    tune_ratio: 1.0,
                });
            }
        }
    }
    Ok(PlaybackSpec {
        start,
        start_ms,
        end,
        reverse,
        loop_crossfade,
        link_loop_start,
        loops,
    })
}

impl<L: Library> Translator<'_, '_, L> {
    /// A layer's keygroups, by its pan, on its bus (routing.rs: the fader
    /// and sends). VWinds layers are silent on the main output (gain 0) and
    /// sound through a pre-fader send. Initially muted/bypassed layers are
    /// kept in IR (silenced) so runtime scripts can unmute/unbypass them.
    fn layer(&mut self, layer: Node) -> Result<(), String> {
        let layer_silent = flag(layer, "Mute") || flag(layer, "Bypass");
        let bus = self.entry.get(&layer.id()).copied().unwrap_or(0);
        let end = self.bus_of.get(&layer.id()).copied().unwrap_or(0);
        let fader = num(layer, "Gain", 1.0)?;
        let feeds = self.out.buses.get(end).is_some_and(|b| {
            b.sends
                .iter()
                .any(|s| s.level > 0.0 && (!s.post_fader || fader > 0.0))
        });
        let pan = num(layer, "Pan", 0.0)?;
        // A zero-gain active layer sounds only when a script raises it.
        if !layer_silent && fader == 0.0 && !feeds && self.out.scripts.is_empty() {
            let keygroups = layer.descendants().filter(|n| n.has_tag_name("Keygroup"));
            for _ in keygroups {
                self.notes.add(
                    ir::Impact::Broken,
                    "silent layer (gain 0, played by script)",
                    layer.attribute("DisplayName").unwrap_or("layer"),
                );
            }
            return Ok(());
        }
        let keys = (midi_or(layer, "LowKey", 0), midi_or(layer, "HighKey", 127));
        let vel_curve = num(layer, "VelocityCurve", 0.0)?.clamp(-1.0, 1.0) as f32;
        let (voice_group, glide) = self.layer_polyphony(layer)?;
        for keygroup in layer.descendants().filter(|n| n.has_tag_name("Keygroup")) {
            let before = self.out.groups.len();
            self.keygroup(keygroup, (1.0, pan), keys, layer_silent, voice_group)?;
            if self.out.groups.len() == before {
                continue;
            }
            self.made
                .insert(keygroup.id(), before..self.out.groups.len());
            // Different waveforms in one stack need separate engine groups,
            // all playing through the same layer.
            for group in self.out.groups.iter_mut().skip(before) {
                group.bus = bus;
                group.voice_group = group.voice_group.or(voice_group);
                group.glide = glide;
                if vel_curve != 0.0 {
                    let exp = 2.0f32.powf(vel_curve);
                    let table = (0..=127u8)
                        .map(|n| (f32::from(n) / 127.0).powf(exp))
                        .collect();
                    fade::shape_gain(group, ir::Source::Velocity, table);
                }
            }
        }
        Ok(())
    }

    /// A layer's own note limit, mono line and glide (docs/engine/voices.md),
    /// from UVIWorkstation's layer play law (the unpacked binary, around
    /// [ref] and the `uvi::Portamento` methods at
    /// [ref]..[ref]):
    /// - `CustomPolyphony` (0: the program's) counts notes; VWinds' sustain
    ///   layers hold 2. A note past it takes every voice of the oldest.
    /// - `PlayMode` 0 Poly, 1 Poly Portamento (each note slides from the last
    ///   key played, held or not), 2 Mono Retrigger (a new voice each note;
    ///   releasing it brings back an older key still down), 3 Mono
    ///   Portamento (a legato note takes over the voice and slides it), 4
    ///   Mono Portamento Slide (as 3, and a detached note slides too, from
    ///   where the last slide had got).
    /// - A layer a script may switch (it quotes `PlayMode` or a
    ///   `Portamento*` name, as Augmented Orchestra's play mode menu and
    ///   glide slider do) always gets its voice group and glide scope, the
    ///   glide at depth 0 while it does not slide; the script runtime sets
    ///   both at run time (`VoiceLine`, `GlideKnob`).
    /// - `PortamentoTime` seconds, or per semitone with `PortamentoMode` 1;
    ///   `PortamentoCurve` -1..=1, the exponential segment of [`ir::Glide`].
    /// - A stolen voice fades linearly over 10 ms (0.01 × rate at every kill
    ///   site, [ref]).
    fn layer_polyphony(
        &mut self,
        layer: Node,
    ) -> Result<(Option<usize>, Option<ir::Glide>), String> {
        // `NumVoicesPerNote` is unison voices per note (default 1 = single voice);
        // IR has no layer-level unison multiplier, so report values > 1 honestly.
        if let Some(v) = layer.attribute("NumVoicesPerNote")
            && num(layer, "NumVoicesPerNote", 1.0)? > 1.0
        {
            self.notes
                .add(ir::Impact::Audible, "unmodelled Layer.NumVoicesPerNote", v);
        }
        let mode = if layer.attribute("PlayMode").is_some() {
            num(layer, "PlayMode", 0.0)?
        } else {
            num(layer, "GlideMode", 0.0)?
        } as u8;
        let mono = matches!(mode, 2..=4);
        let slides = matches!(mode, 1 | 3 | 4);
        let live = [
            "PlayMode",
            "GlideMode",
            "GlideTime",
            "PortamentoTime",
            "PortamentoMode",
            "PortamentoCurve",
        ]
        .iter()
        .any(|w| self.script_words.contains(*w));
        let glide = (slides || live).then(|| -> Result<_, String> {
            let seconds = if layer.attribute("PortamentoTime").is_some() {
                num(layer, "PortamentoTime", 0.03)?
            } else {
                num(layer, "GlideTime", 0.03)?
            };
            Ok(ir::Glide {
                scope: self.glide_scopes,
                depth: if slides { 1.0 } else { 0.0 },
                range: f32::INFINITY,
                from_heard: false,
                seconds: seconds.max(0.0) as f32,
                per_semitone: num(layer, "PortamentoMode", 0.0)? != 0.0,
                legato: mode == 3,
                resume: mode != 1,
                curve: num(layer, "PortamentoCurve", 0.0)?.clamp(-1.0, 1.0) as f32,
            })
        });
        let glide = glide.transpose()?;
        if glide.is_some() {
            self.glide_scopes = self.glide_scopes.saturating_add(1);
        }
        let custom = num(layer, "CustomPolyphony", 0.0)?.clamp(0.0, 256.0) as u16;
        let per_key = num(layer, "NotePolyphony", 0.0)?.clamp(0.0, 256.0) as u16;
        let notes = if mono { 1 } else { custom };
        if notes == 0 && per_key == 0 && !live {
            return Ok((None, glide));
        }
        self.out.voice_groups.push(ir::VoiceGroup {
            voices: notes,
            steal: ir::Steal::Oldest,
            prefer_released: false,
            fade_ms: 10.0,
            exclusive: None,
            per_note: true,
            legato: matches!(mode, 3 | 4),
            returns: mono,
            per_key: (per_key > 0).then_some(per_key),
            ..ir::VoiceGroup::DEFAULT
        });
        let vg = self.out.voice_groups.len() - 1;
        if let (true, Some(g)) = (live, glide) {
            self.lines.insert(layer.id(), (vg, g.scope, custom));
        }
        Ok((Some(vg), glide))
    }

    fn keygroup(
        &mut self,
        kg: Node,
        layer: (f64, f64),
        layer_keys: (u8, u8),
        layer_silent: bool,
        layer_vg: Option<usize>,
    ) -> Result<(), String> {
        let kg_silent = layer_silent || flag(kg, "Bypass") || flag(kg, "Mute");
        let keys = (
            midi_or(kg, "LowKey", 0).max(layer_keys.0),
            midi_or(kg, "HighKey", 127).min(layer_keys.1),
        );
        let velocities = (
            midi_or(kg, "LowVelocity", 1).max(1),
            midi_or(kg, "HighVelocity", 127).max(1),
        );
        if keys.0 > keys.1 || velocities.0 > velocities.1 {
            return Ok(()); // Outside its layer's keys: never plays.
        }
        self.keygroup_effects_and_modes(kg);
        let trigger_mode = num(kg, "TriggerMode", 0.0)? as i32;
        let trigger = if matches!(trigger_mode, 1..=4) || flag(kg, "ReleaseTrigger") {
            ir::Trigger::Release
        } else {
            ir::Trigger::Attack
        };
        if let Some(v) = kg.attribute("TriggerSync")
            && num(kg, "TriggerSync", 0.0)? != 0.0
        {
            self.notes
                .add(ir::Impact::Audible, "unmodelled Keygroup.TriggerSync", v);
        }
        let (mut envelope, env_mods) = self
            .envelope(kg)?
            .unwrap_or_else(|| (ir::Envelope::GATE, Vec::new()));
        let fade_in = num(kg, "FadeIn", 0.0)?.clamp(0.0, 30.0) as f32;
        let fade_out = num(kg, "FadeOut", 0.0)?.clamp(0.0, 30.0) as f32;
        envelope.attack = envelope.attack.max(fade_in);
        envelope.release = envelope.release.max(fade_out);
        let latch = flag(kg, "LatchTrigger");
        let exclusive_vg = {
            let ex = num(kg, "ExclusiveGroup", 0.0)?.max(0.0).round() as u32;
            if ex > 0 {
                let set = u8::try_from(ex).unwrap_or(u8::MAX);
                let base = layer_vg
                    .and_then(|idx| self.out.voice_groups.get(idx).copied())
                    .unwrap_or(ir::VoiceGroup::DEFAULT);
                let idx = self.out.voice_groups.len();
                self.out.voice_groups.push(ir::VoiceGroup {
                    exclusive: Some(set),
                    ..base
                });
                Some(idx)
            } else {
                None
            }
        };
        let volume_db = if kg_silent {
            SILENT_DB
        } else {
            db(num(kg, "Gain", 1.0)?) + db(layer.0) + self.base.volume_db
        };
        let models_start = self.out.slot_models.len();
        let mut group = ir::Group {
            name: kg.attribute("DisplayName").unwrap_or_default().into(),
            volume_db,
            pan: (num(kg, "Pan", 0.0)? + layer.1 + f64::from(self.base.pan)).clamp(-1.0, 1.0)
                as f32,
            tune: self.base.tune,
            envelope,
            mods: env_mods,
            trigger,
            one_shot: latch,
            repeat_cuts: latch,
            // When scripted, keep muted=false with volume_db=-200 so prelude.lua
            // `GroupVolume` unmutes the group; when unscripted, muted=true skips voices.
            muted: kg_silent && self.out.scripts.is_empty(),
            voice_group: exclusive_vg,
            stream: self.base.streaming.then_some(ir::Stream {
                bytes_per_channel: PRELOAD_BYTES,
                grain: GRAIN_BYTES,
            }),
            inserts: self.voice_slots(kg)?,
            start: routing::cycle(kg).into_iter().collect(),
            ..ir::Group::DEFAULT
        };
        provenance::record(
            "uvi.keygroup_gain_pan_tune.v1",
            kg,
            &(layer, self.base.volume_db, self.base.pan, self.base.tune),
            &(group.volume_db, group.pan, group.tune),
        );
        let program = self.program;
        self.cutoff_routes(&mut group, kg);
        for (c, r) in
            matrix::children(kg).filter_map(|c| Some((c, modulation::reach(program, c, PAN)?)))
        {
            self.add_route(&mut group, c, r, |source, amount| {
                ir::ModRoute::new(source, ir::ParamAddr::Pan, amount)
            });
        }
        self.gain_routes(&mut group, kg);
        fade::apply(kg, &mut group)?;
        let placement = placement(kg);
        let span = Span {
            keys,
            velocities,
            key_fade: (0, 0),
            velocity_fade: (0, 0),
        };
        let mut first_active = true;
        let mut interpolation: Option<(ir::Interpolation, bool)> = None;
        let mut explicit_interpolation = false;
        let mut slot_modes: Vec<(u16, ir::Interpolation)> = Vec::new();
        let mut any_tracking = false;
        let mut extra_groups = Vec::new();
        // A player's slot is its place among the keygroup's oscillators, of
        // any kind, as scripts index them. Keep initially bypassed oscillators
        // alive in IR (at SILENT_OSC_DB) so scripts can unbypass them at runtime.
        let scripted_players = !self.out.scripts.is_empty()
            && routing::children(kg, "Oscillators", "").any(routing::plain_player);
        let mut empty = HashMap::new();
        for (slot, player) in routing::children(kg, "Oscillators", "").enumerate() {
            let slot = u16::try_from(slot).unwrap_or(u16::MAX);
            let bypassed = flag(player, "Bypass");
            let track = num(player, "NoteTracking", 1.0)?;
            if !bypassed {
                if first_active {
                    // Note tracking of the first enabled player, semitones per
                    // key (VWinds' contrabassoon tracks 1.008203); mixed
                    // tracking is reported.
                    group.keytrack = track;
                    first_active = false;
                    any_tracking = true;
                } else if track != group.keytrack {
                    self.notes.add(
                        ir::Impact::Audible,
                        "note tracking differs within a keygroup",
                        "",
                    );
                }
            } else if !any_tracking {
                group.keytrack = track;
                any_tracking = true;
            }
            // ponytail: an oscillator's pitch routes move its whole
            // keygroup; split groups when a keygroup's players differ.
            for (c, r) in matrix::children(player)
                .filter_map(|c| Some((c, modulation::reach(program, c, PITCH)?)))
            {
                self.add_route(&mut group, c, r, |source, semitones| {
                    ir::ModRoute::new(source, ir::ParamAddr::Pitch, 1.0).span(semitones)
                });
            }
            let before = group.zones.len();
            if player.has_tag_name("SamplePlayer") {
                let explicit = sample_interpolation(player, &mut self.notes);
                explicit_interpolation |= explicit.is_some();
                let mode = explicit.unwrap_or(ir::Interpolation::High);
                slot_modes.push((slot, mode));
                // SamplePlayer slots share the keygroup's first group.
                // Use the first enabled player as the group default and store
                // explicit per-slot overrides for any differing players.
                if interpolation.is_none()
                    || (!bypassed && matches!(interpolation, Some((_, true))))
                {
                    interpolation = Some((mode, bypassed));
                }
                self.player(player, placement, &span, &mut group, slot, bypassed)?;
            } else {
                // Before the first sample (possibly loaded by script), keep
                // the base group free and put the generator with its siblings.
                let reserve = scripted_players && before == 0 && !routing::plain_player(player);
                let sample_group = reserve.then(|| group.clone());
                let first = extra_groups.len();
                oscillators::translate(
                    self,
                    player,
                    placement,
                    &span,
                    &mut group,
                    &mut extra_groups,
                    slot,
                    bypassed,
                )?;
                if let Some(base) = sample_group
                    && group.generator.is_some()
                {
                    extra_groups.insert(first, std::mem::replace(&mut group, base));
                }
            }
            if scripted_players && group.zones.len() == before && routing::plain_player(player) {
                let mut zone = span.sample_zone(player, slot, bypassed)?;
                let playback = parse_playback_options(player)?;
                if matches!(playback.loops, LoopSpec::Disabled) {
                    self.playback_overrides
                        .insert((self.out.groups.len(), slot));
                }
                zone.reverse = playback.reverse;
                empty.insert(slot, zone);
            }
        }
        if explicit_interpolation && let Some((mode, _)) = interpolation {
            group.set_interpolation(mode);
            for (slot, quality) in slot_modes {
                if quality != mode {
                    group.set_slot_interpolation(slot, quality);
                }
            }
        }
        // Plain sample players always use the base group. A script can
        // populate an empty slot there even before any zones identify it.
        if !empty.is_empty() {
            self.empty_players.insert(self.out.groups.len(), empty);
        }
        self.out.groups.push(group);
        // Inserts are cloned with the group, but the engine looks up their
        // knob models separately by rack and slot.
        let models = &mut self.out.slot_models;
        let original = models_start..models.len();
        for sibling in extra_groups {
            let id = u32::try_from(self.out.groups.len()).map_err(|e| e.to_string())?;
            models.extend_from_within(original.clone());
            for (rack, ..) in models.iter_mut().rev().take(original.len()) {
                *rack = ir::RackAt::Group(id);
            }
            self.out.groups.push(sibling);
        }
        Ok(())
    }

    /// `r`, from `connection`, as a route of `kind` on `group`, its modulator
    /// copied onto the group. The route is named `#key` (scripts set its
    /// amount, [`tree`](Self::tree)); a connection alike in kind and unit
    /// joins it. A ratio of 0 makes one only in a scripted program.
    /// ponytail: joined connections share one amount; split them if a
    /// script sets two players of a keygroup apart.
    pub(super) fn add_route(
        &mut self,
        group: &mut ir::Group,
        connection: Node,
        r: modulation::Route,
        kind: impl Fn(ir::Source, f32) -> ir::ModRoute,
    ) {
        if r.ratio == 0.0 && self.out.scripts.is_empty() {
            return;
        }
        self.carried.extend(blend::carries(connection, &r));
        // Groups are pushed once built: this one goes at the end.
        let at = source_node(self.program, connection).map(|n| (self.out.groups.len(), n.id()));
        let source = modulation::group_source(group, r.source, r.timed, at, &mut self.slots);
        if connection.attribute("Destination") != Some("Depth") {
            self.depth_scales(group, connection, source);
        }
        let kind = kind(source, r.unit * r.ratio);
        let alike = group.mods.iter().find_map(|m| {
            let key = m.name.strip_prefix('#')?.parse().ok()?;
            (m.route == kind && self.units.get(&key) == Some(&r.unit)).then_some(key)
        });
        let key = alike.unwrap_or_else(|| {
            let key = connection.id().get_usize();
            self.units.insert(key, r.unit);
            group.mods.push(ir::Mod {
                name: format!("#{key}"),
                slot: 0,
                target: 0,
                bypass: false,
                route: kind,
            });
            key
        });
        self.routed.insert(connection.id(), key);
    }

    /// Keygroup modes outside the supported enum values are still reported.
    fn keygroup_effects_and_modes(&mut self, kg: Node) {
        if let Some(value) = kg.attribute("TriggerRule")
            && !matches!(value.trim(), "" | "0" | "1" | "2" | "3")
        {
            self.notes.add(ir::Impact::Audible, "trigger rule", value);
        }
        if let Some(value) = kg.attribute("TriggerMode")
            && !matches!(value.trim(), "" | "0" | "1" | "2" | "3" | "4")
        {
            self.notes.add(ir::Impact::Audible, "trigger mode", value);
        }
    }

    /// The zones one oscillator plays, one per sample. A bundle
    /// (`folder*a*b…`) concatenates its members' channels in order, and the
    /// keygroup's GainMatrix (`Gain_<channel>_<output>`) mixes them to the
    /// left and right outputs; without one, the first two channels are left
    /// and right.
    fn player(
        &mut self,
        player: Node,
        placement: Option<Node>,
        span: &Span,
        group: &mut ir::Group,
        slot: u16,
        bypassed: bool,
    ) -> Result<(), String> {
        let reference = player.attribute("SamplePath").unwrap_or_default();
        if reference.is_empty()
            && (bypassed || (!self.out.scripts.is_empty() && routing::plain_player(player)))
        {
            return Ok(());
        }
        let members: Vec<String> = match reference.split('*').collect::<Vec<_>>().as_slice() {
            [single] => vec![(*single).into()],
            [folder, names @ ..] => names.iter().map(|n| format!("{folder}{n}")).collect(),
            [] => Vec::new(),
        };
        let playback = parse_playback_options(player)?;
        if matches!(playback.loops, LoopSpec::Disabled) {
            self.playback_overrides
                .insert((self.out.groups.len(), slot));
        }
        let own = self.own_gains(player, group);
        // The bundle's channel the next member starts at.
        let mut first = 0;
        for path in members {
            let Sampled { sample, loops } = match self.sampled(&path) {
                Ok(sampled) => sampled,
                Err(e) => {
                    let impact = if bypassed {
                        ir::Impact::Latent
                    } else {
                        ir::Impact::Broken
                    };
                    self.notes.add(impact, "missing sample", e);
                    continue;
                }
            };
            let (frames, channels, rate) =
                (sample.frames, usize::from(sample.channels), sample.rate);
            let channels = first..first + channels;
            first = channels.end;
            let mut routes = Vec::new();
            let width = channels.len();
            let mut mix = match placement {
                Some(m) => self.mix(m, channels, group, &mut routes)?,
                // Unmixed outputs past the second are not heard.
                None if channels.start >= 2 => continue,
                None if channels.start == 1 => vec![[0.0, 1.0]],
                None => Vec::new(),
            };
            if !mix.is_empty() && mix.iter().flatten().all(|g| *g == 0.0) {
                continue;
            }
            let index = self.sample_index(sample);
            let member = u16::try_from(group.zones.len()).unwrap_or(u16::MAX);
            group
                .mods
                .extend(gains::own_mix(&own, &mut mix, width, member));
            for (source, row, side) in routes {
                group.mods.push(ir::Mod {
                    name: String::new(),
                    slot: 0,
                    target: 0,
                    bypass: false,
                    route: ir::ModRoute::new(
                        source,
                        ir::ParamAddr::ZoneMix {
                            zone: member,
                            row,
                            side,
                        },
                        1.0,
                    ),
                });
            }
            let ms_frames = if playback.start_ms > 0.0 && rate > 0 {
                (playback.start_ms * 0.001 * f64::from(rate)).round() as u64
            } else {
                0
            };
            let zone_end = playback.end.map_or(frames, |e| e.min(frames));
            let zone_start = playback.start.saturating_add(ms_frames).min(zone_end);
            let zone_loops = match playback.loops {
                LoopSpec::PreserveFile => {
                    let mut out = loops;
                    if playback.loop_crossfade > 0 {
                        for lp in &mut out {
                            if lp.crossfade == 0 {
                                lp.crossfade =
                                    playback.loop_crossfade.min(lp.end.saturating_sub(lp.start));
                            }
                        }
                    }
                    out
                }
                LoopSpec::Disabled => Vec::new(),
                LoopSpec::Authored(mut lp) => {
                    lp.end = if lp.end == 0 {
                        zone_end
                    } else {
                        lp.end.min(frames)
                    };
                    if playback.link_loop_start && lp.start < zone_start {
                        lp.start = zone_start;
                    }
                    lp.start = lp.start.min(lp.end);
                    lp.crossfade = lp.crossfade.min(lp.end.saturating_sub(lp.start));
                    if lp.start < lp.end {
                        vec![lp]
                    } else {
                        Vec::new()
                    }
                }
            };
            let translated = ir::Zone {
                mix,
                sample: index,
                start: zone_start,
                end: zone_end,
                loops: zone_loops,
                reverse: playback.reverse,
                ..span.sample_zone(player, slot, bypassed)?
            };
            provenance::record(
                "uvi.zone_gain_pan_tune.v1",
                player,
                &(index, member),
                &(translated.volume_db, translated.pan, translated.tune),
            );
            group.zones.push(translated);
        }
        // Rows past the bundle carry no signal: what moves them is moot.
        for connection in placement.into_iter().flat_map(|m| m.descendants()) {
            let row = connection.attribute("Destination").and_then(|d| {
                d.strip_prefix("Gain_")?
                    .split_once('_')?
                    .0
                    .parse::<usize>()
                    .ok()
            });
            if row.is_some_and(|r| r > first) {
                self.carried.insert(connection.id());
            }
        }
        Ok(())
    }

    /// The GainMatrix `m`'s left and right rows for bundle `channels`. A
    /// cell a macro moves live keeps its saved gain and gets a route
    /// (`routes`: source, the zone's channel and output side, [`matrix::live`]); one a macro
    /// holds is scaled to where it holds it ([`matrix::held`]). An output
    /// past the second is reported.
    fn mix(
        &mut self,
        m: Node,
        channels: Range<usize>,
        group: &mut ir::Group,
        routes: &mut Vec<(ir::Source, u8, u8)>,
    ) -> Result<Vec<[f32; 2]>, String> {
        let mut rows = Vec::new();
        let first = channels.start;
        for c in channels {
            let at = u8::try_from(c - first).unwrap_or(u8::MAX);
            let gain = |out: usize| num(m, &format!("Gain_{}_{out}", c + 1), 0.0);
            let mut row = [0.0; 2];
            for (side, cell) in (0u8..).zip(row.iter_mut()) {
                let name = format!("Gain_{}_{}", c + 1, side + 1);
                *cell = gain(usize::from(side) + 1)? as f32;
                let on_cell = m.descendants().filter(|n| {
                    n.has_tag_name("SignalConnection")
                        && n.attribute("Destination") == Some(name.as_str())
                });
                for connection in on_cell {
                    if let Some(f) = matrix::held(self.program, connection, false) {
                        *cell *= f;
                    } else if let Some(source) = matrix::live(self.program, connection, group) {
                        routes.push((source, at, side));
                        // The macro's inputs ride along in the route.
                        let inputs = source_node(self.program, connection)
                            .into_iter()
                            .flat_map(|n| n.descendants())
                            .filter(|n| n.has_tag_name("SignalConnection"));
                        self.carried.extend(inputs.map(|n| n.id()));
                    } else if let Some(f) = matrix::held(self.program, connection, true) {
                        // Its macro's inputs are not all carried.
                        *cell *= f;
                        let source = connection.attribute("Source").unwrap_or_default();
                        self.notes.add(
                            ir::Impact::Audible,
                            "matrix macro held at its value",
                            source,
                        );
                    } else {
                        continue;
                    }
                    self.carried.insert(connection.id());
                }
            }
            rows.push(row);
            for out in 3..=12 {
                if gain(out)? != 0.0 {
                    self.notes
                        .add(ir::Impact::Audible, "keygroup output past stereo", "");
                }
            }
        }
        Ok(rows)
    }

    /// The sample at `path`, read from the bank, and its index in the
    /// instrument. One file and offset is one entry, however many zones use it.
    fn sample(&mut self, path: &str) -> Result<ir::Sample, String> {
        self.sampled(path).map(|s| s.sample)
    }

    /// [`Self::sample`] with the loops its file declares.
    fn sampled(&mut self, path: &str) -> Result<Sampled, String> {
        lookup(&mut self.lookups, self.library, self.program_dir, path)
    }

    fn sample_index(&mut self, sample: ir::Sample) -> usize {
        sample_entry(&mut self.samples, &mut self.out.samples, sample)
    }

    /// Every active `<ScriptProcessor>` and script-generating `<EventProcessors>`
    /// child (`Arpeggiator`, `MidiPlayer`, `MidiOut`) in exact XML declaration
    /// order, preserving per-`<Layer>` scope metadata.
    fn event_processors(&mut self) {
        let procs: Vec<Node> = self
            .program
            .descendants()
            .filter(|n| {
                n.is_element()
                    && !flag(*n, "Bypass")
                    && (n.has_tag_name("ScriptProcessor")
                        || n.parent()
                            .is_some_and(|p| p.has_tag_name("EventProcessors")))
            })
            .collect();
        if procs.is_empty() {
            return;
        }
        let has_script = procs.iter().any(|n| n.has_tag_name("ScriptProcessor"));
        let modules = if has_script {
            self.library.modules()
        } else {
            Vec::new()
        };
        let files = if has_script {
            files::modules(&self.library.data(), &mut self.notes)
        } else {
            Vec::new()
        };
        for processor in procs {
            let layer = event_proc::layer_scope(self.program, processor);
            if !processor.has_tag_name("ScriptProcessor") {
                event_proc::push_script_processor(self, processor, layer);
                continue;
            }
            let child = |tag: &str| processor.children().find(|c| c.has_tag_name(tag));
            let script_path = child("Properties").and_then(|p| p.attribute("ScriptPath"));
            let mut raw_source = processor
                .children()
                .find(|c| c.has_tag_name("script"))
                .and_then(|c| c.text())
                .unwrap_or_default()
                .trim()
                .to_string();
            if raw_source.is_empty()
                && let Some(sp) = script_path.filter(|s| !s.trim().is_empty())
                && let Some(ext) = self.library.text_resource(self.program_dir, sp)
            {
                raw_source = ext.trim().to_string();
            }
            let source = match layer {
                Some(idx) => format!(
                    "if Program and Program.layers and Program.layers[{idx}] then this = setmetatable({{ parent = Program.layers[{idx}], program = Program }}, getmetatable(this)) end\n{raw_source}"
                ),
                None => raw_source,
            };
            // Widget values: on the processor, tables in its ScriptData.
            let saved = processor
                .attributes()
                .chain(child("ScriptData").into_iter().flat_map(|d| d.attributes()))
                .filter(|a| !matches!(a.name(), "Name" | "Bypass" | "API_version"))
                .map(|a| format!("{}={}", a.name(), a.value()))
                .collect();
            let mut data = modules.clone();
            data.push(event_proc::scope_module(layer));
            if let Some(state) = child("state").and_then(|s| s.text()) {
                data.push(("__state.lua".into(), load::lua_literal(state).into_bytes()));
            }
            let norm_sp = script_path.map(|p| p.replace('\\', "/"));
            let (rooted, cleaned_sp) = match norm_sp.as_deref() {
                Some(p) if p.starts_with("$/") => (true, Some(p.trim_start_matches("$/"))),
                Some(p) if p.starts_with('$') => (
                    true,
                    Some(p.trim_start_matches('$').trim_start_matches('/')),
                ),
                Some(p) if p.starts_with('/') => (true, Some(p.trim_start_matches('/'))),
                other => (false, other),
            };
            let dir = cleaned_sp
                .and_then(|p| p.rsplit_once('/'))
                .map_or(".", |(dir, _)| if dir.is_empty() { "." } else { dir });
            let in_bank = if rooted || self.program_dir.is_empty() {
                crate::bank::normalize(dir)
            } else {
                crate::bank::normalize(&format!("{}/{dir}", self.program_dir))
            };
            data.push(files::dir_module(&in_bank));
            data.extend(files.iter().cloned());
            self.script_dirs.push(if rooted {
                format!("$/{in_bank}")
            } else {
                dir.into()
            });
            self.out.scripts.push(ir::Script {
                name: processor.attribute("Name").unwrap_or_default().into(),
                slot: self.out.scripts.len(),
                dialect: ir::Dialect::Lua,
                source,
                saved,
                data,
                links: Vec::new(),
                container: None,
                player: false,
                midi_channel: None,
            });
            self.knob_mods(processor);
        }
    }

    /// The routes the processor's connections make onto its script's knobs
    /// (`Destination` is the knob's name, its saved value an attribute): the
    /// knob moves from that value by the source through its mapper at `Ratio`,
    /// held within its range, and runs its `changed`. The source is read by
    /// the engine at control rate: a controller, a script's value, or a free
    /// LFO, inverted or mapped.
    fn knob_mods(&mut self, processor: Node) {
        let script = self.out.scripts.len().saturating_sub(1);
        for c in matrix::children(processor) {
            // The knob, by the parameter the processor saves for it.
            let name = c.attribute("Destination").unwrap_or_default();
            if processor.attribute(name).is_none() {
                continue;
            }
            if num(c, "Ratio", 0.0).ok() == Some(0.0) {
                continue;
            }
            let mut lfos = std::mem::take(&mut self.out.knob_lfos);
            // A multiplicative connection scales the knob's place in its range.
            let scale = flag(c, "ConnectionMode");
            let term = if scale {
                matrix::knob_scale(self.program, c, Some(&mut lfos)).map(|input| ir::Term {
                    input,
                    amount: 1.0,
                    factors: Vec::new(),
                })
            } else {
                matrix::term(self.program, c, Some(&mut lfos))
            };
            let term = term.filter(|t| {
                t.factors.is_empty()
                    && matches!(
                        t.input.source,
                        ir::Source::Controller(_)
                            | ir::Source::ControllerFrom { .. }
                            | ir::Source::Script(_)
                            | ir::Source::Macro(_)
                            | ir::Source::PitchBend
                            | ir::Source::Lfo(_)
                    )
            });
            for l in &mut lfos {
                l.clock = ir::Clock::Free;
            }
            self.out.knob_lfos = lfos;
            let Some(term) = term else {
                continue;
            };
            let blend = ir::Blend {
                base: 0.0,
                terms: vec![term],
            };
            let source = ir::Source::Blend(index_of(&mut self.out.knob_blends, blend));
            self.out.knob_mods.push(ir::KnobMod {
                script,
                name: name.into(),
                source,
                scale,
            });
            self.carried.insert(c.id());
        }
    }
}

/// The key and velocity range a keygroup's oscillators play, and the fades
/// its keygroup gives them.
struct Span {
    keys: (u8, u8),
    velocities: (u8, u8),
    key_fade: (u8, u8),
    velocity_fade: (u8, u8),
}

impl Span {
    fn sample_zone(&self, player: Node, slot: u16, bypassed: bool) -> Result<ir::Zone, String> {
        Ok(ir::Zone {
            tune: num(player, "CoarseTune", 0.0)?
                + num(player, "FineTune", 0.0)? / 100.0
                + num(player, "Pitch", 0.0)?,
            volume_db: if bypassed {
                SILENT_OSC_DB
            } else {
                db(num(player, "Gain", 1.0)?)
            },
            ..self.zone(player, slot)
        })
    }

    fn zone(&self, player: Node, slot: u16) -> ir::Zone {
        // No UVI script addresses a zone by id.
        ir::Zone {
            id: 0,
            mix: Vec::new(),
            sample: 0,
            keys: self.keys.0..=self.keys.1,
            velocities: self.velocities.0..=self.velocities.1,
            velocity_fade: self.velocity_fade,
            key_fade: self.key_fade,
            crossfades: Vec::new(),
            root: midi_or(player, "BaseNote", 60),
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: 0,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            slot,
            envelopes: Vec::new(),
        }
    }
}

/// The node a connection's `$Program/`, `$Layer/`, or relative `./` source names.
fn source_node<'a, 'input>(
    program: Node<'a, 'input>,
    connection: Node<'a, 'input>,
) -> Option<Node<'a, 'input>> {
    let source = connection.attribute("Source")?;
    if source.starts_with("./") {
        let name = source.rsplit('/').next()?;
        return connection.ancestors().find_map(|a| {
            a.children()
                .filter(|c| c.has_tag_name("ControlSignalSources"))
                .flat_map(|c| c.children())
                .find(|m| m.attribute("Name") == Some(name))
        });
    }
    let (scope, name) = match source.strip_prefix("$Layer/") {
        Some(name) => (
            connection.ancestors().find(|n| n.has_tag_name("Layer"))?,
            name,
        ),
        None => (program, source.strip_prefix("$Program/")?),
    };
    scope
        .descendants()
        .find(|n| n.attribute("Name") == Some(name))
}

/// Whether `connection`'s source is a `ConstantModulation` a module above it
/// holds (`./../../Macro 1`, the effect's own control sources).
fn held_macro(connection: Node) -> bool {
    let name = connection
        .attribute("Source")
        .filter(|s| s.starts_with("./"))
        .and_then(|s| s.rsplit('/').next());
    connection.ancestors().any(|a| {
        a.children()
            .filter(|c| c.has_tag_name("ControlSignalSources"))
            .flat_map(|c| c.children())
            .any(|m| m.has_tag_name("ConstantModulation") && m.attribute("Name") == name)
    })
}

fn sample_interpolation(player: Node, notes: &mut Notes) -> Option<ir::Interpolation> {
    let raw = player.attribute("InterpolationMode")?;
    match num(player, "InterpolationMode", 1.0) {
        Ok(0.0) => Some(ir::Interpolation::Standard),
        Ok(1.0) => Some(ir::Interpolation::High),
        Ok(2.0) => Some(ir::Interpolation::Perfect),
        _ => {
            notes.add(
                ir::Impact::Audible,
                "unsupported SamplePlayer.InterpolationMode",
                raw,
            );
            None
        }
    }
}

/// The owners and destinations [`modulation::route`] carries.
const PITCH: (&str, &str) = ("SamplePlayer", "Pitch");
const PAN: (&str, &str) = ("Keygroup", "Pan");

/// `item`'s index in `items`, pushed if absent.
fn index_of<T: PartialEq>(items: &mut Vec<T>, item: T) -> u8 {
    let n = items.iter().position(|i| *i == item).unwrap_or_else(|| {
        items.push(item);
        items.len() - 1
    });
    u8::try_from(n).unwrap_or(u8::MAX)
}

/// A keygroup's GainMatrix: row `k` places member `k` as `[Gain_k_1, Gain_k_2]`.
fn placement<'a, 'input>(kg: Node<'a, 'input>) -> Option<Node<'a, 'input>> {
    routing::children(kg, "Inserts", "GainMatrix").find(|n| !flag(*n, "Bypass"))
}

#[cfg(test)]
mod tests;

/// The identifier-like words `scripts` quote (`"FreqLowMid"`, `'Volume'`),
/// in their sources and Lua modules.
fn quoted_words(scripts: &[ir::Script]) -> HashSet<String> {
    let mut words = HashSet::new();
    let texts = scripts.iter().flat_map(|s| {
        let modules = s.data.iter().filter(|(name, _)| name.ends_with(".lua"));
        std::iter::once(s.source.as_bytes()).chain(modules.map(|(_, bytes)| bytes.as_slice()))
    });
    for text in texts {
        for &quote in b"\"'" {
            for piece in text.split(|&c| c == quote).skip(1).step_by(2) {
                let word = !piece.is_empty()
                    && piece.len() <= 64
                    && piece
                        .iter()
                        .all(|c| c.is_ascii_alphanumeric() || *c == b'_');
                if word && let Ok(w) = std::str::from_utf8(piece) {
                    words.insert(w.to_owned());
                }
            }
        }
    }
    words
}
