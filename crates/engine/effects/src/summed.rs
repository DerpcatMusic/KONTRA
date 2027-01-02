//! EQ bands and filters as stages on summed audio.

use kontra_dsp::core::eq::{
    Bell, Biquad, Side, process_cascade, process_cascade_batch_4, process_cascade_batch_8,
};
use kontra_dsp::filter::{
    ArMode, Formant, LadderKind, MonarkMode, Pass, PassBank, PassBankSettings, Shape, SvDualMode,
    Svf, VowelSet, Vowels,
};
use kontra_ir as ir;

/// The rack's active EQs (their audible bands) and filters, in slot order.
pub fn sections(rack: &[Option<ir::Effect>]) -> Vec<ir::EffectKind> {
    rack.iter()
        .flatten()
        .filter(|e| sounds(e) && summed(e))
        .map(|e| e.kind.clone())
        .collect()
}

/// One EQ band as its biquad at `rate`.
fn band(b: &ir::Bell, rate: u32) -> Biquad {
    let (hz, q, g) = (b.hz, b.q, b.gain_db);
    match b.shape {
        ir::Shape::Peak => kontra_dsp::eq::bell(Bell { hz, q, gain_db: g }, rate),
        ir::Shape::LowShelf => kontra_dsp::eq::shelf(hz, g, q, Side::Low, rate),
        ir::Shape::HighShelf => kontra_dsp::eq::shelf(hz, g, q, Side::High, rate),
        ir::Shape::HighPass => kontra_dsp::core::high_pass(hz, q, rate),
        ir::Shape::LowPass => kontra_dsp::core::low_pass(hz, q, rate),
    }
}

fn pass_settings(hp_hz: Option<f32>, lp_hz: Option<f32>) -> PassBankSettings {
    PassBankSettings {
        hp_on: hp_hz.is_some(),
        hp_hz: hp_hz.unwrap_or(20.0),
        lp_on: lp_hz.is_some(),
        lp_hz: lp_hz.unwrap_or(20_000.0),
    }
}

/// A group's EQ run on one voice or bus (4 bands + optional HP/LP pass bank).
#[derive(Clone)]
pub struct VoiceEq {
    biquads: [Biquad; 4],
    bells: [ir::Bell; 4],
    pass: PassBank,
    pass_cfg: PassBankSettings,
    rate: u32,
}

impl VoiceEq {
    pub fn new(bells: [ir::Bell; 4], rate: u32) -> Self {
        Self::with_pass(bells, None, None, rate)
    }

    pub fn with_pass(bells: [ir::Bell; 4], hp: Option<f32>, lp: Option<f32>, rate: u32) -> Self {
        let pass_cfg = pass_settings(hp, lp);
        Self {
            biquads: bells.map(|b| band(&b, rate)),
            bells,
            pass: PassBank::new(pass_cfg, rate),
            pass_cfg,
            rate,
        }
    }

    /// Moves the bands' coefficients and keeps their state (pass filters off).
    pub fn retune(&mut self, bells: [ir::Bell; 4], rate: u32) {
        self.retune_pass(bells, None, None, rate);
    }

    /// Moves both bands and console pass-filter bank coefficients in place.
    pub fn retune_pass(
        &mut self,
        bells: [ir::Bell; 4],
        hp: Option<f32>,
        lp: Option<f32>,
        rate: u32,
    ) {
        let next_pass = pass_settings(hp, lp);
        if self.bells == bells && self.pass_cfg == next_pass && self.rate == rate {
            return;
        }
        for ((f, prev), &next) in self.biquads.iter_mut().zip(&mut self.bells).zip(&bells) {
            if *prev != next || self.rate != rate {
                f.retune(&band(&next, rate));
                *prev = next;
            }
        }
        if self.rate != rate {
            self.pass = PassBank::new(next_pass, rate);
        } else if self.pass_cfg != next_pass {
            self.pass.set(next_pass);
        }
        self.pass_cfg = next_pass;
        self.rate = rate;
    }

