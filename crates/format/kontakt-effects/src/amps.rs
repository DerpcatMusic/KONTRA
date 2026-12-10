//! Amplifier models: Twang (`0x23`), Jump (`0x4d`), Van51 (`0x52`), AC Box
//! (`0x53`), Hot Solo (`0x54` v`0x10`), Bass Invader (`0x54` v`0x51..=0x52`),
//! and Bass Pro (`0x61`), mapped onto [`ir::AmpStack`].

use kontra_ir as ir;

use crate::module::{Cursor, MixMode, eq_db, exp_range, ids, unit};

pub(crate) const fn base_amp(voicing: ir::AmpVoicing) -> ir::AmpStack {
    ir::AmpStack {
        voicing,
        preamp_gain: 1.0,
        alt_preamp_gain: 0.0,
        drive: 0.35,
        master: 1.0,
        high_gain: false,
        bright: false,
        low_boost: false,
        high_boost: false,
        bass_db: 0.0,
        mid_db: 0.0,
        mid_hz: 650.0,
        treble_db: 0.0,
        presence_db: 0.0,
        resonance_db: 0.0,
        tone_cut_hz: 18_000.0,
        tremolo_hz: 4.0,
        tremolo_depth: 0.0,
        geq_enabled: false,
        geq_db: [0.0; 9],
        geq_gain_db: 0.0,
        mono: false,
    }
}

/// Twang (`0x23`, v`0x50`/`0x51`, `$EFFECT_TYPE_TWANG` = 23).
/// Version `0x50` stores `mono` inverted (`mono ^ 1`); `0x51` stores `mono` directly.
pub mod twang {
    use super::*;

    crate::define_effect! {
        struct Twang,
        init: INIT,
        id: ids::TWANG,
        module_id: 0x23,
        versions: (0x50, 0x51),
        name: "Twang",
        script_type: 23,
        mix: MixMode::InPlace,
        build: |s| ir::EffectKind::AmpStack(amp(s)),
        fields: [
            (volume: f32  = 0.5,   "$ENGINE_PAR_TW_VOLUME"),
            (treble: f32  = 0.5,   "$ENGINE_PAR_TW_TREBLE"),
            (mid:    f32  = 0.5,   "$ENGINE_PAR_TW_MID"),
            (bass:   f32  = 0.5,   "$ENGINE_PAR_TW_BASS"),
            (bright: bool = false, "$ENGINE_PAR_TW_BRIGHT"),
            (mono:   bool = false, "$ENGINE_PAR_TW_MONO"),
        ]
    }

    #[must_use]
    pub fn saved(version: u16, public: &[u8]) -> Option<Twang> {
        if !matches!(version, 0x50 | 0x51) {
            return None;
        }
        let mut cur = Cursor::new(public);
        let volume = cur.f32()?;
        let treble = cur.f32()?;
        let mid = cur.f32()?;
        let bass = cur.f32()?;
        let bright = cur.bool()?;
        let raw_mono = cur.bool()?;
        Some(Twang {
            volume,
            treble,
            mid,
            bass,
            bright,
            mono: if version == 0x50 { !raw_mono } else { raw_mono },
        })
    }

    #[must_use]
    pub fn amp(s: Twang) -> ir::AmpStack {
        let vol = unit(s.volume);
        ir::AmpStack {
            preamp_gain: 1.70 * 15.0f32.powf(vol - 0.5),
            drive: vol,
            master: 1.0,
            bright: s.bright,
            bass_db: eq_db(s.bass, 7.5),
            mid_db: eq_db(s.mid, 8.0),
            mid_hz: 600.0,
            treble_db: eq_db(s.treble, 9.0),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::CleanCombo)
        }
    }
}

/// Jump (`0x4d`, v`0x10`, `$EFFECT_TYPE_JUMP` = 31).
pub mod jump {
    use super::*;

