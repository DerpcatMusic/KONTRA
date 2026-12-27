//! Regions into the instrument model: one zone per region, groups by their
//! group-level settings, samples by file. What the IR cannot carry is a
//! diagnostic (06-FORMATS.md).

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::mem::discriminant;
use std::path::Path;

use kontra_format::Notes;
use kontra_format::builder::SamplePool;
use kontra_format::math::parse_midi_note;
use kontra_ir as ir;

use crate::laws;
use crate::mods;
use crate::parse::{Document, Opcodes};

/// Opcodes this translator maps. Any other is reported as unsupported.
const MAPPED: &[&str] = &[
    "sample",
    "key",
    "lokey",
    "hikey",
    "xfin_lokey",
    "xfin_hikey",
    "xfout_lokey",
    "xfout_hikey",
    "xf_keycurve",
    "lovel",
    "hivel",
    "xfin_lovel",
    "xfin_hivel",
    "xfout_lovel",
    "xfout_hivel",
    "xf_velcurve",
    "xf_cccurve",
    "pitch_keycenter",
    "pitch_keytrack",
    "tune",
    "transpose",
    "bend_up",
    "bend_down",
    "volume",
    "amplitude",
    "pan",
    "offset",
    "end",
    "loop_mode",
    "loopmode",
    "loop_start",
    "loopstart",
    "loop_end",
    "loopend",
    "loop_crossfade",
    "trigger",
    "rt_decay",
    "sustain_sw",
    "sw_lokey",
    "sw_hikey",
    "sw_last",
    "sw_default",
    "sw_label",
    "seq_length",
    "seq_position",
    "lorand",
    "hirand",
    "group",
    "off_by",
    "off_mode",
    "off_time",
    "polyphony",
    "note_polyphony",
    "note_selfmask",
    "amp_veltrack",
    "amp_keytrack",
    "amp_keycenter",
    "direction",
    "cutoff",
    "resonance",
    "fil_type",
    "fil_veltrack",
    "fil_keytrack",
    "fil_keycenter",
    "default_path",
    "ampeg_delay",
    "ampeg_attack",
    "ampeg_hold",
    "ampeg_decay",
    "ampeg_sustain",
    "ampeg_release",
    // 3-band EQ
    "eq1_freq",
    "eq1_bw",
    "eq1_gain",
    "eq1_vel2gain",
    "eq1_vel2freq",
    "eq2_freq",
    "eq2_bw",
    "eq2_gain",
    "eq2_vel2gain",
    "eq2_vel2freq",
    "eq3_freq",
    "eq3_bw",
    "eq3_gain",
    "eq3_vel2gain",
    "eq3_vel2freq",
    // SFZ v1 LFOs
    "amplfo_delay",
    "amplfo_fade",
    "amplfo_freq",
    "amplfo_depth",
    "amplfo_depthchanaft",
    "amplfo_depthpolyaft",
    "amplfo_freqchanaft",
    "amplfo_freqpolyaft",
    "pitchlfo_delay",
    "pitchlfo_fade",
    "pitchlfo_freq",
    "pitchlfo_depth",
    "pitchlfo_depthchanaft",
    "pitchlfo_depthpolyaft",
    "pitchlfo_freqchanaft",
    "pitchlfo_freqpolyaft",
    "fillfo_delay",
    "fillfo_fade",
    "fillfo_freq",
    "fillfo_depth",
    "fillfo_depthchanaft",
    "fillfo_depthpolyaft",
    "fillfo_freqchanaft",
    "fillfo_freqpolyaft",
    // SFZ v1/v2 pitch & filter EGs
    "pitcheg_delay",
    "pitcheg_start",
    "pitcheg_attack",
    "pitcheg_hold",
    "pitcheg_decay",
    "pitcheg_sustain",
    "pitcheg_release",
    "pitcheg_depth",
    "pitcheg_vel2depth",
    "fileg_delay",
    "fileg_start",
    "fileg_attack",
    "fileg_hold",
    "fileg_decay",
    "fileg_sustain",
    "fileg_release",
    "fileg_depth",
    "fileg_vel2depth",
];

const XF_CC_PREFIXES: [&str; 4] = ["xfin_locc", "xfin_hicc", "xfout_locc", "xfout_hicc"];
const CC_PREFIXES: [&str; 11] = [
    "locc",
    "hicc",
    "on_locc",
    "on_hicc",
    "xfin_locc",
    "xfin_hicc",
    "xfout_locc",
    "xfout_hicc",
    "label_cc",
    "set_cc",
    "set_hdcc",
];

fn mapped(name: &str) -> bool {
    MAPPED.contains(&name)
        || CC_PREFIXES.iter().any(|p| cc_number(name, p).is_some())
        || mods::is_mod_opcode(name)
}

/// The controller of `locc5` or `hicc5`.
fn cc_number(name: &str, prefix: &str) -> Option<u8> {
    mods::cc_number(name, prefix)
}

/// Extracts `<control>` CC labels (`label_ccN`) and initial values (`set_ccN` /
/// `set_hdccN`) sorted by CC number.
pub(crate) fn controls(doc: &Document) -> Vec<crate::ControlSpec> {
    let mut by_cc: BTreeMap<u8, (Option<String>, Option<f64>)> = BTreeMap::new();
    for (k, v) in &doc.control {
        if let Some(cc) = cc_number(k, "label_cc") {
            let label = v.trim();
            if !label.is_empty() {
                by_cc.entry(cc).or_default().0 = Some(label.to_owned());
            }
        } else if let Some(cc) = cc_number(k, "set_cc") {
            if let Ok(val) = v.trim().parse::<f64>()
                && val.is_finite()
            {
                by_cc.entry(cc).or_default().1 = Some(val.clamp(0.0, 127.0));
            }
        } else if let Some(cc) = cc_number(k, "set_hdcc")
            && let Ok(val) = v.trim().parse::<f64>()
            && val.is_finite()
        {
            by_cc.entry(cc).or_default().1 = Some((val.clamp(0.0, 1.0) * 127.0).clamp(0.0, 127.0));
        }
    }
    by_cc
        .into_iter()
        .map(|(cc, (label, initial))| crate::ControlSpec {
            cc,
            label: label.unwrap_or_else(|| format!("CC {cc}")),
            initial: initial.unwrap_or(0.0),
        })
        .collect()
}

/// Extracts explicit `<control>` CC initial values (`set_ccN` / `set_hdccN`)
/// sorted by CC number. `label_ccN`-only declarations are excluded so they
/// do not clobber MIDI defaults such as CC 7 = 100 or CC 11 = 127.
fn explicit_cc_initials(doc: &Document) -> BTreeMap<u8, u8> {
    let mut initials = BTreeMap::new();
    for (k, v) in &doc.control {
        if let Some(cc) = cc_number(k, "set_cc") {
            if let Ok(val) = v.trim().parse::<f64>()
                && val.is_finite()
            {
                initials.insert(cc, midi(val.clamp(0.0, 127.0)));
            }
        } else if let Some(cc) = cc_number(k, "set_hdcc")
            && let Ok(val) = v.trim().parse::<f64>()
            && val.is_finite()
        {
            initials.insert(cc, midi((val.clamp(0.0, 1.0) * 127.0).clamp(0.0, 127.0)));
        }
    }
    initials
}

