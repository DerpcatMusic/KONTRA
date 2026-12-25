//! Core `.dspreset` XML translation into [`kontra_ir::Instrument`] using the
//! `kontra-format` SDK (`SamplePool`, `InstrumentBuilder`, `GroupBuilder`, `ZoneBuilder`).

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;

use kontra_format::Notes;
use kontra_format::builder::{GroupBuilder, InstrumentBuilder, SamplePool, ZoneBuilder};
use kontra_format::header::AudioHeader;
use kontra_format::math::{clamp_midi, gain_to_db, parse_midi_note};
use kontra_ir as ir;
use roxmltree::Node;

use crate::effects::{Assets, attr_bool, attr_f32, attr_parse, translate_effects};
use crate::modulators::{ModCx, TargetMap};

/// Shared inheritable settings (`<groups>` -> `<group>` -> `<sample>`).
#[derive(Clone, Debug, PartialEq)]
struct Inherited {
    volume_db: f32,
    pan: f32,
    tuning: f64,
    attack: f32,
    decay: f32,
    sustain: f32,
    release: f32,
    amp_vel_track: f32,
    pitch_key_track: f64,
    seq_mode: Option<SeqMode>,
    seq_length: Option<u8>,
    seq_position: Option<u8>,
    trigger: ir::Trigger,
    silencing_mode: SilencingMode,
    tags: Vec<String>,
    silenced_by_tags: Vec<String>,
    loop_enabled: bool,
    loop_crossfade: u64,
    loop_crossfade_mode: LoopCrossfadeMode,
}

