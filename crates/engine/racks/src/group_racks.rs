//! A group's wet slots (a reverb, a delay, a compressor) on its summed
//! voices. Slots after the group's last per-voice unit (voice_rack.rs) see
//! only linear, fixed stages before them on each voice, so they run once on
//! the group's sum: the voices fold just the slots before that point into
//! their matrix, and the group's own chain runs the rest as a rack.
//!
//! Respects `group.amp_split`: when no active wet slot precedes the amp
//! split, the summed group rack starts at `max(last_voice_unit + 1, amp_split)`
//! so pre-amp linear slots stay before the voice's amp stage while post-amp
//! wet slots run on the post-amp group sum.

use kontra_ir as ir;

use kontra_plan::Group;

use crate::voice_rack::Unit;

/// A kind with a wet path a voice matrix cannot carry.
pub(crate) fn wet(kind: &ir::EffectKind) -> bool {
    matches!(
        kind,
        ir::EffectKind::Reverb(_)
            | ir::EffectKind::Sends(_)
            | ir::EffectKind::Convolution { .. }
            | ir::EffectKind::Delay(_)
            | ir::EffectKind::Scanner(_)
            | ir::EffectKind::Shifter(_)
            | ir::EffectKind::Phaser(_)
            | ir::EffectKind::Notches(_)
            | ir::EffectKind::Ensemble(_)
            | ir::EffectKind::CombBank(_)
            | ir::EffectKind::Compressor(_)
            | ir::EffectKind::Limiter(_)
            | ir::EffectKind::Transient(_)
            | ir::EffectKind::Clipper(_)
            | ir::EffectKind::Cascade(_)
            | ir::EffectKind::Clocked(_)
            | ir::EffectKind::RingMod(_)
            | ir::EffectKind::Rotary(_)
            | ir::EffectKind::Gater(_)
            | ir::EffectKind::BeatMasher(_)
            | ir::EffectKind::BeatSlicer(_)
            | ir::EffectKind::ReverseGrain(_)
            | ir::EffectKind::TransposeStretch(_)
            | ir::EffectKind::DualDelay(_)
            | ir::EffectKind::StereoDetune(_)
            | ir::EffectKind::Wah(_)
            | ir::EffectKind::AmpStack(_)
            | ir::EffectKind::Cabinet(_)
            | ir::EffectKind::ColorSat(_)
            | ir::EffectKind::SpectralMorph(_)
            | ir::EffectKind::Gate(_)
            | ir::EffectKind::AutoWah(_)
            | ir::EffectKind::Tremolo(_)
            | ir::EffectKind::MultibandComp(_)
            | ir::EffectKind::ReverbDelight(_)
            | ir::EffectKind::SurroundPanner(_)
            | ir::EffectKind::Superfast100(_)
            | ir::EffectKind::Chainsaw(_)
            | ir::EffectKind::EpPreamps(_)
            | ir::EffectKind::Fuzz(_)
            | ir::EffectKind::BigFuzz(_)
    )
}

/// Whether slot `n` is an active, unmodulated, non-diagonal `Stereo` effect
/// (`width != 1.0`) that can be promoted to the group's summed rack so voices
/// keep a purely diagonal gain matrix.
#[inline]
pub fn is_promotable_stereo(group: &Group, n: usize, e: &ir::Effect) -> bool {
    !e.bypass
        && matches!(e.kind, ir::EffectKind::Stereo { width, .. } if (width - 1.0).abs() > 1e-6)
        && !kontra_plan::route_depth::moved(&group.mods, n)
}

/// Whether `group` has uniform center pan (`pan == 0`, no L/R swap, and no
/// `ParamAddr::Pan` modulation routes), so a pre-amp non-diagonal `Stereo`
/// matrix commutes with each voice's diagonal amp gain `s * I_2`.
#[inline]
pub fn group_pan_is_center(group: &Group) -> bool {
    group.level.pan == 0.0
        && !group.swap_lr
        && !group
            .mods
            .iter()
            .any(|m| !m.bypass && matches!(m.route.target, ir::ParamAddr::Pan))
}

