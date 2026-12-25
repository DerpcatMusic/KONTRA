//! DecentSampler `<modulators>` (`<lfo>`, `<envelope>`) and `<midi>` (`<cc>`)
//! bindings translated into [`kontra_ir::Mod`].

use std::collections::HashMap;

use kontra_format::Notes;
use kontra_format::math::gain_to_db;
use kontra_ir as ir;
use roxmltree::Node;

use crate::effects::{FILTER_OCTAVES, attr_f32, attr_parse, gain_in_db};

/// Mapping context from DecentSampler XML positions/tags to emitted IR groups.
pub(crate) struct TargetMap<'a> {
    /// Emitted IR group indices for each XML `<group>` index.
    pub group_indices: &'a [Vec<usize>],
    /// Destination slots, indexed by IR group, for each promoted instrument insert.
    pub promoted_filters: HashMap<u8, Vec<u8>>,
    /// Tag name -> `voice_group` index for `level="tag"` bindings.
    pub tag_ids: &'a HashMap<String, usize>,
}

/// Shared mutable state threaded through modulator and MIDI CC translation.
pub(crate) struct ModCx<'a, 't> {
    pub groups: &'a mut [ir::Group],
    pub global_inserts: &'a mut [Option<ir::Effect>],
    pub targets: &'a mut TargetMap<'t>,
    pub notes: &'a mut Notes,
}

const LFO_WAVES: &[(&str, ir::Wave)] = &[
    ("sine", ir::Wave::Sine),
    ("triangle", ir::Wave::Triangle),
    ("square", ir::Wave::Square { width: 0.5 }),
    ("saw", ir::Wave::Saw),
    ("sawtooth", ir::Wave::Saw),
    ("ramp", ir::Wave::Ramp),
    ("random", ir::Wave::Random),
    ("sample_and_hold", ir::Wave::Random),
];

const LFO_SCOPES: &[(&str, ir::Clock)] = &[
    ("voice", ir::Clock::Voice),
    ("global", ir::Clock::Free),
    ("instrument", ir::Clock::Free),
];

/// Effect parameters a route can move on a voice's own filter, EQ, shaper or reducer.
const VOICE_PARAMS: [&str; 5] = [
    "FX_FILTER_FREQUENCY",
    "FX_FILTER_Q",
    "FX_FILTER_GAIN",
    "FX_BIT_DEPTH",
    "FX_DRIVE",
];

#[allow(clippy::large_enum_variant)]
enum BindingSource {
    Direct(ir::Source),
    Lfo(ir::Lfo),
    Envelope(ir::Breakpoints),
}

