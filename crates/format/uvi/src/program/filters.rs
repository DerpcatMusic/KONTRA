//! A keygroup's filters. A `OnePole` (UVIWorkstation's factory names its modes
//! `lpf_1p` and `hpf_1p`, [ref]) is an exponential one-pole at
//! `Freq` Hz, 20 Hz to 20 kHz (coefficient [ref], audio [ref]).
//! A connection on `Freq` moves it along that range's log scale:
//! `Freq × 1000^(Ratio × s)`, `s` the source (0..=1), `1 − s` when
//! `Inverted` (the parameter tables pair 20 and 20000, [ref]; v1's
//! native renders, crates/sampler-uvi/src/modulation.rs). Any source the
//! shared routes carry moves it the same way, `s` bipolar for an LFO.
//!
//! An `XpanderFilter` with the soft saturator (DistortionType 0) is a
//! ladder, its `Freq` on the same range. `Algorithm` I (0) is the explicit
//! ladder with the feedback a sample late, II (1) the zero-delay one:
//! Mode 0..=11 picks the taps (low 1..4 poles, high 1..4, band 2 and 4,
//! notch 2 and 4; the table filled by [ref]), `Q` is the resonance
//! as is and `Drive` the input gain in dB (the setters around
//! [ref], `10^(dB/20)`); `Fat` carries through. The parameter table
//! pairs each setter with its getter in registration order:
//! `Cutoff` stores a float at +0x38 and `Q` one at +0x3c, both raw (no
//! transform in the parameter layer), `Drive` converts dB at [ref].
//! So the Q→feedback law lives in the kernel that reads +0x3c; the kernel
//! has no direct caller or table reference in the unpacked image (probed:
//! call/jmp/lea/pointer scans of [ref]..), so `Q` stays as is and the
//! law is open (ponytail: read it by tracing the kernel's vtable at run time).
//!
//! An `MS20` is the two-pole Sallen-Key on the same `Freq` range: `Morph`
//! mixes low to high, `Q` the resonance as is, `ReferenceVoltage` the drive,
//! and `ResonanceTrim` picks the feedback curve `[a, b]` between eleven
//! pairs ([ref], read by the setup [ref] at `10 × trim`).

use kontra_ir as ir;
use kontra_law::common::DB_GAIN;
use roxmltree::Node;

use super::{Library, Translator, flag, modulation, num};

impl<L: Library> Translator<'_, '_, L> {
    /// The routes on a keygroup's carried filters' `Freq`, as cutoffs, and
    /// on their `Q`, as resonance factors. A bypassed one moves nothing
    /// until a script turns it on. ponytail, unverified: `Q` takes the
    /// connection law of `Gain` ([`modulation::factor`]); in the Xpander's
    /// registration "Cutoff" and "Q" share a
    /// constructor and differ only in Cutoff's `+0x144 = 10`,
    /// beside its `UviFreq` mapping, so Q keeps the default law.
    pub(super) fn cutoff_routes(&mut self, group: &mut ir::Group, kg: Node) {
        let program = self.program;
        let routes = freq_routes(kg)
            .into_iter()
            .filter_map(|(insert, c)| {
                let tag = c.parent()?.parent()?.tag_name().name();
                let q = c.attribute("Destination") == Some("Q") && tag != "OnePole";
                let mut r = if q {
                    modulation::factor(modulation::reach(program, c, (tag, "Q"))?, c)?
                } else {
                    modulation::reach(program, c, (tag, "Freq"))?
                };
                if flag(c, "Bypass") {
                    r.ratio = 0.0;
                }
                Some((insert, c, r, q))
            })
            .collect::<Vec<_>>();
        for (insert, c, r, q) in routes {
            self.add_route(group, c, r, |source, depth| match q {
                true => ir::ModRoute::new(source, ir::ParamAddr::FilterResonance { insert }, depth),
                false => ir::ModRoute::new(source, ir::ParamAddr::FilterCutoff { insert }, depth),
            });
        }
        // KeyTracking="1" tracks 1:1 (1 semitone/key) centered on MIDI note 60 (C3).
        for (n, node) in kg
            .children()
            .filter(|n| n.has_tag_name("Inserts"))
            .flat_map(|n| n.children())
            .filter(Node::is_element)
            .enumerate()
        {
            if !carried(node) || !flag(node, "KeyTracking") || node.has_tag_name("CombFilter") {
                continue;
            }
            let Ok(insert) = u8::try_from(n) else {
                continue;
            };
            let lo = -60.0 / (12.0 * FREQ_OCTAVES);
            let hi = 67.0 / (12.0 * FREQ_OCTAVES);
            let shaper = super::index_of(
                &mut group.shapers,
                ir::Transfer {
                    source: ir::Source::Key,
                    table: vec![lo, hi],
                    ..Default::default()
                },
            );
            group.mods.push(ir::Mod {
                name: String::new(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Shaped(shaper),
                    ir::ParamAddr::FilterCutoff { insert },
                    1.0,
                ),
            });
        }
    }
}