    #[inline]
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if self.pass_cfg.hp_on || self.pass_cfg.lp_on {
            self.pass.process(io);
        }
        process_cascade(&mut self.biquads, io);
    }

    #[inline]
    pub fn process_4_batch(mut eqs: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        for (eq, buf) in eqs.iter_mut().zip(io.iter_mut()) {
            if eq.pass_cfg.hp_on || eq.pass_cfg.lp_on {
                eq.pass.process(buf);
            }
        }
        let [e0, e1, e2, e3] = eqs;
        process_cascade_batch_4(
            [
                &mut e0.biquads,
                &mut e1.biquads,
                &mut e2.biquads,
                &mut e3.biquads,
            ],
            io,
        );
    }

    #[inline]
    pub fn process_8_batch(mut eqs: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        for (eq, buf) in eqs.iter_mut().zip(io.iter_mut()) {
            if eq.pass_cfg.hp_on || eq.pass_cfg.lp_on {
                eq.pass.process(buf);
            }
        }
        let [e0, e1, e2, e3, e4, e5, e6, e7] = eqs;
        process_cascade_batch_8(
            [
                &mut e0.biquads,
                &mut e1.biquads,
                &mut e2.biquads,
                &mut e3.biquads,
                &mut e4.biquads,
                &mut e5.biquads,
                &mut e6.biquads,
                &mut e7.biquads,
            ],
            io,
        );
    }

    pub fn is_silent(&self) -> bool {
        self.pass.is_silent() && self.biquads.iter().all(Biquad::is_silent)
    }
}

/// A section's runner: biquads in series, a formant's parallel bands, or a
/// ladder (not a set of biquads).
pub enum Stage {
    Biquad(Biquad),
    // Boxed: its glide state is six times a biquad; built at load.
    Formant(Box<Formant>),
    Running(Box<Svf>),
    Eq(Box<VoiceEq>),
}

impl Stage {
    pub fn is_silent(&self) -> bool {
        match self {
            Self::Biquad(b) => b.is_silent(),
            Self::Formant(f) => f.is_silent(),
            Self::Running(f) => f.is_silent(),
            Self::Eq(q) => q.is_silent(),
        }
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        match self {
            Self::Biquad(b) => b.process(io),
            Self::Formant(f) => f.process(io),
            Self::Running(f) => f.process(io),
            Self::Eq(q) => q.process(io),
        }
    }
}

fn monark_mode(mode: ir::MonarkMode) -> MonarkMode {
    match mode {
        ir::MonarkMode::Lp1 => MonarkMode::Lp1,
        ir::MonarkMode::Lp2 => MonarkMode::Lp2,
        ir::MonarkMode::Lp4 => MonarkMode::Lp4,
        ir::MonarkMode::Bp => MonarkMode::Bp,
    }
}

/// One insert as a live stage following settings in place (`None` for other kinds).
pub fn live_stage(kind: &ir::EffectKind, rate: u32) -> Option<Stage> {
    use ir::EffectKind as K;
    Some(match kind {
        K::Filter(f) => {
            let mut svf = Svf::new(shape(f));
            svf.set_cutoff(f.hz, rate);
            svf.keep_spare();
            Stage::Running(Box::new(svf))
        }
        K::Eq(bells) => Stage::Eq(Box::new(VoiceEq::new(*bells, rate))),
        K::EqPass {
            bands,
            hp_hz,
            lp_hz,
        } => Stage::Eq(Box::new(VoiceEq::with_pass(*bands, *hp_hz, *lp_hz, rate))),
        K::Formant(f) => Stage::Formant(Box::new(Formant::new(vowels(*f), rate))),
        _ => return None,
    })
}

/// Moves a [`live_stage`] to `kind`'s settings, keeping its state.
pub fn retune(stage: &mut Stage, kind: &ir::EffectKind, rate: u32) -> bool {
    use ir::EffectKind as K;
    match (stage, kind) {
        (Stage::Running(s), K::Filter(f)) => s.retune(shape(f), rate),
        (Stage::Eq(q), K::Eq(bells)) => {
            q.retune(*bells, rate);
            true
        }
        (
            Stage::Eq(q),
            K::EqPass {
                bands,
                hp_hz,
                lp_hz,
            },
        ) => {
            q.retune_pass(*bands, *hp_hz, *lp_hz, rate);
            true
        }
        (Stage::Formant(v), K::Formant(f)) => {
            v.set(vowels(*f), rate);
            true
        }
        _ => false,
    }
}

