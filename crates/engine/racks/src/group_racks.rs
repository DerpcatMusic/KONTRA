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

/// The first slot the group's sum runs, when an active wet slot sits at or
/// after it.
pub fn split(group: &Group, units: &[Unit]) -> Option<usize> {
    let after_units = units
        .iter()
        .map(|u| usize::from(u.insert) + 1)
        .max()
        .unwrap_or(0);
    let amp_split = group.amp_split_index();
    let has_wet =
        |slice: &[Option<ir::Effect>]| slice.iter().flatten().any(|e| !e.bypass && wet(&e.kind));
    if after_units < amp_split
        && has_wet(
            group
                .inserts
                .get(after_units..amp_split)
                .unwrap_or_default(),
        )
    {
        return Some(after_units);
    }
    let post = after_units.max(amp_split);
    has_wet(group.inserts.get(post..).unwrap_or_default()).then_some(post)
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
}