/// Whether slot `n` is an active CC-only modulated `Eq`/`EqPass` promoted out
/// of `voice_rack` so it runs once on the group's summed rack.
#[inline]
pub fn is_promoted_mod_eq(group: &Group, n: usize, e: &ir::Effect) -> bool {
    !e.bypass
        && kontra_plan::route_depth::moved(&group.mods, n)
        && crate::voice_rack::is_group_invariant_eq(group, n, &e.kind)
}

/// Whether a slot requires the group's summed rack: any active wet slot, or
/// any `!voice_rack::supported` wet slot even when initially bypassed (so a
/// runtime script un-bypass activates it in slot order without staying dry-only).
#[inline]
fn requires_group_rack(e: &ir::Effect) -> bool {
    wet(&e.kind) && (!e.bypass || !crate::voice_rack::supported(&e.kind))
}

/// Whether the slice `start..end` contains any slot requiring a group rack
/// even without pre-amp `Stereo` promotion (wet effects or CC-only modulated `Eq`).
pub fn has_non_stereo_group_slot(group: &Group, start: usize, end: usize) -> bool {
    group
        .inserts
        .get(start..end)
        .unwrap_or_default()
        .iter()
        .enumerate()
        .any(|(rel, e)| {
            e.as_ref().is_some_and(|e| {
                requires_group_rack(e) || is_promoted_mod_eq(group, start + rel, e)
            })
        })
}

/// The first slot the group's sum runs, when a wet slot, CC-only
/// modulated `Eq`, or promotable non-diagonal `Stereo` sits at or after it.
pub fn split(group: &Group, units: &[Unit]) -> Option<usize> {
    let after_units = units
        .iter()
        .map(|u| usize::from(u.insert) + 1)
        .max()
        .unwrap_or(0);
    let amp_split = group.amp_split_index();
    let center_pan = group_pan_is_center(group);
    let has_group_slot = |start: usize, end: usize, allow_stereo: bool| {
        group
            .inserts
            .get(start..end)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .any(|(rel, e)| {
                let n = start + rel;
                e.as_ref().is_some_and(|e| {
                    requires_group_rack(e)
                        || is_promoted_mod_eq(group, n, e)
                        || (allow_stereo && is_promotable_stereo(group, n, e))
                })
            })
    };
    if after_units < amp_split && has_group_slot(after_units, amp_split, center_pan) {
        return Some(after_units);
    }
    let post = after_units.max(amp_split);
    // Post-amp Stereo always commutes with summing across voices regardless of pan.
    has_group_slot(post, group.inserts.len(), true).then_some(post)
}

/// The group's slots from `from` on; earlier ones are empty.
pub fn slots(group: &Group, from: usize) -> Vec<Option<ir::Effect>> {
    group
        .inserts
        .iter()
        .enumerate()
        .map(|(n, e)| if n >= from { e.clone() } else { None })
        .collect()
}

#[inline]
fn eval_group_cc_leaf(behaviour: &kontra_behaviour::Behaviour, source: ir::Source) -> Option<f32> {
    let channel = behaviour.channel;
    Some(match source {
        ir::Source::Controller(num) => f32::from(behaviour.cc(channel, num)) * (1.0 / 127.0),
        ir::Source::ControllerFrom { cc: num, start } => {
            if behaviour.cc_arrived(channel, num) {
                f32::from(behaviour.cc(channel, num)) * (1.0 / 127.0)
            } else {
                f32::from(start) * (1.0 / 127.0)
            }
        }
        ir::Source::Constant => 1.0,
        ir::Source::ChannelPressure => behaviour.pressure(channel),
        _ => return None,
    })
}

#[inline]
fn eval_group_cc_source(
    group: &Group,
    behaviour: &kontra_behaviour::Behaviour,
    source: ir::Source,
) -> Option<f32> {
    match source {
        ir::Source::Shaped(id) => {
            let t = group.shapers.get(usize::from(id))?;
            let x = eval_group_cc_leaf(behaviour, t.source)?;
            let x = if t.source.is_bipolar() && !t.table.is_empty() {
                (x + 1.0) * 0.5
            } else {
                x
            };
            Some(t.apply(x))
        }
        other => eval_group_cc_leaf(behaviour, other),
    }
}

