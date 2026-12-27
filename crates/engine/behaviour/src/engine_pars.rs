//! Live dynamics, filter ladder, voice-group, and MIDI channel parameter bindings.
//! Zero audio-thread allocations.

use kontra_ir as ir;

const PREFIX: &[u8] = b"$ENGINE_";

const fn fnv_step(mut h: u32, mut bytes: &[u8]) -> u32 {
    while let Some((&b, rest)) = bytes.split_first() {
        h ^= b.to_ascii_uppercase() as u32;
        h = h.wrapping_mul(0x0100_0193);
        bytes = rest;
    }
    h
}

#[must_use]
pub const fn par_hash(suffix: &[u8]) -> u32 {
    fnv_step(fnv_step(0x811c_9dc5u32, PREFIX), suffix)
}

pub const PAR_VOICE_GROUP: u32 = par_hash(b"PAR_VOICE_GROUP");
pub const PAR_COMP_LINK: u32 = par_hash(b"PAR_COMP_LINK");
pub const PAR_SCOMP_LINK: u32 = par_hash(b"PAR_SCOMP_LINK");
pub const PAR_FCOMP_LINK: u32 = par_hash(b"PAR_FCOMP_LINK");
pub const PAR_COMP_TYPE: u32 = par_hash(b"PAR_COMP_TYPE");
pub const PAR_FILTER_LADDER_HQ: u32 = par_hash(b"PAR_FILTER_LADDER_HQ");
pub const PAR_MIDI_CHANNEL: u32 = par_hash(b"PAR_MIDI_CHANNEL");

#[must_use]
pub const fn is_special_absent(key: u32, group: i32, group_count: usize) -> Option<bool> {
    if key == PAR_VOICE_GROUP {
        Some(group < 0 || group as usize >= group_count)
    } else if key == PAR_MIDI_CHANNEL {
        Some(false)
    } else {
        None
    }
}

/// Applies `COMP_LINK`, `COMP_TYPE`, or `FILTER_LADDER_HQ` directly to an `ir::Effect`.
pub fn set_effect_special(effect: &mut ir::Effect, key: u32, value: i32) -> bool {
    match (&mut effect.kind, key) {
        (ir::EffectKind::Compressor(c), PAR_COMP_LINK | PAR_SCOMP_LINK | PAR_FCOMP_LINK) => {
            c.link = value != 0;
            true
        }
        (ir::EffectKind::Compressor(c), PAR_COMP_TYPE) => {
            match value {
                1 => {
                    c.detector = ir::Detector::Enhanced;
                    c.knee_db = c.knee_db.max(3.0);
                }
                2 => {
                    c.detector = ir::Detector::Bus { auto_release: true };
                    c.knee_db = c.knee_db.max(6.0);
                }
                _ => {
                    c.detector = ir::Detector::Input;
                    c.knee_db = 0.0;
                }
            }
            true
        }
        (ir::EffectKind::Filter(f), PAR_FILTER_LADDER_HQ) => {
            f.ladder = if value != 0 {
                Some(match f.ladder {
                    Some(ir::Ladder::Explicit { taps, fat }) => ir::Ladder::Explicit { taps, fat },
                    Some(ir::Ladder::SallenKey { morph, curve }) => {
                        ir::Ladder::SallenKey { morph, curve }
                    }
                    Some(ir::Ladder::ZeroDelay(t)) => ir::Ladder::ZeroDelay(t),
                    _ => ir::Ladder::ZeroDelay(f.stages.max(1)),
                })
            } else {
                match f.ladder {
                    Some(ir::Ladder::ZeroDelay(_)) | Some(ir::Ladder::OnePole) | None => None,
                    other => other,
                }
            };
            true
        }
        _ => false,
    }
}

/// Reads `COMP_LINK`, `COMP_TYPE`, or `FILTER_LADDER_HQ` from an `ir::Effect`.
#[must_use]
pub fn get_effect_special(effect: &ir::Effect, key: u32) -> Option<i32> {
    match (&effect.kind, key) {
        (ir::EffectKind::Compressor(c), PAR_COMP_LINK | PAR_SCOMP_LINK | PAR_FCOMP_LINK) => {
            Some(i32::from(c.link))
        }
        (ir::EffectKind::Compressor(c), PAR_COMP_TYPE) => Some(match c.detector {
            ir::Detector::Enhanced => 1,
            ir::Detector::Bus { .. } => 2,
            _ => 0,
        }),
        (ir::EffectKind::Filter(f), PAR_FILTER_LADDER_HQ) => Some(i32::from(matches!(
            f.ladder,
            Some(
                ir::Ladder::ZeroDelay(_)
                    | ir::Ladder::Explicit { .. }
                    | ir::Ladder::SallenKey { .. }
            )
        ))),
        _ => None,
    }
}
