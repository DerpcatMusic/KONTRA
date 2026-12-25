//! Regions into the instrument model: one zone per region, groups by their
//! group-level settings, samples by file. What the IR cannot carry is a
//! diagnostic (06-FORMATS.md).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::mem::{Discriminant, discriminant};
use std::path::Path;

use kontra_format::Notes;
use kontra_format::builder::SamplePool;
use kontra_format::math::parse_midi_note;
use kontra_ir as ir;

use crate::laws;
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
    "trigger",
    "rt_decay",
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
    "direction",
    "cutoff",
    "resonance",
    "fil_type",
    "default_path",
    "ampeg_delay",
    "ampeg_attack",
    "ampeg_hold",
    "ampeg_decay",
    "ampeg_sustain",
    "ampeg_release",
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
    MAPPED.contains(&name) || CC_PREFIXES.iter().any(|p| cc_number(name, p).is_some())
}

/// The controller of `locc5` or `hicc5`.
fn cc_number(name: &str, prefix: &str) -> Option<u8> {
    name.strip_prefix(prefix)?
        .parse()
        .ok()
        .filter(|cc: &u8| *cc <= 127)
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

/// Reads the parsed document into an instrument. Sample paths resolve from
/// `base`, then `default_path`.
pub(crate) fn instrument(doc: &Document, base: &Path) -> ir::Instrument {
    let mut build = Build::default();
    for (feature, detail) in &doc.problems {
        build.notes.add(ir::Impact::Audible, feature, detail);
    }
    unmapped(&mut build.notes, &doc.control, "control");
    for spec in controls(doc) {
        build.cc_initials.insert(spec.cc, midi(spec.initial));
    }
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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum StartRuleKey {
    Keyswitch {
        lo: u8,
        hi: u8,
    },
    RoundRobin {
        scope: ir::RrScope,
        position: u8,
        length: u8,
        random: bool,
    },
    Controller {
        cc: u8,
        lo: u8,
        hi: u8,
    },
    Random {
        lo: u16,
        hi: u16,
    },
}

/// Hashable exact key for deduplicating SFZ groups in `O(1)` amortized time.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GroupKey {
    name: String,
    number: u32,
    off_by: Option<u32>,
    polyphony: Option<u16>,
    envelope: [u32; 6],
    veltrack: Option<u32>,
    keytrack: u64,
    trigger: Discriminant<ir::Trigger>,
    release_decay_db: u32,
    one_shot: bool,
    start: Vec<StartRuleKey>,
    on_cc: Vec<(u8, u8, u8)>,
    cc_trigger_key: Option<u8>,
    #[allow(
        clippy::type_complexity,
        reason = "a filter identity key: kind, cutoff, resonance, bands, gain bits"
    )]
    filter: Option<(Discriminant<ir::Pass>, u32, u8, [u32; 3], u32)>,
    oscillator: Option<Discriminant<ir::Wave>>,
}