/// Reads the parsed document into an instrument. Sample paths resolve from
/// `base`, then `default_path`.
pub(crate) fn instrument(doc: &Document, base: &Path) -> ir::Instrument {
    let mut build = Build {
        curves: doc.curves.clone(),
        ..Build::default()
    };
    for (feature, detail) in &doc.problems {
        build.notes.add(ir::Impact::Audible, feature, detail);
    }
    unmapped(&mut build.notes, &doc.control, "control");
    build.cc_initials = explicit_cc_initials(doc);
    let default_path = normalize(doc.control.get("default_path").map_or("", String::as_str));
    let dir = base.join(default_path);
    for region in &doc.regions {
        build.region(region, &dir);
    }
    build.finish()
}

/// Canonical bit representation of `f32`, normalizing `-0.0` to `+0.0`.
fn bits_f32(v: f32) -> u32 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

/// Canonical bit representation of `f64`, normalizing `-0.0` to `+0.0`.
fn bits_f64(v: f64) -> u64 {
    if v == 0.0 { 0 } else { v.to_bits() }
}

/// Deterministic hash fingerprint for `O(1)` amortized group deduplication;
/// exact equality is always verified against [`Entry`] fields.
fn group_fingerprint(
    number: u32,
    off_by: Option<u32>,
    settings: &ir::Group,
    on_cc: &[(u8, u8, u8)],
    cc_trigger_key: Option<u8>,
) -> u64 {
    let mut h = DefaultHasher::new();
    number.hash(&mut h);
    off_by.hash(&mut h);
    settings.name.hash(&mut h);
    settings.polyphony.hash(&mut h);
    bits_f32(settings.volume_db).hash(&mut h);
    bits_f32(settings.pan).hash(&mut h);
    bits_f64(settings.tune).hash(&mut h);
    bits_f64(settings.keytrack).hash(&mut h);
    let env = settings.envelope;
    for f in [
        env.delay,
        env.attack,
        env.hold,
        env.decay,
        env.sustain,
        env.release,
    ] {
        bits_f32(f).hash(&mut h);
    }
    discriminant(&settings.trigger).hash(&mut h);
    bits_f32(settings.release_decay_db).hash(&mut h);
    settings.one_shot.hash(&mut h);
    settings.start.len().hash(&mut h);
    for (_, rule) in &settings.start {
        discriminant(rule).hash(&mut h);
        match rule {
            ir::StartRule::Keyswitch { range } => {
                range.start().hash(&mut h);
                range.end().hash(&mut h);
            }
            ir::StartRule::RoundRobin {
                scope,
                position,
                length,
                random,
                ..
            } => {
                scope.hash(&mut h);
                position.hash(&mut h);
                length.hash(&mut h);
                random.hash(&mut h);
            }
            ir::StartRule::Controller { cc, range } => {
                cc.hash(&mut h);
                range.start().hash(&mut h);
                range.end().hash(&mut h);
            }
            ir::StartRule::Random { lo, hi } => {
                lo.hash(&mut h);
                hi.hash(&mut h);
            }
            _ => {}
        }
    }
    on_cc.hash(&mut h);
    cc_trigger_key.hash(&mut h);
    settings.inserts.len().hash(&mut h);
    for eff in settings.inserts.iter().flatten() {
        discriminant(&eff.kind).hash(&mut h);
        match &eff.kind {
            ir::EffectKind::Filter(f) => {
                discriminant(&f.pass).hash(&mut h);
                bits_f32(f.hz).hash(&mut h);
                f.stages.hash(&mut h);
                f.damping.map(bits_f32).hash(&mut h);
                bits_f32(f.gain).hash(&mut h);
            }
            ir::EffectKind::Eq(bells) => {
                for b in bells {
                    bits_f32(b.hz).hash(&mut h);
                    bits_f32(b.q).hash(&mut h);
                    bits_f32(b.gain_db).hash(&mut h);
                }
            }
            _ => {}
        }
    }
    settings.mods.len().hash(&mut h);
    for m in &settings.mods {
        m.name.hash(&mut h);
        m.route.source.hash(&mut h);
        m.route.target.hash(&mut h);
        bits_f32(m.route.depth).hash(&mut h);
        bits_f32(m.route.span).hash(&mut h);
        bits_f32(m.route.smooth_ms).hash(&mut h);
    }
    settings.lfos.len().hash(&mut h);
    for lfo in &settings.lfos {
        discriminant(&lfo.wave).hash(&mut h);
        discriminant(&lfo.rate).hash(&mut h);
        match lfo.rate {
            ir::Rate::Hz(v) | ir::Rate::Beats(v) => bits_f32(v).hash(&mut h),
            ir::Rate::Steps { beats, count } => {
                bits_f32(beats).hash(&mut h);
                bits_f32(count).hash(&mut h);
            }
        }
        bits_f32(lfo.phase).hash(&mut h);
        bits_f32(lfo.fade_ms).hash(&mut h);
    }
    settings.envelopes.len().hash(&mut h);
    settings.shapers.len().hash(&mut h);
    settings.blends.len().hash(&mut h);
    if let Some(ir::Generator::Oscillator { wave, .. }) = settings.generator.as_ref() {
        discriminant(wave).hash(&mut h);
    }
    h.finish()
}

/// A group under construction: its SFZ number, its `off_by` number, the
/// settings its regions share, and its zones.
struct Entry {
    number: u32,
    off_by: Option<u32>,
    settings: ir::Group,
    on_cc: Vec<(u8, u8, u8)>,
    cc_trigger_key: Option<u8>,
    zones: Vec<ir::Zone>,
}

#[derive(Default)]
struct Build {
    samples: SamplePool<'static>,
    curves: BTreeMap<u16, Vec<f32>>,
    entries: Vec<Entry>,
    entry_buckets: HashMap<u64, Vec<usize>>,
    /// The voice rules of each group number that has one (its polyphony,
    /// key limit or off mode); with off_by targets, each becomes a voice group.
    limits: BTreeMap<u32, ir::VoiceGroup>,
    default_keyswitch: Option<u8>,
    cc_initials: BTreeMap<u8, u8>,
    sustain_on_seen: bool,
    sustain_off_seen: bool,
    notes: Notes,
}