impl Default for Inherited {
    fn default() -> Self {
        Self {
            volume_db: 0.0,
            pan: 0.0,
            tuning: 0.0,
            attack: 0.0,
            decay: 0.0,
            sustain: 1.0,
            release: 0.01,
            amp_vel_track: 1.0,
            pitch_key_track: 1.0,
            seq_mode: None,
            seq_length: None,
            seq_position: None,
            trigger: ir::Trigger::Attack,
            silencing_mode: SilencingMode::Fast,
            tags: Vec::new(),
            silenced_by_tags: Vec::new(),
            loop_enabled: false,
            loop_crossfade: 0,
            loop_crossfade_mode: LoopCrossfadeMode::Linear,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum LoopCrossfadeMode {
    #[default]
    Linear,
    EqualPower,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeqMode {
    Always,
    RoundRobin,
    Random,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SilencingMode {
    Fast,
    Normal,
}

const LOOP_CROSSFADE_MODES: &[(&str, LoopCrossfadeMode)] = &[
    ("linear", LoopCrossfadeMode::Linear),
    ("equal_power", LoopCrossfadeMode::EqualPower),
    ("equalpower", LoopCrossfadeMode::EqualPower),
    ("equal-power", LoopCrossfadeMode::EqualPower),
    ("constant_power", LoopCrossfadeMode::EqualPower),
    ("constantpower", LoopCrossfadeMode::EqualPower),
    ("power", LoopCrossfadeMode::EqualPower),
    ("none", LoopCrossfadeMode::None),
    ("off", LoopCrossfadeMode::None),
];

const SEQ_MODES: &[(&str, SeqMode)] = &[
    ("always", SeqMode::Always),
    ("round_robin", SeqMode::RoundRobin),
    ("random", SeqMode::Random),
    ("true_random", SeqMode::Random),
];

const TRIGGERS: &[(&str, ir::Trigger)] = &[
    ("attack", ir::Trigger::Attack),
    ("release", ir::Trigger::Release),
    ("first", ir::Trigger::First),
    ("legato", ir::Trigger::Legato),
];

const SILENCING_MODES: &[(&str, SilencingMode)] = &[
    ("normal", SilencingMode::Normal),
    ("fast", SilencingMode::Fast),
];

/// Maps DecentSampler tag names to [`ir::VoiceGroup`] indices and tracks which
/// tags participate in polyphony/choke rules as well as all IR groups per tag.
#[derive(Default)]
struct TagRegistry {
    index: HashMap<String, usize>,
    voice_groups: Vec<ir::VoiceGroup>,
    /// Tags referenced by `<tag polyphony=...>` or `silencedByTags`.
    active_voice_tags: HashSet<String>,
    /// All emitted IR group indices carrying each tag (supports multi-tag groups).
    tag_groups: HashMap<String, Vec<usize>>,
}

impl TagRegistry {
    fn intern(&mut self, tag: &str) -> usize {
        if let Some(&idx) = self.index.get(tag) {
            return idx;
        }
        let idx = self.voice_groups.len();
        self.voice_groups.push(ir::VoiceGroup::DEFAULT);
        self.index.insert(tag.to_owned(), idx);
        idx
    }

    fn set_polyphony(&mut self, tag: &str, voices: u16) {
        let idx = self.intern(tag);
        self.active_voice_tags.insert(tag.to_owned());
        if let Some(vg) = self.voice_groups.get_mut(idx) {
            vg.voices = voices;
        }
    }

    fn mark_active_voice_tag(&mut self, tag: &str) {
        self.active_voice_tags.insert(tag.to_owned());
    }

    fn record_group_tags(&mut self, group_idx: usize, tags: &[String]) {
        for tag in tags {
            let entry = self.tag_groups.entry(tag.clone()).or_default();
            if !entry.contains(&group_idx) {
                entry.push(group_idx);
            }
        }
    }

    fn apply_silencing_mode(&mut self, idx: usize, mode: SilencingMode) {
        if let Some(vg) = self.voice_groups.get_mut(idx) {
            match mode {
                SilencingMode::Normal => vg.release = true,
                SilencingMode::Fast => {
                    vg.release = false;
                    vg.fade_ms = 10.0;
                }
            }
        }
    }
}

pub(crate) fn translate(
    root: Node<'_, '_>,
    base_dir: &Path,
    probe: &dyn Fn(&Path) -> io::Result<AudioHeader>,
) -> ir::Instrument {
    let mut notes = Notes::default();
    let mut assets = Assets {
        base_dir,
        pool: SamplePool::with_prober(probe),
        impulses: Vec::new(),
    };
    let mut tags = TagRegistry::default();
    let mut builder = InstrumentBuilder::new("");
    let (mut groups_nodes, mut effects_nodes, mut modulators_nodes, mut midi_nodes) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());

    for child in root.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "tags" => parse_tags_section(child, &mut tags, &mut notes),
            "groups" => groups_nodes.push(child),
            "effects" => effects_nodes.push(child),
            "modulators" => modulators_nodes.push(child),
            "midi" => midi_nodes.push(child),
            "ui" => {
                let _parsed = crate::ui::parse_ui(child);
            }
            other => notes.add(ir::Impact::Audible, &format!("element <{other}>"), ""),
        }
    }

    for fx_node in effects_nodes {
        for effect in translate_effects(fx_node, &mut assets, &mut notes) {
            builder = builder.add_insert(effect);
        }
    }

    // Pre-scan `silencedByTags` across `<groups>`/`<group>`/`<sample>` so multi-tag
    // groups can prioritize voice-group-active tags over purely modulation/UI tags.
    for &groups_node in &groups_nodes {
        collect_silencing_tags(groups_node, &mut tags);
    }

    let mut xml_group_map: Vec<Vec<usize>> = Vec::new();
    let single_groups = groups_nodes.len() == 1;
    for groups_node in groups_nodes {
        let mut global_defaults = Inherited::default();
        apply_inherited(&mut global_defaults, groups_node, &mut notes);
        if single_groups {
            builder = builder.output(ir::Output {
                volume_db: std::mem::take(&mut global_defaults.volume_db),
                ..ir::Output::UNITY
            });
        }
        if let Some(global_tuning) = attr_f64(groups_node, "globalTuning") {
            global_defaults.tuning += global_tuning;
        }

        let group_children: Vec<Node<'_, '_>> =
            groups_node.children().filter(Node::is_element).collect();
        let inferred_group_seq_len = group_children
            .iter()
            .filter(|n| n.has_tag_name("group"))
            .filter_map(|n| attr_parse::<u8>(*n, "seqPosition"))
            .max()
            .unwrap_or(1);

        for child in group_children {
            if !child.has_tag_name("group") {
                notes.add(
                    ir::Impact::Audible,
                    &format!("element <{}>", child.tag_name().name()),
                    "inside <groups>",
                );
                continue;
            }
            let emitted = translate_group(
                child,
                &global_defaults,
                inferred_group_seq_len,
                &mut assets,
                &mut tags,
                &mut builder,
                &mut notes,
            );
            xml_group_map.push(emitted);
        }
    }

    // Modulators & MIDI CC bindings (move out global inserts to avoid double-borrowing `builder`).
    let mut target_map = TargetMap {
        group_indices: &xml_group_map,
        tag_ids: &tags.index,
        tag_groups: &tags.tag_groups,
        promoted_filters: HashMap::new(),
    };
    let mut master_bus: Option<ir::Bus> = None;
    {
        let mut global_inserts = std::mem::take(builder.inserts_mut());
        let mut cx = ModCx {
            groups: builder.groups_mut(),
            global_inserts: &mut global_inserts,
            master_bus: &mut master_bus,
            targets: &mut target_map,
            notes: &mut notes,
        };
        for mod_node in modulators_nodes {
            cx.translate_modulators(mod_node);
        }
        for midi_node in midi_nodes {
            cx.translate_midi(midi_node);
        }
        *builder.inserts_mut() = global_inserts;
    }

    for vg in tags.voice_groups {
        builder = builder.add_voice_group(vg);
    }

    let mut instrument = builder.samples(assets.pool.into_samples()).build(notes);
    if let Some(bus) = master_bus {
        instrument.buses.push(bus);
    }
    instrument.impulses = assets.impulses;
    instrument.diagnostics.extend(ir::validate(&instrument));
    instrument
}

fn collect_silencing_tags(node: Node<'_, '_>, tags: &mut TagRegistry) {
    if let Some(raw) = node.attribute("silencedByTags") {
        for tag in split_tags(raw) {
            tags.mark_active_voice_tag(&tag);
        }
    }
    for child in node.children().filter(Node::is_element) {
        collect_silencing_tags(child, tags);
    }
}

fn parse_tags_section(node: Node<'_, '_>, tags: &mut TagRegistry, notes: &mut Notes) {
    for child in node.children().filter(Node::is_element) {
        if !child.has_tag_name("tag") {
            notes.add(
                ir::Impact::Audible,
                &format!("element <{}>", child.tag_name().name()),
                "inside <tags>",
            );
            continue;
        }
        if let Some(name) = child
            .attribute("name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(poly) = attr_parse::<u16>(child, "polyphony").filter(|&v| v > 0) {
                tags.set_polyphony(name, poly);
            } else {
                tags.intern(name);
            }
        }
    }
}

fn translate_group(
    group_node: Node<'_, '_>,
    global_defaults: &Inherited,
    inferred_group_seq_len: u8,
    assets: &mut Assets<'_, '_>,
    tags: &mut TagRegistry,
    builder: &mut InstrumentBuilder,
    notes: &mut Notes,
) -> Vec<usize> {
    if attr_bool(group_node, "enabled") == Some(false) {
        return Vec::new();
    }

    let mut group_cfg = global_defaults.clone();
    apply_inherited(&mut group_cfg, group_node, notes);
    let group_seq_length = group_cfg.seq_length;
    if group_cfg.seq_length.is_none() && group_cfg.seq_position.is_some() {
        group_cfg.seq_length = Some(inferred_group_seq_len);
    }
    let group_name = group_node.attribute("name").unwrap_or("").to_owned();

    let mut group_effects = Vec::new();
    let mut sample_nodes = Vec::new();
    for child in group_node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "sample" => sample_nodes.push(child),
            "effects" => group_effects.extend(translate_effects(child, assets, notes)),
            other => notes.add(
                ir::Impact::Audible,
                &format!("element <{other}>"),
                "inside <group>",
            ),
        }
    }

    let inferred_sample_seq_len = sample_nodes
        .iter()
        .filter_map(|n| attr_parse::<u8>(*n, "seqPosition"))
        .max()
        .unwrap_or(1);

    let mut primary_zones = Vec::new();
    let mut split_groups = Vec::new();

    for sample_node in sample_nodes {
        let Some(raw_path) = sample_node.attribute("path").map(str::trim) else {
            notes.add(ir::Impact::Broken, "sample without path", &group_name);
            continue;
        };
        let norm_path = raw_path.replace('\\', "/");
        let full_path = assets.base_dir.join(&norm_path);
        let (sample_idx, hdr) = assets.pool.add(norm_path, &full_path, notes);
        let total_frames = hdr.map_or(0, |h| h.frames);
        let embedded_loops = hdr.map(|h| h.loops.clone()).unwrap_or_default();

        let lo_note = sample_node
            .attribute("loNote")
            .and_then(parse_midi_note)
            .unwrap_or(0);
        let hi_note = sample_node
            .attribute("hiNote")
            .and_then(parse_midi_note)
            .unwrap_or(127);
        let root_note = sample_node
            .attribute("rootNote")
            .and_then(parse_midi_note)
            .unwrap_or(if lo_note == hi_note { lo_note } else { 60 });
        let lo_vel = attr_parse::<i32>(sample_node, "loVel").map_or(1, clamp_midi);
        let hi_vel = attr_parse::<i32>(sample_node, "hiVel").map_or(127, clamp_midi);
        let start = attr_u64_lenient(sample_node, "start")
            .unwrap_or(0)
            .min(total_frames);
        let end = attr_u64_lenient(sample_node, "end")
            .unwrap_or(total_frames)
            .min(total_frames);
        let zone_vol = sample_node
            .attribute("volume")
            .and_then(parse_volume_db)
            .unwrap_or(0.0);
        let zone_pan = attr_f32(sample_node, "pan").map_or(0.0, |p| (p / 100.0).clamp(-1.0, 1.0));
        let zone_tune = attr_f64(sample_node, "tuning").unwrap_or(0.0);

        let mut zone_builder = ZoneBuilder::new(sample_idx, total_frames)
            .keys(lo_note.min(hi_note)..=lo_note.max(hi_note))
            .velocities(lo_vel.min(hi_vel)..=lo_vel.max(hi_vel))
            .root(root_note)
            .gain_db(zone_vol)
            .pan(zone_pan)
            .tune(zone_tune)
            .range(start, end);

        let loop_mode =
            parse_loop_crossfade_mode(sample_node, notes).unwrap_or(group_cfg.loop_crossfade_mode);
        if attr_bool(sample_node, "loopEnabled").unwrap_or(group_cfg.loop_enabled) {
            let raw_crossfade =
                attr_u64_lenient(sample_node, "loopCrossfade").unwrap_or(group_cfg.loop_crossfade);
            let crossfade = if loop_mode == LoopCrossfadeMode::None {
                0
            } else {
                raw_crossfade
            };
            if crossfade > 0 && loop_mode == LoopCrossfadeMode::EqualPower {
                notes.add(
                    ir::Impact::Cosmetic,
                    "loopCrossfadeMode equal_power",
                    "carried as linear loop crossfade",
                );
            }
            let explicit_start = attr_u64_lenient(sample_node, "loopStart");
            let explicit_end = attr_u64_lenient(sample_node, "loopEnd");
            if explicit_start.is_none() && explicit_end.is_none() && !embedded_loops.is_empty() {
                let loops = embedded_loops
                    .iter()
                    .map(|l| ir::Loop {
                        crossfade,
                        ..l.to_ir_loop(false)
                    })
                    .collect();
                zone_builder = zone_builder.loops(loops);
            } else {
                let l_start = explicit_start.unwrap_or(start).min(total_frames);
                let l_end = explicit_end.unwrap_or(end).min(total_frames);
                if l_end > l_start {
                    zone_builder = zone_builder.add_loop(ir::Loop {
                        start: l_start,
                        end: l_end,
                        crossfade,
                        ..ir::Loop::default()
                    });
                }
            }
        }

        let zone = zone_builder.build();
        let mut sample_group_cfg = group_cfg.clone();
        let has_override = apply_sample_group_overrides(&mut sample_group_cfg, sample_node, notes);
        if attr_parse::<u8>(sample_node, "seqPosition").is_some()
            && attr_parse::<u8>(sample_node, "seqLength").is_none()
            && group_seq_length.is_none()
        {
            sample_group_cfg.seq_length = Some(inferred_sample_seq_len);
        }
        if has_override && sample_group_cfg != group_cfg {
            split_groups.push((sample_group_cfg, zone));
        } else {
            primary_zones.push(zone);
        }
    }

    let mut emitted_indices = Vec::new();
    if !primary_zones.is_empty() || split_groups.is_empty() {
        let ir_group = build_ir_group(
            &group_name,
            &group_cfg,
            &group_effects,
            primary_zones,
            tags,
            notes,
        );
        let idx = builder.push_group(ir_group);
        tags.record_group_tags(idx, &group_cfg.tags);
        emitted_indices.push(idx);
    }
    for (cfg, zone) in split_groups {
        let ir_group = build_ir_group(&group_name, &cfg, &group_effects, vec![zone], tags, notes);
        let idx = builder.push_group(ir_group);
        tags.record_group_tags(idx, &cfg.tags);
        emitted_indices.push(idx);
    }
    emitted_indices
}

