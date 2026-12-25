//! DecentSampler `<modulators>` (`<lfo>`, `<envelope>`) and `<midi>` (`<cc>`)
//! bindings translated into [`kontra_ir::Mod`] and bus-level [`kontra_ir::ModRoute`].

use std::collections::HashMap;

use kontra_format::Notes;
use kontra_format::math::gain_to_db;
use kontra_ir as ir;
use roxmltree::Node;

use crate::effects::{
    FILTER_OCTAVES, PHASER_EXPONENT, attr_bool, attr_f32, attr_parse, gain_in_db,
};

/// Mapping context from DecentSampler XML positions/tags to emitted IR groups.
pub(crate) struct TargetMap<'a> {
    /// Emitted IR group indices for each XML `<group>` index.
    pub group_indices: &'a [Vec<usize>],
    /// Destination slots, indexed by IR group, for each promoted instrument insert.
    pub promoted_filters: HashMap<u8, Vec<u8>>,
    /// Tag name -> `voice_group` index for fallback `level="tag"` bindings.
    pub tag_ids: &'a HashMap<String, usize>,
    /// Tag name -> all emitted IR group indices carrying that tag (multi-tag groups).
    pub tag_groups: &'a HashMap<String, Vec<usize>>,
}

/// Shared mutable state threaded through modulator and MIDI CC translation.
pub(crate) struct ModCx<'a, 't> {
    pub groups: &'a mut [ir::Group],
    pub global_inserts: &'a mut Vec<Option<ir::Effect>>,
    /// Lazily populated master bus when an instrument-level binding targets a global effect
    /// that cannot be promoted per-voice (reverb, delay, phaser, compressor, etc.).
    pub master_bus: &'a mut Option<ir::Bus>,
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

/// Effect parameters a route can move on a voice's own filter, EQ, shaper, reducer,
/// or on a global bus effect.
const EFFECT_PARAMS: &[&str] = &[
    "FX_FILTER_FREQUENCY",
    "FX_CUTOFF",
    "FX_FILTER_RESONANCE",
    "FX_RESONANCE",
    "FX_FILTER_Q",
    "FX_FILTER_GAIN",
    "FX_BIT_DEPTH",
    "FX_SAMPLE_RATE_REDUCTION",
    "FX_DRIVE",
    "FX_GAIN",
    "FX_REVERB_WET_LEVEL",
    "FX_DELAY_WET_LEVEL",
    "FX_MIX",
    "FX_WET_LEVEL",
    "FX_DRY_LEVEL",
    "FX_REVERB_ROOM_SIZE",
    "FX_REVERB_DAMPING",
    "FX_REVERB_PREDELAY",
    "FX_DELAY_TIME",
    "FX_DELAY_CUTOFF",
    "FX_FEEDBACK_CUTOFF",
    "FX_MOD_RATE",
    "FX_MOD_DEPTH",
    "FX_PHASER_FEEDBACK",
    "FX_COMPRESSOR_THRESHOLD",
    "FX_COMPRESSOR_RATIO",
    "FX_COMPRESSOR_ATTACK",
    "FX_COMPRESSOR_RELEASE",
    "FX_COMPRESSOR_OUTPUT_GAIN",
    "FX_COMPRESSOR_MAKEUP",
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
        let mut table_curve: Option<Vec<f32>> = None;
        let mut out_min = attr_f32(binding, "translationOutputMin");
        let mut out_max = attr_f32(binding, "translationOutputMax");

        if let Some(translation) = binding.attribute("translation") {
            let mode = translation.trim().to_ascii_lowercase();
            match mode.as_str() {
                "linear" => {}
                "table" => {
                    if let Some((norm_tbl, t_min, t_max)) =
                        binding.attribute("translationTable").and_then(parse_table)
                    {
                        table_curve = Some(norm_tbl);
                        out_min = out_min.or(Some(t_min));
                        out_max = out_max.or(Some(t_max));
                    } else {
                        self.notes
                            .add(ir::Impact::Audible, "binding translation", translation);
                    }
                }
                _ => {
                    self.notes
                        .add(ir::Impact::Audible, "binding translation", translation);
                }
            }
        }
        if attr_bool(binding, "translationReversed") == Some(true) {
            match (out_min, out_max) {
                (Some(lo), Some(hi)) => {
                    out_min = Some(hi);
                    out_max = Some(lo);
                }
                _ => {
                    out_min = Some(1.0);
                    out_max = Some(0.0);
                }
            }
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
        let is_effect_param = EFFECT_PARAMS.contains(&normalized_param.as_str());

        // For instrument-level bindings targeting a non-Filter/non-EQ global effect
        // (reverb, delay, phaser, compressor, crush, shaper, convolution, gain), route
        // directly onto a lazily allocated master `ir::Bus` (`buses[0]`).
        if is_effect_param
            && matches!(level.as_str(), "instrument" | "")
            && self.is_bus_global_effect(effect_index, &normalized_param, binding)
        {
            self.apply_bus_effect_binding(
                binding,
                binding_source,
                effect_index,
                &normalized_param,
                out_min,
                out_max,
                mod_amount,
                tau_ms,
                table_curve.as_deref(),
                label,
                param,
            );
            return;
        }

        let slots = if is_effect_param {
            let Some(slot) = self.ensure_voice_effect(&target_indices, effect_index, &level) else {
                self.notes.add(
                    ir::Impact::Audible,
                    "binding target is not a voice filter, EQ, shaper or reducer",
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
            let raw_source = match binding_source {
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
            let source = if let Some(ref tbl) = table_curve {
                let idx = u8::try_from(group.shapers.len()).unwrap_or(u8::MAX);
                group.shapers.push(ir::Transfer {
                    source: raw_source,
                    table: tbl.clone(),
                    ..ir::Transfer::default()
                });
                ir::Source::Shaped(idx)
            } else {
                raw_source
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
                    let curve = match raw_source {
                        ir::Source::Controller(_) => ir::Curve::Depth { power: 1 },
                        _ => ir::Curve::Signed,
                    };
                    ir::ModRoute::new(source, ir::ParamAddr::Volume, span.clamp(-1.0, 1.0))
                        .law(ir::RouteLaw::Gain(curve))
                        .smooth(tau_ms)
                }
                "ENV_ATTACK" | "AMP_ATTACK" => env_time_route(
                    source,
                    ir::EnvStage::Attack,
                    out_min,
                    out_max,
                    mod_amount,
                    tau_ms,
                ),
                "ENV_DECAY" | "AMP_DECAY" => env_time_route(
                    source,
                    ir::EnvStage::Decay,
                    out_min,
                    out_max,
                    mod_amount,
                    tau_ms,
                ),
                "ENV_RELEASE" | "AMP_RELEASE" => env_time_route(
                    source,
                    ir::EnvStage::Release,
                    out_min,
                    out_max,
                    mod_amount,
                    tau_ms,
                ),
                "ENV_SUSTAIN" | "AMP_SUSTAIN" => {
                    let span = match (out_min, out_max) {
                        (Some(lo), Some(hi)) => (hi - lo) * mod_amount,
                        _ => mod_amount,
                    };
                    ir::ModRoute::new(
                        source,
                        ir::ParamAddr::EnvelopeStage {
                            envelope: None,
                            stage: ir::EnvStage::Sustain,
                        },
                        span.clamp(-1.0, 1.0),
                    )
                    .law(ir::RouteLaw::Gain(ir::Curve::Depth { power: 1 }))
                    .smooth(tau_ms)
                }
                "FX_FILTER_FREQUENCY" | "FX_CUTOFF"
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
                    .smooth(tau_ms)
                }
                "FX_FILTER_FREQUENCY" | "FX_CUTOFF" if is_filter => {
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
                    .smooth(tau_ms)
                }
                "FX_FILTER_RESONANCE" | "FX_RESONANCE" | "FX_FILTER_Q" if is_filter => {
                    let q_octaves = target
                        .and_then(|e| match e.kind {
                            ir::EffectKind::Filter(f) if f.q_octaves > 0.0 => Some(f.q_octaves),
                            _ => None,
                        })
                        .unwrap_or(4.0);
                    let depth = match (out_min, out_max) {
                        (Some(lo), Some(hi)) if lo > 0.0 && hi > 0.0 => {
                            ((hi / lo).log2() / q_octaves) * mod_amount
                        }
                        (Some(lo), Some(hi)) => ((hi - lo) / q_octaves) * mod_amount,
                        _ => mod_amount,
                    };
                    ir::ModRoute::new(
                        source,
                        ir::ParamAddr::FilterResonance {
                            insert: resolved_insert,
                        },
                        depth.clamp(-1.0, 1.0),
                    )
                    .smooth(tau_ms)
                }
                "PITCH" | "GROUP_TUNING" | "GLOBAL_TUNING" => {
                    let semitones = match (out_min, out_max) {
                        (Some(lo), Some(hi)) => {
                            if matches!(raw_source, ir::Source::Controller(_)) {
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
                        .smooth(tau_ms)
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
                    if matches!(raw_source, ir::Source::Controller(_))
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
                    .smooth(tau_ms)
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
                let raw = binding.attribute("tags").unwrap_or("");
                let mut out = Vec::new();
                for tag in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    if let Some(indices) = self.targets.tag_groups.get(tag) {
                        for &idx in indices {
                            if !out.contains(&idx) {
                                out.push(idx);
                            }
                        }
                    } else if let Some(&vg_idx) = self.targets.tag_ids.get(tag) {
                        for (i, g) in self.groups.iter().enumerate() {
                            if g.voice_group == Some(vg_idx) && !out.contains(&i) {
                                out.push(i);
                            }
                        }
                    }
                }
                out
            }
            other => {
                self.notes.add(ir::Impact::Audible, "binding level", other);
                Vec::new()
            }
        }
    }

    fn global_rack(&self) -> &[Option<ir::Effect>] {
        match self.master_bus.as_ref() {
            Some(bus) => &bus.inserts,
            None => self.global_inserts,
        }
    }

    fn global_rack_mut(&mut self) -> &mut [Option<ir::Effect>] {
        match self.master_bus.as_mut() {
            Some(bus) => &mut bus.inserts,
            None => self.global_inserts,
        }
    }

    /// Returns `true` if instrument-level slot `effect_index` holds a non-Filter/non-EQ
    /// effect that `effect_route` knows how to modulate on a master bus.
    fn is_bus_global_effect(
        &self,
        effect_index: u8,
        normalized_param: &str,
        binding: Node<'_, '_>,
    ) -> bool {
        let Some(Some(fx)) = self.global_rack().get(usize::from(effect_index)) else {
            return false;
        };
        if matches!(fx.kind, ir::EffectKind::Filter(_) | ir::EffectKind::Eq(_)) {
            return false;
        }
        let decibels = effect_node(binding, "instrument", effect_index).is_some_and(gain_in_db);
        effect_route(normalized_param, fx, decibels).is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_bus_effect_binding(
        &mut self,
        binding: Node<'_, '_>,
        binding_source: &BindingSource,
        effect_index: u8,
        normalized_param: &str,
        out_min: Option<f32>,
        out_max: Option<f32>,
        mod_amount: f32,
        tau_ms: f32,
        table_curve: Option<&[f32]>,
        label: &str,
        raw_param: &str,
    ) {
        if matches!(binding_source, BindingSource::Envelope(_)) {
            self.notes.add(
                ir::Impact::Audible,
                "envelope binding cannot modulate instrument bus effect",
                format!("{label}:{raw_param} -> slot {effect_index}"),
            );
            return;
        }
        let decibels = effect_node(binding, "instrument", effect_index).is_some_and(gain_in_db);
        let bus = self.ensure_master_bus();
        let Some(Some(fx)) = bus.inserts.get_mut(usize::from(effect_index)) else {
            return;
        };
        let Some(law) = effect_route(normalized_param, fx, decibels) else {
            self.notes
                .add(ir::Impact::Audible, &format!("binding {raw_param}"), label);
            return;
        };
        let (lo, hi) = (
            law.at(out_min.unwrap_or(0.0)),
            law.at(out_max.unwrap_or(1.0)),
        );
        let raw_source = match binding_source {
            BindingSource::Direct(src) => *src,
            BindingSource::Lfo(lfo) => {
                let mut free_lfo = *lfo;
                free_lfo.clock = ir::Clock::Free;
                let idx = u8::try_from(bus.lfos.len()).unwrap_or(u8::MAX);
                bus.lfos.push(free_lfo);
                ir::Source::Lfo(idx)
            }
            BindingSource::Envelope(_) => return,
        };
        if matches!(raw_source, ir::Source::Controller(_)) {
            law.param.set(fx, lo);
        }
        let source = if let Some(tbl) = table_curve {
            let idx = u8::try_from(bus.blends.len()).unwrap_or(u8::MAX);
            bus.blends.push(ir::Blend {
                base: 0.0,
                terms: vec![ir::Term {
                    input: ir::Transfer {
                        source: raw_source,
                        table: tbl.to_vec(),
                        ..ir::Transfer::default()
                    },
                    amount: 1.0,
                    factors: Vec::new(),
                }],
            });
            ir::Source::Blend(idx)
        } else {
            raw_source
        };
        bus.mods.push(
            ir::ModRoute::new(
                source,
                ir::ParamAddr::EffectParam {
                    insert: effect_index,
                    param: law.param,
                },
                (hi - lo) * mod_amount,
            )
            .smooth(tau_ms),
        );
    }

    fn ensure_master_bus(&mut self) -> &mut ir::Bus {
        let global_inserts = &mut self.global_inserts;
        self.master_bus.get_or_insert_with(|| ir::Bus {
            name: "Master FX".to_owned(),
            volume_db: 0.0,
            pan: 0.0,
            inserts: std::mem::take(global_inserts),
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        })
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
            .global_rack()
            .get(..idx)
            .into_iter()
            .flatten()
            .flatten()
            .any(|fx| !fx.bypass);

        let promoted = {
            let global_fx = self.global_rack_mut().get_mut(idx)?.as_mut()?;
            if !matches!(
                global_fx.kind,
                ir::EffectKind::Filter(_) | ir::EffectKind::Eq(_)
            ) {
                return None;
            }
            let clone = global_fx.clone();
            global_fx.bypass = true;
            clone
        };

        // Validate all destinations before mutating groups.
        let slots: Vec<u8> = self
            .groups
            .iter()
            .map(|group| u8::try_from(group.inserts.len()))
            .collect::<Result<_, _>>()
            .ok()?;
        let resolved = resolve_slots(&slots)?;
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

fn env_time_route(
    source: ir::Source,
    stage: ir::EnvStage,
    out_min: Option<f32>,
    out_max: Option<f32>,
    mod_amount: f32,
    tau_ms: f32,
) -> ir::ModRoute {
    let depth = match (out_min, out_max) {
        (Some(lo), Some(hi)) if hi > 0.0 => ((hi - lo) / hi.max(1e-4)) * mod_amount,
        (Some(lo), Some(hi)) => (hi - lo) * mod_amount,
        _ => mod_amount,
    };
    ir::ModRoute::new(
        source,
        ir::ParamAddr::EnvelopeStage {
            envelope: None,
            stage,
        },
        depth.clamp(-1.0, 1.0),
    )
    .law(ir::RouteLaw::Time(ir::TimeScale::Linear { power: 1 }))
    .smooth(tau_ms)
}

/// Parses DecentSampler `translationTable="x1,y1;x2,y2;..."` into a 128-entry
/// normalized `[0, 1]` transfer table plus `(min_y, max_y)`.
fn parse_table(raw: &str) -> Option<(Vec<f32>, f32, f32)> {
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for pair in raw.split(';') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let (xs, ys) = pair.split_once(',')?;
        let x: f32 = xs.trim().parse().ok()?;
        let y: f32 = ys.trim().parse().ok()?;
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        pts.push((x, y));
    }
    if pts.len() < 2 {
        return None;
    }
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let x_min = pts.first()?.0;
    let x_max = pts.last()?.0;
    let x_span = (x_max - x_min).max(1e-6);
    let mut y_min = f32::INFINITY;
    let mut y_max = f32::NEG_INFINITY;
    for &(_, y) in &pts {
        y_min = y_min.min(y);
        y_max = y_max.max(y);
    }
    let y_span = y_max - y_min;
    let table: Vec<f32> = (0..128)
        .map(|i| {
            let x = x_min + (i as f32 / 127.0) * x_span;
            let y = interp_points(&pts, x);
            if y_span.abs() <= 1e-6 {
                0.0
            } else {
                ((y - y_min) / y_span).clamp(0.0, 1.0)
            }
        })
        .collect();
    Some((table, y_min, y_max))
}

fn interp_points(pts: &[(f32, f32)], x: f32) -> f32 {
    let Some(&(first_x, first_y)) = pts.first() else {
        return 0.0;
    };
    if x <= first_x {
        return first_y;
    }
    for win in pts.windows(2) {
        if let [(x0, y0), (x1, y1)] = *win
            && x <= x1
        {
            let dx = x1 - x0;
            if dx <= 1e-9 {
                return y1;
            }
            let t = ((x - x0) / dx).clamp(0.0, 1.0);
            return y0 + (y1 - y0) * t;
        }
    }
    pts.last().map_or(first_y, |&(_, y)| y)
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
        offset: 0.0,
        kind: ValueKind::Linear,
    };
    Some(match (param, &effect.kind) {
        ("FX_FILTER_FREQUENCY" | "FX_CUTOFF", K::Eq(_)) => law(ir::EffectParam::BellHz(0), 1.0),
        ("FX_FILTER_Q", K::Eq(b)) if b[0].shape == ir::Shape::Peak => {
            law(ir::EffectParam::BellQ(0), 1.0)
        }
        ("FX_FILTER_GAIN", K::Eq(_)) => EffectLaw {
            kind: if decibels {
                ValueKind::Linear
            } else {
                ValueKind::LinearToDb
            },
            ..law(ir::EffectParam::BellGain(0), 1.0)
        },
        ("FX_BIT_DEPTH", K::Crush(_)) => law(ir::EffectParam::CrushBits, 1.0),
        ("FX_SAMPLE_RATE_REDUCTION", K::Crush(_)) => EffectLaw {
            kind: ValueKind::CrushRate,
            ..law(ir::EffectParam::CrushRate, 1.0)
        },
        ("FX_DRIVE" | "FX_GAIN", K::Shaper(s)) => match s.curve {
            ir::DriveCurve::Tanh(_) => law(ir::EffectParam::ShaperAmount, 1.0),
            ir::DriveCurve::Fold(_) => {
                law(ir::EffectParam::ShaperAmount, 1.0 / effect.output.max(1e-6))
            }
            _ => return None,
        },
        ("FX_GAIN", K::Gain(_)) => law(ir::EffectParam::Output, 1.0),
        (
            "FX_REVERB_WET_LEVEL" | "FX_DELAY_WET_LEVEL" | "FX_MIX" | "FX_WET_LEVEL",
            K::Reverb(_)
            | K::Delay(_)
            | K::Phaser(_)
            | K::Convolution { .. }
            | K::Shifter(_)
            | K::Crush(_)
            | K::Shaper(_)
            | K::OtherWet,
        ) => law(ir::EffectParam::Output, 1.0),
        (
            "FX_DRY_LEVEL",
            K::Reverb(_) | K::Delay(_) | K::Phaser(_) | K::Convolution { .. } | K::Shifter(_),
        ) => law(ir::EffectParam::Dry, 1.0),
        ("FX_REVERB_ROOM_SIZE", K::Reverb(_)) => EffectLaw {
            param: ir::EffectParam::ReverbSeconds,
            scale: 5.6,
            offset: 0.4,
            kind: ValueKind::Linear,
        },
        ("FX_REVERB_DAMPING", K::Reverb(_)) => law(ir::EffectParam::ReverbDamping, 1.0),
        ("FX_REVERB_PREDELAY", K::Reverb(_)) => law(ir::EffectParam::ReverbPredelay, 1.0),
        ("FX_DELAY_TIME", K::Delay(_)) => law(ir::EffectParam::DelayMs, 1000.0),
        ("FX_DELAY_CUTOFF" | "FX_FEEDBACK_CUTOFF", K::Delay(_)) => {
            law(ir::EffectParam::DelayDampingHz, 1.0)
        }
        ("FX_MOD_RATE", K::Phaser(_)) => law(ir::EffectParam::ModRate, 1.0),
        ("FX_MOD_DEPTH", K::Phaser(_)) => law(ir::EffectParam::PhaserExponent, PHASER_EXPONENT),
        ("FX_PHASER_FEEDBACK", K::Phaser(_)) => law(ir::EffectParam::PhaserFeedback, 1.0),
        ("FX_COMPRESSOR_THRESHOLD", K::Compressor(_)) => {
            law(ir::EffectParam::CompressorThreshold, 1.0)
        }
        ("FX_COMPRESSOR_RATIO", K::Compressor(_)) => law(ir::EffectParam::CompressorRatio, 1.0),
        ("FX_COMPRESSOR_ATTACK", K::Compressor(_)) => law(ir::EffectParam::CompressorAttack, 1.0),
        ("FX_COMPRESSOR_RELEASE", K::Compressor(_)) => law(ir::EffectParam::CompressorRelease, 1.0),
        ("FX_COMPRESSOR_OUTPUT_GAIN" | "FX_COMPRESSOR_MAKEUP", K::Compressor(_)) => {
            law(ir::EffectParam::CompressorMakeup, 1.0)
        }
        _ => return None,
    })
}

enum ValueKind {
    Linear,
    LinearToDb,
    CrushRate,
}

struct EffectLaw {
    param: ir::EffectParam,
    scale: f32,
    offset: f32,
    kind: ValueKind,
}

impl EffectLaw {
    fn at(&self, v: f32) -> f32 {
        match self.kind {
            ValueKind::Linear => self.offset + v * self.scale,
            ValueKind::LinearToDb => gain_to_db(v.clamp(0.0001, 10.0)),
            ValueKind::CrushRate => {
                let factor = v.clamp(1.0, 32.0);
                if factor > 1.0 {
                    1.0 / (factor - 1.0)
                } else {
                    1.0
                }
            }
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