impl Build {
    fn region(&mut self, ops: &Opcodes, dir: &Path) {
        let sample = raw(ops, &["sample"]).unwrap_or("*sine");
        if sample == "*silence" {
            self.notes.add(ir::Impact::Cosmetic, "silence region", "");
            return;
        }
        let builtin_wave = match sample {
            "*sine" => Some(ir::Wave::Sine),
            "*saw" => Some(ir::Wave::Saw),
            "*square" => Some(ir::Wave::Square { width: 0.5 }),
            "*tri" | "*triangle" => Some(ir::Wave::Triangle),
            "*noise" => Some(ir::Wave::Random),
            _ if sample.starts_with('*') => {
                self.notes
                    .add(ir::Impact::Audible, "built-in sample", sample);
                return;
            }
            _ => None,
        };
        let (sample_idx, total, sample_rate) = if builtin_wave.is_some() {
            (0, 0, 44_100)
        } else {
            let sample_name = normalize(sample);
            let path = dir.join(&sample_name);
            let (idx, hdr) = self.samples.add(sample_name, &path, &mut self.notes);
            (
                idx,
                hdr.map_or(0, |h| h.frames),
                hdr.map_or(44_100, |h| h.sample_rate.max(1)),
            )
        };

        // `key=-1` is the standard SFZ idiom for a region that notes cannot
        // trigger directly (used alongside `on_loccN`/`on_hiccN`).
        let key_disabled = raw(ops, &["key"]) == Some("-1");
        let key = if key_disabled {
            None
        } else {
            self.read(ops, &["key"], parse_midi_note)
        };
        let root = self
            .read(ops, &["pitch_keycenter"], parse_midi_note)
            .or(key)
            .unwrap_or(60);

        let trigger = self
            .read(ops, &["trigger"], laws::trigger)
            .unwrap_or_default();
        if let Some(sw) = self.read(ops, &["sustain_sw"], laws::sustain_sw) {
            if sw {
                self.sustain_on_seen = true;
            } else {
                self.sustain_off_seen = true;
            }
        }
        let parsed_on_cc = self.on_cc_triggers(ops);
        // SFZ / ARIA: `on_loccN`/`on_hiccN` are disregarded on release regions.
        let on_cc = if trigger == ir::Trigger::Release {
            Vec::new()
        } else {
            parsed_on_cc
        };
        let cc_trigger_key = (!on_cc.is_empty()).then_some(root);

        let lo = self
            .read(ops, &["lokey"], parse_midi_note)
            .or(key)
            .unwrap_or(if key_disabled { 127 } else { 0 });
        let hi = self
            .read(ops, &["hikey"], parse_midi_note)
            .or(key)
            .unwrap_or(if key_disabled { 0 } else { 127 });
        let [xfin_lokey, xfin_hikey, xfout_lokey, xfout_hikey] =
            ["xfin_lokey", "xfin_hikey", "xfout_lokey", "xfout_hikey"]
                .map(|k| self.read(ops, &[k], parse_midi_note));
        let (keys, key_fade) = if let Some(trigger_key) = cc_trigger_key {
            (trigger_key..=trigger_key, (0, 0))
        } else {
            laws::span(lo, hi, xfin_lokey.unwrap_or(lo), xfout_hikey.unwrap_or(hi))
        };

        let vlo = self.number(ops, &["lovel"]).map_or(0, midi);
        let vhi = self.number(ops, &["hivel"]).map_or(127, midi);
        let [xfin_lovel, xfin_hivel, xfout_lovel, xfout_hivel] =
            ["xfin_lovel", "xfin_hivel", "xfout_lovel", "xfout_hivel"]
                .map(|k| self.number(ops, &[k]).map(midi));
        let (velocities, velocity_fade) = laws::span(
            vlo,
            vhi,
            xfin_lovel.unwrap_or(vlo),
            xfout_hivel.unwrap_or(vhi),
        );

        let mut crossfades = Vec::new();
        let key_law = self.xf_law(ops, "xf_keycurve");
        crossfades.extend(build_crossfade(
            ir::CrossfadeControl::Key,
            (xfin_lokey, xfin_hikey),
            (xfout_lokey, xfout_hikey),
            (lo, hi),
            key_law,
        ));
        let vel_law = self.xf_law(ops, "xf_velcurve");
        crossfades.extend(build_crossfade(
            ir::CrossfadeControl::Velocity,
            (xfin_lovel, xfin_hivel),
            (xfout_lovel, xfout_hivel),
            (vlo, vhi),
            vel_law,
        ));
        self.cc_crossfades(ops, &mut crossfades);

        let start = self.number(ops, &["offset"]).map_or(0, frames).min(total);
        // -1 is a region that triggers but plays nothing (it can still choke
        // its off_by targets); end is otherwise inclusive.
        let end = self
            .number(ops, &["end"])
            .map_or(total, |e| {
                if e == -1.0 {
                    0
                } else {
                    frames(e).saturating_add(1)
                }
            })
            .min(total);
        let loops = self.looped(ops, total, sample_idx, sample_rate);
        let one_shot = !on_cc.is_empty() && loops.is_empty();
        let zone = ir::Zone {
            id: 0,
            mix: Vec::new(),
            sample: sample_idx,
            keys,
            velocities,
            velocity_fade,
            key_fade,
            crossfades,
            root,
            tune: self.number(ops, &["transpose"]).unwrap_or(0.0)
                + self.number(ops, &["tune"]).unwrap_or(0.0) / 100.0,
            volume_db: self.number(ops, &["volume"]).unwrap_or(0.0) as f32
                + self
                    .number(ops, &["amplitude"])
                    .map_or(0.0, laws::amplitude_db),
            pan: self.number(ops, &["pan"]).map_or(0.0, laws::pan),
            start: start.min(end),
            end,
            start_mod: 0,
            loops,
            one_shot,
            reverse: raw(ops, &["direction"]) == Some("reverse"),
            slot: 0,
            envelopes: Vec::new(),
        };

        let mut settings = self.settings(ops, trigger);
        if let Some(wave) = builtin_wave {
            settings.generator = Some(ir::Generator::Oscillator {
                wave,
                tune_semitones: 0.0,
                phase: 0.0,
            });
        }
        let grouped = self.number(ops, &["group"]);
        let number = grouped.map_or(0, whole);
        let off_by = self.number(ops, &["off_by"]).map(whole);
        let polyphony = self.number(ops, &["polyphony"]).map(voices);
        if grouped.is_none() {
            // Without a group number the limit is its own (sfizz: the
            // region's or its header's): kept per group of settings.
            settings.polyphony = polyphony;
        }
        self.voice_rules(ops, number, grouped.and(polyphony));
        let index = self.entry(number, off_by, settings, on_cc, cc_trigger_key);
        if let Some(entry) = self.entries.get_mut(index) {
            entry.zones.push(zone);
        }
        unmapped(&mut self.notes, ops, "opcode");
    }