fn build_ir_group(
    name: &str,
    cfg: &Inherited,
    effects: &[ir::Effect],
    zones: Vec<ir::Zone>,
    tags: &mut TagRegistry,
    notes: &mut Notes,
) -> ir::Group {
    let mut gb = GroupBuilder::new(name)
        .gain_db(cfg.volume_db)
        .pan(cfg.pan)
        .tune(cfg.tuning)
        .keytrack(cfg.pitch_key_track)
        .adsr(cfg.attack, cfg.decay, cfg.sustain, cfg.release)
        .with_velocity_tracking(cfg.amp_vel_track)
        .trigger(cfg.trigger);

    for effect in effects.iter().cloned() {
        gb = gb.add_insert(effect);
    }

    // Round-robin / random sequence start rule.
    let effective_seq_mode = cfg
        .seq_mode
        .or_else(|| cfg.seq_position.map(|_| SeqMode::RoundRobin));
    if let Some(mode) = effective_seq_mode
        && mode != SeqMode::Always
        && let length = cfg.seq_length.unwrap_or(1)
        && length > 1
    {
        let pos = cfg.seq_position.unwrap_or(1).saturating_sub(1);
        gb = gb.add_start_rule(
            ir::Join::And,
            ir::StartRule::RoundRobin {
                scope: ir::RrScope::Global,
                position: pos,
                length,
                random: mode == SeqMode::Random,
                no_repeat: mode == SeqMode::Random,
                release_redraws: false,
            },
        );
    }

    // Voice-group tags and choke rules.
    // All tags are recorded in `tags.tag_groups` for `level="tag"` modulation bindings.
    // For the single `ir::Group::voice_group` slot, prioritize tags with polyphony/choke rules.
    if let Some(first_tag) = cfg.tags.first() {
        let mut active_matches = Vec::new();
        for tag in &cfg.tags {
            let vg_idx = tags.intern(tag);
            if tags.active_voice_tags.contains(tag) {
                active_matches.push((tag.as_str(), vg_idx));
            }
        }
        let chosen_vg = active_matches
            .first()
            .map(|&(_, idx)| idx)
            .unwrap_or_else(|| tags.intern(first_tag));
        tags.apply_silencing_mode(chosen_vg, cfg.silencing_mode);
        gb = gb.voice_group(Some(chosen_vg));
        if active_matches.len() > 1 {
            let names: Vec<&str> = active_matches.iter().map(|&(n, _)| n).collect();
            notes.add(ir::Impact::Audible, "multiple tags", names.join(","));
        }
    }
    if !cfg.silenced_by_tags.is_empty() {
        let mut chokes: Vec<usize> = Vec::with_capacity(cfg.silenced_by_tags.len());
        for tag in &cfg.silenced_by_tags {
            let vg_idx = tags.intern(tag);
            if !chokes.contains(&vg_idx) {
                chokes.push(vg_idx);
            }
        }
        gb = gb.off_by(chokes);
    }

    for zone in zones {
        gb = gb.add_zone(zone);
    }
    gb.build()
}