/// Octaves of the `Freq` range a connection's ratio of 1 spans: 20 Hz to 20 kHz.
const FREQ_OCTAVES: f32 = 9.965_784;

/// The MS20 feedback curve `[a, b]` at `ResonanceTrim` 0, 0.1, .. 1.
#[rustfmt::skip]
const TRIM: [[f32; 2]; 11] = [
    [2.063_635, 1.314_278], [2.061_92, 1.385_688], [2.061_411, 1.463_379],
    [2.061_943, 1.548_671], [2.063_361, 1.643_228], [2.065_561, 1.749_079],
    [2.068_483, 1.868_755], [2.072_104, 2.005_497], [2.076_427, 2.163_567],
    [2.081_486, 2.348_711], [2.087_344, 2.568_901],
];

/// The curve at `trim` (0..=1), linear between the pairs.
pub(super) fn trim_curve(trim: f64) -> [f32; 2] {
    let at = (trim.clamp(0.0, 1.0) * 10.0) as f32;
    let i = (at.floor() as usize).min(9);
    let [lo, hi] = [i, i + 1].map(|j| TRIM.get(j).copied().unwrap_or_default());
    let f = at - i as f32;
    [lo[0] + f * (hi[0] - lo[0]), lo[1] + f * (hi[1] - lo[1])]
}

/// An `XpanderFilter` on the carried solver (`Mode 0..=14`, `Algorithm 0..=1`).
fn ladder_shape(node: Node) -> bool {
    matches!(num(node, "Algorithm", 0.0), Ok(a) if a == 0.0 || a == 1.0)
        && num(node, "Mode", 3.0).is_ok_and(|m| (0.0..=14.0).contains(&m) && m.fract() == 0.0)
}

/// A keygroup insert this crate carries: a `OnePole`, `XpanderFilter`,
/// `MS20` or `CombFilter` (including initially bypassed ones, which are kept
/// in IR with `bypass: true` so scripts can unbypass them at runtime).
pub(super) fn carried(node: Node) -> bool {
    let xpander = node.has_tag_name("XpanderFilter") && ladder_shape(node);
    let comb = node.has_tag_name("CombFilter")
        && num(node, "Mode", 0.0).is_ok_and(|m| (0.0..=3.0).contains(&m));
    (node.has_tag_name("OnePole") || node.has_tag_name("MS20") || xpander || comb)
        && node
            .parent()
            .filter(|p| p.has_tag_name("Inserts"))
            .and_then(|p| p.parent())
            .is_some_and(|p| p.has_tag_name("Keygroup"))
}

/// A keygroup's carried filters' connections, each with its filter's slot.
fn freq_routes<'a, 'i>(kg: Node<'a, 'i>) -> Vec<(u8, Node<'a, 'i>)> {
    kg.children()
        .filter(|n| n.has_tag_name("Inserts"))
        .flat_map(|n| n.children())
        .filter(Node::is_element)
        .enumerate()
        .filter(|(_, node)| carried(*node))
        .filter_map(|(n, node)| {
            let insert = u8::try_from(n).ok()?;
            Some(
                node.children()
                    .filter(|c| c.has_tag_name("Connections"))
                    .flat_map(|c| c.children())
                    .filter(move |c| c.is_element())
                    .map(move |c| (insert, c)),
            )
        })
        .flatten()
        .collect()
}

/// An insert on a bus (a layer, aux or chain) that is an explicit ladder: the
/// same filter a keygroup runs (including initially bypassed ones).
pub(super) fn on_bus(node: Node) -> bool {
    node.has_tag_name("XpanderFilter") && ladder_shape(node)
}

/// Builds an `XpanderFilter` across all 15 Oberheim/Falcon modes (`0..=14`):
/// `0..=11` = 4-pole ladder tap selectors `1..=12` (`Explicit` / `ZeroDelay`);
/// `12` = Notch+LP (`ParLpHp`); `13` = LP+HP (`SerLpHp`); `14` = Dual-peak Phaser/BP (`ParBpBp`).
#[rustfmt::skip]
pub(super) fn xpander_filter(hz: f32, q: f32, drive_db: f32, mode: f32, algorithm: f32, fat: f32) -> ir::Filter {
    let (q, m) = (q.clamp(0.0, 1.0), mode.round().clamp(0.0, 14.0) as u8);
    let (pass, ladder) = match m {
        0..=11 => (
            if m == 1 { ir::Pass::High } else { ir::Pass::Low },
            if (algorithm - 1.0).abs() < 0.5 { ir::Ladder::ZeroDelay(m + 1) } else { ir::Ladder::Explicit { taps: m + 1, fat: fat.clamp(0.0, 1.0) } },
        ),
        12 => (ir::Pass::Notch, ir::Ladder::SvDual { mode: ir::SvDualMode::ParLpHp, bandwidth: (0.5 + q * 0.35).clamp(0.1, 1.0), morph: 0.5 }),
        13 => (ir::Pass::Band, ir::Ladder::SvDual { mode: ir::SvDualMode::SerLpHp, bandwidth: (1.0 - q * 0.6).clamp(0.15, 1.0), morph: 0.5 }),
        _ => (ir::Pass::Notch, ir::Ladder::SvDual { mode: ir::SvDualMode::ParBpBp, bandwidth: (0.25 + (1.0 - q) * 0.5).clamp(0.1, 1.0), morph: 0.5 }),
    };
    ir::Filter {
        pass, hz: hz.clamp(20.0, 20_000.0), stages: 0, ladder: Some(ladder),
        damping: [2.0 * (1.0 - q); 3], gain: DB_GAIN.eval_unclamped(drive_db.clamp(-20.0, 20.0)),
        octaves: FREQ_OCTAVES, q_octaves: 0.0, band_2v1: false,
    }
}