    /// The group-level settings of a region: envelope, keytrack, trigger,
    /// release decay, velocity tracking, keyswitches, round robin, controller
    /// conditions, voice filter, 3-band EQ, LFOs, EGs, and CC modulations.
    fn settings(&mut self, ops: &Opcodes, trigger: ir::Trigger) -> ir::Group {
        let mut envelope = laws::ENVELOPE;
        for (name, field) in [
            ("ampeg_delay", &mut envelope.delay),
            ("ampeg_attack", &mut envelope.attack),
            ("ampeg_hold", &mut envelope.hold),
            ("ampeg_decay", &mut envelope.decay),
            ("ampeg_release", &mut envelope.release),
        ] {
            if let Some(v) = self.number(ops, &[name]) {
                *field = laws::seconds(v);
            }
        }
        if let Some(v) = self.number(ops, &["ampeg_sustain"]) {
            envelope.sustain = laws::sustain(v);
        }
        let rt_decay = self.number(ops, &["rt_decay"]);
        let release_decay_db = if trigger == ir::Trigger::Release {
            rt_decay.map_or(0.0, laws::rt_decay)
        } else {
            0.0
        };
        let name = raw(ops, &["sw_label"])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
            .to_owned();

        let mut inserts = Vec::new();
        let filter_slot = if let Some(filter) = self.filter(ops) {
            let slot = u8::try_from(inserts.len()).ok();
            inserts.push(Some(filter));
            slot
        } else {
            None
        };
        let eq_slot = if let Some(eq) = mods::build_eq(ops, &mut self.notes) {
            let slot = u8::try_from(inserts.len()).ok();
            inserts.push(Some(eq));
            slot
        } else {
            None
        };

        let mut group = ir::Group {
            name,
            envelope,
            mods: laws::velocity_track(self.number(ops, &["amp_veltrack"]).unwrap_or(100.0))
                .into_iter()
                .collect(),
            keytrack: self.number(ops, &["pitch_keytrack"]).unwrap_or(100.0) / 100.0,
            trigger,
            release_decay_db,
            one_shot: raw(ops, &["loop_mode", "loopmode"]) == Some("one_shot"),
            start: self.start_rules(ops),
            inserts,
            ..ir::Group::DEFAULT
        };

        mods::apply_modulations(
            ops,
            &self.curves,
            &self.cc_initials,
            filter_slot,
            eq_slot,
            &mut group,
            &mut self.notes,
        );
        group
    }

    /// `sw_lokey`/`sw_hikey`/`sw_last`/`sw_default`, `seq_length`/`seq_position`,
    /// `locc`/`hicc` pairs, and `lorand`/`hirand`, all ANDed.
    fn start_rules(&mut self, ops: &Opcodes) -> Vec<(ir::Join, ir::StartRule)> {
        let mut rules = Vec::new();
        let sw_lo = self.read(ops, &["sw_lokey"], parse_midi_note);
        let sw_hi = self.read(ops, &["sw_hikey"], parse_midi_note);
        let sw_range = match (sw_lo, sw_hi) {
            (Some(lo), Some(hi)) if lo > hi => {
                self.notes.add(
                    ir::Impact::Audible,
                    "keyswitch range",
                    format!("{lo}..{hi}"),
                );
                None
            }
            (Some(lo), Some(hi)) => Some(lo..=hi),
            (Some(lo), None) => Some(lo..=127),
            (None, Some(hi)) => Some(0..=hi),
            (None, None) => None,
        };
        if let Some(def) = self.read(ops, &["sw_default"], parse_midi_note) {
            if sw_range.as_ref().is_none_or(|r| r.contains(&def)) {
                self.default_keyswitch = Some(def);
            } else if let Some(ref r) = sw_range {
                self.notes.add(
                    ir::Impact::Audible,
                    "keyswitch default",
                    format!("{def} outside {}..={}", r.start(), r.end()),
                );
            }
        }
        if let Some(last) = self.read(ops, &["sw_last"], parse_midi_note) {
            if sw_range.as_ref().is_none_or(|r| r.contains(&last)) {
                rules.push((
                    ir::Join::And,
                    ir::StartRule::Keyswitch { range: last..=last },
                ));
            } else if let Some(ref r) = sw_range {
                self.notes.add(
                    ir::Impact::Audible,
                    "keyswitch out of range",
                    format!("{last} outside {}..={}", r.start(), r.end()),
                );
            }
        }
        let length = self.number(ops, &["seq_length"]).map_or(1, whole);
        if length > 1 {
            let position = self
                .number(ops, &["seq_position"])
                .map_or(1, whole)
                .saturating_sub(1);
            rules.push((
                ir::Join::And,
                ir::StartRule::RoundRobin {
                    scope: ir::RrScope::Key,
                    position: u8::try_from(position).unwrap_or(0),
                    length: u8::try_from(length).unwrap_or(u8::MAX),
                    random: false,
                    no_repeat: false,
                    release_redraws: false,
                },
            ));
        }
        let ccs: BTreeSet<u8> = ops
            .keys()
            .filter_map(|k| cc_number(k, "locc").or_else(|| cc_number(k, "hicc")))
            .collect();
        for cc in ccs {
            let lo = self.number(ops, &[&format!("locc{cc}")]).map_or(0, midi);
            let hi = self.number(ops, &[&format!("hicc{cc}")]).map_or(127, midi);
            if lo <= hi {
                rules.push((
                    ir::Join::And,
                    ir::StartRule::Controller { cc, range: lo..=hi },
                ));
            } else {
                self.notes
                    .add(ir::Impact::Audible, "cc range", format!("cc{cc}"));
            }
        }
        let lorand = self.number(ops, &["lorand"]);
        let hirand = self.number(ops, &["hirand"]);
        if lorand.is_some() || hirand.is_some() {
            let lo_f = lorand.unwrap_or(0.0).clamp(0.0, 1.0);
            let hi_f = hirand.unwrap_or(1.0).clamp(0.0, 1.0);
            let lo = (lo_f * 10_000.0).round() as u16;
            let hi = (hi_f * 10_000.0).round() as u16;
            if lo > hi {
                self.notes.add(
                    ir::Impact::Audible,
                    "random range",
                    format!("{lo_f}..{hi_f}"),
                );
            } else if !(lo == 0 && hi == 10_000) {
                rules.push((ir::Join::And, ir::StartRule::Random { lo, hi }));
            }
        }
        rules
    }

    /// SFZ crossfade law opcode (`xf_keycurve`, `xf_velcurve`, `xf_cccurve`):
    /// defaults to `"power"` (equal-power sine/cosine); `"gain"` is linear.
    fn xf_law(&mut self, ops: &Opcodes, name: &str) -> ir::CrossfadeLaw {
        match raw(ops, &[name]) {
            None | Some("power") => ir::CrossfadeLaw::EqualPower,
            Some("gain") => ir::CrossfadeLaw::Linear,
            Some(other) => {
                self.notes.add(
                    ir::Impact::Audible,
                    "invalid value",
                    format!("{name}={other}"),
                );
                ir::CrossfadeLaw::EqualPower
            }
        }
    }

    /// `xfin_loccN`/`xfin_hiccN`/`xfout_loccN`/`xfout_hiccN` crossfades.
    fn cc_crossfades(&mut self, ops: &Opcodes, out: &mut Vec<ir::Crossfade>) {
        let ccs: BTreeSet<u8> = ops
            .keys()
            .filter_map(|k| XF_CC_PREFIXES.iter().find_map(|p| cc_number(k, p)))
            .collect();
        if ccs.is_empty() {
            return;
        }
        let law = self.xf_law(ops, "xf_cccurve");
        for cc in ccs {
            let [in_lo, in_hi, out_lo, out_hi] =
                XF_CC_PREFIXES.map(|p| self.number(ops, &[&format!("{p}{cc}")]).map(midi));
            out.extend(build_crossfade(
                ir::CrossfadeControl::Cc(cc),
                (in_lo, in_hi),
                (out_lo, out_hi),
                (0, 127),
                law,
            ));
        }
    }

