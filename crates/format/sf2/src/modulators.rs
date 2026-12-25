//! SoundFont 2.01 §8.2 / §8.4 modulator decoding, default-modulator override
//! matching, curve shaping, and translation onto [`kontra_ir::ModRoute`].

use kontra_format::Notes;
use kontra_ir as ir;

use crate::gens;
use crate::laws;
use crate::parser::Modulator;

/// Default SF2 modulator keys (`source, destination, amount_source`) from §8.4.
pub(crate) const DEF_VEL_TO_VOL: (u16, u16, u16) = (0x0502, gens::INITIAL_ATTENUATION, 0x0000);
pub(crate) const DEF_VEL_TO_FC: (u16, u16, u16) = (0x0102, gens::INITIAL_FILTER_FC, 0x0000);
pub(crate) const DEF_PRESSURE_TO_VIB: (u16, u16, u16) = (0x000D, gens::VIB_LFO_TO_PITCH, 0x0000);
pub(crate) const DEF_CC1_TO_VIB: (u16, u16, u16) = (0x0081, gens::VIB_LFO_TO_PITCH, 0x0000);

/// Decibels per octave of filter Q (`20 * log10(2)`).
const DB_PER_Q_OCTAVE: f32 = 6.020_6;

/// Octaves of Q a [`ir::ParamAddr::FilterResonance`] route of depth 1 moves.
pub(crate) const RESONANCE_Q_OCTAVES: f32 = 8.0;

/// Merges `local` zone modulators over `global` zone modulators (SF2 2.01 §8.2.1):
/// identical `(source, destination, amount_source)` replaces the earlier record.
pub(crate) fn merge_zone_mods(global: &[Modulator], local: &[Modulator]) -> Vec<Modulator> {
    let mut out = Vec::with_capacity(global.len() + local.len());
    for &m in global.iter().chain(local.iter()) {
        if let Some(existing) = out.iter_mut().find(|e| same_key(**e, m)) {
            *existing = m;
        } else {
            out.push(m);
        }
    }
    out
}

/// Returns `true` if two SF2 modulators share `(source, destination, amount_source)`.
pub(crate) fn same_key(a: Modulator, b: Modulator) -> bool {
    a.source == b.source && a.destination == b.destination && a.amount_source == b.amount_source
}

/// Returns `true` if `mods` contains an instrument modulator overriding `key`.
pub(crate) fn overrides_default(inst_mods: &[Modulator], key: (u16, u16, u16)) -> bool {
    inst_mods
        .iter()
        .any(|m| (m.source, m.destination, m.amount_source) == key)
}

/// Whether any modulator in `mods` requires the group's filter, mod LFO, or mod envelope.
pub(crate) fn needs_resources(
    inst_mods: &[Modulator],
    preset_mods: &[Modulator],
) -> (bool, bool, bool) {
    let mut filter = false;
    let mut mod_lfo = false;
    let mut mod_env = false;
    for m in inst_mods.iter().chain(preset_mods.iter()) {
        if m.amount == 0 || (m.destination & 0x8000) != 0 {
            continue;
        }
        match m.destination {
            gens::INITIAL_FILTER_FC | gens::INITIAL_FILTER_Q => filter = true,
            gens::MOD_LFO_TO_PITCH | gens::MOD_LFO_TO_VOLUME => mod_lfo = true,
            gens::MOD_LFO_TO_FILTER_FC => {
                filter = true;
                mod_lfo = true;
            }
            gens::MOD_ENV_TO_PITCH => mod_env = true,
            gens::MOD_ENV_TO_FILTER_FC => {
                filter = true;
                mod_env = true;
            }
            _ => {}
        }
    }
    (filter, mod_lfo, mod_env)
}

/// Decoded SF2 `SFModulator` source operand (SF2 2.01 §8.2).
#[derive(Clone, Copy, Debug)]
struct DecodedSource {
    source: ir::Source,
    direction: bool,
    polarity: bool,
    curve_type: u8,
    is_constant: bool,
}