impl ModCx<'_, '_> {
    /// Translates a `<modulators>` section (`<lfo>` and `<envelope>` elements).
    pub(crate) fn translate_modulators(&mut self, node: Node<'_, '_>) {
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "lfo" => self.apply_lfo(child),
                "envelope" => self.apply_envelope(child),
                other => self
                    .notes
                    .add(ir::Impact::Audible, &format!("modulator <{other}>"), ""),
            }
        }
    }

    /// Translates a `<midi>` section (`<cc>` bindings).
    pub(crate) fn translate_midi(&mut self, node: Node<'_, '_>) {
        for child in node.children().filter(Node::is_element) {
            if !child.has_tag_name("cc") {
                self.notes.add(
                    ir::Impact::Audible,
                    &format!("midi element <{}>", child.tag_name().name()),
                    "",
                );
                continue;
            }
            let Some(cc) = attr_parse::<u8>(child, "number").filter(|&n| n <= 127) else {
                self.notes.add(
                    ir::Impact::Audible,
                    "invalid midi cc number",
                    child.attribute("number").unwrap_or(""),
                );
                continue;
            };
            self.apply_child_bindings(
                child,
                &BindingSource::Direct(ir::Source::Controller(cc)),
                1.0,
                5.0,
                &format!("cc{cc}"),
                false,
            );
        }
    }

    fn apply_lfo(&mut self, node: Node<'_, '_>) {
        let freq = attr_f32(node, "frequency").unwrap_or(1.0).max(0.001);
        let mod_amount = attr_f32(node, "modAmount").unwrap_or(1.0);
        let phase = attr_f32(node, "phase").unwrap_or(0.0);
        let fade_ms = attr_f32(node, "fadeIn").unwrap_or(0.0).max(0.0) * 1000.0;
        let wave = lookup_attr(
            node,
            "waveform",
            "sine",
            LFO_WAVES,
            "lfo waveform",
            self.notes,
        )
        .unwrap_or(ir::Wave::Sine);
        let clock = lookup_attr(node, "scope", "voice", LFO_SCOPES, "lfo scope", self.notes)
            .unwrap_or(ir::Clock::Voice);
        let lfo = ir::Lfo {
            wave,
            rate: ir::Rate::Hz(freq),
            phase,
            fade_ms,
            clock,
        };
        self.apply_child_bindings(node, &BindingSource::Lfo(lfo), mod_amount, 0.0, "lfo", true);
    }

    fn apply_envelope(&mut self, node: Node<'_, '_>) {
        let attack = attr_f32(node, "attack").unwrap_or(0.01).max(0.0);
        let decay = attr_f32(node, "decay").unwrap_or(0.1).max(0.0);
        let sustain = attr_f32(node, "sustain").unwrap_or(1.0).clamp(0.0, 1.0);
        let release = attr_f32(node, "release").unwrap_or(0.1).max(0.0);
        let mod_amount = attr_f32(node, "modAmount").unwrap_or(1.0);
        let breakpoints = ir::Breakpoints {
            start: 0.0,
            points: vec![
                ir::Breakpoint {
                    ms: attack * 1000.0,
                    level: 1.0,
                    curve: 0.0,
                },
                ir::Breakpoint {
                    ms: 0.0,
                    level: 1.0,
                    curve: 0.0,
                },
                ir::Breakpoint {
                    ms: decay * 1000.0,
                    level: sustain,
                    curve: 0.0,
                },
                ir::Breakpoint {
                    ms: release * 1000.0,
                    level: 0.0,
                    curve: 0.0,
                },
            ],
            sustain: Some(2),
            loop_from: None,
            stages: true,
        };
        self.apply_child_bindings(
            node,
            &BindingSource::Envelope(breakpoints),
            mod_amount,
            0.0,
            "envelope",
            false,
        );
    }

    fn apply_child_bindings(
        &mut self,
        parent: Node<'_, '_>,
        source: &BindingSource,
        mod_amount: f32,
        tau_ms: f32,
        label: &str,
        warn_unknown: bool,
    ) {
        for binding in parent.children().filter(Node::is_element) {
            if !binding.has_tag_name("binding") {
                if warn_unknown {
                    self.notes.add(
                        ir::Impact::Audible,
                        &format!("LFO element <{}>", binding.tag_name().name()),
                        "",
                    );
                }
                continue;
            }
            self.apply_binding(binding, source, mod_amount, tau_ms, label);
        }
    }

    fn apply_binding(
        &mut self,
        binding: Node<'_, '_>,
        binding_source: &BindingSource,
        mod_amount: f32,
        tau_ms: f32,
        label: &str,
    ) {
        let param = binding.attribute("parameter").unwrap_or("").trim();
        if let Some(translation) = binding.attribute("translation")
            && !translation.trim().eq_ignore_ascii_case("linear")
        {
            self.notes
                .add(ir::Impact::Audible, "binding translation", translation);
        }

        let level = binding
            .attribute("level")
            .unwrap_or("instrument")
            .trim()
            .to_ascii_lowercase();
        let target_indices = self.resolve_target_groups(&level, binding);
        if target_indices.is_empty() {
            return;
        }

        let out_min = attr_f32(binding, "translationOutputMin");
        let out_max = attr_f32(binding, "translationOutputMax");
        // At instrument level `position` names the effect; at group level, the group.
        let effect_index = binding
            .attribute("effectIndex")
            .or_else(|| {
                matches!(level.as_str(), "instrument" | "")
                    .then(|| binding.attribute("position"))
                    .flatten()
            })
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);

        let normalized_param = param.to_ascii_uppercase();
        // A modulated instrument-level filter or EQ is promoted to per-voice
        // group inserts, where cutoff and effect routes move it on every voice.
        let slots = if VOICE_PARAMS.contains(&normalized_param.as_str()) {
            let Some(slot) = self.ensure_voice_effect(&target_indices, effect_index, &level) else {
                self.notes.add(
                    ir::Impact::Audible,
                    "effect binding without a per-voice filter, EQ, shaper or reducer",
                    format!("{label}:{param} -> slot {effect_index}"),
                );
                return;
            };
            slot
        } else {
            vec![effect_index; target_indices.len()]
        };

        let mut unsupported = false;
        for (&g_idx, resolved_insert) in target_indices.iter().zip(slots) {
            let Some(group) = self.groups.get_mut(g_idx) else {
                continue;
            };
            let source = match binding_source {
                BindingSource::Direct(src) => *src,
                BindingSource::Lfo(lfo) => {
                    let idx = u8::try_from(group.lfos.len()).unwrap_or(u8::MAX);
                    group.lfos.push(*lfo);
                    ir::Source::Lfo(idx)
                }
                BindingSource::Envelope(bp) => {
                    let idx = u8::try_from(group.envelopes.len()).unwrap_or(u8::MAX);
                    group.envelopes.push(bp.clone());
                    ir::Source::Envelope(idx)
                }
            };

            let target = group
                .inserts
                .get(usize::from(resolved_insert))
                .and_then(Option::as_ref);
            let is_filter = target.is_some_and(|e| matches!(e.kind, ir::EffectKind::Filter(_)));
            let fx_route = target.and_then(|e| {
                let decibels = effect_node(binding, &level, effect_index).is_some_and(gain_in_db);
                effect_route(&normalized_param, e, decibels)
            });

            let kind = match normalized_param.as_str() {
                "AMP_VOLUME" | "GROUP_VOLUME" => {
                    let span = match (out_min, out_max) {
                        (Some(lo), Some(hi)) => (hi - lo) * mod_amount,
                        _ => mod_amount,
                    };
                    let curve = match source {
                        ir::Source::Controller(_) => ir::Curve::Depth { power: 1 },
                        _ => ir::Curve::Signed,
                    };
                    ir::ModRoute::new(source, ir::ParamAddr::Volume, span.clamp(-1.0, 1.0))
                        .law(ir::RouteLaw::Gain(curve))
                        .smooth(tau_ms)
                }
                "FX_FILTER_FREQUENCY"
                    if is_filter
                        && binding.attribute("modBehavior") == Some("add")
                        && let (Some(lo), Some(hi)) = (out_min, out_max) =>
                {
                    ir::ModRoute::new(
                        source,
                        ir::ParamAddr::FilterCutoff {
                            insert: resolved_insert,
                        },
                        1.0,
                    )
                    .law(ir::RouteLaw::Range([lo * mod_amount, hi * mod_amount]))
                }
                "FX_FILTER_FREQUENCY" if is_filter => {
                    let octaves = target
                        .and_then(|e| match e.kind {
                            ir::EffectKind::Filter(f) if f.octaves > 0.0 => Some(f.octaves),
                            _ => None,
                        })
                        .unwrap_or(FILTER_OCTAVES);
                    let depth = match (out_min, out_max) {
                        (Some(lo), Some(hi)) if lo > 0.0 && hi > 0.0 => {
                            ((hi / lo).log2() / octaves) * mod_amount
                        }
                        _ => mod_amount,
                    };
                    ir::ModRoute::new(
                        source,
                        ir::ParamAddr::FilterCutoff {
                            insert: resolved_insert,
                        },
                        depth.clamp(-1.0, 1.0),
                    )
                }
                "PITCH" | "GROUP_TUNING" | "GLOBAL_TUNING" => {
                    let semitones = match (out_min, out_max) {
                        (Some(lo), Some(hi)) => {
                            if matches!(source, ir::Source::Controller(_)) {
                                group.tune += f64::from(lo * mod_amount);
                            }
                            (hi - lo) * mod_amount
                        }
                        _ => mod_amount,
                    };
                    ir::ModRoute::new(source, ir::ParamAddr::Pitch, 1.0)
                        .span(semitones)
                        .smooth(tau_ms)
                }
                "PAN" | "GROUP_PAN" => {
                    let amount = match (out_min, out_max) {
                        (Some(lo), Some(hi)) => ((hi - lo) / 100.0) * mod_amount,
                        _ => mod_amount,
                    };
                    ir::ModRoute::new(source, ir::ParamAddr::Pan, amount.clamp(-1.0, 1.0))
                }
                _ => {
                    let Some(law) = &fx_route else {
                        unsupported = true;
                        break;
                    };
                    let param = law.param;
                    let (lo, hi) = (
                        law.at(out_min.unwrap_or(0.0)),
                        law.at(out_max.unwrap_or(1.0)),
                    );
                    // A controller sets the value outright, from `lo` up.
                    if matches!(source, ir::Source::Controller(_))
                        && let Some(Some(fx)) = group.inserts.get_mut(usize::from(resolved_insert))
                    {
                        param.set(fx, lo);
                    }
                    ir::ModRoute::new(
                        source,
                        ir::ParamAddr::EffectParam {
                            insert: resolved_insert,
                            param,
                        },
                        (hi - lo) * mod_amount,
                    )
                }
            };

            group.mods.push(ir::Mod {
                name: format!("{label}:{param}"),
                slot: 0,
                target: 0,
                bypass: false,
                route: kind,
            });
        }

        if unsupported {
            self.notes
                .add(ir::Impact::Audible, &format!("binding {param}"), label);
        }
    }

    fn resolve_target_groups(&mut self, level: &str, binding: Node<'_, '_>) -> Vec<usize> {
        match level {
            "instrument" | "" => (0..self.groups.len()).collect(),
            "group" => self
                .targets
                .group_indices
                .get(group_position(binding))
                .cloned()
                .unwrap_or_default(),
            "tag" => {
                let tag = binding.attribute("tags").unwrap_or("").trim();
                let Some(&vg_idx) = self.targets.tag_ids.get(tag) else {
                    return Vec::new();
                };
                self.groups
                    .iter()
                    .enumerate()
                    .filter_map(|(i, g)| (g.voice_group == Some(vg_idx)).then_some(i))
                    .collect()
            }
            other => {
                self.notes.add(ir::Impact::Audible, "binding level", other);
                Vec::new()
            }
        }
    }

    /// Ensures target groups have an insert at `effect_index` for a cutoff or
    /// effect route, promoting linear instrument-level filters/EQs per voice.
    fn ensure_voice_effect(
        &mut self,
        target_indices: &[usize],
        effect_index: u8,
        level: &str,
    ) -> Option<Vec<u8>> {
        let idx = usize::from(effect_index);
        if !matches!(level, "instrument" | "") {
            return target_indices
                .iter()
                .all(|&g_idx| {
                    self.groups
                        .get(g_idx)
                        .and_then(|g| g.inserts.get(idx))
                        .and_then(Option::as_ref)
                        .is_some()
                })
                .then(|| vec![effect_index; target_indices.len()]);
        }

        let resolve_slots = |slots: &[u8]| {
            target_indices
                .iter()
                .map(|&g_idx| slots.get(g_idx).copied())
                .collect::<Option<Vec<_>>>()
        };
        if let Some(slots) = self.targets.promoted_filters.get(&effect_index) {
            return resolve_slots(slots);
        }

        let reordered = self
            .global_inserts
            .get(..idx)
            .into_iter()
            .flatten()
            .flatten()
            .any(|fx| !fx.bypass);

        let global_fx = self.global_inserts.get_mut(idx)?.as_mut()?;
        if !matches!(
            global_fx.kind,
            ir::EffectKind::Filter(_) | ir::EffectKind::Eq(_)
        ) {
            return None;
        }

        // Validate all destinations before mutating either rack.
        let slots: Vec<u8> = self
            .groups
            .iter()
            .map(|group| u8::try_from(group.inserts.len()))
            .collect::<Result<_, _>>()
            .ok()?;
        let resolved = resolve_slots(&slots)?;
        let promoted = global_fx.clone();
        global_fx.bypass = true;
        for group in self.groups.iter_mut() {
            group.inserts.push(Some(promoted.clone()));
        }
        if reordered {
            self.notes.add(
                ir::Impact::Audible,
                "promoted global filter reordered before preceding global effects",
                format!("slot {effect_index}"),
            );
        }
        self.targets.promoted_filters.insert(effect_index, slots);
        Some(resolved)
    }
}