    /// `loop_start`/`loop_end`/`loop_crossfade` as the zone's loops, SFZ's inclusive end made
    /// exclusive. When `loop_mode` enables looping without explicit points,
    /// embedded loops from the sample file header (`smpl` / `INST`) are used.
    fn looped(
        &mut self,
        ops: &Opcodes,
        total: u64,
        sample_idx: usize,
        sample_rate: u32,
    ) -> Vec<ir::Loop> {
        let mode = raw(ops, &["loop_mode", "loopmode"]).unwrap_or("no_loop");
        let crossfade = self.number(ops, &["loop_crossfade"]).map_or(0, |secs| {
            (secs.max(0.0) * f64::from(sample_rate)).round() as u64
        });
        match laws::loops(mode) {
            None => {
                self.notes.add(ir::Impact::Audible, "loop_mode", mode);
                Vec::new()
            }
            Some(false) => Vec::new(),
            Some(true) => {
                let until_release = mode == "loop_sustain";
                let explicit_start = self.number(ops, &["loop_start", "loopstart"]);
                let explicit_end = self.number(ops, &["loop_end", "loopend"]);
                if explicit_start.is_none()
                    && explicit_end.is_none()
                    && let Some(hdr) = self.samples.header(sample_idx)
                    && !hdr.loops.is_empty()
                {
                    return hdr
                        .loops
                        .iter()
                        .map(|l| ir::Loop {
                            crossfade,
                            ..l.to_ir_loop(until_release)
                        })
                        .collect();
                }

                let start = explicit_start.map_or(0, frames).min(total);
                let end = explicit_end
                    .map_or(total, |end| frames(end).saturating_add(1))
                    .min(total);
                if end > start {
                    vec![ir::Loop {
                        start,
                        end,
                        crossfade,
                        until_release,
                        ..ir::Loop::default()
                    }]
                } else {
                    if total > 0 {
                        self.notes.add(
                            ir::Impact::Audible,
                            "empty loop",
                            format!("{start}..{end}"),
                        );
                    }
                    Vec::new()
                }
            }
        }
    }

    /// `fil_type` and `cutoff`/`resonance` as a group insert, which runs per voice.
    fn filter(&mut self, ops: &Opcodes) -> Option<ir::Effect> {
        let explicit_cutoff = self.number(ops, &["cutoff"]);
        let has_fil_mod = mods::has_filter_modulation(ops);
        let cutoff = match explicit_cutoff {
            Some(c) => c,
            None if ops.contains_key("fil_type") || has_fil_mod => 20_000.0,
            None => return None,
        };
        let shape = self
            .read(ops, &["fil_type"], laws::filter)
            .unwrap_or(laws::DEFAULT_FILTER);
        let k = laws::damping(self.number(ops, &["resonance"]).unwrap_or(0.0));
        Some(ir::Effect {
            kind: ir::EffectKind::Filter(laws::voice_filter(shape, cutoff, k)),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })
    }

    /// The voice rules a region gives its group number (the last region's
    /// win, as sfizz's): `polyphony` with `group`, `note_polyphony` and
    /// `note_selfmask`, `off_mode` and `off_time`.
    fn voice_rules(&mut self, ops: &Opcodes, number: u32, polyphony: Option<u16>) {
        let per_key = self.number(ops, &["note_polyphony"]).map(voices);
        let mask = raw(ops, &["note_selfmask"]);
        let off = raw(ops, &["off_mode", "offmode"]);
        let off_time = self.number(ops, &["off_time"]);
        if polyphony.is_none() && per_key.is_none() && off.is_none() && off_time.is_none() {
            return;
        }
        let limit = self.limits.entry(number).or_insert(laws::VOICE_GROUP);
        if let Some(v) = polyphony {
            limit.voices = v;
        }
        if per_key.is_some() {
            limit.per_key = per_key;
            limit.quieter_only = !matches!(mask, Some("off" | "dontmask"));
        }
        // off_time alone is off_mode=time.
        match (off, off_time) {
            (Some("normal"), _) => limit.release = true,
            (Some("time") | None, Some(t)) => {
                limit.release = false;
                limit.fade_ms = (t.max(0.0) * 1000.0) as f32;
            }
            (Some("fast" | "time"), _) => {
                limit.release = false;
                limit.fade_ms = laws::VOICE_GROUP.fade_ms;
            }
            (Some(other), _) => self.notes.add(ir::Impact::Audible, "off_mode", other),
            (None, None) => {}
        }
    }

    /// Parses `on_loccN`/`on_hiccN` CC-trigger ranges on a region.
    /// `-1` is SFZ's sentinel for unassigned.
    fn on_cc_triggers(&mut self, ops: &Opcodes) -> Vec<(u8, u8, u8)> {
        let ccs: BTreeSet<u8> = ops
            .keys()
            .filter_map(|k| cc_number(k, "on_locc").or_else(|| cc_number(k, "on_hicc")))
            .collect();
        let mut triggers = Vec::new();
        for cc in ccs {
            let raw_lo = self.number(ops, &[&format!("on_locc{cc}")]);
            let raw_hi = self.number(ops, &[&format!("on_hicc{cc}")]);
            let active_lo = raw_lo.filter(|&v| v >= 0.0);
            let active_hi = raw_hi.filter(|&v| v >= 0.0);
            if active_lo.is_none() && active_hi.is_none() {
                continue;
            }
            let lo = active_lo.map_or(0, midi);
            let hi = active_hi.map_or(127, midi);
            if lo <= hi {
                triggers.push((cc, lo, hi));
            } else {
                self.notes
                    .add(ir::Impact::Audible, "on_cc range", format!("cc{cc}"));
            }
        }
        triggers
    }

    /// The index of the group with these settings, made when new (`O(1)` amortized lookup).
    fn entry(
        &mut self,
        number: u32,
        off_by: Option<u32>,
        settings: ir::Group,
        on_cc: Vec<(u8, u8, u8)>,
        cc_trigger_key: Option<u8>,
    ) -> usize {
        let fp = group_fingerprint(number, off_by, &settings, &on_cc, cc_trigger_key);
        if let Some(bucket) = self.entry_buckets.get(&fp)
            && let Some(&idx) = bucket.iter().find(|&&i| {
                self.entries.get(i).is_some_and(|e| {
                    e.number == number
                        && e.off_by == off_by
                        && e.on_cc == on_cc
                        && e.cc_trigger_key == cc_trigger_key
                        && e.settings == settings
                })
            })
        {
            return idx;
        }
        let idx = self.entries.len();
        self.entries.push(Entry {
            number,
            off_by,
            settings,
            on_cc,
            cc_trigger_key,
            zones: Vec::new(),
        });
        self.entry_buckets.entry(fp).or_default().push(idx);
        idx
    }