fn parse_loop_crossfade_mode(node: Node<'_, '_>, notes: &mut Notes) -> Option<LoopCrossfadeMode> {
    let raw = node.attribute("loopCrossfadeMode")?;
    let key = raw.trim().to_ascii_lowercase();
    if let Some(mode) = LOOP_CROSSFADE_MODES
        .iter()
        .find_map(|&(k, v)| (k == key).then_some(v))
    {
        Some(mode)
    } else {
        notes.add(ir::Impact::Audible, "loopCrossfadeMode", &key);
        None
    }
}

/// Applies `<groups>` or `<group>` attributes onto `cfg`.
fn apply_inherited(cfg: &mut Inherited, node: Node<'_, '_>, notes: &mut Notes) {
    if let Some(raw) = node.attribute("volume") {
        if let Some(db) = parse_volume_db(raw) {
            cfg.volume_db += db;
        } else {
            notes.add(ir::Impact::Audible, "invalid volume", raw);
        }
    }
    if let Some(pan) = attr_f32(node, "pan") {
        cfg.pan = (pan / 100.0).clamp(-1.0, 1.0);
    }
    let group_tuning = if node.has_tag_name("group") {
        attr_f64(node, "groupTuning").or_else(|| attr_f64(node, "tuning"))
    } else {
        attr_f64(node, "tuning")
    };
    if let Some(tuning) = group_tuning {
        cfg.tuning += tuning;
    }
    if let Some(loop_enabled) = attr_bool(node, "loopEnabled") {
        cfg.loop_enabled = loop_enabled;
    }
    if let Some(xfade) = attr_u64_lenient(node, "loopCrossfade") {
        cfg.loop_crossfade = xfade;
    }
    if let Some(mode) = parse_loop_crossfade_mode(node, notes) {
        cfg.loop_crossfade_mode = mode;
    }
    apply_sample_group_overrides(cfg, node, notes);
}

