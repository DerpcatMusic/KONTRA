//! The laws KSP's engine-parameter knobs go through.

use kontra_ir as ir;
use kontra_law::common::BIPOLAR;

macro_rules! unit_slots {
    ($($par:ident => $slot:expr),* $(,)?) => {
        [$( (concat!("$ENGINE_PAR_", stringify!($par)), ir::KnobTarget::Slot($slot), ir::Law::Linear { lo: 0.0, hi: 1.0 }) ),*]
    };
}

/// What KSP's `$ENGINE_PAR_*` knobs set (value ÷ 1e6 is the knob x), each
/// through Kontakt's law from the knob to the physical value: one row per
/// name; coupled modules contribute their rows directly.
pub(crate) fn script_knobs() -> Vec<(&'static str, ir::KnobTarget, ir::Law)> {
    const LFO_HZ: [f32; 2] = crate::laws::LFO_RATE_HZ;
    use ir::EffectParam as E;
    use ir::KnobTarget::{Effect, LfoPhase, LfoRate, LfoSteps, LfoWeight, LfoWidth, Slot, Speed};
    use ir::SlotKnob as S;
    let lin = |lo, hi| ir::Law::Linear { lo, hi };
    let exp = |lo, hi| ir::Law::Exp { lo, hi };
    let on = || ir::Law::Breakpoints([(0.0, 0.0, 0.0), (1e-6, 1.0, 0.0), (1.0, 1.0, 0.0)].into());
    let damping = || {
        ir::Law::Table(
            (0..=64u8)
                .map(|n| crate::drive::damping_hz(f32::from(n) / 64.0))
                .collect(),
        )
    };
    let tr_in =
        || ir::Law::Breakpoints([(0.0, -24.0, 0.0), (0.5, 0.0, 0.0), (1.0, 6.0, 0.0)].into());

    let mut rows: Vec<(&'static str, ir::KnobTarget, ir::Law)> = unit_slots! {
        CUTOFF => S::Cutoff,                 RESONANCE => S::Resonance,
        FREQ1 => S::BandHz(0),               BW1 => S::BandWidth(0),          GAIN1 => S::BandGain(0),
        FREQ2 => S::BandHz(1),               BW2 => S::BandWidth(1),          GAIN2 => S::BandGain(1),
        FREQ3 => S::BandHz(2),               BW3 => S::BandWidth(2),          GAIN3 => S::BandGain(2),
        RV_PREDELAY => S::ReverbPredelay,    RV_SIZE => S::ReverbSize,        RV_COLOUR => S::ReverbColour,
        RV_STEREO => S::ReverbStereo,        RV_DAMPING => S::ReverbDamping,
        DL_TIME => S::DelayTime,             DL_FEEDBACK => S::DelayFeedback,
        DL_PAN => S::DelayPan,               DL_DAMPING => S::DelayDamping,
        COMP_ATTACK => S::Attack,            COMP_DECAY => S::Release,
        SEQ_LF_GAIN => S::BandGain(0),       SEQ_LF_FREQ => S::BandHz(0),
        SEQ_LMF_GAIN => S::BandGain(1),      SEQ_LMF_FREQ => S::BandHz(1),    SEQ_LMF_Q => S::BandWidth(1),
        SEQ_HMF_GAIN => S::BandGain(2),      SEQ_HMF_FREQ => S::BandHz(2),    SEQ_HMF_Q => S::BandWidth(2),
        SEQ_HF_GAIN => S::BandGain(3),       SEQ_HF_FREQ => S::BandHz(3),
        SEQ_HP_FREQ => S::Knob(12),          SEQ_LP_FREQ => S::Knob(13),
        SCOMP_THRESHOLD => S::Threshold,     SCOMP_MAKEUP => S::Makeup,       SCOMP_MIX => S::Mix,
        FILTER_SHIFTB => S::StageShift(1),   FILTER_SHIFTC => S::StageShift(2),
        FILTER_RESB => S::StageResonance(1), FILTER_RESC => S::StageResonance(2),
        FILTER_TYPEA => S::StageMorph(0),    FILTER_TYPEB => S::StageMorph(1), FILTER_TYPEC => S::StageMorph(2),
        FILTER_BYPA => S::StageWet(0),       FILTER_BYPB => S::StageWet(1),    FILTER_BYPC => S::StageWet(2),
        FILTER_GAIN => S::OutputGain,
    }
    .into();

    rows.extend([
        (
            "$ENGINE_PAR_LIM_IN_GAIN",
            Effect(E::LimiterInput),
            lin(-24.0, 24.0),
        ),
        (
            "$ENGINE_PAR_LIM_RELEASE",
            Effect(E::LimiterRelease),
            ir::Law::Breakpoints(LIMITER_RELEASE_MS.into()),
        ),
        ("$ENGINE_PAR_SEQ_LF_BELL", Slot(S::BandBell(0)), on()),
        ("$ENGINE_PAR_SEQ_HF_BELL", Slot(S::BandBell(3)), on()),
        ("$ENGINE_PAR_SEQ_HP", Slot(S::Knob(14)), on()),
        ("$ENGINE_PAR_SEQ_LP", Slot(S::Knob(15)), on()),
        ("$ENGINE_PAR_SCOMP_RATIO", Slot(S::Ratio), six_steps()),
        ("$ENGINE_PAR_SCOMP_ATTACK", Slot(S::Attack), six_steps()),
        ("$ENGINE_PAR_SCOMP_RELEASE", Slot(S::Release), six_steps()),
        ("$ENGINE_PAR_SCOMP_LINK", Slot(S::Knob(6)), on()),
        ("$ENGINE_PAR_DL_TIME_UNIT", Slot(S::Knob(4)), lin(0.0, 1e6)),
        (
            "$ENGINE_PAR_GAIN",
            Effect(E::FilterGain),
            exp(0.125_892_54, 7.943_282),
        ),
        (
            "$ENGINE_PAR_BANDWIDTH",
            Effect(E::FilterBandwidth),
            lin(0.0, 6.0),
        ),
        (
            "$ENGINE_PAR_HP_RESONANCE",
            Effect(E::SecondaryResonance),
            lin(0.0, 1.0),
        ),
        (
            "$ENGINE_PAR_LP_RESONANCE",
            Effect(E::PrimaryResonance),
            lin(0.0, 1.0),
        ),
        ("$ENGINE_PAR_FILTER_FM", Effect(E::FilterFm), lin(0.0, 1.0)),
        (
            "$ENGINE_PAR_FILTER_FEEDBACK_TYPE",
            Effect(E::FilterFeedbackType),
            lin(0.0, 1e6),
        ),
        (
            "$ENGINE_PAR_FILTER_FEEDBACK",
            Effect(E::FilterFeedback),
            lin(0.0, 1.0),
        ),
        (
            "$ENGINE_PAR_FORMANT_TALK",
            Effect(E::FormantTalk),
            lin(0.0, 1.0),
        ),
        (
            "$ENGINE_PAR_FORMANT_SHARP",
            Effect(E::FormantSharp),
            lin(0.0, 1.0),
        ),
        (
            "$ENGINE_PAR_FORMANT_SIZE",
            Effect(E::FormantSize),
            lin(0.0, 1.0),
        ),
        ("$ENGINE_PAR_SHAPE", Effect(E::ShaperAmount), BIPOLAR),
        ("$ENGINE_PAR_DRIVE", Effect(E::ShaperAmount), lin(0.0, 1.0)),
        ("$ENGINE_PAR_DAMPING", Effect(E::ShaperLowpassHz), damping()),
        ("$ENGINE_PAR_BITS", Effect(E::CrushBits), lin(0.0, 16.0)),
        ("$ENGINE_PAR_FREQUENCY", Effect(E::CrushRate), lin(0.0, 1.0)),
        // The setter stores `65·x − 68` dB, in Kontakt dB as a saved one.
        (
            "$ENGINE_PAR_THRESHOLD",
            Effect(E::CompressorThreshold),
            lin(
                -68.0 * crate::laws::KONTAKT_DB,
                -3.0 * crate::laws::KONTAKT_DB,
            ),
        ),
        // The setter stores the slope `25^(−x)`, shown as `1:(1/r)`; load's `1/r`.
        (
            "$ENGINE_PAR_RATIO",
            Effect(E::CompressorRatio),
            exp(1.0, 25.0),
        ),
        (
            "$ENGINE_PAR_TR_ATTACK",
            Effect(E::TransientAttack),
            lin(-120.0, 120.0),
        ),
        (
            "$ENGINE_PAR_TR_SUSTAIN",
            Effect(E::TransientSustain),
            lin(-115.0, 115.0),
        ),
        ("$ENGINE_PAR_TR_INPUT", Effect(E::TransientGain), tr_in()),
        (
            "$ENGINE_PAR_INTMOD_FREQUENCY",
            LfoRate,
            exp(LFO_HZ[0], LFO_HZ[1]),
        ),
        (
            "$ENGINE_PAR_INTMOD_FREQUENCY",
            LfoSteps,
            exp(48.0 / LFO_HZ[0], 48.0 / LFO_HZ[1]),
        ),
        ("$ENGINE_PAR_INTMOD_PULSEWIDTH", LfoWidth, lin(0.05, 0.95)),
        ("$ENGINE_PAR_LFO_PHASE", LfoPhase, lin(0.0, 1.0)),
        ("$ENGINE_PAR_LFO_SINE", LfoWeight(0), BIPOLAR),
        ("$ENGINE_PAR_LFO_SAW", LfoWeight(1), BIPOLAR),
        ("$ENGINE_PAR_LFO_TRI", LfoWeight(2), BIPOLAR),
        ("$ENGINE_PAR_LFO_RECT", LfoWeight(3), BIPOLAR),
        ("$ENGINE_PAR_LFO_RAND", LfoWeight(4), BIPOLAR),
        ("$ENGINE_PAR_SPEED", Speed, crate::laws::speed()),
    ]);

    macro_rules! extend_modules {
        ($($m:ident),* $(,)?) => { $( rows.extend(crate::$m::rows()); )* };
    }
    rows.extend(crate::dynamics::feedback_rows());
    rows.extend(crate::impulse::script_knobs());
    extend_modules!(
        skreamer,
        tape,
        dstortion,
        supergt,
        phasis,
        choral,
        raum,
        wowflutter,
        flair,
        bite,
        freak,
        psyche,
        vibrato,
        replika,
        delays,
        rotator,
        mangling,
        ringmod,
        stereo_tune,
        cry_wah,
        twin_delay,
        plate_reverb,
        amps,
        cabinet,
        cat,
        skreamer_deluxe,
        kolor,
        dyx,
        ep_preamps,
        fuzz,
        reverb_delight,
        surround_panner,
    );
    rows.extend(crate::kolor::dirt::rows());
    rows.extend(crate::effects::live_rows());
    rows
}