    /// The value of the first opcode in `names` that parses. A value that does
    /// not parse is reported and read as absent.
    fn read<T>(
        &mut self,
        ops: &Opcodes,
        names: &[&str],
        parse: impl Fn(&str) -> Option<T>,
    ) -> Option<T> {
        let text = raw(ops, names)?;
        let value = parse(text);
        if value.is_none() {
            let name = names.first().copied().unwrap_or_default();
            self.notes.add(
                ir::Impact::Audible,
                "invalid value",
                format!("{name}={text}"),
            );
        }
        value
    }

    fn number(&mut self, ops: &Opcodes, names: &[&str]) -> Option<f64> {
        self.read(ops, names, |text| {
            text.parse().ok().filter(|v: &f64| v.is_finite())
        })
    }

    fn finish(self) -> ir::Instrument {
        // Group numbers with voice rules, and those an off_by names (a choke
        // stops its targets as their own number's rule does).
        let mut limits = self.limits;
        for e in &self.entries {
            if let Some(n) = e.off_by {
                limits.entry(n).or_insert(laws::VOICE_GROUP);
            }
        }
        let numbers: Vec<u32> = limits.keys().copied().collect();
        let index = |n: u32| numbers.iter().position(|&x| x == n);
        let cc_initials = &self.cc_initials;
        let groups = self
            .entries
            .into_iter()
            .enumerate()
            .map(|(gi, e)| {
                let key = e.cc_trigger_key.unwrap_or(60);
                let group = u32::try_from(gi).ok();
                let relays = e
                    .on_cc
                    .into_iter()
                    .map(|(cc, low, high)| ir::Relay {
                        on: ir::RelayOn::Cc {
                            cc,
                            low,
                            high,
                            initial: cc_initials.get(&cc).copied(),
                            group,
                        },
                        key,
                        velocity: Some(127),
                        velocity_scale: None,
                    })
                    .collect();
                ir::Group {
                    off_by: e.off_by.and_then(index).into_iter().collect(),
                    voice_group: index(e.number),
                    relays,
                    zones: e.zones,
                    ..e.settings
                }
            })
            .collect();
        let mut notes = self.notes;
        if self.sustain_on_seen && self.sustain_off_seen {
            notes.add(
                ir::Impact::Cosmetic,
                "mixed sustain_sw",
                "instrument-wide sustain_mode kept Standard",
            );
        }
        let mut out = ir::Instrument {
            samples: self.samples.into_samples(),
            groups,
            default_keyswitch: self.default_keyswitch,
            voice_groups: limits.into_values().collect(),
            initial_ccs: self.cc_initials.into_iter().collect(),
            diagnostics: notes.finish(),
            ..ir::Instrument::DEFAULT
        };
        if self.sustain_off_seen && !self.sustain_on_seen {
            out.set_sustain_mode(ir::SustainMode::CcOnly);
        }
        let issues = ir::validate(&out);
        out.diagnostics.extend(issues);
        out
    }
}

fn fade_pair(lo: Option<u8>, hi: Option<u8>, d_lo: u8, d_hi: u8) -> Option<(i16, i16)> {
    (lo.is_some() || hi.is_some())
        .then(|| (lo.unwrap_or(d_lo), hi.unwrap_or(d_hi)))
        .filter(|(lo, hi)| hi > lo)
        .map(|(lo, hi)| (i16::from(lo), i16::from(hi)))
}

/// Builds an explicit key, velocity, or CC crossfade when any `xfin_*`/`xfout_*`
/// opcode is present on the region.
fn build_crossfade(
    control: ir::CrossfadeControl,
    fade_in_bounds: (Option<u8>, Option<u8>),
    fade_out_bounds: (Option<u8>, Option<u8>),
    (default_in_hi, default_out_lo): (u8, u8),
    law: ir::CrossfadeLaw,
) -> Option<ir::Crossfade> {
    let fade_in = fade_pair(fade_in_bounds.0, fade_in_bounds.1, 0, default_in_hi);
    let fade_out = fade_pair(fade_out_bounds.0, fade_out_bounds.1, default_out_lo, 127);
    (fade_in.is_some() || fade_out.is_some()).then_some(ir::Crossfade {
        control,
        fade_in,
        fade_out,
        law,
    })
}

/// The first of `names` that is present, as written.
fn raw<'a>(ops: &'a Opcodes, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|name| ops.get(*name))
        .map(String::as_str)
}

/// Reports every opcode this does not map.
fn unmapped(notes: &mut Notes, ops: &Opcodes, scope: &str) {
    for (name, value) in ops {
        if !mapped(name) {
            notes.add(ir::Impact::Audible, &format!("{scope} {name}"), value);
        }
    }
}

/// Backslashes to slashes, without surrounding spaces.
fn normalize(path: &str) -> String {
    path.trim().replace('\\', "/")
}

fn midi(value: f64) -> u8 {
    value.clamp(0.0, 127.0).round() as u8
}

fn frames(value: f64) -> u64 {
    value.max(0.0) as u64
}

fn voices(value: f64) -> u16 {
    value.clamp(1.0, f64::from(u16::MAX)) as u16
}