/// Apply CC routes once on each active summed group. Read the current unmodulated
/// slot on every span so script edits and CC changes never compound the gain.
pub fn sync_group_cc_inserts(
    groups: &[Group],
    behaviour: &kontra_behaviour::Behaviour,
    owner: usize,
    rack: &mut crate::rack::Rack,
) {
    let Some(group) = groups.get(owner) else {
        return;
    };
    if !group.has_mod(kontra_plan::mod_bits::VOICE_RACK) {
        return;
    }
    for (slot_idx, slot) in rack.slots.iter_mut().enumerate() {
        if slot.is_none() {
            continue;
        }
        let Some(base) = group.inserts.get(slot_idx).and_then(Option::as_ref) else {
            continue;
        };
        if let (
            ir::EffectKind::Sends(levels),
            Some(ir::Effect {
                kind: ir::EffectKind::Sends(active),
                ..
            }),
        ) = (&base.kind, slot.as_mut())
        {
            *active = *levels;
            for m in &group.mods {
                if m.bypass {
                    continue;
                }
                let r = m.route;
                if let ir::ParamAddr::EffectParam {
                    insert,
                    param: ir::EffectParam::SendLevel(send),
                } = r.target
                    && usize::from(insert) == slot_idx
                    && let ir::RouteLaw::Gain(curve) = r.law
                    && let Some(level) = active.get_mut(usize::from(send))
                    && let Some(x) = eval_group_cc_source(group, behaviour, r.source)
                {
                    *level *= kontra_plan::modulation::fast_curve_gain(curve, r.depth, x);
                }
            }
            continue;
        }
        if base.bypass {
            continue;
        }
        let base_bells = match &base.kind {
            ir::EffectKind::Eq(b) | ir::EffectKind::EqPass { bands: b, .. } => b,
            _ => continue,
        };
        let mut moved = false;
        let mut invariant = true;
        let mut shift = [0.0f32; 4];
        let mut limit = [f32::INFINITY; 4];
        for m in &group.mods {
            let r = m.route;
            match r.target {
                ir::ParamAddr::EffectParam { insert, .. } if usize::from(insert) == slot_idx => {
                    invariant = false;
                    break;
                }
                ir::ParamAddr::EqBandGain { insert, band } if usize::from(insert) == slot_idx => {
                    if r.smooth_ms != 0.0
                        || !crate::voice_rack::is_group_invariant_source(group, r.source)
                    {
                        invariant = false;
                        break;
                    }
                    if !m.bypass {
                        moved = true;
                        let lim = match r.law {
                            ir::RouteLaw::Clamp(l) => l.abs(),
                            _ => f32::INFINITY,
                        };
                        let input = eval_group_cc_source(group, behaviour, r.source).unwrap_or(0.0);
                        let amount = input * r.depth;
                        if let (Some(s), Some(l)) = (
                            shift.get_mut(usize::from(band)),
                            limit.get_mut(usize::from(band)),
                        ) {
                            (*s, *l) = (*s + amount, l.min(lim));
                        }
                    }
                }
                _ => {}
            }
        }
        if !invariant || !moved {
            continue;
        }
        let mut next_bells = *base_bells;
        for ((b, s), l) in next_bells.iter_mut().zip(shift).zip(limit) {
            b.gain_db = (b.gain_db + s).min(l).max(-l);
        }
        match (&base.kind, slot.as_mut()) {
            (
                ir::EffectKind::Eq(_),
                Some(ir::Effect {
                    kind: ir::EffectKind::Eq(active_bells),
                    bypass,
                    output,
                    dry,
                }),
            ) => {
                *active_bells = next_bells;
                *bypass = base.bypass;
                *output = base.output;
                *dry = base.dry;
            }
            (
                ir::EffectKind::EqPass { hp_hz, lp_hz, .. },
                Some(ir::Effect {
                    kind:
                        ir::EffectKind::EqPass {
                            bands: active_bells,
                            hp_hz: active_hp,
                            lp_hz: active_lp,
                        },
                    bypass,
                    output,
                    dry,
                }),
            ) => {
                *active_bells = next_bells;
                *active_hp = *hp_hz;
                *active_lp = *lp_hz;
                *bypass = base.bypass;
                *output = base.output;
                *dry = base.dry;
            }
            _ => {
                let mut updated = base.clone();
                match &mut updated.kind {
                    ir::EffectKind::Eq(b) | ir::EffectKind::EqPass { bands: b, .. } => {
                        *b = next_bells;
                    }
                    _ => {}
                }
                *slot = Some(updated);
            }
        }
    }
}