/// Declaratively applies group-level XML attributes onto `cfg`, returning `true` if any matched.
fn apply_sample_group_overrides(
    cfg: &mut Inherited,
    node: Node<'_, '_>,
    notes: &mut Notes,
) -> bool {
    let mut touched = false;
    macro_rules! set_opt {
        ($expr:expr => |$v:ident| $body:expr) => {
            if let Some($v) = $expr {
                $body;
                touched = true;
            }
        };
    }
    macro_rules! set_enum {
        ($attr:literal, $table:expr => |$v:ident| $body:expr) => {
            if let Some(raw) = node.attribute($attr) {
                touched = true;
                let key = raw.trim().to_ascii_lowercase();
                if let Some($v) = $table.iter().find_map(|&(k, v)| (k == key).then_some(v)) {
                    $body;
                } else {
                    notes.add(ir::Impact::Audible, $attr, &key);
                }
            }
        };
    }

    set_opt!(attr_f32(node, "attack") => |v| cfg.attack = v.max(0.0));
    set_opt!(attr_f32(node, "decay") => |v| cfg.decay = v.max(0.0));
    set_opt!(attr_f32(node, "sustain") => |v| cfg.sustain = v.clamp(0.0, 1.0));
    set_opt!(attr_f32(node, "release") => |v| cfg.release = v.max(0.0));
    set_opt!(attr_f32(node, "ampVelTrack") => |v| cfg.amp_vel_track = v.clamp(-1.0, 1.0));
    set_opt!(attr_f64(node, "pitchKeyTrack") => |v| cfg.pitch_key_track = v);
    set_opt!(attr_parse::<u8>(node, "seqLength") => |v| cfg.seq_length = Some(v));
    set_opt!(attr_parse::<u8>(node, "seqPosition") => |v| cfg.seq_position = Some(v));
    set_opt!(node.attribute("tags") => |raw| cfg.tags = split_tags(raw));
    set_opt!(node.attribute("silencedByTags") => |raw| cfg.silenced_by_tags = split_tags(raw));

    set_enum!("seqMode", SEQ_MODES => |v| cfg.seq_mode = Some(v));
    set_enum!("trigger", TRIGGERS => |v| cfg.trigger = v);
    set_enum!("silencingMode", SILENCING_MODES => |v| cfg.silencing_mode = v);
    touched
}