fn whole(value: f64) -> u32 {
    value.clamp(0.0, f64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    /// A zone naming sample 9 of an instrument with none.
    fn dangling_zone() -> ir::Zone {
        ir::Zone {
            id: 0,
            sample: 9,
            keys: 0..=127,
            velocities: 1..=127,
            velocity_fade: (0, 0),
            key_fade: (0, 0),
            crossfades: Vec::new(),
            root: 60,
            tune: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            start: 0,
            end: 1000,
            start_mod: 0,
            loops: Vec::new(),
            one_shot: false,
            reverse: false,
            mix: Vec::new(),
            slot: 0,
            envelopes: Vec::new(),
        }
    }

    fn parse_synth(sfz: &str) -> ir::Instrument {
        crate::parse(sfz, Path::new("."))
    }

    #[test]
    fn finish_reports_invalid_references() {
        let mut build = Build::default();
        build.entries.push(Entry {
            number: 0,
            off_by: None,
            settings: ir::Group::DEFAULT,
            on_cc: Vec::new(),
            cc_trigger_key: None,
            zones: vec![dangling_zone()],
        });
        build.notes.add(ir::Impact::Cosmetic, "kept", "");
        let out = build.finish();
        let features: Vec<_> = out.diagnostics.iter().map(|d| d.feature.as_str()).collect();
        assert!(features.contains(&"kept"), "{features:?}");
        assert!(
            features.contains(&"ir.zone.sample_out_of_bounds"),
            "{features:?}"
        );
    }

    #[test]
    fn define_supports_redefinition_nesting_and_cycle_guard() {
        let sfz = "\
#define $BASE 60
#define $NOTE $BASE
<region> sample=*sine key=$NOTE
#define $BASE 64
<region> sample=*sine key=$NOTE
";
        let inst = parse_synth(sfz);
        assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
        let keys: Vec<u8> = inst
            .groups
            .iter()
            .flat_map(|g| &g.zones)
            .map(|z| *z.keys.start())
            .collect();
        assert_eq!(keys, [60, 64], "redefined $BASE must take effect");

        // Self-referential cycle must terminate cleanly with diagnostic, never hang or OOM.
        let cycle = "\
#define $A $B
#define $B $A
<region> sample=*sine key=$A
";
        let cyc_inst = parse_synth(cycle);
        assert!(
            cyc_inst
                .diagnostics
                .iter()
                .any(|d| d.feature == "#define depth"),
            "{:?}",
            cyc_inst.diagnostics
        );

        // Exponential macro blowup guard.
        let blowup = "\
#define $X $X$X
<region> sample=*sine key=$X
";
        let blow_inst = parse_synth(blowup);
        assert!(
            blow_inst
                .diagnostics
                .iter()
                .any(|d| d.feature == "#define expansion limit" || d.feature == "#define depth"),
            "{:?}",
            blow_inst.diagnostics
        );
    }

    #[test]
    fn curve_header_shapes_cc_modulations_and_interpolates_points() {
        let sfz = "\
<control>
set_cc1=64
<curve>
curve_index=7
v000=0
v064=0.25
v127=1
<region>
sample=*sine
cutoff=800
cutoff_oncc1=2400
cutoff_curvecc1=7
cutoff_smoothcc1=15
gain_cc11=-12
pan_cc10=50
tune_cc2=200
";
        let inst = parse_synth(sfz);
        assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
        assert!(ir::validate(&inst).is_empty());
        let g = &inst.groups[0];

        // Cutoff CC1 uses custom curve 7 shaped over ControllerFrom { cc: 1, start: 64 }.
        let cut = g.mods.iter().find(|m| m.name == "cutoff_oncc1").unwrap();
        assert_eq!(cut.route.target, ir::ParamAddr::FilterCutoff { insert: 0 });
        assert!((cut.route.depth - 2400.0 / 1200.0 / laws::CUTOFF_OCTAVES).abs() < 1e-6);
        assert!((cut.route.smooth_ms - 15.0).abs() < 1e-6);
        let ir::Source::Shaped(sh_idx) = cut.route.source else {
            panic!("expected shaped curve source, got {:?}", cut.route.source);
        };
        let shaper = &g.shapers[usize::from(sh_idx)];
        assert_eq!(
            shaper.source,
            ir::Source::ControllerFrom { cc: 1, start: 64 }
        );
        assert_eq!(shaper.table.len(), 128);
        assert!((shaper.table[0] - 0.0).abs() < 1e-6);
        assert!((shaper.table[32] - 0.125).abs() < 1e-5);
        assert!((shaper.table[64] - 0.25).abs() < 1e-6);
        assert!((shaper.table[127] - 1.0).abs() < 1e-6);

        // gain_cc11=-12 gives 0 dB at CC=0 and -12 dB at CC=127.
        let gain_mod = g.mods.iter().find(|m| m.name == "gain_oncc11").unwrap();
        let ir::RouteLaw::Gain(ir::Curve::Decibels(span)) = gain_mod.route.law else {
            panic!("expected Decibels law, got {:?}", gain_mod.route.law);
        };
        assert!((span - 12.0).abs() < 1e-5);
        let ir::Source::Shaped(g_sh) = gain_mod.route.source else {
            panic!("expected inverted shaper for negative gain_cc");
        };
        assert!((g.shapers[usize::from(g_sh)].apply(0.0) - 1.0).abs() < 1e-6);
        assert!((g.shapers[usize::from(g_sh)].apply(1.0) - 0.0).abs() < 1e-6);

        // pan_cc10=50 -> Pan depth 0.5; tune_cc2=200 -> Pitch span 2.0 st.
        let pan = g.mods.iter().find(|m| m.name == "pan_oncc10").unwrap();
        assert_eq!(pan.route.target, ir::ParamAddr::Pan);
        assert!((pan.route.depth - 0.5).abs() < 1e-6);

        let tune = g.mods.iter().find(|m| m.name == "tune_oncc2").unwrap();
        assert_eq!(tune.route.target, ir::ParamAddr::Pitch);
        assert!((tune.route.span - 2.0).abs() < 1e-6);
    }

    #[test]
    fn v1_and_v2_lfos_and_egs_translate_cleanly() {
        let sfz = "\
<region>
sample=*sine
cutoff=1200
amplfo_freq=5 amplfo_depth=3 amplfo_delay=0.1 amplfo_fade=0.2
pitchlfo_freq=6 pitchlfo_depth=50 pitchlfo_depthcc1=100
fillfo_freq=2 fillfo_depth=600
lfo01_freq=4 lfo01_wave=7 lfo01_pitch=25 lfo01_cutoff_oncc1=1200
pitcheg_attack=0.05 pitcheg_decay=0.2 pitcheg_sustain=50 pitcheg_release=0.3 pitcheg_depth=1200
fileg_attack=0.01 fileg_decay=0.4 fileg_sustain=25 fileg_release=0.5 fileg_depth=2400 fileg_vel2depth=1200
";
        let inst = parse_synth(sfz);
        assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
        assert!(ir::validate(&inst).is_empty());
        let g = &inst.groups[0];

        // 3 v1 LFOs + 1 numbered lfo01
        assert_eq!(g.lfos.len(), 4);
        assert_eq!(g.lfos[0].wave, ir::Wave::Sine);
        assert!((g.lfos[0].fade_ms - 300.0).abs() < 1e-3);
        assert_eq!(g.lfos[3].wave, ir::Wave::Saw);

        // 2 EGs: pitcheg + fileg
        assert_eq!(g.envelopes.len(), 2);

        // Verify routes exist and carry expected targets/spans
        assert!(g.mods.iter().any(|m| m.name == "amplfo_depth"));
        assert!(g.mods.iter().any(|m| {
            m.name == "pitchlfo_depth"
                && m.route.target == ir::ParamAddr::Pitch
                && (m.route.span - 0.5).abs() < 1e-6
        }));
        assert!(g.mods.iter().any(|m| {
            m.name == "pitchlfo_depth_oncc1"
                && matches!(m.route.source, ir::Source::Blend(_))
                && (m.route.span - 1.0).abs() < 1e-6
        }));
        assert!(g.mods.iter().any(|m| m.name == "fillfo_depth"));
        assert!(
            g.mods
                .iter()
                .any(|m| { m.name == "lfo01_pitch" && (m.route.span - 0.25).abs() < 1e-6 })
        );
        assert!(g.mods.iter().any(|m| {
            m.name == "lfo01_cutoff_oncc1"
                && matches!(m.route.source, ir::Source::Blend(_))
                && m.route.target == ir::ParamAddr::FilterCutoff { insert: 0 }
        }));
        assert!(g.mods.iter().any(|m| {
            m.name == "pitcheg_depth"
                && m.route.target == ir::ParamAddr::Pitch
                && (m.route.span - 12.0).abs() < 1e-6
        }));
        assert!(g.mods.iter().any(|m| {
            m.name == "fileg_depth"
                && m.route.target == ir::ParamAddr::FilterCutoff { insert: 0 }
                && (m.route.depth - 2.0 / laws::CUTOFF_OCTAVES).abs() < 1e-6
        }));
        assert!(g.mods.iter().any(|m| {
            m.name == "fileg_vel2depth"
                && matches!(m.route.source, ir::Source::Blend(_))
                && m.route.target == ir::ParamAddr::FilterCutoff { insert: 0 }
        }));
    }

    #[test]
    fn eq_bend_sustain_keytrack_fil_veltrack_and_loop_crossfade() {
        let sfz = "\
<region>
sample=*sine
sustain_sw=off
bend_up=1200 bend_down=-200
amp_keytrack=-0.5 amp_keycenter=60
cutoff=1000 fil_veltrack=2400
eq1_freq=100 eq1_bw=1.0 eq1_gain=6
eq2_freq=1000 eq2_bw=0.5 eq2_gain=-3 eq2_gain_oncc74=6
eq3_freq=8000 eq3_bw=2.0 eq3_gain=2
";
        let inst = parse_synth(sfz);
        assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
        assert!(ir::validate(&inst).is_empty());
        assert_eq!(inst.sustain_mode(), ir::SustainMode::CcOnly);

        let g = &inst.groups[0];
        // Insert 0 = Filter, Insert 1 = 3-band EQ
        assert_eq!(g.inserts.len(), 2);
        assert!(matches!(
            g.inserts[0].as_ref().map(|e| &e.kind),
            Some(ir::EffectKind::Filter(_))
        ));
        let Some(Some(ir::Effect {
            kind: ir::EffectKind::Eq(bells),
            ..
        })) = g.inserts.get(1)
        else {
            panic!("expected EQ in insert 1: {:?}", g.inserts);
        };
        assert!((bells[0].hz - 100.0).abs() < 1e-3);
        assert!((bells[0].q - std::f32::consts::SQRT_2).abs() < 1e-3);
        assert!((bells[0].gain_db - 6.0).abs() < 1e-5);
        assert!((bells[1].gain_db + 3.0).abs() < 1e-5);
        assert!((bells[2].gain_db - 2.0).abs() < 1e-5);

        // Asymmetric pitch bend (+12 / -2 st)
        let bend = g.mods.iter().find(|m| m.name == "pitch_bend").unwrap();
        assert!((bend.route.span - 12.0).abs() < 1e-5);
        let ir::Source::Shaped(b_sh) = bend.route.source else {
            panic!("asymmetric bend must use shaper");
        };
        assert!((g.shapers[usize::from(b_sh)].apply(0.0) * 12.0 + 2.0).abs() < 1e-4);
        assert!((g.shapers[usize::from(b_sh)].apply(0.5) * 12.0).abs() < 1e-5);
        assert!((g.shapers[usize::from(b_sh)].apply(1.0) * 12.0 - 12.0).abs() < 1e-4);

        // amp_keytrack: at key=60 total dB = 0; at key=72 total dB = -6.0
        let kt = g.mods.iter().find(|m| m.name == "amp_keytrack").unwrap();
        let ir::RouteLaw::Gain(ir::Curve::Decibels(span)) = kt.route.law else {
            panic!("expected Decibels law");
        };
        let ir::Source::Shaped(kt_sh) = kt.route.source else {
            panic!("expected shaped Key");
        };
        let db_at = |key: u8| {
            let x = g.shapers[usize::from(kt_sh)].apply(f32::from(key) / 127.0);
            g.volume_db + 20.0 * ir::Curve::Decibels(span).gain(1.0, x).log10()
        };
        assert!(db_at(60).abs() < 1e-3, "key 60 -> {}", db_at(60));
        assert!((db_at(72) + 6.0).abs() < 1e-3, "key 72 -> {}", db_at(72));
        assert!((db_at(48) - 6.0).abs() < 1e-3, "key 48 -> {}", db_at(48));

        // fil_veltrack = 2400 cents -> 2.0 / CUTOFF_OCTAVES
        let fvt = g.mods.iter().find(|m| m.name == "fil_veltrack").unwrap();
        assert_eq!(fvt.route.target, ir::ParamAddr::FilterCutoff { insert: 0 });
        assert!((fvt.route.depth - 2.0 / laws::CUTOFF_OCTAVES).abs() < 1e-6);

        // eq2_gain_oncc74 -> EqBandGain { insert: 1, band: 1 }
        let eq_mod = g.mods.iter().find(|m| m.name == "eq2_gain_oncc74").unwrap();
        assert_eq!(
            eq_mod.route.target,
            ir::ParamAddr::EqBandGain { insert: 1, band: 1 }
        );
        assert!((eq_mod.route.depth - 6.0).abs() < 1e-6);
    }

    #[test]
    fn loop_crossfade_converts_seconds_to_frames() {
        let dir = std::env::temp_dir().join(format!("kontra-sfz-xfade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // Minimal 48 kHz mono WAV with 48_000 frames.
        let frames = 48_000u32;
        let data_len = frames * 2;
        let mut wav = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        wav.extend(16u32.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(1u16.to_le_bytes());
        wav.extend(48_000u32.to_le_bytes());
        wav.extend(96_000u32.to_le_bytes());
        wav.extend(2u16.to_le_bytes());
        wav.extend(16u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(data_len.to_le_bytes());
        wav.resize(wav.len() + data_len as usize, 0);
        let riff = (wav.len() - 8) as u32;
        wav.splice(4..8, riff.to_le_bytes());
        std::fs::write(dir.join("tone.wav"), wav).unwrap();

        let inst = crate::parse(
            "<region> sample=tone.wav loop_mode=loop_continuous loop_start=4800 loop_end=23999 loop_crossfade=0.05\n",
            &dir,
        );
        let _ = std::fs::remove_dir_all(&dir);
        assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
        let lp = &inst.groups[0].zones[0].loops[0];
        assert_eq!(lp.start, 4_800);
        assert_eq!(lp.end, 24_000);
        assert_eq!(lp.crossfade, 2_400, "0.05 s at 48 kHz = 2400 frames");
    }

    #[test]
    fn control_set_cc_populates_instrument_initial_ccs_without_label_only_clobber() {
        let sfz = "\
<control>
label_cc7=Volume
set_cc1=127
set_hdcc74=0.5
<region> sample=*sine key=60 xfin_locc1=64 xfin_hicc1=127 on_locc1=100 on_hicc1=127
";
        let inst = parse_synth(sfz);
        assert!(inst.diagnostics.is_empty(), "{:?}", inst.diagnostics);
        assert_eq!(inst.initial_ccs, vec![(1, 127), (74, 64)]);
        assert_eq!(
            inst.groups[0].relays[0].on,
            ir::RelayOn::Cc {
                cc: 1,
                low: 100,
                high: 127,
                initial: Some(127),
                group: Some(0),
            }
        );
    }
}