/// One field a slot knob moves, and the law it moves it by.
pub(crate) type SlotKnob = (ir::SlotKnob, ir::EffectParam, ir::Law);

/// The cutoff and resonance knobs of filter `kind` through [`crate::laws::filter`].
pub(crate) fn filter_knobs(kind: i32, cutoff: f32, resonance: f32, gain: f32) -> Vec<SlotKnob> {
    use ir::EffectParam::{FilterDamping, FilterGain, FilterHz, FilterLastDamping};
    let filter = |u, r| crate::laws::filter(kind, u, r, gain).map(ir::EffectKind::Filter);
    let mut out = sampled(ir::SlotKnob::Cutoff, &[FilterHz], &|u| filter(u, resonance));
    // The last stage by position, so the knob follows a switch of shape.
    let stages = crate::laws::filter(kind, cutoff, resonance, gain).map_or(0, |f| f.stages);
    let mut fields = vec![FilterLastDamping, FilterGain];
    fields.extend((0..3).filter(|&n| n + 1 != stages).map(FilterDamping));
    out.extend(sampled(ir::SlotKnob::Resonance, &fields, &|r| {
        filter(cutoff, r)
    }));
    out
}

/// Filter shape `kind`'s own cutoff and resonance laws, built once for [`crate::laws::SWITCHABLE`].
pub(crate) fn shape_laws(kind: i32) -> std::sync::Arc<[SlotKnob]> {
    static LAWS: std::sync::LazyLock<Vec<(i32, std::sync::Arc<[SlotKnob]>)>> =
        std::sync::LazyLock::new(|| {
            crate::laws::SWITCHABLE
                .into_iter()
                .flatten()
                .chain(crate::laws::EXTRA_SWITCHABLE.iter().copied())
                .map(|k| (k, own_laws(k).into()))
                .collect()
        });
    LAWS.iter()
        .find(|(k, _)| *k == kind)
        .map_or_else(|| [].into(), |(_, laws)| laws.clone())
}

fn own_laws(kind: i32) -> Vec<SlotKnob> {
    use ir::EffectParam::{FilterDamping, FilterGain, FilterHz};
    use ir::SlotKnob::{Cutoff, Resonance};
    [
        (Cutoff, FilterHz),
        (Resonance, FilterDamping(0)),
        (Resonance, FilterDamping(1)),
        (Resonance, FilterDamping(2)),
        (Resonance, FilterGain),
    ]
    .into_iter()
    .filter_map(|(knob, field)| {
        let values: Option<Vec<f32>> = (0..=64u8)
            .map(|n| {
                let x = f32::from(n) / 64.0;
                let (u, r) = if knob == Cutoff { (x, 0.5) } else { (0.5, x) };
                let f = crate::laws::filter(kind, u, r, 0.0)?;
                field.field_mut(&mut ir::EffectKind::Filter(f)).copied()
            })
            .collect();
        Some((knob, field, ir::Law::Table(values?.into())))
    })
    .collect()
}