impl DecodedSource {
    fn decode(raw: u16) -> Option<Self> {
        let index = (raw & 0x007F) as u8;
        let cc_flag = (raw & 0x0080) != 0;
        let direction = (raw & 0x0100) != 0;
        let polarity = (raw & 0x0200) != 0;
        let curve_type = ((raw >> 10) & 0x3F) as u8;
        if curve_type > 3 {
            return None;
        }
        if cc_flag {
            // SF2 2.01 §8.2.1 illegal / reserved MIDI CCs.
            if matches!(index, 0 | 6 | 32 | 33..=63 | 98..=101 | 120..=127) {
                return None;
            }
            Some(Self {
                source: ir::Source::Controller(index),
                direction,
                polarity,
                curve_type,
                is_constant: false,
            })
        } else {
            let (source, is_constant) = match index {
                0 => (ir::Source::Constant, true),
                2 => (ir::Source::Velocity, false),
                3 => (ir::Source::Key, false),
                10 => (ir::Source::PolyPressure, false),
                13 => (ir::Source::ChannelPressure, false),
                14 => (ir::Source::PitchBend, false),
                // General controller 16 (Pitch Wheel Sensitivity): constant 2/127 normalized.
                16 => (ir::Source::Constant, true),
                _ => return None,
            };
            Some(Self {
                source,
                direction,
                polarity,
                curve_type,
                is_constant,
            })
        }
    }

    fn is_unipolar_identity(self) -> bool {
        !self.is_constant
            && !self.direction
            && !self.polarity
            && self.curve_type == 0
            && !matches!(self.source, ir::Source::PitchBend)
    }

    /// Evaluates the SF2 2.01 §8.2.4 mapping table (128 points over `0..=127`)
    /// with optional absolute-value transform baked in.
    fn table(self, abs: bool) -> Vec<f32> {
        if self.is_constant {
            return vec![1.0, 1.0];
        }
        (0..128)
            .map(|i| {
                let x = i as f32 / 127.0;
                let d = if self.direction { 1.0 - x } else { x };
                let y = match self.curve_type {
                    0 => d,
                    1 => sf2_concave(d),
                    2 => 1.0 - sf2_concave(1.0 - d),
                    3 => {
                        if d < 0.5 {
                            0.0
                        } else {
                            1.0
                        }
                    }
                    _ => d,
                };
                let v = if self.polarity { 2.0 * y - 1.0 } else { y };
                if abs { v.abs() } else { v }
            })
            .collect()
    }
}

/// SF2 2.01 §8.2.4 96 dB concave curve (`0..=1 -> 0..=1`):
/// `-40/96 * log10(1 - d)` clamped to `0..=1` (0 at d=0, 1 at d=1).
fn sf2_concave(d: f32) -> f32 {
    if d <= 0.0 {
        0.0
    } else if d >= 1.0 {
        1.0
    } else {
        (-(40.0 / 96.0) * (1.0 - d).log10()).clamp(0.0, 1.0)
    }
}

/// Context needed to emit SF2 modulator routes onto an [`ir::Group`].
pub(crate) struct ModEmitCx<'a> {
    pub group: &'a mut ir::Group,
    pub swing_db: &'a mut f32,
    pub cutoff_octaves: f32,
    pub mod_lfo: Option<ir::Source>,
    pub vib_lfo: ir::Source,
    pub mod_env: Option<ir::Source>,
    pub has_filter: bool,
    pub notes: &'a mut Notes,
}