/// Whether an insert runs as a summed stage at all.
pub fn summed(e: &ir::Effect) -> bool {
    use ir::EffectKind as K;
    matches!(
        e.kind,
        K::Eq(_) | K::EqPass { .. } | K::Filter(_) | K::Formant(_)
    )
}

/// Whether a summed insert is heard: not bypassed, and an EQ only while active.
pub fn sounds(e: &ir::Effect) -> bool {
    use ir::EffectKind as K;
    !e.bypass
        && match e.kind {
            K::Eq(bands) => bands.iter().any(ir::Bell::sounds),
            K::EqPass {
                bands,
                hp_hz,
                lp_hz,
            } => hp_hz.is_some() || lp_hz.is_some() || bands.iter().any(ir::Bell::sounds),
            _ => true,
        }
}

pub fn vowels(f: ir::Formant) -> Vowels {
    let set = match f.set {
        ir::VowelSet::First => VowelSet::First,
        ir::VowelSet::Second => VowelSet::Second,
    };
    Vowels {
        talk: f.talk,
        sharp: f.sharp,
        size: f.size,
        set,
    }
}

pub fn stages(sections: &[ir::EffectKind], rate: u32) -> Box<[Stage]> {
    let mut out = Vec::new();
    for section in sections {
        match section {
            ir::EffectKind::Eq(bands) => {
                out.extend(
                    bands
                        .iter()
                        .filter(|b| b.sounds())
                        .map(|b| Stage::Biquad(band(b, rate))),
                );
            }
            ir::EffectKind::Filter(f) if f.ladder.is_none() => {
                out.extend(
                    kontra_dsp::filter::sections(&shape(f), rate)
                        .into_iter()
                        .map(Stage::Biquad),
                );
            }
            other => {
                if let Some(stage) = live_stage(other, rate) {
                    out.push(stage);
                }
            }
        }
    }
    out.into()
}

pub fn shape(f: &ir::Filter) -> Shape {
    use LadderKind as K;
    use ir::Ladder as L;
    let pass = match f.pass {
        ir::Pass::Low => Pass::Low,
        ir::Pass::High => Pass::High,
        ir::Pass::Band => Pass::Band,
        ir::Pass::Notch => Pass::Notch,
    };
    let ladder = f.ladder.map(|l| match l {
        L::OnePole => K::OnePole,
        L::ZeroDelay(taps) => K::ZeroDelay(taps),
        L::Explicit { taps, fat } => K::Explicit { taps, fat },
        L::SallenKey { morph, curve } => K::SallenKey { morph, curve },
        L::Monark {
            mode,
            fm,
            feedback_type,
            feedback,
        } => K::Monark {
            mode: monark_mode(mode),
            fm: fm.clamp(0.0, 1.0),
            feedback_type: feedback_type.round().clamp(0.0, 2.0) as u8,
            feedback: feedback.clamp(0.0, 1.0),
        },
        L::Ar {
            mode,
            pole_morph,
            curve,
        } => K::Ar {
            mode: match mode {
                ir::ArMode::Low => ArMode::Low,
                ir::ArMode::Band => ArMode::Band,
                ir::ArMode::High => ArMode::High,
            },
            pole_morph,
            curve,
        },
        L::Daft => K::Daft,
        L::SimpleLpHp { hp_hz } => K::SimpleLpHp { hp_hz },
        L::DualSkf {
            hp_hz,
            hp_res,
            lp_res,
            drive,
            parallel,
        } => K::DualSkf {
            hp_hz,
            hp_res,
            lp_res,
            drive: 1.0 + drive.clamp(0.0, 1.0) * 7.0,
            parallel,
        },
        L::SvDual {
            mode,
            bandwidth,
            morph,
        } => K::SvDual {
            mode: match mode {
                ir::SvDualMode::ParLpHp => SvDualMode::ParLpHp,
                ir::SvDualMode::ParBpBp => SvDualMode::ParBpBp,
                ir::SvDualMode::SerLpHp => SvDualMode::SerLpHp,
            },
            bandwidth,
            morph,
        },
    });
    Shape {
        pass,
        hz: f.hz,
        stages: f.stages,
        ladder,
        damping: f.damping,
        gain: f.gain,
        band_2v1: f.band_2v1,
    }
}

pub fn run(stages: &mut [Stage], io: &mut [[f32; 2]]) {
    for stage in stages {
        stage.process(io);
    }
}