/// The filter at `node` (one `carried` or `on_bus` accepts), for slot `slot`.
pub(super) fn effect(node: Node, slot: usize) -> ir::Effect {
    let bypass = flag(node, "Bypass");
    if node.has_tag_name("CombFilter") {
        let raw_mode = num(node, "Mode", 0.0).unwrap_or(0.0) as i32;
        let q = (num(node, "Q", 0.0).unwrap_or(0.0) as f32).clamp(-0.999, 0.999);
        let feedback = if raw_mode == 3 { -q } else { q };
        let comb = ir::Comb {
            hz: (num(node, "Freq", 440.0).unwrap_or(440.0) as f32)
                .clamp(ir::COMB_LOWEST_HZ, 20_000.0),
            feedback,
            forward: raw_mode == 1,
            octaves: FREQ_OCTAVES,
        };
        return ir::Effect {
            kind: ir::EffectKind::Comb(comb),
            bypass,
            output: 1.0,
            dry: 0.0,
        };
    }
    let hz = num(node, "Freq", 20_000.0).unwrap_or(20_000.0) as f32;
    let mode = num(node, "Mode", 0.0).unwrap_or(0.0);
    let mut filter = ir::Filter {
        pass: if mode == 1.0 {
            ir::Pass::High
        } else {
            ir::Pass::Low
        },
        hz: hz.clamp(20.0, 20_000.0),
        stages: 0,
        ladder: None,
        damping: [2.0; 3],
        gain: 1.0,
        octaves: FREQ_OCTAVES,
        q_octaves: 0.0,
        band_2v1: false,
    };
    if node.has_tag_name("OnePole") {
        filter.ladder = Some(ir::Ladder::OnePole);
    }
    if node.has_tag_name("XpanderFilter") {
        // Algorithm I is the classic solver, the feedback a sample late;
        // II the zero-delay one (UVI Falcon manual, Xpander Filter).
        filter = xpander_filter(
            hz,
            num(node, "Q", 0.0).unwrap_or(0.0) as f32,
            num(node, "Drive", 0.0).unwrap_or(0.0) as f32,
            mode as f32,
            num(node, "Algorithm", 0.0).unwrap_or(0.0) as f32,
            num(node, "Fat", 1.0).unwrap_or(1.0) as f32,
        );
    }
    if node.has_tag_name("MS20") {
        let q = num(node, "Q", 0.0).unwrap_or(0.0).clamp(0.0, 1.0) as f32;
        filter.ladder = Some(ir::Ladder::SallenKey {
            morph: num(node, "Morph", 1.0).unwrap_or(1.0).clamp(0.0, 1.0) as f32,
            curve: trim_curve(num(node, "ResonanceTrim", 0.5).unwrap_or(0.5)),
        });
        filter.damping = [2.0 * (1.0 - q); 3];
        filter.gain = num(node, "ReferenceVoltage", 1.0).unwrap_or(1.0).max(0.01) as f32;
    }
    super::provenance::record("uvi.filter.v1", node, &slot, &filter);
    ir::Effect {
        kind: ir::EffectKind::Filter(filter),
        bypass,
        output: 1.0,
        dry: 0.0,
    }
}

/// A keygroup's inserts by slot (a slot not carried passes its input).
/// Returns `(node, effect)` so callers can bind script `fx` and `knobs` handles.
pub(super) fn keygroup<'a, 'i>(kg: Node<'a, 'i>) -> Vec<Option<(Node<'a, 'i>, ir::Effect)>> {
    let mut inserts = Vec::new();
    let slots = kg
        .children()
        .filter(|n| n.has_tag_name("Inserts"))
        .flat_map(|n| n.children())
        .filter(Node::is_element);
    for node in slots {
        if !carried(node) {
            inserts.push(None);
            continue;
        }
        let effect = effect(node, inserts.len());
        inserts.push(Some((node, effect)));
    }
    inserts
}