    crate::define_effect! {
        struct Jump,
        init: INIT,
        id: ids::JUMP,
        module_id: 0x4d,
        versions: (0x10, 0x10),
        name: "Jump",
        script_type: 31,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |s| ir::EffectKind::AmpStack(amp(s)),
        fields: [
            (preamp:   f32  = 0.5,   "$ENGINE_PAR_JMP_PREAMP"),
            (master:   f32  = 0.5,   "$ENGINE_PAR_JMP_MASTER"),
            (presence: f32  = 0.5,   "$ENGINE_PAR_JMP_PRESENCE"),
            (treble:   f32  = 0.5,   "$ENGINE_PAR_JMP_TREBLE"),
            (mid:      f32  = 0.5,   "$ENGINE_PAR_JMP_MID"),
            (bass:     f32  = 0.5,   "$ENGINE_PAR_JMP_BASS"),
            (higain:   bool = false, "$ENGINE_PAR_JMP_HIGAIN"),
            (mono:     bool = false, "$ENGINE_PAR_JMP_MONO"),
        ]
    }

    #[must_use]
    pub fn amp(s: Jump) -> ir::AmpStack {
        let pre = unit(s.preamp);
        let mst = unit(s.master);
        ir::AmpStack {
            preamp_gain: 0.097 * 25.0f32.powf(pre - 0.5),
            drive: pre,
            master: 2.0 * mst,
            high_gain: s.higain,
            bass_db: eq_db(s.bass, 4.0),
            mid_db: eq_db(s.mid, 6.0),
            mid_hz: 800.0,
            treble_db: eq_db(s.treble, 4.0),
            presence_db: eq_db(s.presence, 6.0),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::BritishHighGain)
        }
    }
}

/// Van51 (`0x52`, v`0x10`, `$EFFECT_TYPE_VAN51` = 32).
pub mod van51 {
    use super::*;

    crate::define_effect! {
        struct Van51,
        init: INIT,
        id: ids::VAN51,
        module_id: 0x52,
        versions: (0x10, 0x10),
        name: "Van51",
        script_type: 32,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |s| ir::EffectKind::AmpStack(amp(s)),
        fields: [
            (pregain_rhythm: f32  = 0.45,  "$ENGINE_PAR_V5_PREGAINRHYTHM"),
            (pregain_lead:   f32  = 0.65,  "$ENGINE_PAR_V5_PREGAINLEAD"),
            (bass:           f32  = 0.5,   "$ENGINE_PAR_V5_BASS"),
            (mid:            f32  = 0.5,   "$ENGINE_PAR_V5_MID"),
            (treble:         f32  = 0.5,   "$ENGINE_PAR_V5_TREBLE"),
            (postgain:       f32  = 0.5,   "$ENGINE_PAR_V5_POSTGAIN"),
            (resonance:      f32  = 0.5,   "$ENGINE_PAR_V5_RESONANCE"),
            (presence:       f32  = 0.5,   "$ENGINE_PAR_V5_PRESENCE"),
            (lead_channel:   bool = false, "$ENGINE_PAR_V5_LEADCHANNEL"),
            (higain:         bool = false, "$ENGINE_PAR_V5_HIGAIN"),
            (bright:         bool = false, "$ENGINE_PAR_V5_BRIGHT"),
            (crunch:         bool = false, "$ENGINE_PAR_V5_CRUNCH"),
            (mono:           bool = false, "$ENGINE_PAR_V5_MONO"),
        ]
    }

    #[must_use]
    pub fn amp(s: Van51) -> ir::AmpStack {
        let rhythm = unit(s.pregain_rhythm);
        let lead = unit(s.pregain_lead);
        let (active, alt) = if s.lead_channel {
            (lead, rhythm)
        } else {
            (rhythm, lead)
        };
        let channel_mult = if s.lead_channel { 3.8 } else { 1.0 };
        let post = unit(s.postgain);
        ir::AmpStack {
            preamp_gain: 16.0 * 8.0f32.powf(active - 0.5) * channel_mult,
            alt_preamp_gain: 16.0 * 8.0f32.powf(alt - 0.5),
            drive: active,
            master: 2.0 * post,
            high_gain: s.higain,
            bright: s.bright,
            low_boost: s.crunch,
            high_boost: s.lead_channel,
            bass_db: eq_db(s.bass, 6.0),
            mid_db: eq_db(s.mid, 7.0),
            mid_hz: 750.0,
            treble_db: eq_db(s.treble, 5.0),
            presence_db: eq_db(s.presence, 6.0),
            resonance_db: eq_db(s.resonance, 6.0),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::ModernHighGain)
        }
    }
}

