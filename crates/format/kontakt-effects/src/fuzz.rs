//! Stomp fuzz/distortion pedals: Fuzz (`0x6e`), Big Fuzz (`0x6f`), and Chainsaw (`0x77`).
//!
//! Each maps onto its dedicated IR stomp unit ([`ir::Fuzz`], [`ir::BigFuzz`], [`ir::Chainsaw`])
//! with independent Bass/Treble EQ shelves and full KSP `$ENGINE_PAR_*` knob coverage.

use kontra_ir as ir;

use crate::module::{MixMode, eq_db, ids, unit};

/// Fuzz (`0x6e`, v`0x10`, `$EFFECT_TYPE_FUZZ` = 59).
/// Binary layout (`k-stomps-b.md`): 3 floats (`amount`, `bass`, `treble`) + 1 bool (`mono`).
#[allow(clippy::module_inception)]
pub mod fuzz {
    use super::*;

    crate::define_effect! {
        struct Fuzz,
        init: INIT,
        id: ids::FUZZ,
        module_id: 0x6e,
        versions: (0x10, 0x10),
        name: "Fuzz",
        script_type: 59,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |f| {
            ir::EffectKind::Fuzz(ir::Fuzz {
                gain: unit(f.amount),
                tone: 0.75,
                bass_db: eq_db(f.bass, 12.0),
                treble_db: eq_db(f.treble, 12.0),
                bias: 0.0,
                level: 1.0,
                mix: 1.0,
                mono: f.mono,
            })
        },
        fields: [
            (amount: f32  = 0.5,   "$ENGINE_PAR_FUZZ_AMOUNT"),
            (bass:   f32  = 0.5,   "$ENGINE_PAR_FUZZ_BASS"),
            (treble: f32  = 0.5,   "$ENGINE_PAR_FUZZ_TREBLE"),
            (mono:   bool = false, "$ENGINE_PAR_FUZZ_MONO"),
        ]
    }
}

/// Big Fuzz (`0x6f`, v`0x10`, `$EFFECT_TYPE_BIGFUZZ` = 60).
/// Binary layout (`k-stomps-a.md`): 4 floats (`sustain`, `tone`, `bass`, `treble`) + 1 bool (`mono`).
pub mod big_fuzz {
    use super::*;

    crate::define_effect! {
        struct BigFuzz,
        init: INIT,
        id: ids::BIG_FUZZ,
        module_id: 0x6f,
        versions: (0x10, 0x10),
        name: "Big Fuzz",
        script_type: 60,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |b| {
            ir::EffectKind::BigFuzz(ir::BigFuzz {
                sustain: unit(b.sustain),
                tone: unit(b.tone),
                bass_db: eq_db(b.bass, 12.0),
                treble_db: eq_db(b.treble, 12.0),
                level: 1.0,
                mix: 1.0,
                bass_boost: false,
                mono: b.mono,
            })
        },
        fields: [
            (sustain: f32  = 0.5,   "$ENGINE_PAR_BIGFUZZ_SUSTAIN"),
            (tone:    f32  = 0.5,   "$ENGINE_PAR_BIGFUZZ_TONE"),
            (bass:    f32  = 0.5,   "$ENGINE_PAR_BIGFUZZ_BASS"),
            (treble:  f32  = 0.5,   "$ENGINE_PAR_BIGFUZZ_TREBLE"),
            (mono:    bool = false, "$ENGINE_PAR_BIGFUZZ_MONO"),
        ]
    }
}

/// Chainsaw (`0x77`, v`0x10`, `$EFFECT_TYPE_CHAINSAW` = 68).
/// Binary layout (`k-stomps-a.md`): 4 floats (`distortion`, `low`, `high`, `level`) + 1 bool (`mono`).
pub mod chainsaw {
    use super::*;

    crate::define_effect! {
        struct Chainsaw,
        init: INIT,
        id: ids::CHAINSAW,
        module_id: 0x77,
        versions: (0x10, 0x10),
        name: "Chainsaw",
        script_type: 68,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |c| {
            ir::EffectKind::Chainsaw(ir::Chainsaw {
                drive: unit(c.distortion),
                low: unit(c.low),
                high: unit(c.high),
                level: unit(c.level),
                mix: 1.0,
                mono: c.mono,
            })
        },
        fields: [
            (distortion: f32  = 0.5,   "$ENGINE_PAR_CS_DISTORTION"),
            (low:        f32  = 0.5,   "$ENGINE_PAR_CS_LOW"),
            (high:       f32  = 0.5,   "$ENGINE_PAR_CS_HIGH"),
            (level:      f32  = 0.5,   "$ENGINE_PAR_CS_LEVEL"),
            (mono:       bool = false, "$ENGINE_PAR_CS_MONO"),
        ]
    }
}

/// All KSP `$ENGINE_PAR_*` rows for Fuzz, Big Fuzz, and Chainsaw.
#[must_use]
pub fn rows() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    let mut out = Vec::with_capacity(14);
    out.extend(fuzz::rows());
    out.extend(big_fuzz::rows());
    out.extend(chainsaw::rows());
    out
}