/// Marks groups that have any non-center zone pan as non-center so pre-amp
/// non-diagonal `Stereo` effects are not promoted past per-voice zone panning.
#[must_use]
pub fn groups_with_zone_pan_guard<'a>(
    groups: &'a [Group],
    zones: &[kontra_plan::Zone],
) -> std::borrow::Cow<'a, [Group]> {
    let needs_guard = zones.iter().any(|z| {
        z.pan != 0.0
            && groups
                .get(z.group as usize)
                .is_some_and(group_pan_is_center)
    });
    if !needs_guard {
        return std::borrow::Cow::Borrowed(groups);
    }
    let mut gs = groups.to_vec();
    for z in zones {
        if z.pan != 0.0
            && let Some(g) = gs.get_mut(z.group as usize)
            && g.level.pan == 0.0
        {
            g.level.pan = f32::MIN_POSITIVE;
        }
    }
    std::borrow::Cow::Owned(gs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_starts_at_amp_split_when_only_post_amp_slots_are_wet() {
        let mut g = Group::standard();
        g.amp_split = 6;
        g.inserts = vec![None; 8];
        g.inserts[0] = Some(ir::Effect {
            kind: ir::EffectKind::Invert {
                phase: false,
                swap: true,
            },
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        g.inserts[6] = Some(ir::Effect {
            kind: ir::EffectKind::Compressor(ir::Compressor {
                threshold_db: -20.0,
                ratio: 4.0,
                knee_db: 0.0,
                attack_ms: 5.0,
                release_ms: 50.0,
                makeup_db: 0.0,
                makeup_slope: 0.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                mix: 1.0,
                detector: ir::Detector::Input,
                sidechain_hz: None,
                sidechain_bus: None,
            }),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        assert_eq!(split(&g, &[]), Some(6));
    }

    #[test]
    fn stereo_promotion_respects_pre_amp_pan_commutation() {
        let stereo = Some(ir::Effect {
            kind: ir::EffectKind::Stereo {
                width: 0.5,
                pan: 0.0,
            },
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        // Pre-amp Stereo with center pan promotes to group rack (starting at `after_units == 0`).
        let mut centered = Group::standard();
        centered.inserts = vec![None; 8];
        centered.inserts[1] = stereo.clone();
        assert_eq!(split(&centered, &[]), Some(0));

        // Pre-amp Stereo with non-center group pan does NOT promote.
        let mut panned = Group::standard();
        panned.level.pan = 0.25;
        panned.inserts = vec![None; 8];
        panned.inserts[1] = stereo.clone();
        assert_eq!(split(&panned, &[]), None);

        // Pre-amp Stereo with modulated pan does NOT promote.
        let mut mod_pan = Group::standard();
        mod_pan.inserts = vec![None; 8];
        mod_pan.inserts[1] = stereo.clone();
        mod_pan.mods.push(ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(ir::Source::Controller(10), ir::ParamAddr::Pan, 0.5),
        });
        assert_eq!(split(&mod_pan, &[]), None);

        // Post-amp Stereo (slot >= amp_split) promotes even with non-center pan.
        let mut post_amp = Group::standard();
        post_amp.level.pan = 0.5;
        post_amp.amp_split = 1;
        post_amp.inserts = vec![None; 8];
        post_amp.inserts[1] = stereo;
        assert_eq!(split(&post_amp, &[]), Some(1));
    }

    #[test]
    fn eq_promotion_promotes_cc_only_and_keeps_velocity_per_voice() {
        let eq = Some(ir::Effect {
            kind: ir::EffectKind::Eq([ir::Bell::FLAT; 4]),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        // CC-only modulated Eq promotes to group rack (empty voice template).
        let mut cc_group = Group::standard();
        cc_group.inserts = vec![None; 8];
        cc_group.inserts[0] = eq.clone();
        cc_group.mods.push(ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Controller(1),
                ir::ParamAddr::EqBandGain { insert: 0, band: 0 },
                6.0,
            ),
        });
        let cc_units = crate::voice_rack::template(&cc_group, 48_000);
        assert!(cc_units.is_empty(), "CC-only Eq should leave voice_rack");
        assert_eq!(split(&cc_group, &cc_units), Some(0));

        // Velocity-modulated Eq stays per-voice.
        let mut vel_group = Group::standard();
        vel_group.inserts = vec![None; 8];
        vel_group.inserts[0] = eq;
        vel_group.mods.push(ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Velocity,
                ir::ParamAddr::EqBandGain { insert: 0, band: 0 },
                6.0,
            ),
        });
        let vel_units = crate::voice_rack::template(&vel_group, 48_000);
        assert_eq!(vel_units.len(), 1, "Velocity Eq must remain per-voice");
        assert_eq!(split(&vel_group, &vel_units), None);
    }

    #[test]
    fn wet_recognises_notches_ensemble_comb_bank_and_clipper() {
        let fx = |kind| {
            Some(ir::Effect {
                kind,
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })
        };
        let cases = [
            ir::EffectKind::Notches(ir::Notches {
                stages: 4,
                hz: 600.0,
                octaves: 2.0,
                spread: 0.5,
                spread_swing: 0.0,
                spread_limit: 1.0,
                feedback: 0.4,
                loop_width: 1.0,
                loop_top: 1.0,
                rounding: 0.0,
                depth: 0.7,
                warp: 0.0,
                phase: 0.25,
                mix: 0.5,
                low_cut_hz: 20.0,
                internal_hz: 48_000.0,
                rate: ir::Rate::Hz(0.5),
                polarity: ir::Polarity::Normal,
            }),
            ir::EffectKind::Ensemble(ir::Ensemble {
                voices: ir::Shared::Owned(std::sync::Arc::new(ir::EnsembleVoices {
                    delay: [0.008; ir::ENSEMBLE_VOICES],
                    rate: [0.6; ir::ENSEMBLE_VOICES],
                    start: [0.0; ir::ENSEMBLE_VOICES],
                    bend: [0.0; ir::ENSEMBLE_VOICES],
                    wobble_rate: [0.0; ir::ENSEMBLE_VOICES],
                    wobble: [0.0; ir::ENSEMBLE_VOICES],
                    smooth_hz: [20.0; ir::ENSEMBLE_VOICES],
                    filter: [ir::Section::IDENTITY; ir::ENSEMBLE_VOICES],
                })),
                span: 0.02,
                hz: 0.6,
                sweep: 0.5,
                levels: [0.5; ir::ENSEMBLE_VOICES],
                angles: [0.0; ir::ENSEMBLE_VOICES],
                scatter: [0.0; ir::ENSEMBLE_VOICES],
                feedback: 0.2,
                polarity: ir::Polarity::Normal,
                input: 1.0,
                wet: 0.5,
                direct: 0.5,
                shelf: ir::Section::IDENTITY,
            }),
            ir::EffectKind::CombBank(ir::CombBank {
                root_hz: 220.0,
                lowest_hz: 20.0,
                feedback: 0.5,
                voices: 4.0,
                damping: 0.5,
                depth: 0.3,
                offset: 0.0,
                scan_depth: 0.0,
                width: 1.0,
                mix: 0.5,
                ratio: [1.0; 4],
                detune: [0.0; 4],
                rate: ir::Rate::Hz(0.3),
                polarity: ir::Polarity::Normal,
                mode: ir::CombMode::Standard,
                scan_shape: ir::ScanShape::Triangle,
            }),
            ir::EffectKind::Clipper(ir::Clipper {
                drive: 4.0,
                limit: 0.8,
                tone_hz: 3000.0,
                coupling_hz: 80.0,
                saturation: 0.6,
                slope: 1.0,
                asymmetry: 0.1,
                dc_hz: 15.0,
                mono: false,
            }),
        ];
        for kind in cases {
            let mut g = Group::standard();
            g.amp_split = 0;
            g.inserts = vec![fx(kind.clone())];
            assert_eq!(split(&g, &[]), Some(0), "dropped wet kind: {kind:?}");
        }
    }

    #[test]
    fn non_voice_rack_wet_before_voice_rack_drive_is_not_skipped() {
        let mut g = Group::standard();
        g.amp_split = 4;
        g.inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::Limiter(ir::Limiter {
                    release_ms: 50.0,
                    ceiling_db: -1.0,
                    ..ir::Limiter::PEAK
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::Clipper(ir::Clipper {
                    drive: 4.0,
                    limit: 0.7,
                    tone_hz: 4000.0,
                    coupling_hz: 80.0,
                    saturation: 0.5,
                    slope: 1.0,
                    asymmetry: 0.0,
                    dc_hz: 15.0,
                    mono: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
        ];
        let units = crate::voice_rack::template(&g, 48_000);
        // Slot 0 (Limiter) cannot run per-voice, so VoiceRack stops at 0
        // and GroupRacks runs slot 0 then slot 1 in exact slot order.
        assert!(units.is_empty(), "slot 1 must not jump ahead of slot 0");
        assert_eq!(split(&g, &units), Some(0));
    }

    #[test]
    fn bypassed_unsupported_wet_before_drive_keeps_group_rack_and_preserves_filter_fast_path() {
        // Case 1: Bypassed Limiter (wet, !supported) at slot 0 before Overdrive at slot 1.
        // Slot 1 must NOT jump into voice_rack, and split must start at 0 so un-bypassing
        // slot 0 later via script runs Limiter -> Overdrive in exact slot order.
        let mut g = Group::standard();
        g.amp_split = 4;
        g.inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::Limiter(ir::Limiter {
                    release_ms: 50.0,
                    ceiling_db: -1.0,
                    ..ir::Limiter::PEAK
                }),
                bypass: true,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::Overdrive(ir::Overdrive {
                    split_hz: [200.0, 1000.0, 4000.0],
                    smooth_hz: [2000.0, 4000.0, 8000.0],
                    drive: 0.7,
                    mix: 1.0,
                    level: 1.0,
                    curve: std::borrow::Cow::Borrowed(&[]),
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
        ];
        let units = crate::voice_rack::template(&g, 48_000);
        assert!(
            units.is_empty(),
            "Overdrive must not jump ahead of initially-bypassed Limiter"
        );
        assert_eq!(split(&g, &units), Some(0));

        // Case 2: Modulated LP2 filter at slot 0 (Afflatus voice-rack fast path) followed by
        // initially-bypassed Limiter at slot 1 keeps slot 0 in voice_rack and splits at 1.
        let mut g2 = Group::standard();
        g2.amp_split = 4;
        g2.inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::Filter(ir::Filter {
                    hz: 1200.0,
                    ..ir::Filter::default()
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            g.inserts[0].clone(),
        ];
        g2.mods.push(ir::Mod {
            name: String::new(),
            slot: 0,
            target: 0,
            bypass: false,
            route: ir::ModRoute::new(
                ir::Source::Velocity,
                ir::ParamAddr::FilterCutoff { insert: 0 },
                0.5,
            ),
        });
        let units2 = crate::voice_rack::template(&g2, 48_000);
        assert_eq!(units2.len(), 1);
        assert_eq!(
            crate::voice_rack::single_lp_simd_stages(&units2, &g2.inserts, g2.amp_split),
            1,
            "Afflatus single-LP2 SIMD fast path must remain intact"
        );
        assert_eq!(split(&g2, &units2), Some(1));
    }
}