/// Parses DecentSampler volume: `"0dB"`, `"-6 dB"`, or linear gain (`"0.5"` -> -6.02 dB).
pub(crate) fn parse_volume_db(s: &str) -> Option<f32> {
    let trimmed = s.trim();
    if let Some(prefix) = ["dB", "db", "DB", "Db"]
        .iter()
        .find_map(|sfx| trimmed.strip_suffix(sfx))
    {
        return prefix.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    }
    let val = trimmed.parse::<f32>().ok().filter(|v| v.is_finite())?;
    if val < 0.0 {
        Some(val)
    } else if val == 0.0 {
        Some(-144.0)
    } else {
        Some(gain_to_db(val))
    }
}

fn split_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn attr_f64(node: Node<'_, '_>, name: &str) -> Option<f64> {
    attr_parse::<f64>(node, name).filter(|v| v.is_finite())
}

/// Parses a non-negative integer frame attribute, accepting floating-point strings like `"512.0"`.
fn attr_u64_lenient(node: Node<'_, '_>, name: &str) -> Option<u64> {
    if let Some(v) = attr_parse::<u64>(node, name) {
        return Some(v);
    }
    attr_f64(node, name)
        .filter(|&v| v >= 0.0)
        .map(|v| v.round() as u64)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]

    use std::path::Path;

    use kontra_format::header::AudioHeader;
    use kontra_ir as ir;

    fn parse_xml(xml: &str) -> ir::Instrument {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let probe = |_p: &Path| {
            Ok(AudioHeader {
                sample_rate: 48_000,
                channels: 2,
                frames: 48_000,
                loops: Vec::new(),
            })
        };
        super::translate(doc.root_element(), Path::new("/tmp"), &probe)
    }

    #[test]
    fn multi_tag_groups_route_all_chokes_and_tag_bindings() {
        let xml = r#"
<DecentSampler>
  <tags>
    <tag name="hihat_open" polyphony="1"/>
  </tags>
  <groups>
    <group name="OpenHat" tags="cymbal,hihat_open" silencedByTags="hihat_closed,hihat_pedal">
      <sample path="open.wav" rootNote="46"/>
    </group>
    <group name="ClosedHat" tags="cymbal,hihat_closed">
      <sample path="closed.wav" rootNote="42"/>
    </group>
    <group name="PedalHat" tags="hihat_pedal">
      <sample path="pedal.wav" rootNote="44"/>
    </group>
  </groups>
  <midi>
    <cc number="1">
      <binding level="tag" tags="cymbal" parameter="AMP_VOLUME" translationOutputMin="0" translationOutputMax="1"/>
    </cc>
    <cc number="11">
      <binding level="tag" tags="hihat_open,hihat_pedal" parameter="PAN" translationOutputMin="-50" translationOutputMax="50"/>
    </cc>
  </midi>
</DecentSampler>"#;
        let inst = parse_xml(xml);
        assert!(
            !inst
                .diagnostics
                .iter()
                .any(|d| d.feature == "multiple tags" || d.feature == "multiple silencedByTags"),
            "unexpected tag diagnostics: {:?}",
            inst.diagnostics
        );
        // OpenHat should be silenced by BOTH hihat_closed and hihat_pedal.
        assert_eq!(inst.groups[0].off_by.len(), 2);
        // OpenHat should prioritize active voice-group tag `hihat_open` (polyphony 1) over non-VG tag `cymbal`.
        let open_vg = inst.groups[0].voice_group.unwrap();
        assert_eq!(inst.voice_groups[open_vg].voices, 1);

        // CC1 `tags="cymbal"` hits both OpenHat (0) and ClosedHat (1), not PedalHat (2).
        assert!(
            inst.groups[0]
                .mods
                .iter()
                .any(|m| m.name == "cc1:AMP_VOLUME")
        );
        assert!(
            inst.groups[1]
                .mods
                .iter()
                .any(|m| m.name == "cc1:AMP_VOLUME")
        );
        assert!(
            !inst.groups[2]
                .mods
                .iter()
                .any(|m| m.name == "cc1:AMP_VOLUME")
        );

        // CC11 `tags="hihat_open,hihat_pedal"` hits OpenHat (0) and PedalHat (2).
        assert!(inst.groups[0].mods.iter().any(|m| m.name == "cc11:PAN"));
        assert!(!inst.groups[1].mods.iter().any(|m| m.name == "cc11:PAN"));
        assert!(inst.groups[2].mods.iter().any(|m| m.name == "cc11:PAN"));
    }

    #[test]
    fn loop_crossfade_mode_aliases_and_float_frame_values() {
        let xml = r#"
<DecentSampler>
  <groups>
    <group name="A" loopEnabled="true" loopCrossfade="512.0" loopCrossfadeMode="equalpower">
      <sample path="a.wav" start="10.0" end="20000.0" loopStart="100.0" loopEnd="15000.0"/>
    </group>
    <group name="B" loopEnabled="true" loopCrossfade="512" loopCrossfadeMode="none">
      <sample path="b.wav" loopStart="100" loopEnd="15000"/>
    </group>
  </groups>
</DecentSampler>"#;
        let inst = parse_xml(xml);
        assert!(
            !inst
                .diagnostics
                .iter()
                .any(|d| d.feature == "loopCrossfadeMode"),
            "aliases should not emit unknown loopCrossfadeMode: {:?}",
            inst.diagnostics
        );
        assert_eq!(inst.groups[0].zones[0].start, 10);
        assert_eq!(inst.groups[0].zones[0].end, 20_000);
        assert_eq!(inst.groups[0].zones[0].loops[0].start, 100);
        assert_eq!(inst.groups[0].zones[0].loops[0].end, 15_000);
        assert_eq!(inst.groups[0].zones[0].loops[0].crossfade, 512);
        // Mode "none" clears loop crossfade.
        assert_eq!(inst.groups[1].zones[0].loops[0].crossfade, 0);
    }

    #[test]
    fn env_filter_q_table_and_bus_global_effect_bindings() {
        let xml = r#"
<DecentSampler>
  <groups>
    <group name="Lead">
      <effects>
        <effect type="lowpass" frequency="4000" resonance="0.7"/>
        <effect type="bit_crusher" bitDepth="16" sampleRateReduction="1"/>
      </effects>
      <sample path="lead.wav" rootNote="60"/>
    </group>
  </groups>
  <effects>
    <effect type="reverb" roomSize="0.5" damping="0.3" wetLevel="0.2" dryLevel="0.8"/>
    <effect type="delay" delayTime="0.3" feedback="0.4" wetLevel="0.2"/>
    <effect type="phaser" modRate="0.5" modDepth="0.3" feedback="0.4"/>
    <effect type="compressor" threshold="-12" ratio="4" attack="5" release="100"/>
  </effects>
  <midi>
    <cc number="73"><binding level="group" position="0" parameter="ENV_ATTACK" translationOutputMin="0.01" translationOutputMax="2.0"/></cc>
    <cc number="72"><binding level="group" position="0" parameter="ENV_RELEASE" translationOutputMin="0.05" translationOutputMax="3.0"/></cc>
    <cc number="71"><binding level="group" position="0" effectIndex="0" parameter="FX_FILTER_RESONANCE" translationOutputMin="0.7" translationOutputMax="5.6"/></cc>
    <cc number="74"><binding level="group" position="0" effectIndex="0" parameter="FX_CUTOFF" translation="table" translationTable="0,200;0.5,1000;1,12000"/></cc>
    <cc number="75"><binding level="group" position="0" effectIndex="1" parameter="FX_SAMPLE_RATE_REDUCTION" translationOutputMin="1" translationOutputMax="16"/></cc>
    <cc number="91"><binding level="instrument" effectIndex="0" parameter="FX_REVERB_WET_LEVEL" translationOutputMin="0" translationOutputMax="1"/></cc>
    <cc number="92"><binding level="instrument" effectIndex="0" parameter="FX_REVERB_ROOM_SIZE" translationOutputMin="0" translationOutputMax="1"/></cc>
    <cc number="93"><binding level="instrument" effectIndex="1" parameter="FX_DELAY_TIME" translationOutputMin="0.1" translationOutputMax="1.0"/></cc>
    <cc number="94"><binding level="instrument" effectIndex="2" parameter="FX_MOD_DEPTH" translationOutputMin="0" translationOutputMax="1"/></cc>
    <cc number="95"><binding level="instrument" effectIndex="3" parameter="FX_COMPRESSOR_THRESHOLD" translationOutputMin="-40" translationOutputMax="-6"/></cc>
  </midi>
</DecentSampler>"#;
        let inst = parse_xml(xml);
        assert!(
            inst.diagnostics.is_empty(),
            "expected zero diagnostics on valid bindings & IR validation, got: {:?}",
            inst.diagnostics
        );
        let g = &inst.groups[0];
        assert!(g.mods.iter().any(|m| {
            m.route.target
                == ir::ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: ir::EnvStage::Attack,
                }
        }));
        assert!(g.mods.iter().any(|m| {
            m.route.target
                == ir::ParamAddr::EnvelopeStage {
                    envelope: None,
                    stage: ir::EnvStage::Release,
                }
        }));
        assert!(
            g.mods
                .iter()
                .any(|m| m.route.target == ir::ParamAddr::FilterResonance { insert: 0 })
        );
        let cutoff = g
            .mods
            .iter()
            .find(|m| m.route.target == ir::ParamAddr::FilterCutoff { insert: 0 })
            .unwrap();
        assert!(matches!(cutoff.route.source, ir::Source::Shaped(_)));
        assert!(g.mods.iter().any(|m| {
            m.route.target
                == ir::ParamAddr::EffectParam {
                    insert: 1,
                    param: ir::EffectParam::CrushRate,
                }
        }));

        // Global effects moved onto master bus with 5 bus modulation routes.
        assert_eq!(inst.buses.len(), 1);
        assert!(inst.inserts.is_empty());
        assert_eq!(inst.buses[0].mods.len(), 5);
        assert!(inst.buses[0].mods.iter().any(|r| {
            r.target
                == ir::ParamAddr::EffectParam {
                    insert: 0,
                    param: ir::EffectParam::Output,
                }
        }));
        assert!(inst.buses[0].mods.iter().any(|r| {
            r.target
                == ir::ParamAddr::EffectParam {
                    insert: 0,
                    param: ir::EffectParam::ReverbSeconds,
                }
        }));
        assert!(inst.buses[0].mods.iter().any(|r| {
            r.target
                == ir::ParamAddr::EffectParam {
                    insert: 1,
                    param: ir::EffectParam::DelayMs,
                }
        }));
        assert!(inst.buses[0].mods.iter().any(|r| {
            r.target
                == ir::ParamAddr::EffectParam {
                    insert: 2,
                    param: ir::EffectParam::PhaserExponent,
                }
        }));
        assert!(inst.buses[0].mods.iter().any(|r| {
            r.target
                == ir::ParamAddr::EffectParam {
                    insert: 3,
                    param: ir::EffectParam::CompressorThreshold,
                }
        }));
    }
}