/// Compressor saved attack and release ms curves (probes/knob_save_laws.lua).
pub(crate) const COMP_ATTACK_MS: [(f32, f32, f32); 2] = [(0.0, 1.0, 5.811), (1.0, 1000.0, 0.0)];
pub(crate) const COMP_RELEASE_MS: [(f32, f32, f32); 2] = [(0.0, 50.0, 3.8734), (1.0, 2500.0, 0.0)];

/// The Compressor's attack and release knobs through [`crate::laws::compressor`].
pub(crate) fn compressor_knobs(mode: i32, saved: [f32; 4], link: bool) -> Vec<SlotKnob> {
    use ir::EffectParam::{CompressorAttack, CompressorRelease};
    let [t, r, a, rel] = saved;
    let ms = |points: [(f32, f32, f32); 2], x| ir::Law::Breakpoints(points.into()).eval(x);
    let comp = |a, rel| {
        Some(ir::EffectKind::Compressor(crate::laws::compressor(
            mode, t, r, a, rel, link,
        )))
    };
    let mut out = sampled(ir::SlotKnob::Attack, &[CompressorAttack], &|x| {
        comp(ms(COMP_ATTACK_MS, x), rel)
    });
    out.extend(sampled(ir::SlotKnob::Release, &[CompressorRelease], &|x| {
        comp(a, ms(COMP_RELEASE_MS, x))
    }));
    out
}

/// 1/2/3-band EQ saved Hz, octaves and dB laws (probes/eq_knob_laws.lua).
pub(crate) const EQ_SAVED: [ir::Law; 3] = [
    ir::Law::Exp {
        lo: 20.0,
        hi: 20_000.0,
    },
    ir::Law::Linear {
        lo: 1.0 / 3.0,
        hi: 3.0,
    },
    ir::Law::Linear {
        lo: -18.0,
        hi: 18.0,
    },
];

/// Each band's frequency, bandwidth and gain knobs through [`crate::laws::eq_band`].
pub(crate) fn eq_knobs(saved: &[[f32; 3]]) -> Vec<SlotKnob> {
    use ir::EffectParam::{BellGain, BellHz, BellQ};
    let mut out = Vec::new();
    for (n, band) in saved.iter().enumerate() {
        let Ok(b) = u8::try_from(n) else { break };
        let knobs = [
            (ir::SlotKnob::BandHz(b), BellHz(b)),
            (ir::SlotKnob::BandWidth(b), BellQ(b)),
            (ir::SlotKnob::BandGain(b), BellGain(b)),
        ];
        for ((knob, field), (k, law)) in knobs.into_iter().zip(EQ_SAVED.iter().enumerate()) {
            out.extend(sampled(knob, &[field], &|x| {
                let mut v = *band;
                *v.get_mut(k)? = law.eval(x);
                let [hz, octaves, db] = v;
                let mut bands = [ir::Bell::FLAT; 4];
                *bands.get_mut(n)? = crate::laws::eq_band(hz, octaves, db)?;
                Some(ir::EffectKind::Eq(bands))
            }));
        }
    }
    out
}

/// A new Solid Bus Comp's saved knobs (threshold, make-up, attack, release, ratio, mix).
pub(crate) const BUS_COMP_INIT: [f32; 6] = [0.5, 0.2, 0.5, 0.5, 0.5, 1.0];

/// Fresh Tape Saturator, DStortion and Supercharger GT records as their INIT presets save them.
#[rustfmt::skip]
static TAPE_INIT: [u8; 13] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x00];
#[rustfmt::skip]
static DSTORTION_INIT: [u8; 25] = [0x04, 0x56, 0xce, 0x3e, 0x00, 0x00, 0xc0, 0x3e, 0x29, 0x5c, 0x2f, 0x3f, 0x8d, 0x97, 0x0e, 0x3f, 0xe1, 0x7a, 0x34, 0x3f, 0x6d, 0xe7, 0xfb, 0x3e, 0x01];
#[rustfmt::skip]
static SUPERGT_INIT: [u8; 45] = [0x00, 0x00, 0x00, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x3f, 0xbc, 0xbb, 0xbb, 0x3e, 0x39, 0x8e, 0xe3, 0x3e, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00];