fn lookup_attr<T: Copy>(
    node: Node<'_, '_>,
    attr: &str,
    default_key: &str,
    table: &[(&str, T)],
    diag: &str,
    notes: &mut Notes,
) -> Option<T> {
    let key = node
        .attribute(attr)
        .unwrap_or(default_key)
        .trim()
        .to_ascii_lowercase();
    let found = table.iter().find_map(|&(k, v)| (k == key).then_some(v));
    if found.is_none() {
        notes.add(ir::Impact::Audible, diag, &key);
    }
    found
}

/// The control `param` moves on `effect` and its law from DecentSampler's value.
fn effect_route(param: &str, effect: &ir::Effect, decibels: bool) -> Option<EffectLaw> {
    use ir::EffectKind as K;
    let law = |param, scale| EffectLaw {
        param,
        scale,
        to_db: false,
    };
    Some(match (param, &effect.kind) {
        ("FX_FILTER_FREQUENCY", K::Eq(_)) => law(ir::EffectParam::BellHz(0), 1.0),
        ("FX_FILTER_Q", K::Eq(b)) if b[0].shape == ir::Shape::Peak => {
            law(ir::EffectParam::BellQ(0), 1.0)
        }
        ("FX_FILTER_GAIN", K::Eq(_)) => EffectLaw {
            to_db: !decibels,
            ..law(ir::EffectParam::BellGain(0), 1.0)
        },
        ("FX_BIT_DEPTH", K::Crush(_)) => law(ir::EffectParam::CrushBits, 1.0),
        ("FX_DRIVE", K::Shaper(s)) => match s.curve {
            ir::DriveCurve::Tanh(_) => law(ir::EffectParam::ShaperAmount, 1.0),
            ir::DriveCurve::Fold(_) => {
                law(ir::EffectParam::ShaperAmount, 1.0 / effect.output.max(1e-6))
            }
            _ => return None,
        },
        _ => return None,
    })
}