/// Translates combined instrument + preset modulators onto `cx.group`.
/// Preset modulators with the same `(source, destination, amount_source)` add onto
/// instrument modulators (SF2 2.01 §9.4); any unsupported modulator reports an
/// `Audible` diagnostic rather than silently dropping.
pub(crate) fn apply_custom_modulators(
    inst_mods: &[Modulator],
    preset_mods: &[Modulator],
    cx: &mut ModEmitCx<'_>,
) {
    // Combine instrument modulators (absolute) + preset modulators (additive).
    let mut combined: Vec<(Modulator, i32, &'static str)> = inst_mods
        .iter()
        .map(|&m| (m, i32::from(m.amount), "instrument"))
        .collect();
    for &pm in preset_mods {
        if let Some(slot) = combined.iter_mut().find(|(im, _, _)| same_key(*im, pm)) {
            slot.1 += i32::from(pm.amount);
        } else {
            combined.push((pm, i32::from(pm.amount), "preset"));
        }
    }

    for (m, amount, level) in combined {
        if amount == 0 {
            // Amount 0 either disables an overridden default modulator or is a no-op.
            continue;
        }
        if (m.destination & 0x8000) != 0 {
            report_unmapped(cx.notes, level, m, amount);
            continue;
        }
        if m.transform != 0 && m.transform != 2 {
            report_unmapped(cx.notes, level, m, amount);
            continue;
        }
        let abs = m.transform == 2;
        let Some(src) = DecodedSource::decode(m.source) else {
            report_unmapped(cx.notes, level, m, amount);
            continue;
        };
        let Some(amt_src) = DecodedSource::decode(m.amount_source) else {
            report_unmapped(cx.notes, level, m, amount);
            continue;
        };

        let label = format!("sf2 mod {:#06x} -> {}", m.source, gens::name(m.destination));
        if !emit_modulator(&label, src, amt_src, abs, m.destination, amount, cx) {
            report_unmapped(cx.notes, level, m, amount);
        }
    }
}

fn report_unmapped(notes: &mut Notes, level: &str, m: Modulator, amount: i32) {
    notes.add(
        ir::Impact::Audible,
        "modulator",
        format!(
            "{level}: source {:#06x} → {} by {}",
            m.source,
            gens::name(m.destination),
            amount
        ),
    );
}

fn emit_modulator(
    label: &str,
    src: DecodedSource,
    amt_src: DecodedSource,
    abs: bool,
    destination: u16,
    amount: i32,
    cx: &mut ModEmitCx<'_>,
) -> bool {
    match destination {
        gens::INITIAL_FILTER_FC => {
            if !cx.has_filter {
                return false;
            }
            let routed = build_source(cx.group, src, amt_src, abs);
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(
                    routed,
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    (amount as f32) / 1200.0 / cx.cutoff_octaves,
                ),
            );
            true
        }
        gens::INITIAL_FILTER_Q => {
            if !cx.has_filter {
                return false;
            }
            let routed = build_source(cx.group, src, amt_src, abs);
            // SF2 filter Q amount is in centibels (0.1 dB steps).
            let db = amount as f32 / 10.0;
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(
                    routed,
                    ir::ParamAddr::FilterResonance { insert: 0 },
                    (db / DB_PER_Q_OCTAVE) / RESONANCE_Q_OCTAVES,
                ),
            );
            true
        }
        gens::INITIAL_ATTENUATION => {
            // SF2 modulators use spec 0.1 dB/cB attenuation (negative gain when amount > 0).
            let delta_db = -(amount as f32) / 10.0;
            if amt_src.is_constant {
                let raw_tbl = src.table(abs);
                let mut min_db = f32::INFINITY;
                let mut max_db = f32::NEG_INFINITY;
                for &v in &raw_tbl {
                    let db = delta_db * v;
                    min_db = min_db.min(db);
                    max_db = max_db.max(db);
                }
                let span = max_db - min_db;
                if span <= 1e-6 {
                    *cx.swing_db += max_db;
                    return true;
                }
                *cx.swing_db += max_db;
                let norm: Vec<f32> = raw_tbl
                    .iter()
                    .map(|&v| ((delta_db * v - min_db) / span).clamp(0.0, 1.0))
                    .collect();
                let shaper = push_shaper(
                    cx.group,
                    ir::Transfer {
                        source: src.source,
                        table: norm,
                        ..ir::Transfer::default()
                    },
                );
                push_route(
                    cx.group,
                    label,
                    ir::ModRoute::new(ir::Source::Shaped(shaper), ir::ParamAddr::Volume, 1.0)
                        .law(ir::RouteLaw::Gain(ir::Curve::Decibels(span))),
                );
                true
            } else {
                // Two-source attenuation via Blend into centered Decibels span.
                let peak = delta_db.abs();
                *cx.swing_db += peak;
                let blend = push_two_source_blend(cx.group, src, amt_src, abs, None);
                push_route(
                    cx.group,
                    label,
                    ir::ModRoute::new(
                        ir::Source::Blend(blend),
                        ir::ParamAddr::Volume,
                        delta_db.signum(),
                    )
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(2.0 * peak))),
                );
                true
            }
        }
        gens::PAN => {
            let routed = build_source(cx.group, src, amt_src, abs);
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(routed, ir::ParamAddr::Pan, amount as f32 / 500.0),
            );
            true
        }
        gens::FINE_TUNE => {
            let routed = build_source(cx.group, src, amt_src, abs);
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(routed, ir::ParamAddr::Pitch, 1.0).span(laws::semitones(amount)),
            );
            true
        }
        gens::COARSE_TUNE => {
            let routed = build_source(cx.group, src, amt_src, abs);
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(routed, ir::ParamAddr::Pitch, 1.0).span(amount as f32),
            );
            true
        }
        gens::VIB_LFO_TO_PITCH => {
            let blend =
                push_two_source_blend(cx.group, src, amt_src, abs, Some((cx.vib_lfo, true)));
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(ir::Source::Blend(blend), ir::ParamAddr::Pitch, 1.0)
                    .span(laws::semitones(amount)),
            );
            true
        }
        gens::MOD_LFO_TO_PITCH => {
            let Some(lfo) = cx.mod_lfo else {
                return false;
            };
            let blend = push_two_source_blend(cx.group, src, amt_src, abs, Some((lfo, true)));
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(ir::Source::Blend(blend), ir::ParamAddr::Pitch, 1.0)
                    .span(laws::semitones(amount)),
            );
            true
        }
        gens::MOD_LFO_TO_FILTER_FC => {
            let (Some(lfo), true) = (cx.mod_lfo, cx.has_filter) else {
                return false;
            };
            let blend = push_two_source_blend(cx.group, src, amt_src, abs, Some((lfo, true)));
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(
                    ir::Source::Blend(blend),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    (amount as f32) / 1200.0 / cx.cutoff_octaves,
                ),
            );
            true
        }
        gens::MOD_LFO_TO_VOLUME => {
            let Some(lfo) = cx.mod_lfo else {
                return false;
            };
            let a = laws::swing_db(amount);
            *cx.swing_db += a.abs();
            let blend = push_two_source_blend(cx.group, src, amt_src, abs, Some((lfo, true)));
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(ir::Source::Blend(blend), ir::ParamAddr::Volume, a.signum())
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(2.0 * a.abs()))),
            );
            true
        }
        gens::MOD_ENV_TO_PITCH => {
            let Some(env) = cx.mod_env else {
                return false;
            };
            let blend = push_two_source_blend(cx.group, src, amt_src, abs, Some((env, false)));
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(ir::Source::Blend(blend), ir::ParamAddr::Pitch, 1.0)
                    .span(laws::semitones(amount)),
            );
            true
        }
        gens::MOD_ENV_TO_FILTER_FC => {
            let (Some(env), true) = (cx.mod_env, cx.has_filter) else {
                return false;
            };
            let blend = push_two_source_blend(cx.group, src, amt_src, abs, Some((env, false)));
            push_route(
                cx.group,
                label,
                ir::ModRoute::new(
                    ir::Source::Blend(blend),
                    ir::ParamAddr::FilterCutoff { insert: 0 },
                    (amount as f32) / 1200.0 / cx.cutoff_octaves,
                ),
            );
            true
        }
        _ => false,
    }
}

