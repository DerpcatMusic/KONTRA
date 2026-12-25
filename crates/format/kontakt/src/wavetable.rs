//! A Kontakt wavetable group (source mode 9) as the model's wavetable.

use kontra_format::Notes;
use kontra_ir::{self as ir, FormShaper, Side, Warp, WarpShape};
use kontra_law::kontakt::{INHARMONIC_RANGE, MOD_FM_HZ, MOD_TUNE_RANGE};
use ni_file::kontakt::objects::WavetableSource;

/// The source's table, forms, start phase, inharmonic stretch and mod
/// oscillator. The oscillator plays a sine whatever its saved wave.
pub(crate) fn wavetable(source: &WavetableSource, group: &str, notes: &mut Notes) -> ir::Wavetable {
    let unit = |v: f32| {
        if v.is_finite() {
            v.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let mut warp = |form: u32, amount: f32| {
        let kind = form.checked_sub(1);
        let shape = kind.and_then(shape);
        if shape.is_none() {
            notes.add(
                ir::Impact::Audible,
                "wavetable phase form",
                format!("{group}: {form}"),
            );
        }
        Warp {
            shape: shape.unwrap_or(WarpShape::Off),
            shaper: kind.map_or(FormShaper::Off, shaper),
            amount: unit(amount),
        }
    };
    let warps = [
        warp(source.form_type, source.form1),
        warp(source.form2_type, source.form2),
    ];
    kontra_law::record(|| kontra_law::Application {
        id: kontra_law::LawId("kontakt.wavetable.v1"),
        location: format!("groups/{group}/wavetable"),
        input: format!(
            "mod type={} wave={} amount={} tune={}, inharmonic={}:{}",
            source.mod_type,
            source.mod_wave,
            source.mod_amount,
            source.mod_tune,
            source.inharmonic_enabled,
            source.inharmonic
        ),
        output: String::new(),
    });
    // The reader's names are swapped: `mod_wave` holds the type and
    // `mod_type` the wave (probes saved with type FM1/FM2 and wave sine read
    // wave=1/2, type=0); the tune is in octaves (+5 st reads 0.41666). The
    // record has no tune unit: a saved tune reads in semitones.
    let kind = mod_kind(source.mod_wave);
    if kind.is_none() {
        notes.add(ir::Impact::Audible, "wavetable modulation", group);
    }
    let mod_tune = if source.mod_tune.is_finite() {
        ((12.0 * source.mod_tune + 36.0) / 72.0).clamp(0.0, 1.0)
    } else {
        0.5
    };
    ir::Wavetable {
        position: unit(source.position),
        phase: unit(source.phase),
        phase_random: unit(source.phase_random),
        gain: LEVEL,
        inharmonic: ir::Inharmonic {
            on: source.inharmonic_enabled,
            amount: unit(source.inharmonic),
            range: INHARMONIC_RANGE,
        },
        modosc: ir::ModOsc {
            kind: kind.unwrap_or(ir::ModOscKind::Off),
            amount: unit(source.mod_amount),
            tune: mod_tune,
            tune_range: MOD_TUNE_RANGE,
            fm_hz: MOD_FM_HZ,
            wave: wave_of(source.mod_type),
            unit: ir::TuneUnit::Semitones,
        },
        // The record holds 1..=4, taken as LOFI..BEST (the default group saves 3, High).
        quality: ir::Quality::from_index(i32::try_from(source.quality).unwrap_or(0) - 1)
            .unwrap_or_default(),
        warps,
    }
}

/// The mod oscillator wave a saved id names: `$NI_WT_MOD_WAVE_*` 0..=8 (sine,
/// triangle, TX2..TX8); the record allows up to 12, which Kontakt's own list
/// does not name: they play as the sine.
fn wave_of(id: u32) -> u8 {
    u8::try_from(id).ok().filter(|&w| w <= 8).unwrap_or(0)
}

/// Kontakt plays a wavetable group 6.9 dB below the same cycles in sampler
/// mode, whatever their level: measured on an oracle probe, a 0.5 saw and a
/// 0.25 sine, each −6.9 dB against ours at unity.
const LEVEL: f32 = 0.45;

/// The wavetable value a modulation target moves: Kontakt adds the routes
/// to it in its 0..=1 units and clamps the sum every 32 frames
/// (`fminf`/`fmaxf` at [ref]..[ref], targets +0x10260/4/74).
pub(crate) fn target(param: &str) -> Option<ir::TableValue> {
    Some(match param {
        "wavetablePosition" => ir::TableValue::Position,
        "warpFactor" => ir::TableValue::Warp(0),
        "warpFactor2" => ir::TableValue::Warp(1),
        "wavetableInharmonic" => ir::TableValue::Inharmonic,
        "wavetableModAmount" => ir::TableValue::ModAmount,
        "wavetableModFrequency" => ir::TableValue::ModTune,
        _ => return None,
    })
}

/// The mod oscillator kind of each `$NI_WT_MOD_TYPE_*` value (OFF 0, FM1 1,
/// FM2 2, FM3 3, RM 4, MIX 5, PM1 6, PM2 7, PM3 8, BLEND 9), a script's
/// `$ENGINE_PAR_WT_MOD_TYPE` and the saved type alike. Every type but BLEND
/// (a guess) renders as Kontakt does at amount ¼ on a sine probe
/// (scratch/laneDSP/b8 mo2_case*, partials within 1 dB; FM3's pitch pull
/// 303 Hz vs 307): FM1 moves the table's frequency, FM2 sounds the
/// oscillator moved by the table, FM3 and PM3 feed the table back, PM1 and
/// PM2 (without forms) move its phase, RM scales by 1 − A.
#[must_use]
pub fn mod_kinds() -> Vec<Option<ir::ModOscKind>> {
    (0..10).map(mod_kind).collect()
}

fn mod_kind(kind: u32) -> Option<ir::ModOscKind> {
    use ir::ModOscKind as K;
    Some(match kind {
        0 => K::Off,
        1 => K::Fm,
        2 => K::FmBy,
        3 => K::FmFeedback,
        4 => K::Ring,
        5 => K::Mix,
        6 => K::Pm,
        7 => K::PmPost,
        8 => K::PmFeedback,
        9 => K::Blend,
        _ => return None,
    })
}

/// The warp and shaper of each `$NI_WT_FORM_*` value, a script's form mode:
/// the KSP values are the kinds below (LINEAR 0, SATURATE 18, WRAP 27).
#[must_use]
pub fn warp_modes() -> Vec<Option<(WarpShape, FormShaper)>> {
    (0..=33).map(|k| shape(k).map(|s| (s, shaper(k)))).collect()
}

/// Kontakt's phase forms, numbered as its phase routine
/// switches on them: one less than the saved form.
fn shape(kind: u32) -> Option<WarpShape> {
    let skew = |reach, side| WarpShape::Skew { reach, side };
    Some(match kind {
        0 => WarpShape::Off,
        // SYNC1..SYNC3 (1..=3) and SYNC4..SYNC6 (24..=26) share the identical
        // `Sync` phase warp in Kontakt 8.13.1 and are differentiated by their
        // post-read windowing shaper in `shaper()` below (Off, Edges, Window,
        // Arch, Peak, Fall).
        1..=3 | 24..=26 => WarpShape::Sync,
        // SATURATE (18), FOLD (19), 2/4/6/8 BLINDS (20..=23), and WRAP (27)
        // leave read phase unwarped (`Off`) and operate on the read sample
        // amplitude in `shaper()` below.
        18..=23 | 27 => WarpShape::Off,
        4 => WarpShape::Cosine,
        5 => WarpShape::Arcsine,
        6 => WarpShape::CosineArcsine,
        7 => WarpShape::Pulse,
        8 => skew(0.9, Side::Minus),
        9 => skew(0.9, Side::Plus),
        10 => skew(0.9, Side::Both),
        11 => WarpShape::Flip,
        12 => WarpShape::Mirror,
        13 => WarpShape::Quantize,
        14 => skew(0.98, Side::Minus),
        15 => skew(0.98, Side::Plus),
        16 => skew(0.98, Side::Both),
        17 => WarpShape::Seesaw,
        28 => WarpShape::Exp,
        29 => WarpShape::Log,
        30 => WarpShape::LogExp,
        31 => WarpShape::Bend { side: Side::Minus },
        32 => WarpShape::Bend { side: Side::Plus },
        33 => WarpShape::Bend { side: Side::Both },
        _ => return None,
    })
}

/// What each form does to the level read, numbered as Kontakt's shaper
/// switches on them, after both phase warps.
fn shaper(kind: u32) -> FormShaper {
    match kind {
        2 => FormShaper::Edges,
        3 => FormShaper::Window,
        18 => FormShaper::Saturate,
        19 => FormShaper::Fold,
        20 => FormShaper::Blinds(2),
        21 => FormShaper::Blinds(4),
        22 => FormShaper::Blinds(6),
        23 => FormShaper::Blinds(8),
        24 => FormShaper::Arch,
        25 => FormShaper::Peak,
        26 => FormShaper::Fall,
        27 => FormShaper::Wrap,
        _ => FormShaper::Off,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_six_conflux_wavetable_targets() {
        let cases = [
            ("wavetablePosition", ir::TableValue::Position),
            ("warpFactor", ir::TableValue::Warp(0)),
            ("warpFactor2", ir::TableValue::Warp(1)),
            ("wavetableInharmonic", ir::TableValue::Inharmonic),
            ("wavetableModAmount", ir::TableValue::ModAmount),
            ("wavetableModFrequency", ir::TableValue::ModTune),
        ];
        for (name, want) in cases {
            assert_eq!(target(name), Some(want), "{name}");
        }
        assert_eq!(target("unknown"), None);
    }

    #[test]
    fn sanitizes_non_finite_and_out_of_range_source_values() {
        let src = WavetableSource {
            common: [0; 30],
            position: f32::NAN,
            phase: f32::INFINITY,
            phase_random: -0.5,
            form1: 2.0,
            form2: f32::NEG_INFINITY,
            form_type: 1,
            form2_type: 1,
            inharmonic_enabled: true,
            inharmonic: f32::NAN,
            mod_type: 0,
            mod_wave: 1,
            mod_amount: 1.5,
            mod_tune: f32::NAN,
            quality: 3,
            unknown_tail: [0; 16],
        };
        let mut notes = Notes::default();
        let wt = wavetable(&src, "WT", &mut notes);
        assert_eq!(wt.position, 0.0);
        assert_eq!(wt.phase, 0.0);
        assert_eq!(wt.phase_random, 0.0);
        assert_eq!(wt.warps[0].amount, 1.0);
        assert_eq!(wt.warps[1].amount, 0.0);
        assert_eq!(wt.inharmonic.amount, 0.0);
        assert_eq!(wt.modosc.amount, 1.0);
        assert_eq!(wt.modosc.tune, 0.5);
    }

    #[test]
    fn kt09_pm1_and_pm2_map_to_distinct_pre_and_post_form_kinds() {
        let kinds = mod_kinds();
        assert_eq!(kinds[6], Some(ir::ModOscKind::Pm));
        assert_eq!(kinds[7], Some(ir::ModOscKind::PmPost));
    }

    #[test]
    fn all_34_kontakt_forms_map_to_distinct_warp_shaper_pairs() {
        let modes = warp_modes();
        assert_eq!(modes.len(), 34);
        let mut pairs = Vec::with_capacity(34);
        for (kind, mode) in modes.into_iter().enumerate() {
            let pair = mode.unwrap_or_else(|| panic!("form {kind} must map to Some"));
            assert!(
                !pairs.contains(&pair),
                "form {kind} collided with an earlier form: {pair:?}"
            );
            pairs.push(pair);
        }
        // Verify SYNC1..6 (1..=3, 24..=26) share Sync warp with distinct shapers.
        for (kind, want) in [
            (1, FormShaper::Off),
            (2, FormShaper::Edges),
            (3, FormShaper::Window),
            (24, FormShaper::Arch),
            (25, FormShaper::Peak),
            (26, FormShaper::Fall),
        ] {
            assert_eq!(pairs[kind], (WarpShape::Sync, want), "kind={kind}");
        }
        // Verify 18..=23 and 27 map to their amplitude shapers.
        for (kind, want) in [
            (18, FormShaper::Saturate),
            (19, FormShaper::Fold),
            (20, FormShaper::Blinds(2)),
            (21, FormShaper::Blinds(4)),
            (22, FormShaper::Blinds(6)),
            (23, FormShaper::Blinds(8)),
            (27, FormShaper::Wrap),
        ] {
            assert_eq!(pairs[kind], (WarpShape::Off, want), "kind={kind}");
        }
    }
}