/// AC Box (`0x53`, v`0x10`, `$EFFECT_TYPE_ACBOX` = 33).
pub mod ac_box {
    use super::*;

    crate::define_effect! {
        struct AcBox,
        init: INIT,
        id: ids::AC_BOX,
        module_id: 0x53,
        versions: (0x10, 0x10),
        name: "AC Box",
        script_type: 33,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |s| ir::EffectKind::AmpStack(amp(s)),
        fields: [
            (normal_volume:    f32  = 0.5,   "$ENGINE_PAR_AC_NORMALVOLUME"),
            (brilliant_volume: f32  = 0.5,   "$ENGINE_PAR_AC_BRILLIANTVOLUME"),
            (bass:             f32  = 0.5,   "$ENGINE_PAR_AC_BASS"),
            (treble:           f32  = 0.5,   "$ENGINE_PAR_AC_TREBLE"),
            (tone_cut:         f32  = 0.25,  "$ENGINE_PAR_AC_TONECUT"),
            (tremolo_speed:    f32  = 0.4,   "$ENGINE_PAR_AC_TREMOLOSPEED"),
            (tremolo_depth:    f32  = 0.0,   "$ENGINE_PAR_AC_TREMOLODEPTH"),
            (mono:             bool = false, "$ENGINE_PAR_AC_MONO"),
        ]
    }

    #[must_use]
    pub fn amp(s: AcBox) -> ir::AmpStack {
        let norm = unit(s.normal_volume);
        let brill = unit(s.brilliant_volume);
        let cut = unit(s.tone_cut);
        ir::AmpStack {
            preamp_gain: 0.2 + 1.2 * norm + 1.87 * 15.0f32.powf(brill - 0.5),
            alt_preamp_gain: brill,
            drive: (0.5 * norm + 0.5 * brill).clamp(0.0, 1.0),
            master: 1.0,
            bass_db: eq_db(s.bass, 6.0),
            mid_db: 0.0,
            mid_hz: 700.0,
            treble_db: eq_db(s.treble, 12.5),
            tone_cut_hz: exp_range(1.0 - cut, 1_080.0, 18_000.0),
            tremolo_hz: exp_range(s.tremolo_speed, 0.8, 12.0),
            tremolo_depth: unit(s.tremolo_depth),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::ClassACombo)
        }
    }
}

/// Hot Solo (`0x54`, v`0x10` only, `$EFFECT_TYPE_HOTSOLO` = 34).
pub mod hot_solo {
    use super::*;

    crate::define_effect! {
        struct HotSolo,
        init: INIT,
        id: ids::HOT_SOLO,
        module_id: 0x54,
        versions: (0x10, 0x10),
        name: "Hot Solo",
        script_type: 34,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |s| ir::EffectKind::AmpStack(amp(s)),
        fields: [
            (pre_normal:    f32  = 0.45,  "$ENGINE_PAR_HS_PRENORMAL"),
            (pre_overdrive: f32  = 0.65,  "$ENGINE_PAR_HS_PREOVERDRIVE"),
            (master:        f32  = 0.5,   "$ENGINE_PAR_HS_MASTER"),
            (presence:      f32  = 0.5,   "$ENGINE_PAR_HS_PRESENCE"),
            (depth:         f32  = 0.5,   "$ENGINE_PAR_HS_DEPTH"),
            (treble:        f32  = 0.5,   "$ENGINE_PAR_HS_TREBLE"),
            (mid:           f32  = 0.5,   "$ENGINE_PAR_HS_MID"),
            (bass:          f32  = 0.5,   "$ENGINE_PAR_HS_BASS"),
            (overdrive:     bool = false, "$ENGINE_PAR_HS_OVERDRIVE"),
            (mono:          bool = false, "$ENGINE_PAR_HS_MONO"),
        ]
    }

    #[must_use]
    pub fn amp(s: HotSolo) -> ir::AmpStack {
        let norm = unit(s.pre_normal);
        let od = unit(s.pre_overdrive);
        let (active, alt) = if s.overdrive { (od, norm) } else { (norm, od) };
        let mst = unit(s.master);
        ir::AmpStack {
            preamp_gain: 4.58 * 6.0f32.powf(active - 0.5),
            alt_preamp_gain: 4.58 * 6.0f32.powf(alt - 0.5),
            drive: active,
            master: 2.0 * mst,
            high_gain: s.overdrive,
            bass_db: eq_db(s.bass, 6.0),
            mid_db: eq_db(s.mid, 6.0),
            mid_hz: 720.0,
            treble_db: eq_db(s.treble, 5.0),
            presence_db: eq_db(s.presence, 6.0),
            resonance_db: eq_db(s.depth, 4.0),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::LeadHighGain)
        }
    }
}