struct EffectLaw {
    param: ir::EffectParam,
    scale: f32,
    to_db: bool,
}

impl EffectLaw {
    fn at(&self, v: f32) -> f32 {
        if self.to_db {
            gain_to_db(v.clamp(0.0001, 10.0))
        } else {
            v * self.scale
        }
    }
}

/// A group binding's group: `position`, or its alias `groupIndex`.
fn group_position(binding: Node<'_, '_>) -> usize {
    attr_parse(binding, "position")
        .or_else(|| attr_parse(binding, "groupIndex"))
        .unwrap_or(0)
}

fn child_nth<'a, 'i>(
    parent: Node<'a, 'i>,
    container: &str,
    item: &str,
    index: usize,
) -> Option<Node<'a, 'i>> {
    parent
        .children()
        .filter(|n| n.has_tag_name(container))
        .flat_map(|g| g.children())
        .filter(|n| n.has_tag_name(item))
        .nth(index)
}

/// The `<effect>` element a binding at `level` addresses, for attributes the
/// IR does not keep (a gain's unit).
fn effect_node<'a, 'i>(binding: Node<'a, 'i>, level: &str, index: u8) -> Option<Node<'a, 'i>> {
    let root = binding.document().root_element();
    let owner = match level {
        "instrument" | "" => root,
        "group" => child_nth(root, "groups", "group", group_position(binding))?,
        _ => return None,
    };
    child_nth(owner, "effects", "effect", usize::from(index))
}