fn build_source(
    group: &mut ir::Group,
    src: DecodedSource,
    amt_src: DecodedSource,
    abs: bool,
) -> ir::Source {
    if amt_src.is_constant {
        if src.is_constant {
            return ir::Source::Constant;
        }
        if src.is_unipolar_identity() {
            return src.source;
        }
        let shaper = push_shaper(
            group,
            ir::Transfer {
                source: src.source,
                table: src.table(abs),
                ..ir::Transfer::default()
            },
        );
        ir::Source::Shaped(shaper)
    } else {
        let blend = push_two_source_blend(group, src, amt_src, abs, None);
        ir::Source::Blend(blend)
    }
}

fn push_two_source_blend(
    group: &mut ir::Group,
    src: DecodedSource,
    amt_src: DecodedSource,
    abs: bool,
    carrier: Option<(ir::Source, bool)>,
) -> u8 {
    let mut factors = Vec::new();
    let input = if let Some((carrier_src, bipolar)) = carrier {
        if !src.is_constant {
            factors.push(ir::Factor {
                input: ir::Transfer {
                    source: src.source,
                    table: src.table(abs),
                    ..ir::Transfer::default()
                },
                depth: 1.0,
            });
        }
        if !amt_src.is_constant {
            factors.push(ir::Factor {
                input: ir::Transfer {
                    source: amt_src.source,
                    table: amt_src.table(abs),
                    ..ir::Transfer::default()
                },
                depth: 1.0,
            });
        }
        ir::Transfer {
            source: carrier_src,
            table: if bipolar { vec![-1.0, 1.0] } else { Vec::new() },
            ..ir::Transfer::default()
        }
    } else {
        if !amt_src.is_constant {
            factors.push(ir::Factor {
                input: ir::Transfer {
                    source: amt_src.source,
                    table: amt_src.table(abs),
                    ..ir::Transfer::default()
                },
                depth: 1.0,
            });
        }
        ir::Transfer {
            source: src.source,
            table: src.table(abs),
            ..ir::Transfer::default()
        }
    };
    let idx = u8::try_from(group.blends.len()).unwrap_or(u8::MAX);
    group.blends.push(ir::Blend {
        base: 0.0,
        terms: vec![ir::Term {
            input,
            amount: 1.0,
            factors,
        }],
    });
    idx
}

fn push_shaper(group: &mut ir::Group, transfer: ir::Transfer) -> u8 {
    let idx = u8::try_from(group.shapers.len()).unwrap_or(u8::MAX);
    group.shapers.push(transfer);
    idx
}

fn push_route(group: &mut ir::Group, name: &str, route: ir::ModRoute) {
    group.mods.push(ir::Mod {
        name: name.to_owned(),
        slot: 0,
        target: 0,
        bypass: false,
        route,
    });
}