/// Bass Pro (`0x61`, v`0x10`, `$EFFECT_TYPE_BASSPRO` = 47).
pub mod bass_pro {
    use super::*;

    crate::define_effect! {
        struct BassPro,
        init: INIT,
        id: ids::BASS_PRO,
        module_id: 0x61,
        versions: (0x10, 0x10),
        name: "Bass Pro",
        script_type: 47,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |s| ir::EffectKind::AmpStack(amp(s)),
        fields: [
            (gain:       f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GAIN"),
            (bass:       f32  = 0.5,   "$ENGINE_PAR_BASSPRO_BASS"),
            (mid:        f32  = 0.5,   "$ENGINE_PAR_BASSPRO_MID"),
            (midfreq:    f32  = 0.5,   "$ENGINE_PAR_BASSPRO_MIDFREQ"),
            (treble:     f32  = 0.5,   "$ENGINE_PAR_BASSPRO_TREBLE"),
            (drive:      f32  = 0.35,  "$ENGINE_PAR_BASSPRO_DRIVE"),
            (master:     f32  = 0.5,   "$ENGINE_PAR_BASSPRO_MASTER"),
            (geq_40:     f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_40"),
            (geq_90:     f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_90"),
            (geq_180:    f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_180"),
            (geq_300:    f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_300"),
            (geq_500:    f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_500"),
            (geq_1k:     f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_1K"),
            (geq_2k:     f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_2K"),
            (geq_4k:     f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_4K"),
            (geq_10k:    f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_10K"),
            (geq_volume: f32  = 0.5,   "$ENGINE_PAR_BASSPRO_GEQ_VOLUME"),
            (ultra_lo:   bool = false, "$ENGINE_PAR_BASSPRO_ULTRALO"),
            (ultra_hi:   bool = false, "$ENGINE_PAR_BASSPRO_ULTRAHI"),
            (bright:     bool = false, "$ENGINE_PAR_BASSPRO_BRIGHT"),
            (geq:        bool = false, "$ENGINE_PAR_BASSPRO_GEQ"),
            (mono:       bool = false, "$ENGINE_PAR_BASSPRO_MONO"),
        ]
    }

    #[must_use]
    pub fn amp(s: BassPro) -> ir::AmpStack {
        let g = unit(s.gain);
        let mst = unit(s.master);
        let geq_bands = [
            s.geq_40, s.geq_90, s.geq_180, s.geq_300, s.geq_500, s.geq_1k, s.geq_2k, s.geq_4k,
            s.geq_10k,
        ];
        ir::AmpStack {
            preamp_gain: 2.71 * 5.0f32.powf(g - 0.5),
            drive: unit(s.drive),
            master: 2.0 * mst,
            bright: s.bright,
            low_boost: s.ultra_lo,
            high_boost: s.ultra_hi,
            bass_db: eq_db(s.bass, 10.0),
            mid_db: eq_db(s.mid, 10.0),
            mid_hz: exp_range(s.midfreq, 220.0, 3_000.0),
            treble_db: eq_db(s.treble, 10.0),
            geq_enabled: s.geq,
            geq_db: geq_bands.map(|b| eq_db(b, 12.0)),
            geq_gain_db: eq_db(s.geq_volume, 12.0),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::BassTube)
        }
    }
}

/// Bass Invader (`0x54`, v`0x51..=0x52`, `$EFFECT_TYPE_BASSINVADER` = 20).
/// Shares chunk id `0x54` with Hot Solo (v`0x10`); disambiguated by version.
pub mod bass_invader {
    use super::*;

    crate::define_effect! {
        struct BassInvader,
        init: INIT,
        id: ids::BASS_INVADER,
        module_id: 0x54,
        versions: (0x51, 0x52),
        name: "Bass Invader",
        script_type: 20,
        mix: MixMode::InPlace,
        build: |s| ir::EffectKind::AmpStack(amp(s)),
        fields: [
            (volume:      f32  = 0.5,   "$ENGINE_PAR_BASSINVADER_VOLUME"),
            (treble:      f32  = 0.5,   "$ENGINE_PAR_BASSINVADER_TREBLE"),
            (hi_mid:      f32  = 0.5,   "$ENGINE_PAR_BASSINVADER_HI_MID"),
            (lo_mid:      f32  = 0.5,   "$ENGINE_PAR_BASSINVADER_LO_MID"),
            (bass:        f32  = 0.5,   "$ENGINE_PAR_BASSINVADER_BASS"),
            (boost:       f32  = 0.35,  "$ENGINE_PAR_BASSINVADER_BOOST"),
            (master:      f32  = 0.5,   "$ENGINE_PAR_BASSINVADER_MASTER"),
            (lo_cut:      bool = false, "$ENGINE_PAR_BASSINVADER_LO_CUT"),
            (mid_contour: bool = false, "$ENGINE_PAR_BASSINVADER_MID_CONTOUR"),
            (hi_boost:    bool = false, "$ENGINE_PAR_BASSINVADER_HI_BOOST"),
            (mono:        bool = false, "$ENGINE_PAR_BASSINVADER_MONO"),
        ]
    }

    #[must_use]
    pub fn saved(version: u16, public: &[u8]) -> Option<BassInvader> {
        if !matches!(version, 0x51 | 0x52) {
            return None;
        }
        let mut cur = Cursor::new(public);
        Some(BassInvader {
            volume: cur.f32()?,
            treble: cur.f32()?,
            hi_mid: cur.f32()?,
            lo_mid: cur.f32()?,
            bass: cur.f32()?,
            boost: cur.f32()?,
            master: cur.f32()?,
            lo_cut: cur.bool()?,
            mid_contour: cur.bool()?,
            hi_boost: cur.bool()?,
            mono: if version >= 0x52 { cur.bool()? } else { false },
        })
    }

    #[must_use]
    pub fn amp(s: BassInvader) -> ir::AmpStack {
        let vol = unit(s.volume);
        let boost = unit(s.boost);
        let mid_mix = 0.5 * (unit(s.lo_mid) + unit(s.hi_mid));
        ir::AmpStack {
            preamp_gain: 2.2 * 6.0f32.powf(vol - 0.5),
            drive: (0.25 + 0.75 * boost).clamp(0.0, 1.0),
            master: 2.0 * unit(s.master),
            bright: s.hi_boost,
            low_boost: !s.lo_cut,
            high_boost: s.hi_boost,
            bass_db: eq_db(s.bass, 10.0) - if s.lo_cut { 4.0 } else { 0.0 },
            mid_db: eq_db(mid_mix, 10.0) - if s.mid_contour { 5.0 } else { 0.0 },
            mid_hz: 620.0,
            treble_db: eq_db(s.treble, 10.0),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::BassTube)
        }
    }
}

/// SuperFast 100 (`0x76`, v`0x10`, `$EFFECT_TYPE_SUPERFAST100` = 67) onto
/// [`ir::AmpStack`] (`AmpVoicing::HotSolo`).
pub mod superfast_100 {
    use super::*;

    crate::define_effect! {
        struct SuperFast100,
        init: INIT,
        id: ids::SUPERFAST_100,
        module_id: 0x76,
        versions: (0x10, 0x10),
        name: "SuperFast 100",
        script_type: 67,
        mix: MixMode::InPlace,
        saved: 0x10,
        build: |s| ir::EffectKind::Superfast100(effect(s)),
        fields: [
            (normal_gain: f32  = 0.5,   "$ENGINE_PAR_SF100_NORMAL_GAIN"),
            (od_gain:     f32  = 0.5,   "$ENGINE_PAR_SF100_OD_GAIN"),
            (bass:        f32  = 0.5,   "$ENGINE_PAR_SF100_BASS"),
            (mid:         f32  = 0.5,   "$ENGINE_PAR_SF100_MID"),
            (treble:      f32  = 0.5,   "$ENGINE_PAR_SF100_TREBLE"),
            (master:      f32  = 0.5,   "$ENGINE_PAR_SF100_MASTER"),
            (presence:    f32  = 0.5,   "$ENGINE_PAR_SF100_PRESENCE"),
            (depth:       f32  = 0.5,   "$ENGINE_PAR_SF100_DEPTH"),
            (overdrive:   bool = false, "$ENGINE_PAR_SF100_OVERDRIVE"),
            (crunch:      bool = false, "$ENGINE_PAR_SF100_CRUNCH"),
            (bright:      bool = false, "$ENGINE_PAR_SF100_BRIGHT"),
            (mono:        bool = false, "$ENGINE_PAR_SF100_MONO"),
        ]
    }

    /// Dedicated IR settings for SuperFast 100.
    #[must_use]
    pub fn effect(s: SuperFast100) -> ir::Superfast100 {
        let channel = if s.overdrive {
            ir::SuperfastChannel::Overdrive
        } else if s.crunch {
            ir::SuperfastChannel::Crunch
        } else {
            ir::SuperfastChannel::Normal
        };
        let gain = unit(if s.overdrive {
            s.od_gain
        } else {
            s.normal_gain
        });
        ir::Superfast100 {
            channel,
            gain,
            master: unit(s.master),
            bass_db: eq_db(s.bass, 10.0),
            mid_db: eq_db(s.mid, 10.0),
            treble_db: eq_db(s.treble, 10.0),
            presence_db: eq_db(s.presence, 8.0),
            depth_db: eq_db(s.depth, 8.0),
            output_db: 0.0,
            bright: s.bright,
            mono: s.mono,
        }
    }

    /// Physical IR settings for `s`.
    #[must_use]
    pub fn amp(s: SuperFast100) -> ir::AmpStack {
        let drive = unit(if s.overdrive {
            s.od_gain
        } else {
            s.normal_gain
        });
        let crunch_gain = if s.crunch { 1.4 } else { 1.0 };
        ir::AmpStack {
            preamp_gain: 2.3 * crunch_gain * 5.0f32.powf(drive - 0.5),
            drive,
            master: 2.0 * unit(s.master),
            bright: s.bright,
            high_gain: s.overdrive || s.crunch,
            bass_db: eq_db(s.bass, 10.0),
            mid_db: eq_db(s.mid, 10.0),
            mid_hz: 750.0,
            treble_db: eq_db(s.treble, 10.0) + if s.bright { 3.0 } else { 0.0 },
            presence_db: eq_db(s.presence, 8.0),
            resonance_db: eq_db(s.depth, 8.0),
            mono: s.mono,
            ..base_amp(ir::AmpVoicing::LeadHighGain)
        }
    }
}

/// All KSP knob rows for the eight amplifier modules.
#[must_use]
pub fn rows() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    let mut out = Vec::with_capacity(90);
    out.extend(twang::rows());
    out.extend(jump::rows());
    out.extend(van51::rows());
    out.extend(ac_box::rows());
    out.extend(hot_solo::rows());
    out.extend(bass_pro::rows());
    out.extend(bass_invader::rows());
    out.extend(superfast_100::rows());
    out
}

/// Fresh [`ir::SlotType`] entries for the six original script-loadable
/// amplifier modules (saved type indices are pinned; newer amps append in
/// `script_knobs::slot_types`).
#[must_use]
pub fn slot_types() -> Vec<ir::SlotType> {
    vec![
        twang::slot_type(),
        jump::slot_type(),
        van51::slot_type(),
        ac_box::slot_type(),
        hot_solo::slot_type(),
        bass_pro::slot_type(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twang_v50_inverts_mono_bit_and_v51_keeps_it() {
        let mut raw = Vec::new();
        for f in [0.4f32, 0.6, 0.5, 0.7] {
            raw.extend(f.to_le_bytes());
        }
        raw.extend([1u8, 0]);
        let old = twang::saved(0x50, &raw).unwrap();
        let new = twang::saved(0x51, &raw).unwrap();
        assert!(old.bright && old.mono && new.bright && !new.mono);
        // Hot Solo rejects Bass Invader versions (0x51/0x52).
        let hs_bytes = vec![0u8; 34];
        assert!(hot_solo::saved(0x10, &hs_bytes).is_some());
        assert!(hot_solo::saved(0x51, &hs_bytes).is_none());
    }
}