impl GroupKey {
    fn of(
        number: u32,
        off_by: Option<u32>,
        settings: &ir::Group,
        on_cc: &[(u8, u8, u8)],
        cc_trigger_key: Option<u8>,
    ) -> Self {
        let env = settings.envelope;
        let veltrack = settings.mods.first().and_then(|m| match m.route {
            ir::ModRoute {
                target: ir::ParamAddr::Volume,
                depth,
                ..
            } => Some(bits_f32(depth)),
            _ => None,
        });
        let start = settings
            .start
            .iter()
            .filter_map(|(_, rule)| match *rule {
                ir::StartRule::Keyswitch { ref range } => Some(StartRuleKey::Keyswitch {
                    lo: *range.start(),
                    hi: *range.end(),
                }),
                ir::StartRule::RoundRobin {
                    scope,
                    position,
                    length,
                    random,
                    ..
                } => Some(StartRuleKey::RoundRobin {
                    scope,
                    position,
                    length,
                    random,
                }),
                ir::StartRule::Controller { cc, ref range } => Some(StartRuleKey::Controller {
                    cc,
                    lo: *range.start(),
                    hi: *range.end(),
                }),
                ir::StartRule::Random { lo, hi } => Some(StartRuleKey::Random { lo, hi }),
                _ => None,
            })
            .collect();
        let filter = settings
            .inserts
            .first()
            .and_then(|slot| slot.as_ref())
            .and_then(|eff| match eff.kind {
                ir::EffectKind::Filter(f) => Some((
                    discriminant(&f.pass),
                    bits_f32(f.hz),
                    f.stages,
                    f.damping.map(bits_f32),
                    bits_f32(f.gain),
                )),
                _ => None,
            });
        let oscillator = settings.generator.as_ref().and_then(|g| match g {
            ir::Generator::Oscillator { wave, .. } => Some(discriminant(wave)),
            _ => None,
        });
        Self {
            name: settings.name.clone(),
            number,
            off_by,
            polyphony: settings.polyphony,
            envelope: [
                env.delay,
                env.attack,
                env.hold,
                env.decay,
                env.sustain,
                env.release,
            ]
            .map(bits_f32),
            veltrack,
            keytrack: bits_f64(settings.keytrack),
            trigger: discriminant(&settings.trigger),
            release_decay_db: bits_f32(settings.release_decay_db),
            one_shot: settings.one_shot,
            start,
            on_cc: on_cc.to_vec(),
            cc_trigger_key,
            filter,
            oscillator,
        }
    }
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
    entries: Vec<Entry>,
    entry_index: HashMap<GroupKey, usize>,
    /// The voice rules of each group number that has one (its polyphony,
    /// key limit or off mode); with off_by targets, each becomes a voice group.
    limits: BTreeMap<u32, ir::VoiceGroup>,
    default_keyswitch: Option<u8>,
    cc_initials: BTreeMap<u8, u8>,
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
        let (sample_idx, total) = if builtin_wave.is_some() {
            (0, 0)
        } else {
            let sample_name = normalize(sample);
            let path = dir.join(&sample_name);
            let (idx, hdr) = self.samples.add(sample_name, &path, &mut self.notes);
            (idx, hdr.map_or(0, |h| h.frames))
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
        let loops = self.looped(ops, total, sample_idx);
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
            one_shot: false,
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
    /// conditions.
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
        ir::Group {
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
            inserts: self.filter(ops).into_iter().map(Some).collect(),
            ..ir::Group::DEFAULT
        }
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

    /// `loop_start`/`loop_end` as the zone's loops, SFZ's inclusive end made
    /// exclusive. When `loop_mode` enables looping without explicit points,
    /// embedded loops from the sample file header (`smpl` / `INST`) are used.
    fn looped(&mut self, ops: &Opcodes, total: u64, sample_idx: usize) -> Vec<ir::Loop> {
        let mode = raw(ops, &["loop_mode", "loopmode"]).unwrap_or("no_loop");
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
                        .map(|l| l.to_ir_loop(until_release))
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
        let cutoff = self.number(ops, &["cutoff"])?;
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

    /// The index of the group with these settings, made when new (`O(1)` lookup).
    fn entry(
        &mut self,
        number: u32,
        off_by: Option<u32>,
        settings: ir::Group,
        on_cc: Vec<(u8, u8, u8)>,
        cc_trigger_key: Option<u8>,
    ) -> usize {
        let key = GroupKey::of(number, off_by, &settings, &on_cc, cc_trigger_key);
        if let Some(&idx) = self.entry_index.get(&key) {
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
        self.entry_index.insert(key, idx);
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
        let on_cc_script = synthesize_on_cc_script(&self.entries, &self.cc_initials);
        let groups = self
            .entries
            .into_iter()
            .map(|e| ir::Group {
                off_by: e.off_by.and_then(index).into_iter().collect(),
                voice_group: index(e.number),
                zones: e.zones,
                ..e.settings
            })
            .collect();
        let mut out = ir::Instrument {
            samples: self.samples.into_samples(),
            groups,
            scripts: on_cc_script.into_iter().collect(),
            default_keyswitch: self.default_keyswitch,
            voice_groups: limits.into_values().collect(),
            diagnostics: self.notes.finish(),
            ..ir::Instrument::DEFAULT
        };
        let issues = ir::validate(&out);
        out.diagnostics.extend(issues);
        out
    }
}

/// One CC trigger range and the root key used to trigger its matching groups.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CcTrigger {
    lo: u8,
    hi: u8,
    key: u8,
}

/// Synthesizes a compact KSP script that edge-triggers `on_loccN`/`on_hiccN`
/// groups when their MIDI CC enters `[lo, hi]` and disallows those groups on
/// normal MIDI notes.
fn synthesize_on_cc_script(
    entries: &[Entry],
    cc_initials: &BTreeMap<u8, u8>,
) -> Option<ir::Script> {
    let mut cc_groups = Vec::new();
    let mut by_cc: BTreeMap<u8, BTreeMap<CcTrigger, Vec<usize>>> = BTreeMap::new();
    for (gi, entry) in entries.iter().enumerate() {
        if entry.on_cc.is_empty() {
            continue;
        }
        cc_groups.push(gi);
        let key = entry.cc_trigger_key.unwrap_or(60);
        for &(cc, lo, hi) in &entry.on_cc {
            by_cc
                .entry(cc)
                .or_default()
                .entry(CcTrigger { lo, hi, key })
                .or_default()
                .push(gi);
        }
    }
    if cc_groups.is_empty() {
        return None;
    }

    let mut src = String::from("on init\n  declare %sfz_prev_cc[128]\n");
    for &cc in by_cc.keys() {
        let initial = cc_initials.get(&cc).copied().unwrap_or(0);
        let _ = writeln!(src, "  %sfz_prev_cc[{cc}] := {initial}");
    }
    src.push_str("end on\n\non note\n");
    for &gi in &cc_groups {
        let _ = writeln!(src, "  disallow_group({gi})");
    }
    src.push_str("end on\n\non controller\n");
    for (cc, ranges) in &by_cc {
        let _ = writeln!(src, "  if ($CC_NUM = {cc})");
        for (&CcTrigger { lo, hi, key }, groups) in ranges {
            let cond = match (lo, hi) {
                (0, 127) => format!("%CC[{cc}] # %sfz_prev_cc[{cc}]"),
                (0, h) => format!("%sfz_prev_cc[{cc}] > {h} and %CC[{cc}] <= {h}"),
                (l, 127) => format!("%sfz_prev_cc[{cc}] < {l} and %CC[{cc}] >= {l}"),
                (l, h) => format!(
                    "(%sfz_prev_cc[{cc}] < {l} or %sfz_prev_cc[{cc}] > {h}) and %CC[{cc}] >= {l} and %CC[{cc}] <= {h}"
                ),
            };
            let _ = writeln!(src, "    if ({cond})");
            src.push_str("      disallow_group($ALL_GROUPS)\n");
            for &gi in groups {
                let _ = writeln!(src, "      allow_group({gi})");
            }
            let _ = writeln!(src, "      play_note({key}, 127, 0, 0)");
            src.push_str("    end if\n");
        }
        let _ = writeln!(src, "    %sfz_prev_cc[{cc}] := %CC[{cc}]");
        src.push_str("  end if\n");
    }
    src.push_str("end on\n");

    Some(ir::Script {
        name: "sfz_on_cc".into(),
        slot: 0,
        dialect: ir::Dialect::Ksp,
        source: src,
        saved: Vec::new(),
        data: Vec::new(),
        links: Vec::new(),
        container: None,
        player: false,
        midi_channel: None,
    })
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
}