/// The types loaded from an INIT record: type id, module, version, record.
pub(crate) fn init_records() -> [(i32, u16, u16, &'static [u8]); 3] {
    [
        (26, 0x42, 0x10, &TAPE_INIT[..]),
        (36, 0x56, 0x10, &DSTORTION_INIT[..]),
        (46, 0x60, 0x51, &SUPERGT_INIT[..]),
    ]
}

/// The INIT Compressor: mode 0, −3 dB, ratio 1, 50 ms, 299.9 ms, linked.
const COMPRESSOR_INIT: [f32; 4] = [-3.0, 1.0, 50.0, 299.9];

pub fn slot_types() -> Vec<ir::SlotType> {
    let unit = |kind| ir::Effect {
        kind,
        bypass: false,
        output: 1.0,
        dry: 0.0,
    };
    let filter = crate::laws::filter(100, 0.0, 0.0, 0.0).map(|f| unit(ir::EffectKind::Filter(f)));
    let saved = [0.3656, 0.6201, 0.858].map(|x| {
        let [hz, octaves, db] = &EQ_SAVED;
        [hz.eval(x), octaves.eval(0.0625), db.eval(0.5)]
    });
    let mut bands = [ir::Bell::FLAT; 4];
    for (band, &[hz, octaves, db]) in bands.iter_mut().zip(&saved) {
        *band = crate::laws::eq_band(hz, octaves, db).unwrap_or(ir::Bell::FLAT);
    }
    let ty = |id, subtype, reads, effect, laws| ir::SlotType {
        id,
        subtype,
        reads,
        kind: if subtype { 7 } else { id },
        effect,
        laws,
        model: None,
    };
    let eq = Some(unit(ir::EffectKind::Eq(bands)));
    let clocked =
        |kind| crate::clocked::clocked(kind, 0.0, 0.0).map(|c| unit(ir::EffectKind::Clocked(c)));
    let versatile = Some(unit(ir::EffectKind::Cascade(crate::versatile::cascade(
        crate::versatile::DEFAULT,
    ))));
    let reverb = Some(ir::Effect {
        dry: 1.0,
        ..unit(ir::EffectKind::Reverb(crate::reverb::reverb(
            0,
            [0.5, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, 1.0],
        )))
    });
    let sends = Some(unit(ir::EffectKind::Sends([1.0; 8])));
    let replika = crate::replika::delay(crate::replika::INIT).map(|d| ir::Effect {
        dry: 1.0,
        ..unit(ir::EffectKind::Delay(d))
    });
    let bus_comp = Some(unit(ir::EffectKind::Compressor(
        crate::laws::bus_compressor(BUS_COMP_INIT, true).0,
    )));
    let mut shapes = crate::laws::filter_shapes().into_iter().map(|s| {
        ty(
            s.id,
            true,
            s.id,
            Some(unit(ir::EffectKind::Filter(s.filter))),
            s.laws,
        )
    });
    let pinned_shapes = crate::laws::SWITCHABLE.into_iter().flatten().count();

    // A saved project/preset names a loaded type by index here: new entries are appended, never inserted.
    let mut types = vec![
        ir::SlotType {
            model: Some(crate::solid_knobs::bus_model(BUS_COMP_INIT, true)),
            ..ty(29, false, 0, bus_comp, [].into())
        },
        ty(39, false, 0, reverb, [].into()),
        ty(11, false, 0, sends, [].into()),
        ir::SlotType {
            model: Some(crate::replika::model(crate::replika::INIT)),
            ..ty(
                40,
                false,
                0,
                replika,
                crate::replika::extra_knobs(crate::replika::INIT).into(),
            )
        },
        ty(0, false, 0, None, [].into()),
        ty(7, false, 100, filter, shape_laws(100)),
        ir::SlotType {
            model: Some(crate::effects::eq_init_model(&saved)),
            ..ty(24, true, 24, eq, eq_knobs(&saved).into())
        },
        ty(19, true, 19, versatile, crate::versatile::knobs().into()),
        ty(13, true, 13, clocked(13), crate::clocked::knobs().into()),
        ty(14, true, 14, clocked(14), crate::clocked::knobs().into()),
        ty(15, true, 15, clocked(15), crate::clocked::knobs().into()),
    ];
    types.extend(shapes.by_ref().take(pinned_shapes));
    types.push(ty(0, true, 0, None, [].into()));
    types.extend([
        crate::phasis::slot_type(),
        crate::choral::slot_type(),
        crate::flair::slot_type(),
        crate::raum::slot_type(),
        crate::wowflutter::slot_type(),
    ]);
    let [t, r, a, rel] = COMPRESSOR_INIT;
    let compressor = Some(unit(ir::EffectKind::Compressor(crate::laws::compressor(
        0, t, r, a, rel, true,
    ))));
    types.push(ir::SlotType {
        model: Some(crate::effects::compressor_init_model(t, r, a, rel)),
        ..ty(
            2,
            false,
            0,
            compressor,
            compressor_knobs(0, COMPRESSOR_INIT, true).into(),
        )
    });
    for (id, public, model) in [
        (26, &TAPE_INIT[..], crate::tape::model as fn(&[u8]) -> _),
        (36, &DSTORTION_INIT[..], crate::dstortion::model),
        (46, &SUPERGT_INIT[..], crate::supergt::model),
    ] {
        let model = model(public);
        let effect = model.as_ref().and_then(|m| m.build(&m.saved)).map(unit);
        types.push(ir::SlotType {
            model,
            ..ty(id, false, 0, effect, [].into())
        });
    }
    types.push(ir::SlotType {
        model: Some(crate::effects::distortion_init_model(0, 0.25, 0.0)),
        ..ty(
            10,
            false,
            0,
            crate::drive::distortion(0, 0.25, 0.0).map(unit),
            [].into(),
        )
    });
    types.push(ir::SlotType {
        model: Some(crate::effects::stereo_init_model(0.5, 0.0, false)),
        ..ty(
            9,
            false,
            0,
            Some(unit(ir::EffectKind::Stereo {
                width: 0.5,
                pan: 0.0,
            })),
            [].into(),
        )
    });
    let geq =
        crate::solid_knobs::solid_model_v11([0.5; 10], [false; 2], [0.0, 1.0], [false, false]);
    types.push(ir::SlotType {
        effect: geq.build(&geq.saved).map(unit),
        model: Some(geq),
        ..ty(28, false, 0, None, [].into())
    });
    let irc = Some(ir::Effect {
        dry: 1.0,
        ..unit(ir::EffectKind::Convolution {
            impulse: ir::Impulse::NONE,
        })
    });
    types.push(ty(19, false, 0, irc, [].into()));

    macro_rules! push_models {
        ($($m:ident($init:ident)),* $(,)?) => {
            $( types.push(crate::$m::MODULE.slot_type_model(crate::$m::model(crate::$m::$init))); )*
        };
    }
    push_models!(bite(FRESH), freak(FRESH), psyche(INIT), vibrato(INIT));
    types.push(crate::rotator::slot_type());
    types.extend(crate::mangling::slot_types());
    push_models!(
        ringmod(INIT),
        stereo_tune(INIT),
        cry_wah(INIT),
        twin_delay(INIT),
        plate_reverb(INIT)
    );
    types.extend(crate::amps::slot_types());
    push_models!(
        cabinet(INIT),
        cat(INIT),
        skreamer_deluxe(INIT),
        kolor(INIT),
        dyx(INIT)
    );
    types.push(crate::amps::bass_invader::slot_type());
    types.push(crate::kolor::dirt::slot_type());
    types.push(crate::amps::superfast_100::slot_type());
    types.push(crate::fuzz::chainsaw::slot_type());
    types.push(crate::ep_preamps::slot_type());
    types.push(crate::fuzz::fuzz::slot_type());
    types.push(crate::fuzz::big_fuzz::slot_type());
    types.push(crate::reverb_delight::slot_type());
    types.push(crate::surround_panner::slot_type());
    types.extend(shapes);
    types.push(
        crate::delays::DELAY
            .slot_type_model(crate::delays::delay_model([250.0, 0.3, 0.0, 0.0, -1.0])),
    );

    // Appended dynamic-load effects & filter/EQ subtypes (indices after DELAY).
    let push_init_model = |types: &mut Vec<ir::SlotType>, id: i32, model: ir::KnobModel| {
        let effect = model.build(&model.saved).map(unit);
        types.push(ir::SlotType {
            model: Some(model),
            ..ty(id, false, 0, effect, [].into())
        });
    };
    push_init_model(
        &mut types,
        3,
        crate::effects::limiter_init_model(0.0, 100.0),
    );
    push_init_model(
        &mut types,
        4,
        crate::effects::inverter_init_model(false, false),
    );
    push_init_model(&mut types, 6, crate::effects::saturation_init_model(0, 0.0));
    push_init_model(
        &mut types,
        8,
        crate::effects::lofi_init_model(0.0, 0.0, 0.0, 0.5),
    );
    types.push(
        crate::delays::PHASER
            .slot_type_model(crate::delays::phaser_model([0.5, 0.5, 0.5, 0.0, -1.0])),
    );
    types.push(
        crate::delays::FLANGER.slot_type_model(crate::delays::flanger_model([
            0.5, 0.5, 0.5, 0.0, 2.0, -1.0,
        ])),
    );
    types.push(
        crate::delays::CHORUS.slot_type_model(crate::delays::chorus_model([0.5, 0.5, 0.0, -1.0])),
    );
    let legacy_rv_init = (0.0, [0.5, 0.5, 0.5, 0.5]);
    types.push(ty(
        17,
        false,
        0,
        Some(ir::Effect {
            dry: 1.0,
            ..unit(ir::EffectKind::Reverb(crate::legacy_reverb::reverb(
                legacy_rv_init.0,
                legacy_rv_init.1,
            )))
        }),
        legacy_reverb_knobs(legacy_rv_init).into(),
    ));
    push_init_model(&mut types, 20, crate::effects::gainer_init_model(1.0));
    types.push(
        crate::skreamer::MODULE
            .slot_type_model(crate::skreamer::MODULE.knob_model(&[0.5, 0.5, 0.5, 0.5, 0.5])),
    );
    push_init_model(
        &mut types,
        27,
        crate::effects::transient_init_model(0.5, 0.5, 0.5, false),
    );
    types.push(crate::dynamics::FEEDBACK_MODULE.slot_type_model(
        crate::dynamics::FEEDBACK_MODULE.knob_model(&[0.0, 0.5, 0.5, 0.5, 0.5, 1.0, 1.0, 0.0]),
    ));
    push_init_model(
        &mut types,
        45,
        crate::effects::transparent_limiter_init_model(0.0, 0.5, 1.0),
    );

    // EQ 1-Band (22), EQ 2-Band (23), Formant I/II (90/91) with live KnobModels, and all Legacy filters.
    for (id, n_bands) in [(22, 1usize), (23, 2usize)] {
        let slice = saved.get(..n_bands).unwrap_or(&[]);
        let mut eq_bands = [ir::Bell::FLAT; 4];
        for (dst, &[hz, octaves, db]) in eq_bands.iter_mut().zip(slice) {
            *dst = crate::laws::eq_band(hz, octaves, db).unwrap_or(ir::Bell::FLAT);
        }
        types.push(ir::SlotType {
            model: Some(crate::effects::eq_init_model(slice)),
            ..ty(
                id,
                true,
                id,
                Some(unit(ir::EffectKind::Eq(eq_bands))),
                eq_knobs(slice).into(),
            )
        });
    }
    for (id, set) in [(90, ir::VowelSet::First), (91, ir::VowelSet::Second)] {
        types.push(ir::SlotType {
            model: Some(crate::effects::formant_init_model(set, 0.5, 0.5, 0.5)),
            ..ty(
                id,
                true,
                id,
                Some(unit(ir::EffectKind::Formant(ir::Formant {
                    talk: 0.5,
                    sharp: 0.5,
                    size: 0.5,
                    set,
                }))),
                [].into(),
            )
        });
    }
    for legacy_id in [2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 16, 17] {
        if let Some(f) = crate::laws::filter(legacy_id, 0.5, 0.0, 0.0) {
            types.push(ty(
                legacy_id,
                true,
                legacy_id,
                Some(unit(ir::EffectKind::Filter(f))),
                shape_laws(legacy_id),
            ));
        }
    }
    types
}

/// Legacy Reverb predelay and Limiter release ms curves (probes/fx_knob_laws.lua).
pub(crate) const REVERB_PREDELAY_MS: [(f32, f32, f32); 2] = [(0.0, 0.0, 4.511), (1.0, 180.0, 0.0)];
pub(crate) const LIMITER_RELEASE_MS: [(f32, f32, f32); 2] =
    [(0.0, 10.0, 4.424_846_6), (1.0, 1000.0, 0.0)];

/// The legacy Reverb's knobs through [`crate::legacy_reverb::reverb`].
pub(crate) fn legacy_reverb_knobs((predelay_ms, saved): (f32, [f32; 4])) -> Vec<SlotKnob> {
    use ir::EffectParam as E;
    use ir::SlotKnob as K;
    let build = |p, k: [f32; 4]| Some(ir::EffectKind::Reverb(crate::legacy_reverb::reverb(p, k)));
    let predelay = ir::Law::Breakpoints(REVERB_PREDELAY_MS.into());
    let mut out = sampled(K::ReverbPredelay, &[E::ReverbPredelay], &|x| {
        build(predelay.eval(x), saved)
    });
    let fields = [
        E::ReverbSeconds,
        E::ReverbDamping,
        E::ReverbStereo,
        E::ReverbHighCut,
    ];
    for (n, knob) in [
        K::ReverbSize,
        K::ReverbColour,
        K::ReverbStereo,
        K::ReverbDamping,
    ]
    .into_iter()
    .enumerate()
    {
        out.extend(sampled(knob, &fields, &|x| {
            let mut k = saved;
            *k.get_mut(n)? = x;
            build(predelay_ms, k)
        }));
    }
    out
}

/// Legacy Delay saved ms curve (5..2900 ms).
#[cfg(test)]
const DELAY_MS: [(f32, f32, f32); 2] = [(0.0, 5.0, 6.027), (1.0, 2900.0, 0.0)];

/// The legacy Delay's time, feedback, pan and damping knobs through [`crate::delays::delay`].
#[cfg(test)]
pub(crate) fn delay_knobs(saved: [f32; 5]) -> Vec<SlotKnob> {
    use ir::EffectParam as E;
    use ir::SlotKnob as K;
    let time = ir::Law::Breakpoints(DELAY_MS.into());
    let cells: Vec<_> = (0..4)
        .flat_map(|n| [E::DelayInput(n), E::DelayLoop(n)])
        .collect();
    let knobs = [
        (K::DelayTime, &[E::DelayMs][..]),
        (K::DelayFeedback, &cells[..]),
        (K::DelayPan, &cells[..]),
        (K::DelayDamping, &[E::DelayDampingHz][..]),
    ];
    let mut out = Vec::new();
    for (n, (knob, fields)) in knobs.into_iter().enumerate() {
        out.extend(sampled(knob, fields, &|x| {
            let mut k = saved;
            *k.get_mut(n)? = if n == 0 { time.eval(x) } else { x };
            let [ms, feedback, pan, damping, unit] = k;
            Some(ir::EffectKind::Delay(crate::delays::delay(
                ms, feedback, pan, damping, unit,
            )))
        }));
    }
    out
}

/// Each of `fields` that moves in the effect `build` makes for a knob at 65 settings.
pub(crate) fn sampled(
    knob: ir::SlotKnob,
    fields: &[ir::EffectParam],
    build: &dyn Fn(f32) -> Option<ir::EffectKind>,
) -> Vec<SlotKnob> {
    const STEPS: u8 = 64;
    let at = (0..=STEPS).map(|n| f32::from(n) / f32::from(STEPS));
    moving(at, fields, build)
        .map(|(field, values)| (knob, field, ir::Law::Table(values.into())))
        .collect()
}

/// A six-position switch's KSP value onto the position it saves, `⌊6x⌋/6`.
fn six_steps() -> ir::Law {
    let ends = (0..6u8).flat_map(|k| {
        let (at, end) = (f32::from(k) / 6.0, f32::from(k + 1) / 6.0 - 2e-7);
        [(at, at, 0.0), (if k == 5 { 1.0 } else { end }, at, 0.0)]
    });
    ir::Law::Breakpoints(ends.collect())
}

/// Each of `fields` with its values in what `build` makes at `at`, if it moves.
fn moving(
    at: impl Iterator<Item = f32>,
    fields: &[ir::EffectParam],
    build: &dyn Fn(f32) -> Option<ir::EffectKind>,
) -> impl Iterator<Item = (ir::EffectParam, Vec<f32>)> {
    let kinds = at
        .map(build)
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    fields.iter().filter_map(move |&field| {
        let mut kinds = kinds.clone();
        let values: Vec<f32> = kinds
            .iter_mut()
            .map(|k| field.field_mut(k).copied())
            .collect::<Option<_>>()?;
        let first = values.first()?;
        values.iter().any(|v| v != first).then_some((field, values))
    })
}

#[cfg(test)]
mod tests {
    /// A script's threshold lands where the same dB saved would (audit KT-06): both are
    /// Kontakt dB, `2^(dB/6)`.
    #[test]
    fn a_scripted_threshold_is_the_saved_one_in_true_db() {
        let rows = script_knobs();
        let law = &rows
            .iter()
            .find(|r| r.0 == "$ENGINE_PAR_THRESHOLD")
            .unwrap()
            .2;
        for x in [0.0, 0.25, 0.5, 1.0] {
            let saved = crate::laws::compressor(2, 65.0 * x - 68.0, 0.5, 1.0, 100.0, false);
            assert!((law.eval(x) - saved.threshold_db).abs() < 1e-4, "{x}");
        }
    }

    use super::*;

    #[test]
    fn the_sampled_filter_knobs_land_on_the_filter_law_between_samples() {
        for kind in [6, 31, 52, 70, 101] {
            let knobs = filter_knobs(kind, 0.4, 0.3, 0.0);
            let law = |field| {
                let (_, _, l) = knobs.iter().find(|(_, f, _)| *f == field).unwrap();
                l.clone()
            };
            let hz = crate::laws::filter(kind, 0.637, 0.3, 0.0).unwrap().hz;
            let got = law(ir::EffectParam::FilterHz).eval(0.637);
            assert!((got / hz - 1.0).abs() < 2e-3, "{kind}: {got} vs {hz}");
            let k = crate::laws::filter(kind, 0.4, 0.711, 0.0).unwrap().damping[0];
            let got = law(ir::EffectParam::FilterLastDamping).eval(0.711);
            assert!((got / k - 1.0).abs() < 2e-2, "{kind}: {got} vs {k}");
        }
    }

    /// Measured natively (KSP writes, a 1 kHz tone 0..−30 dB): ratio knob
    /// .55 and .7 compress 4:1, .9 compresses 5:1.
    #[test]
    fn the_bus_compressor_switches_step_where_kontakt_saves_them() {
        let model =
            crate::solid_knobs::bus_model([0.3, 0.3, 1.0 / 6.0, 1.0 / 6.0, 1.0 / 6.0, 0.3], true);
        // A KSP value through its row's step, then the model.
        let at = |k: usize, x: f32| {
            let mut p = model.saved.to_vec();
            p[k] = six_steps().eval(x);
            match model.build(&p) {
                Some(ir::EffectKind::Compressor(c)) => c,
                _ => panic!(),
            }
        };
        let got = [0.0, 0.2, 0.4, 0.55, 0.7, 0.9, 1.0].map(|x| at(4, x).ratio);
        assert_eq!(got, [1.5, 2.0, 3.0, 4.0, 4.0, 5.0, 5.0]);
        // The threshold's offset follows the ratio: 4:1 is 1 dB above 3:1.
        assert!((at(4, 0.55).threshold_db - at(4, 0.4).threshold_db - 1.0).abs() < 1e-4);
        // KSP 166666 is still the first position, 166667 the second.
        assert_eq!(
            [at(2, 0.166_666).attack_ms, at(2, 0.166_667).attack_ms],
            [0.1, 0.3]
        );
    }

    #[test]
    fn the_compressor_knobs_land_on_the_saves_kontakt_writes() {
        // (x, saved attack ms, saved release ms), probes/knob_save_laws.lua.
        let saves = [
            (0.1, 3.364_088, 74.600_525),
            (0.5, 52.827, 358.699_37),
            (0.9, 558.393_4, 1_696.474_4),
        ];
        for mode in 0..3 {
            let knobs = compressor_knobs(mode, [-14.0, 0.5, 10.0, 100.0], false);
            let law = |knob| &knobs.iter().find(|(k, _, _)| *k == knob).unwrap().2;
            for (x, a, rel) in saves {
                let want = crate::laws::compressor(mode, -14.0, 0.5, a, 100.0, false).attack_ms;
                let got = law(ir::SlotKnob::Attack).eval(x);
                assert!(
                    (got / want - 1.0).abs() < 3e-3,
                    "{mode} {x}: {got} vs {want}"
                );
                let want = crate::laws::compressor(mode, -14.0, 0.5, 10.0, rel, false).release_ms;
                let got = law(ir::SlotKnob::Release).eval(x);
                assert!(
                    (got / want - 1.0).abs() < 3e-3,
                    "{mode} {x}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn the_eq_knobs_land_on_the_bands_kontakt_saves() {
        let knobs = eq_knobs(&[[1000.0, 1.0, 0.0], [100.0, 2.0, 6.0]]);
        let law = |knob| &knobs.iter().find(|(k, _, _)| *k == knob).unwrap().2;
        // (x, saved Hz, octaves, dB), probes/eq_knob_laws.lua.
        for (x, hz, octaves, db) in [
            (0.1, 39.905_247, 0.6, -14.4),
            (0.5, 632.455_5, 1.666_666_7, 0.0),
            (0.9, 10_023.743, 2.733_333_3, 14.4),
        ] {
            let want = crate::laws::eq_band(hz, 2.0, 6.0).unwrap().hz;
            let got = law(ir::SlotKnob::BandHz(1)).eval(x);
            assert!((got / want - 1.0).abs() < 3e-3, "{x}: {got} vs {want}");
            let want = crate::laws::eq_band(1000.0, octaves, 0.0).unwrap().q;
            let got = law(ir::SlotKnob::BandWidth(0)).eval(x);
            assert!((got / want - 1.0).abs() < 3e-3, "{x}: {got} vs {want}");
            let want = crate::laws::eq_band(1000.0, 1.0, db).unwrap().gain_db;
            let got = law(ir::SlotKnob::BandGain(0)).eval(x);
            assert!((got - want).abs() < 0.05, "{x}: {got} vs {want}");
        }
    }

    #[test]
    fn the_delay_knobs_land_on_the_saves_kontakt_writes() {
        // ANALOG STRINGS' send delay: 250 ms, feedback .31459, pan 1, damping .5.
        let knobs = delay_knobs([250.0, 0.314_59, 1.0, 0.5, 0.0]);
        let law = |knob, field| {
            let row = knobs.iter().find(|(k, f, _)| *k == knob && *f == field);
            &row.unwrap().2
        };
        // (x, saved ms), fx_legacy_delay_reverb_mod.tsv; ANALOG writes 0.594553 for its 250.
        for (x, ms) in [
            (0.1, 10.789_63),
            (0.5, 140.527_2),
            (0.9, 1_586.318),
            (0.594_553, 250.0),
        ] {
            let got = law(ir::SlotKnob::DelayTime, ir::EffectParam::DelayMs).eval(x);
            assert!((got / ms - 1.0).abs() < 2e-3, "{x}: {got} vs {ms}");
        }
        let fed = law(ir::SlotKnob::DelayFeedback, ir::EffectParam::DelayInput(0)).eval(0.4);
        assert!((fed - 0.98 * 0.4).abs() < 1e-5, "{fed}");
        let crossed = law(ir::SlotKnob::DelayPan, ir::EffectParam::DelayLoop(1)).eval(0.25);
        assert!((crossed - 0.25 * 0.98 * 0.314_59).abs() < 1e-5, "{crossed}");
        assert!(
            delay_knobs([1.0, 0.5, 0.5, 0.5, 0.25])
                .iter()
                .all(|(k, _, _)| *k != ir::SlotKnob::DelayTime)
        );
    }

    /// Una Corda switches a Versatile bus slot to the ladder (30).
    /// Saved projects and presets name a loaded type by its index in
    /// [`slot_types`] (Codex r4549008544): this pins every index. A new
    /// type is appended at the end, and its line added here.
    #[test]
    fn the_saved_type_indices_never_move() {
        #[rustfmt::skip]
        const PINNED: &[(i32, bool)] = &[
            (29, false), (39, false), (11, false), (40, false), (0, false), (7, false),
            (24, true), (19, true), (13, true), (14, true), (15, true),
            (100, true), (101, true), (102, true), (103, true), (104, true), (105, true),
            (106, true), (107, true), (108, true), (70, true), (71, true),
            (30, true), (31, true), (32, true), (33, true), (34, true), (35, true),
            (36, true), (37, true), (38, true), (39, true), (40, true), (41, true),
            (50, true), (51, true), (52, true), (53, true), (54, true), (55, true),
            (56, true), (57, true), (58, true), (59, true), (60, true), (61, true),
            (62, true),
            // Appended entries, in order. The pairs are Kontakt's own
            // `$EFFECT_TYPE_*` ids, not indices: Phasis (41) is index 48,
            // Choral (43) index 49, Flair (42) index 50, Raum (51) index
            // 51, Wow/Flutter (56) index 52.
            (0, true),
            (41, false),
            (43, false),
            (42, false),
            (51, false),
            (56, false),
            (2, false),
            (26, false),
            (36, false),
            (46, false),
            (10, false),
            (9, false),
            (28, false),
            (19, false),
            (52, false),
            (54, false),
            (49, false),
            (55, false),
            // Rotator, Beat Masher, Gater, Beat Slicer, Reverse Grain,
            // Transpose Stretch.
            (22, false),
            (62, false),
            (63, false),
            (64, false),
            (65, false),
            (66, false),
            // Ring Modulator, Stereo Tune, Cry Wah, Twin Delay, Plate Reverb.
            (50, false),
            (61, false),
            (37, false),
            (57, false),
            (38, false),
            // Twang, Jump, Van51, AC Box, Hot Solo, Bass Pro, Cabinet, Cat,
            // Skreamer Deluxe, Kolor, AET Filter (DYX).
            (23, false),
            (31, false),
            (32, false),
            (33, false),
            (34, false),
            (47, false),
            (24, false),
            (35, false),
            (69, false),
            (70, false),
            (25, false),
            // Bass Invader (48), Dirt (53).
            (48, false),
            (53, false),
            // SuperFast 100 (67), Chainsaw (68), EP Preamps (58),
            // Fuzz (59), Big Fuzz (60), Reverb Delight (71), Surround Panner (5).
            (67, false),
            (68, false),
            (58, false),
            (59, false),
            (60, false),
            (71, false),
            (5, false),
            // Extra filter subtypes: SV Par/Ser (63..=65), Simple LP/HP (120),
            // Dual SKF (130), Monark (140..=143).
            (63, true),
            (64, true),
            (65, true),
            (120, true),
            (130, true),
            (140, true),
            (141, true),
            (142, true),
            (143, true),
            // Legacy Delay (18).
            (18, false),
            // Dynamic-load effects: Limiter (3), Inverter (4), Saturation (6), Lo-Fi (8),
            // Phaser (14), Flanger (15), Chorus (16), Legacy Reverb (17), Gainer (20),
            // Skreamer (21), Transient Master (27), Feedback Compressor (30),
            // Transparent Limiter (45).
            (3, false),
            (4, false),
            (6, false),
            (8, false),
            (14, false),
            (15, false),
            (16, false),
            (17, false),
            (20, false),
            (21, false),
            (27, false),
            (30, false),
            (45, false),
            // Dynamic-load EQ 1/2-band (22, 23), Formant I/II (90, 91), and Legacy filters.
            (22, true),
            (23, true),
            (90, true),
            (91, true),
            (2, true),
            (3, true),
            (4, true),
            (6, true),
            (7, true),
            (8, true),
            (9, true),
            (10, true),
            (11, true),
            (12, true),
            (16, true),
            (17, true),
        ];
        let types: Vec<_> = slot_types().iter().map(|t| (t.id, t.subtype)).collect();
        assert_eq!(types, PINNED);
    }

    #[test]
    fn a_script_loads_the_compressor_tape_saturator_dstortion_and_supergt() {
        let types = slot_types();
        for (id, modelled) in [
            (2, true),
            (26, true),
            (36, true),
            (46, true),
            (10, true),
            (9, true),
            (28, true),
            (19, false),
            (49, true),
            (55, true),
            (52, true),
            (54, true),
        ] {
            let t = types.iter().find(|t| t.id == id && !t.subtype).unwrap();
            assert!(
                t.effect
                    .as_ref()
                    .is_some_and(|e| !matches!(e.kind, ir::EffectKind::Other))
            );
            assert_eq!(t.model.is_some(), modelled, "{id}");
        }
    }

    #[test]
    fn a_fresh_supergt_compresses_once_a_script_raises_compress() {
        use kontra_effects::processors::{Dsp, Responses, processor};
        use kontra_kontakt_effects::supergt::{INIT, Knobs, supergt};
        let types = slot_types();
        let fresh = types
            .iter()
            .find(|t| t.id == 46 && !t.subtype)
            .and_then(|t| t.effect.as_ref())
            .unwrap();
        let level = |compress: Option<f32>| {
            let Dsp::Wet(mut unit, _) = processor(Some(fresh), 48_000, &Responses(&[], &[])) else {
                panic!("no Super GT processor");
            };
            if let Some(compress) = compress {
                unit.set(&supergt(Knobs { compress, ..INIT }), 120.0);
            }
            let mut peak = 0.0f32;
            for block in 0..375 {
                let mut io: Vec<[f32; 2]> = (0..256)
                    .map(|i| {
                        let t = (block * 256 + i) as f32 / 48_000.0;
                        let v = 0.4 * (std::f32::consts::TAU * 1000.0 * t).sin();
                        [v, v]
                    })
                    .collect();
                unit.process(&mut io);
                if block > 300 {
                    peak = io.iter().fold(peak, |p, f| p.max(f[0].abs()));
                }
            }
            peak
        };
        let (open, squeezed) = (level(None), level(Some(1.0)));
        assert!(
            squeezed < open * 0.5,
            "COMPRESS 1 did not compress: {open} vs {squeezed}"
        );
    }

    #[test]
    fn every_switchable_filter_shape_loads_as_a_subtype() {
        let types = slot_types();
        let ladder = types.iter().find(|t| t.id == 30 && t.subtype).unwrap();
        assert_eq!((ladder.kind, ladder.reads), (7, 30));
        assert!(matches!(
            ladder.effect.as_ref().map(|e| &e.kind),
            Some(ir::EffectKind::Filter(_))
        ));
        let none = types.iter().find(|t| t.id == 0 && t.subtype).unwrap();
        assert_eq!((none.kind, none.reads, &none.effect), (7, 0, &None));
    }

    #[test]
    fn a_loaded_reverb_and_send_levels_start_where_kontakt_puts_them() {
        let types = slot_types();
        let effect = |id: i32| {
            let found = types.iter().find(|t| t.id == id && !t.subtype);
            found.and_then(|t| t.effect.clone())
        };
        let Some(ir::Effect {
            kind: ir::EffectKind::Reverb(r),
            dry,
            output,
            ..
        }) = effect(39)
        else {
            panic!("no reverb type");
        };
        // RV2_TIME .5: 0.5·e^(3.7·0.5) s; Room; stereo 1.
        assert!((r.seconds - 0.5 * 1.85f32.exp()).abs() < 1e-4);
        let [room, _] = crate::reverb_networks();
        assert_eq!(
            (r.network, r.stereo, dry, output),
            (Some(room), 1.0, 1.0, 1.0)
        );
        let sends = effect(11).map(|e| e.kind);
        assert_eq!(sends, Some(ir::EffectKind::Sends([1.0; 8])));
        // A new Solid Bus Comp: 4:1 (ratio .5), 0 dB make-up, fully wet.
        let Some(ir::EffectKind::Compressor(c)) = effect(29).map(|e| e.kind) else {
            panic!("no bus compressor type");
        };
        assert_eq!((c.ratio, c.makeup_db, c.mix), (4.0, 0.0, 1.0));
    }

    #[test]
    fn the_reverb_and_limiter_knobs_land_on_the_saves_kontakt_writes() {
        let knobs = legacy_reverb_knobs((10.0, [0.5; 4]));
        let law = |knob| &knobs.iter().find(|(k, _, _)| *k == knob).unwrap().2;
        // (x, saved predelay ms), probes/fx_knob_laws.lua.
        for (x, ms) in [(0.1, 1.140_032_3), (0.5, 17.078_783), (0.9, 113.922_356)] {
            let got = law(ir::SlotKnob::ReverbPredelay).eval(x);
            assert!((got / ms - 1.0).abs() < 3e-3, "{x}: {got} vs {ms}");
        }
        let size = crate::legacy_reverb::reverb(10.0, [0.25, 0.5, 0.5, 0.5]).seconds;
        assert!((law(ir::SlotKnob::ReverbSize).eval(0.25) / size - 1.0).abs() < 1e-3);
        let rows = script_knobs();
        let row = |name| &rows.iter().find(|(n, _, _)| *n == name).unwrap().2;
        for x in [0.0, 0.3, 0.754_65, 1.0] {
            let hz = crate::drive::damping_hz(x);
            assert!((row("$ENGINE_PAR_DAMPING").eval(x) / hz - 1.0).abs() < 2e-3);
        }
        for (x, db, ms) in [
            (0.1, -19.2, 16.678_839),
            (0.5, 0.0, 107.654_01),
            (0.9, 19.2, 641.722_96),
        ] {
            assert!((row("$ENGINE_PAR_LIM_IN_GAIN").eval(x) - db).abs() < 1e-3);
            let got = row("$ENGINE_PAR_LIM_RELEASE").eval(x);
            assert!((got / ms - 1.0).abs() < 1e-3, "{x}: {got} vs {ms}");
        }
    }

    #[test]
    fn eq1_eq2_and_formant_slot_types_carry_live_knob_models() {
        let types = slot_types();
        for (id, expected_knobs) in [(22, 3usize), (23, 6usize), (90, 2usize), (91, 2usize)] {
            let slot = types
                .iter()
                .find(|t| t.id == id && t.subtype)
                .unwrap_or_else(|| panic!("missing subtype {id}"));
            let model = slot
                .model
                .as_ref()
                .unwrap_or_else(|| panic!("subtype {id} missing live KnobModel"));
            assert_eq!(model.knobs.len(), expected_knobs, "subtype {id}");
            let base = slot.effect.as_ref().expect("slot effect");
            let built = model
                .build(&model.saved)
                .unwrap_or_else(|| panic!("subtype {id} failed initial build"));
            match (&built, &base.kind) {
                (ir::EffectKind::Eq(a), ir::EffectKind::Eq(b)) => {
                    for (ba, bb) in a.iter().zip(b) {
                        assert_eq!(ba.shape, bb.shape, "subtype {id}");
                        assert!((ba.hz - bb.hz).abs() < 1e-3, "subtype {id} hz");
                        assert!((ba.q - bb.q).abs() < 1e-5, "subtype {id} q");
                        assert!((ba.gain_db - bb.gain_db).abs() < 1e-4, "subtype {id} db");
                    }
                }
                _ => assert_eq!(built, base.kind, "subtype {id} initial build mismatch"),
            }

            let mut moved = model.saved.to_vec();
            moved[0] = (moved[0] + 0.35).rem_euclid(1.0);
            let updated = model
                .build_effect(&moved, base)
                .unwrap_or_else(|| panic!("subtype {id} failed live build_effect"));
            assert_ne!(
                updated.kind, base.kind,
                "subtype {id} live knob move must alter effect"
            );
        }
    }
}
