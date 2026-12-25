//! Lossless declarative schema and bidirectional IR mappers for all 56
//! [`kontra_ir::EffectKind`] variants and their supporting parameter structs.

use std::borrow::Cow;
use std::sync::Arc;

use kontra_format::Notes;
use kontra_ir as ir;
use serde::{Deserialize, Serialize};

const fn default_true() -> bool {
    true
}

const fn default_one_f32() -> f32 {
    1.0
}

const fn default_upward_threshold_db() -> f32 {
    -40.0
}

const fn default_upward_max_gain_db() -> f32 {
    18.0
}

fn is_default_upward_threshold(v: &f32) -> bool {
    (*v - -40.0).abs() == 0.0
}

fn is_default_upward_max_gain(v: &f32) -> bool {
    (*v - 18.0).abs() == 0.0
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn is_one_f32(v: &f32) -> bool {
    (*v - 1.0).abs() == 0.0
}

/// Frequency or tempo-synced rate ([`ir::Rate`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "rate_kind", rename_all = "snake_case")]
pub enum RateSpec {
    Hz { hz: f32 },
    Beats { beats: f32 },
    Steps { beats: f32, count: f32 },
}

pub(crate) const fn map_rate(v: RateSpec) -> ir::Rate {
    match v {
        RateSpec::Hz { hz } => ir::Rate::Hz(hz),
        RateSpec::Beats { beats } => ir::Rate::Beats(beats),
        RateSpec::Steps { beats, count } => ir::Rate::Steps { beats, count },
    }
}

pub(crate) const fn unmap_rate(v: ir::Rate) -> RateSpec {
    match v {
        ir::Rate::Hz(hz) => RateSpec::Hz { hz },
        ir::Rate::Beats(beats) => RateSpec::Beats { beats },
        ir::Rate::Steps { beats, count } => RateSpec::Steps { beats, count },
    }
}

/// Delay time in milliseconds or quarter-note beats ([`ir::DelayTime`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "time_kind", rename_all = "snake_case")]
pub enum DelayTimeSpec {
    Ms { ms: f32 },
    Beats { beats: f32 },
}

const fn map_delay_time(v: DelayTimeSpec) -> ir::DelayTime {
    match v {
        DelayTimeSpec::Ms { ms } => ir::DelayTime::Ms(ms),
        DelayTimeSpec::Beats { beats } => ir::DelayTime::Beats(beats),
    }
}

const fn unmap_delay_time(v: ir::DelayTime) -> DelayTimeSpec {
    match v {
        ir::DelayTime::Ms(ms) => DelayTimeSpec::Ms { ms },
        ir::DelayTime::Beats(beats) => DelayTimeSpec::Beats { beats },
    }
}

/// Analog prototype biquad section ([`ir::Section`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SectionSpec {
    pub hz: f32,
    pub num: [f32; 3],
    pub den: [f32; 3],
}

const fn map_section(s: SectionSpec) -> ir::Section {
    ir::Section {
        hz: s.hz,
        num: s.num,
        den: s.den,
    }
}

const fn unmap_section(s: ir::Section) -> SectionSpec {
    SectionSpec {
        hz: s.hz,
        num: s.num,
        den: s.den,
    }
}

/// Signal-order stage where a [`SectionSpec`] executes ([`ir::Stage`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageSpec {
    In,
    Pre,
    Post,
    Out,
}

const fn map_stage(s: StageSpec) -> ir::Stage {
    match s {
        StageSpec::In => ir::Stage::In,
        StageSpec::Pre => ir::Stage::Pre,
        StageSpec::Post => ir::Stage::Post,
        StageSpec::Out => ir::Stage::Out,
    }
}

const fn unmap_stage(s: ir::Stage) -> StageSpec {
    match s {
        ir::Stage::In => StageSpec::In,
        ir::Stage::Pre => StageSpec::Pre,
        ir::Stage::Post => StageSpec::Post,
        ir::Stage::Out => StageSpec::Out,
    }
}

/// One staged linear filter section inside a waveshaper ([`ir::Sections`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShaperSectionSpec {
    pub stage: StageSpec,
    pub section: SectionSpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PassSpec {
    Low,
    High,
    Band,
    Notch,
}

pub(crate) const fn map_pass(v: PassSpec) -> ir::Pass {
    match v {
        PassSpec::Low => ir::Pass::Low,
        PassSpec::High => ir::Pass::High,
        PassSpec::Band => ir::Pass::Band,
        PassSpec::Notch => ir::Pass::Notch,
    }
}

pub(crate) const fn unmap_pass(v: ir::Pass) -> PassSpec {
    match v {
        ir::Pass::Low => PassSpec::Low,
        ir::Pass::High => PassSpec::High,
        ir::Pass::Band => PassSpec::Band,
        ir::Pass::Notch => PassSpec::Notch,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqShapeSpec {
    Peak,
    LowShelf,
    HighShelf,
    HighPass,
    LowPass,
}

pub(crate) const fn map_eq_shape(v: EqShapeSpec) -> ir::Shape {
    match v {
        EqShapeSpec::Peak => ir::Shape::Peak,
        EqShapeSpec::LowShelf => ir::Shape::LowShelf,
        EqShapeSpec::HighShelf => ir::Shape::HighShelf,
        EqShapeSpec::HighPass => ir::Shape::HighPass,
        EqShapeSpec::LowPass => ir::Shape::LowPass,
    }
}

pub(crate) const fn unmap_eq_shape(v: ir::Shape) -> EqShapeSpec {
    match v {
        ir::Shape::Peak => EqShapeSpec::Peak,
        ir::Shape::LowShelf => EqShapeSpec::LowShelf,
        ir::Shape::HighShelf => EqShapeSpec::HighShelf,
        ir::Shape::HighPass => EqShapeSpec::HighPass,
        ir::Shape::LowPass => EqShapeSpec::LowPass,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BellSpec {
    pub shape: EqShapeSpec,
    pub hz: f32,
    pub q: f32,
    pub gain_db: f32,
}

pub(crate) const fn map_bell(b: BellSpec) -> ir::Bell {
    ir::Bell {
        shape: map_eq_shape(b.shape),
        hz: b.hz,
        q: b.q,
        gain_db: b.gain_db,
    }
}

pub(crate) const fn unmap_bell(b: ir::Bell) -> BellSpec {
    BellSpec {
        shape: unmap_eq_shape(b.shape),
        hz: b.hz,
        q: b.q,
        gain_db: b.gain_db,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompLinkModeSpec {
    Unlinked,
    StereoSum,
    #[default]
    StereoMax,
}

const fn map_comp_link_mode(v: CompLinkModeSpec) -> ir::CompLinkMode {
    match v {
        CompLinkModeSpec::Unlinked => ir::CompLinkMode::Unlinked,
        CompLinkModeSpec::StereoSum => ir::CompLinkMode::StereoSum,
        CompLinkModeSpec::StereoMax => ir::CompLinkMode::StereoMax,
    }
}

const fn unmap_comp_link_mode(v: ir::CompLinkMode) -> CompLinkModeSpec {
    match v {
        ir::CompLinkMode::Unlinked => CompLinkModeSpec::Unlinked,
        ir::CompLinkMode::StereoSum => CompLinkModeSpec::StereoSum,
        ir::CompLinkMode::StereoMax => CompLinkModeSpec::StereoMax,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectorSpec {
    #[default]
    Input,
    Output,
    Trigger,
    Enhanced,
    Bus {
        #[serde(default)]
        auto_release: bool,
    },
}

pub(crate) const fn map_detector(v: DetectorSpec) -> ir::Detector {
    match v {
        DetectorSpec::Input => ir::Detector::Input,
        DetectorSpec::Output => ir::Detector::Output,
        DetectorSpec::Trigger => ir::Detector::Trigger,
        DetectorSpec::Enhanced => ir::Detector::Enhanced,
        DetectorSpec::Bus { auto_release } => ir::Detector::Bus { auto_release },
    }
}

pub(crate) const fn unmap_detector(v: ir::Detector) -> DetectorSpec {
    match v {
        ir::Detector::Input => DetectorSpec::Input,
        ir::Detector::Output => DetectorSpec::Output,
        ir::Detector::Trigger => DetectorSpec::Trigger,
        ir::Detector::Enhanced => DetectorSpec::Enhanced,
        ir::Detector::Bus { auto_release } => DetectorSpec::Bus { auto_release },
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArModeSpec {
    #[default]
    Low,
    Band,
    High,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonarkModeSpec {
    Lp1,
    Lp2,
    #[default]
    Lp4,
    Bp,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SvDualModeSpec {
    #[default]
    ParLpHp,
    ParBpBp,
    SerLpHp,
}

/// Alternative filter kernel ([`ir::Ladder`], all 10 variants).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ladder_kind", rename_all = "snake_case")]
pub enum LadderSpec {
    OnePole,
    ZeroDelay {
        taps: u8,
    },
    Explicit {
        taps: u8,
        fat: f32,
    },
    SallenKey {
        morph: f32,
        curve: [f32; 2],
    },
    Monark {
        mode: MonarkModeSpec,
        fm: f32,
        feedback_type: f32,
        feedback: f32,
    },
    Ar {
        mode: ArModeSpec,
        pole_morph: f32,
        curve: [f32; 2],
    },
    Daft,
    SimpleLpHp {
        hp_hz: f32,
    },
    DualSkf {
        hp_hz: f32,
        hp_res: f32,
        lp_res: f32,
        drive: f32,
        parallel: bool,
    },
    SvDual {
        mode: SvDualModeSpec,
        bandwidth: f32,
        morph: f32,
    },
}

const fn map_ladder(l: LadderSpec) -> ir::Ladder {
    match l {
        LadderSpec::OnePole => ir::Ladder::OnePole,
        LadderSpec::ZeroDelay { taps } => ir::Ladder::ZeroDelay(taps),
        LadderSpec::Explicit { taps, fat } => ir::Ladder::Explicit { taps, fat },
        LadderSpec::SallenKey { morph, curve } => ir::Ladder::SallenKey { morph, curve },
        LadderSpec::Monark {
            mode,
            fm,
            feedback_type,
            feedback,
        } => ir::Ladder::Monark {
            mode: match mode {
                MonarkModeSpec::Lp1 => ir::MonarkMode::Lp1,
                MonarkModeSpec::Lp2 => ir::MonarkMode::Lp2,
                MonarkModeSpec::Lp4 => ir::MonarkMode::Lp4,
                MonarkModeSpec::Bp => ir::MonarkMode::Bp,
            },
            fm,
            feedback_type,
            feedback,
        },
        LadderSpec::Ar {
            mode,
            pole_morph,
            curve,
        } => ir::Ladder::Ar {
            mode: match mode {
                ArModeSpec::Low => ir::ArMode::Low,
                ArModeSpec::Band => ir::ArMode::Band,
                ArModeSpec::High => ir::ArMode::High,
            },
            pole_morph,
            curve,
        },
        LadderSpec::Daft => ir::Ladder::Daft,
        LadderSpec::SimpleLpHp { hp_hz } => ir::Ladder::SimpleLpHp { hp_hz },
        LadderSpec::DualSkf {
            hp_hz,
            hp_res,
            lp_res,
            drive,
            parallel,
        } => ir::Ladder::DualSkf {
            hp_hz,
            hp_res,
            lp_res,
            drive,
            parallel,
        },
        LadderSpec::SvDual {
            mode,
            bandwidth,
            morph,
        } => ir::Ladder::SvDual {
            mode: match mode {
                SvDualModeSpec::ParLpHp => ir::SvDualMode::ParLpHp,
                SvDualModeSpec::ParBpBp => ir::SvDualMode::ParBpBp,
                SvDualModeSpec::SerLpHp => ir::SvDualMode::SerLpHp,
            },
            bandwidth,
            morph,
        },
    }
}

const fn unmap_ladder(l: ir::Ladder) -> LadderSpec {
    match l {
        ir::Ladder::OnePole => LadderSpec::OnePole,
        ir::Ladder::ZeroDelay(taps) => LadderSpec::ZeroDelay { taps },
        ir::Ladder::Explicit { taps, fat } => LadderSpec::Explicit { taps, fat },
        ir::Ladder::SallenKey { morph, curve } => LadderSpec::SallenKey { morph, curve },
        ir::Ladder::Monark {
            mode,
            fm,
            feedback_type,
            feedback,
        } => LadderSpec::Monark {
            mode: match mode {
                ir::MonarkMode::Lp1 => MonarkModeSpec::Lp1,
                ir::MonarkMode::Lp2 => MonarkModeSpec::Lp2,
                ir::MonarkMode::Lp4 => MonarkModeSpec::Lp4,
                ir::MonarkMode::Bp => MonarkModeSpec::Bp,
            },
            fm,
            feedback_type,
            feedback,
        },
        ir::Ladder::Ar {
            mode,
            pole_morph,
            curve,
        } => LadderSpec::Ar {
            mode: match mode {
                ir::ArMode::Low => ArModeSpec::Low,
                ir::ArMode::Band => ArModeSpec::Band,
                ir::ArMode::High => ArModeSpec::High,
            },
            pole_morph,
            curve,
        },
        ir::Ladder::Daft => LadderSpec::Daft,
        ir::Ladder::SimpleLpHp { hp_hz } => LadderSpec::SimpleLpHp { hp_hz },
        ir::Ladder::DualSkf {
            hp_hz,
            hp_res,
            lp_res,
            drive,
            parallel,
        } => LadderSpec::DualSkf {
            hp_hz,
            hp_res,
            lp_res,
            drive,
            parallel,
        },
        ir::Ladder::SvDual {
            mode,
            bandwidth,
            morph,
        } => LadderSpec::SvDual {
            mode: match mode {
                ir::SvDualMode::ParLpHp => SvDualModeSpec::ParLpHp,
                ir::SvDualMode::ParBpBp => SvDualModeSpec::ParBpBp,
                ir::SvDualMode::SerLpHp => SvDualModeSpec::SerLpHp,
            },
            bandwidth,
            morph,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VowelSetSpec {
    First,
    Second,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CascadeStageSpec {
    pub q: f32,
    pub limit: f32,
    pub peak: f32,
    pub morph: f32,
    pub wet: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockedShapeSpec {
    Allpass,
    VowelLow,
    VowelHigh,
}

/// Waveshaper transfer curve ([`ir::DriveCurve`], all 11 variants).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "curve_kind", rename_all = "snake_case")]
pub enum DriveCurveSpec {
    Soft { drive: f32 },
    Power { drive: f32 },
    Sine { drive: f32 },
    Fold { drive: f32 },
    Tanh { drive: f32 },
    Atan { drive: f32 },
    Saturate { drive: f32 },
    Table { drive: f32, points: Vec<f32> },
    MonoTable { drive: f32, points: Vec<f32> },
    Blend { drive: f32, rows: Vec<f32>, t: f32 },
    AsymBlend { rows: Vec<f32>, t: f32 },
}

fn map_drive_curve(c: &DriveCurveSpec) -> ir::DriveCurve {
    match c {
        DriveCurveSpec::Soft { drive } => ir::DriveCurve::Soft(*drive),
        DriveCurveSpec::Power { drive } => ir::DriveCurve::Power(*drive),
        DriveCurveSpec::Sine { drive } => ir::DriveCurve::Sine(*drive),
        DriveCurveSpec::Fold { drive } => ir::DriveCurve::Fold(*drive),
        DriveCurveSpec::Tanh { drive } => ir::DriveCurve::Tanh(*drive),
        DriveCurveSpec::Atan { drive } => ir::DriveCurve::Atan(*drive),
        DriveCurveSpec::Saturate { drive } => ir::DriveCurve::Saturate(*drive),
        DriveCurveSpec::Table { drive, points } => ir::DriveCurve::Table {
            drive: *drive,
            points: Cow::Owned(points.clone()),
        },
        DriveCurveSpec::MonoTable { drive, points } => ir::DriveCurve::MonoTable {
            drive: *drive,
            points: Cow::Owned(points.clone()),
        },
        DriveCurveSpec::Blend { drive, rows, t } => ir::DriveCurve::Blend {
            drive: *drive,
            rows: Cow::Owned(rows.clone()),
            t: *t,
        },
        DriveCurveSpec::AsymBlend { rows, t } => ir::DriveCurve::AsymBlend {
            rows: Cow::Owned(rows.clone()),
            t: *t,
        },
    }
}

fn unmap_drive_curve(c: &ir::DriveCurve) -> DriveCurveSpec {
    match c {
        ir::DriveCurve::Soft(drive) => DriveCurveSpec::Soft { drive: *drive },
        ir::DriveCurve::Power(drive) => DriveCurveSpec::Power { drive: *drive },
        ir::DriveCurve::Sine(drive) => DriveCurveSpec::Sine { drive: *drive },
        ir::DriveCurve::Fold(drive) => DriveCurveSpec::Fold { drive: *drive },
        ir::DriveCurve::Tanh(drive) => DriveCurveSpec::Tanh { drive: *drive },
        ir::DriveCurve::Atan(drive) => DriveCurveSpec::Atan { drive: *drive },
        ir::DriveCurve::Saturate(drive) => DriveCurveSpec::Saturate { drive: *drive },
        ir::DriveCurve::Table { drive, points } => DriveCurveSpec::Table {
            drive: *drive,
            points: points.to_vec(),
        },
        ir::DriveCurve::MonoTable { drive, points } => DriveCurveSpec::MonoTable {
            drive: *drive,
            points: points.to_vec(),
        },
        ir::DriveCurve::Blend { drive, rows, t } => DriveCurveSpec::Blend {
            drive: *drive,
            rows: rows.to_vec(),
            t: *t,
        },
        ir::DriveCurve::AsymBlend { rows, t } => DriveCurveSpec::AsymBlend {
            rows: rows.to_vec(),
            t: *t,
        },
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShaperSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_lowpass_hz: Option<f32>,
    pub curve: DriveCurveSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lowpass_hz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highpass_hz: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sections: Vec<ShaperSectionSpec>,
}

fn map_shaper(s: &ShaperSpec, notes: &mut Notes) -> ir::Shaper {
    let mut moving: [Option<(ir::Stage, ir::Section)>; 3] = [None; 3];
    for (dst, src) in moving.iter_mut().zip(s.sections.iter()) {
        *dst = Some((map_stage(src.stage), map_section(src.section)));
    }
    if s.sections.len() > 3 {
        notes.add(
            ir::Impact::Cosmetic,
            "native.shaper.sections_truncated",
            format!(
                "shaper had {} sections; ir::Sections carries at most 3 dynamic sections",
                s.sections.len()
            ),
        );
    }
    ir::Shaper {
        pre_lowpass_hz: s.pre_lowpass_hz,
        curve: map_drive_curve(&s.curve),
        lowpass_hz: s.lowpass_hz,
        highpass_hz: s.highpass_hz,
        sections: ir::Sections::new(&[], moving),
    }
}

fn unmap_shaper(s: &ir::Shaper) -> ShaperSpec {
    ShaperSpec {
        pre_lowpass_hz: s.pre_lowpass_hz,
        curve: unmap_drive_curve(&s.curve),
        lowpass_hz: s.lowpass_hz,
        highpass_hz: s.highpass_hz,
        sections: s
            .sections
            .iter()
            .map(|(stage, section)| ShaperSectionSpec {
                stage: unmap_stage(stage),
                section: unmap_section(section),
            })
            .collect(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConverterSpec {
    pub clock_hz: f32,
    pub jitter: f32,
    pub pre_hz: f32,
    pub post_hz: f32,
    pub highpass_hz: f32,
    pub step: f32,
    pub mu: f32,
    pub dither: f32,
    pub drive_in: f32,
    pub drive_out: f32,
    pub soft: f32,
    pub trim: f32,
    pub wet: f32,
    pub dry: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub midrise: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ring_source", rename_all = "snake_case")]
pub enum RingSourceSpec {
    Oscillator,
    Sidechain {
        contour: f32,
        attack: f32,
        release: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bandpass_hz: Option<f32>,
    },
    Radio {
        gain: f32,
        tuned_hz: f32,
        damping: f32,
        makeup: f32,
        product: f32,
        noise: f32,
    },
    Modulated {
        edge: f32,
        fm_ms: f32,
        lfo_rate: RateSpec,
        lfo_depth: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        lfo_square: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RaumModeSpec {
    Grounded,
    Airy,
    Cosmic,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RaumSpec {
    pub mode: RaumModeSpec,
    pub predelay: DelayTimeSpec,
    pub predelay_feedback: f32,
    pub low_shelf_hz: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub freeze: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sparse: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReverbInputTapSpec {
    pub line: u8,
    pub sign: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReverbOutputTapSpec {
    pub line: u8,
    pub weight0: f32,
    pub weight1: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ReverbNetworkSpec {
    pub growth: [f32; ir::NETWORK_LINES],
    pub offset: [f32; ir::NETWORK_LINES],
    pub sequence: [u8; ir::NETWORK_LINES],
    pub inputs_l: [ReverbInputTapSpec; 10],
    pub inputs_r: [ReverbInputTapSpec; 10],
    pub inject_lead: u32,
    pub taps_l: [ReverbOutputTapSpec; 8],
    pub taps_r: [ReverbOutputTapSpec; 8],
    pub units: [[u16; 3]; 4],
    pub unit_count: u8,
    pub unit_feedback: f32,
    pub hf: [f32; 3],
    pub level: [f32; 2],
    pub shelf_hz: f32,
    pub rate: f32,
    pub max_rate: f32,
    pub glide_s: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CombNetworkSpec {
    pub combs_ms: [f32; 8],
    pub allpasses_ms: [f32; 4],
    pub spread_ms: f32,
    pub input_gain: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HadamardNetworkSpec {
    pub lines: u8,
    pub shape: f32,
    pub diffusers: bool,
    pub diffuser_ms: f32,
    pub decay_low: f32,
    pub decay_high: f32,
    pub low_hz: f32,
    pub high_hz: f32,
    pub low_cut: bool,
    pub high_cut: bool,
    pub freeze: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "network_kind", rename_all = "snake_case")]
pub enum ReverbNetworkKindSpec {
    Lines(Box<ReverbNetworkSpec>),
    Combs(CombNetworkSpec),
    Hadamard(HadamardNetworkSpec),
    Plate,
    Raum(RaumSpec),
}

fn map_reverb_network(n: &ReverbNetworkKindSpec) -> ir::Network {
    match n {
        ReverbNetworkKindSpec::Lines(spec) => {
            let map_in = |arr: [ReverbInputTapSpec; 10]| arr.map(|t| (t.line, t.sign));
            let map_out =
                |arr: [ReverbOutputTapSpec; 8]| arr.map(|t| (t.line, t.weight0, t.weight1));
            ir::Network::Lines(ir::Shared::owned(ir::ReverbNetwork {
                growth: spec.growth,
                offset: spec.offset,
                sequence: spec.sequence,
                inputs: [map_in(spec.inputs_l), map_in(spec.inputs_r)],
                inject_lead: spec.inject_lead,
                taps: [map_out(spec.taps_l), map_out(spec.taps_r)],
                units: spec.units,
                unit_count: spec.unit_count,
                unit_feedback: spec.unit_feedback,
                hf: spec.hf,
                level: spec.level,
                shelf_hz: spec.shelf_hz,
                rate: spec.rate,
                max_rate: spec.max_rate,
                glide_s: spec.glide_s,
            }))
        }
        ReverbNetworkKindSpec::Combs(c) => ir::Network::Combs(ir::Shared::owned(ir::CombNetwork {
            combs_ms: c.combs_ms,
            allpasses_ms: c.allpasses_ms,
            spread_ms: c.spread_ms,
            input_gain: c.input_gain,
        })),
        ReverbNetworkKindSpec::Hadamard(h) => ir::Network::Hadamard(ir::HadamardNetwork {
            lines: h.lines,
            shape: h.shape,
            diffusers: h.diffusers,
            diffuser_ms: h.diffuser_ms,
            decay_low: h.decay_low,
            decay_high: h.decay_high,
            low_hz: h.low_hz,
            high_hz: h.high_hz,
            low_cut: h.low_cut,
            high_cut: h.high_cut,
            freeze: h.freeze,
        }),
        ReverbNetworkKindSpec::Plate => ir::Network::Plate,
        ReverbNetworkKindSpec::Raum(r) => ir::Network::Raum(ir::Raum {
            mode: match r.mode {
                RaumModeSpec::Grounded => ir::RaumMode::Grounded,
                RaumModeSpec::Airy => ir::RaumMode::Airy,
                RaumModeSpec::Cosmic => ir::RaumMode::Cosmic,
            },
            predelay: map_delay_time(r.predelay),
            predelay_feedback: r.predelay_feedback,
            low_shelf_hz: r.low_shelf_hz,
            freeze: r.freeze,
            sparse: r.sparse,
        }),
    }
}

fn unmap_reverb_network(n: &ir::Network) -> ReverbNetworkKindSpec {
    match n {
        ir::Network::Lines(net) => {
            let [in_l, in_r] = net.inputs;
            let [t_l, t_r] = net.taps;
            ReverbNetworkKindSpec::Lines(Box::new(ReverbNetworkSpec {
                growth: net.growth,
                offset: net.offset,
                sequence: net.sequence,
                inputs_l: in_l.map(|(line, sign)| ReverbInputTapSpec { line, sign }),
                inputs_r: in_r.map(|(line, sign)| ReverbInputTapSpec { line, sign }),
                inject_lead: net.inject_lead,
                taps_l: t_l.map(|(line, weight0, weight1)| ReverbOutputTapSpec {
                    line,
                    weight0,
                    weight1,
                }),
                taps_r: t_r.map(|(line, weight0, weight1)| ReverbOutputTapSpec {
                    line,
                    weight0,
                    weight1,
                }),
                units: net.units,
                unit_count: net.unit_count,
                unit_feedback: net.unit_feedback,
                hf: net.hf,
                level: net.level,
                shelf_hz: net.shelf_hz,
                rate: net.rate,
                max_rate: net.max_rate,
                glide_s: net.glide_s,
            }))
        }
        ir::Network::Combs(c) => ReverbNetworkKindSpec::Combs(CombNetworkSpec {
            combs_ms: c.combs_ms,
            allpasses_ms: c.allpasses_ms,
            spread_ms: c.spread_ms,
            input_gain: c.input_gain,
        }),
        ir::Network::Hadamard(h) => ReverbNetworkKindSpec::Hadamard(HadamardNetworkSpec {
            lines: h.lines,
            shape: h.shape,
            diffusers: h.diffusers,
            diffuser_ms: h.diffuser_ms,
            decay_low: h.decay_low,
            decay_high: h.decay_high,
            low_hz: h.low_hz,
            high_hz: h.high_hz,
            low_cut: h.low_cut,
            high_cut: h.high_cut,
            freeze: h.freeze,
        }),
        ir::Network::Plate => ReverbNetworkKindSpec::Plate,
        ir::Network::Raum(r) => ReverbNetworkKindSpec::Raum(RaumSpec {
            mode: match r.mode {
                ir::RaumMode::Grounded => RaumModeSpec::Grounded,
                ir::RaumMode::Airy => RaumModeSpec::Airy,
                ir::RaumMode::Cosmic => RaumModeSpec::Cosmic,
            },
            predelay: unmap_delay_time(r.predelay),
            predelay_feedback: r.predelay_feedback,
            low_shelf_hz: r.low_shelf_hz,
            freeze: r.freeze,
            sparse: r.sparse,
        }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CompressorSpec {
    pub threshold_db: f32,
    pub ratio: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub knee_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub makeup_db: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub makeup_slope: f32,
    #[serde(default = "default_true")]
    pub link: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_mode: Option<CompLinkModeSpec>,
    #[serde(default = "default_one_f32")]
    pub mix: f32,
    #[serde(default)]
    pub detector: DetectorSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain_hz: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidechain_bus: Option<u16>,
}

const fn map_compressor(c: CompressorSpec) -> ir::Compressor {
    let link_mode = match c.link_mode {
        Some(m) => map_comp_link_mode(m),
        None if c.link => ir::CompLinkMode::StereoMax,
        None => ir::CompLinkMode::Unlinked,
    };
    ir::Compressor {
        threshold_db: c.threshold_db,
        ratio: c.ratio,
        knee_db: c.knee_db,
        attack_ms: c.attack_ms,
        release_ms: c.release_ms,
        makeup_db: c.makeup_db,
        makeup_slope: c.makeup_slope,
        link: c.link,
        link_mode,
        mix: c.mix,
        detector: map_detector(c.detector),
        sidechain_hz: c.sidechain_hz,
        sidechain_bus: c.sidechain_bus,
    }
}

const fn unmap_compressor(c: ir::Compressor) -> CompressorSpec {
    CompressorSpec {
        threshold_db: c.threshold_db,
        ratio: c.ratio,
        knee_db: c.knee_db,
        attack_ms: c.attack_ms,
        release_ms: c.release_ms,
        makeup_db: c.makeup_db,
        makeup_slope: c.makeup_slope,
        link: c.link,
        link_mode: Some(unmap_comp_link_mode(c.link_mode)),
        mix: c.mix,
        detector: unmap_detector(c.detector),
        sidechain_hz: c.sidechain_hz,
        sidechain_bus: c.sidechain_bus,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolaritySpec {
    Normal,
    Inverted,
}

const fn map_polarity(p: PolaritySpec) -> ir::Polarity {
    match p {
        PolaritySpec::Normal => ir::Polarity::Normal,
        PolaritySpec::Inverted => ir::Polarity::Inverted,
    }
}

const fn unmap_polarity(p: ir::Polarity) -> PolaritySpec {
    match p {
        ir::Polarity::Normal => PolaritySpec::Normal,
        ir::Polarity::Inverted => PolaritySpec::Inverted,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnsembleVoicesSpec {
    pub delay: [f32; ir::ENSEMBLE_VOICES],
    pub rate: [f32; ir::ENSEMBLE_VOICES],
    pub start: [f32; ir::ENSEMBLE_VOICES],
    pub bend: [f32; ir::ENSEMBLE_VOICES],
    pub wobble_rate: [f32; ir::ENSEMBLE_VOICES],
    pub wobble: [f32; ir::ENSEMBLE_VOICES],
    pub smooth_hz: [f32; ir::ENSEMBLE_VOICES],
    pub filter: [SectionSpec; ir::ENSEMBLE_VOICES],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CombModeSpec {
    Standard,
    ThruZero,
    Scan,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScanShapeSpec {
    Triangle,
    SawUp,
    SawDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "voicing_kind", rename_all = "snake_case")]
pub enum AmpVoicingSpec {
    CleanCombo,
    BritishHighGain,
    ModernHighGain,
    ClassACombo,
    LeadHighGain,
    HardClipPedal,
    BassTube,
    BassInvader,
    MidOverdrive { variant: u8 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoWahModeSpec {
    LowPass,
    #[default]
    BandPass,
    HighPass,
    Peak,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TremoloShapeSpec {
    #[default]
    Sine,
    Triangle,
    Saw,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MultibandBandSpec {
    pub threshold_db: f32,
    pub ratio: f32,
    pub knee_db: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub makeup_db: f32,
    pub gain_db: f32,
    #[serde(
        default = "default_upward_threshold_db",
        skip_serializing_if = "is_default_upward_threshold"
    )]
    pub upward_threshold_db: f32,
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    pub upward_ratio: f32,
    #[serde(
        default = "default_upward_max_gain_db",
        skip_serializing_if = "is_default_upward_max_gain"
    )]
    pub upward_max_gain_db: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bypass: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelightTypeSpec {
    #[default]
    SpringA,
    SpringB,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuperfastChannelSpec {
    Normal,
    Crunch,
    #[default]
    Overdrive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpPreampModelSpec {
    #[default]
    Suitcase,
    Mk1,
    Wurli,
    Tube,
}

/// Complete declarative enum covering all 56 [`ir::EffectKind`] variants.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EffectKindSpec {
    Gain {
        gain: f32,
    },
    Invert {
        #[serde(default, skip_serializing_if = "is_false")]
        phase: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        swap: bool,
    },
    Stereo {
        width: f32,
        pan: f32,
    },
    Matrix {
        rows: [[f32; 2]; 2],
    },
    /// Backwards-compatible v1/v2 4-band EQ (also decodes v1 `hp_hz`/`lp_hz` as `EqPass`).
    Eq {
        bands: [BellSpec; 4],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hp_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lp_hz: Option<f32>,
    },
    EqPass {
        bands: [BellSpec; 4],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hp_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lp_hz: Option<f32>,
    },
    Filter {
        pass: PassSpec,
        hz: f32,
        stages: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ladder: Option<LadderSpec>,
        damping: [f32; 3],
        #[serde(default = "default_one_f32")]
        gain: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        band_2v1: bool,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        octaves: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        q_octaves: f32,
    },
    Formant {
        talk: f32,
        sharp: f32,
        size: f32,
        set: VowelSetSpec,
    },
    Cascade {
        hz: f32,
        gain: f32,
        shifts: [f32; 2],
        stages: [CascadeStageSpec; 3],
    },
    Clocked {
        shape: ClockedShapeSpec,
        cutoff: f32,
        resonance: f32,
    },
    Shaper {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pre_lowpass_hz: Option<f32>,
        curve: DriveCurveSpec,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lowpass_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        highpass_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sections: Vec<ShaperSectionSpec>,
    },
    Crush {
        rate: f32,
        bits: f32,
        noise: f32,
        noise_tone: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        converter: Option<ConverterSpec>,
    },
    Overdrive {
        split_hz: [f32; 3],
        smooth_hz: [f32; 3],
        drive: f32,
        mix: f32,
        level: f32,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        curve: Vec<f32>,
    },
    Clipper {
        drive: f32,
        limit: f32,
        tone_hz: f32,
        coupling_hz: f32,
        saturation: f32,
        slope: f32,
        asymmetry: f32,
        dc_hz: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
    },
    RingMod {
        hz: f32,
        spread: f32,
        bias: f32,
        quadrature: f32,
        drive: f32,
        highpass_hz: f32,
        feedback: f32,
        wet: f32,
        #[serde(rename = "ring_dry")]
        dry: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        gate: bool,
        source: RingSourceSpec,
    },
    Sends {
        levels: [f32; 8],
    },
    Convolution {
        impulse: u16,
    },
    Reverb {
        seconds: f32,
        size: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        network: Option<ReverbNetworkKindSpec>,
        damping: f32,
        diffusion: f32,
        predelay_ms: f32,
        high_cut_hz: f32,
        low_shelf_db: f32,
        stereo: f32,
        modulation_ms: f32,
        modulation_hz: f32,
    },
    Compressor {
        threshold_db: f32,
        ratio: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        knee_db: f32,
        attack_ms: f32,
        release_ms: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        makeup_db: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        makeup_slope: f32,
        #[serde(default = "default_true")]
        link: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        link_mode: Option<CompLinkModeSpec>,
        #[serde(default = "default_one_f32")]
        mix: f32,
        #[serde(default)]
        detector: DetectorSpec,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_bus: Option<u16>,
    },
    Strip {
        compressor: CompressorSpec,
        shaper: ShaperSpec,
    },
    Limiter {
        input_db: f32,
        ceiling_db: f32,
        release_ms: f32,
        knee_db: f32,
        attack_ms: f32,
        smooth_ms: f32,
        slow: f32,
        lookahead_ms: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        clip: bool,
    },
    Delay {
        time: DelayTimeSpec,
        depth_ms: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        second_head: bool,
        input: [[f32; 2]; 2],
        feedback: [[f32; 2]; 2],
        output_matrix: [[f32; 2]; 2],
        damping_hz: f32,
        low_cut_hz: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        steep_low_cut: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        body: Vec<SectionSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        triangle_s: Option<f32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        shape: Vec<f32>,
        noise: [f32; 2],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        high_shelf: Option<BellSpec>,
        spread_ms: f32,
        rate: RateSpec,
        phase: f32,
        direct: f32,
    },
    Scanner {
        sections: u8,
        henry: f32,
        farad: f32,
        last_farad: f32,
        load_ohm: f32,
        hz: f32,
        lead: f32,
        split_hz: f32,
        high: f32,
        blend: f32,
        mix: f32,
        shunt_ohm: [f32; 6],
        taps: [u8; 9],
    },
    Shifter {
        time: DelayTimeSpec,
        right: f32,
        feedback: f32,
        cross: f32,
        speed: [f32; 2],
    },
    Phaser {
        stages: u8,
        #[serde(default, skip_serializing_if = "is_false")]
        triangle: bool,
        hz: f32,
        spread_hz: f32,
        exponent: f32,
        feedback: f32,
        phase: f32,
        rate: RateSpec,
    },
    Notches {
        stages: u8,
        hz: f32,
        octaves: f32,
        spread: f32,
        spread_swing: f32,
        spread_limit: f32,
        feedback: f32,
        loop_width: f32,
        loop_top: f32,
        rounding: f32,
        depth: f32,
        warp: f32,
        phase: f32,
        mix: f32,
        low_cut_hz: f32,
        internal_hz: f32,
        rate: RateSpec,
        polarity: PolaritySpec,
    },
    Ensemble {
        voices: Box<EnsembleVoicesSpec>,
        span: f32,
        hz: f32,
        sweep: f32,
        levels: [f32; ir::ENSEMBLE_VOICES],
        angles: [f32; ir::ENSEMBLE_VOICES],
        scatter: [f32; ir::ENSEMBLE_VOICES],
        feedback: f32,
        polarity: PolaritySpec,
        input: f32,
        wet: f32,
        direct: f32,
        shelf: SectionSpec,
    },
    CombBank {
        root_hz: f32,
        lowest_hz: f32,
        feedback: f32,
        voices: f32,
        damping: f32,
        depth: f32,
        offset: f32,
        scan_depth: f32,
        width: f32,
        mix: f32,
        ratio: [f32; 4],
        detune: [f32; 4],
        rate: RateSpec,
        polarity: PolaritySpec,
        mode: CombModeSpec,
        scan_shape: ScanShapeSpec,
    },
    Comb {
        hz: f32,
        feedback: f32,
        octaves: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        forward: bool,
    },
    Transient {
        attack: f32,
        sustain: f32,
        gain_db: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        clip: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_bus: Option<u16>,
    },
    Rotary {
        #[serde(default, skip_serializing_if = "is_false")]
        fast: bool,
        horn_slow_hz: f32,
        horn_fast_hz: f32,
        drum_slow_hz: f32,
        drum_fast_hz: f32,
        accel_hi: f32,
        accel_lo: f32,
        crossover_hz: f32,
        balance: f32,
        distance: f32,
        mix: f32,
    },
    Gater {
        rate: RateSpec,
        shape: f32,
        noise: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        stutter: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mute_input: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        active: bool,
    },
    BeatMasher {
        length_beats: f32,
        rotate: f32,
        gate: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        reverse: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        wrap: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mash: bool,
    },
    BeatSlicer {
        bars: u8,
        pattern: u8,
        style: u8,
        buzz: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        gate: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        slice: bool,
    },
    ReverseGrain {
        speed: f32,
        grain_ms: f32,
        pitch_ratio: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        forward: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        invert_grains: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        reverse: bool,
    },
    TransposeStretch {
        semitones: f32,
        amount: f32,
        grain_ms: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        stretch: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        grain_mode: bool,
        bars: u8,
    },
    DualDelay {
        predelay_l: DelayTimeSpec,
        predelay_r: DelayTimeSpec,
        time_l: DelayTimeSpec,
        time_r: DelayTimeSpec,
        feedback_l: f32,
        feedback_r: f32,
        cross_feedback: f32,
        level_l: f32,
        level_r: f32,
        width: f32,
    },
    StereoDetune {
        split_hz: f32,
        ratio: f32,
        spread: f32,
        mix: f32,
    },
    Wah {
        peak_hz: f32,
        peak_q: f32,
        peak_gain: f32,
        low_hz: f32,
        low_gain: f32,
        mid_hz: f32,
        mid_gain: f32,
        high_hz: f32,
        high_gain: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
    },
    AmpStack {
        voicing: AmpVoicingSpec,
        preamp_gain: f32,
        alt_preamp_gain: f32,
        drive: f32,
        master: f32,
        bass_db: f32,
        mid_db: f32,
        mid_hz: f32,
        treble_db: f32,
        presence_db: f32,
        resonance_db: f32,
        tone_cut_hz: f32,
        tremolo_hz: f32,
        tremolo_depth: f32,
        geq_gain_db: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        high_gain: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        bright: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        low_boost: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        high_boost: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        geq_enabled: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
        geq_db: [f32; 9],
    },
    Cabinet {
        model: u8,
        size: f32,
        air: f32,
        bass_db: f32,
        treble_db: f32,
    },
    ColorSat {
        character: u8,
        #[serde(default, skip_serializing_if = "is_false")]
        boost: bool,
        drive: f32,
        boost_db: f32,
        bass_saver: f32,
        lpf_hz: f32,
        hpf_hz: f32,
        bass_db: f32,
        mid_db: f32,
        mid_hz: f32,
        mid_q: f32,
        treble_db: f32,
        mix: f32,
    },
    SpectralMorph {
        morph: f32,
        amount: f32,
        bank: u8,
        #[serde(default, skip_serializing_if = "is_false")]
        tracking: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fingerprints: Option<Vec<[f32; 16]>>,
    },
    Gate {
        threshold_db: f32,
        exp_threshold_db: f32,
        ratio: f32,
        range_db: f32,
        hysteresis_db: f32,
        attack_ms: f32,
        hold_ms: f32,
        release_ms: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sc_hpf_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sc_lpf_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "is_false")]
        link: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_bus: Option<u16>,
    },
    AutoWah {
        base_hz: f32,
        depth: f32,
        sensitivity: f32,
        attack_ms: f32,
        release_ms: f32,
        resonance: f32,
        level_db: f32,
        mix: f32,
        rate: RateSpec,
        mode: AutoWahModeSpec,
        #[serde(default, skip_serializing_if = "is_false")]
        invert: bool,
    },
    Tremolo {
        shape: TremoloShapeSpec,
        rate: RateSpec,
        depth: f32,
        stereo_phase_deg: f32,
        smooth: f32,
        gain: f32,
    },
    MultibandComp {
        low_hz: f32,
        high_hz: f32,
        output_db: f32,
        mix: f32,
        bands: [MultibandBandSpec; 3],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_hz: Option<f32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sidechain_bus: Option<u16>,
    },
    ReverbDelight {
        #[serde(default, skip_serializing_if = "is_false")]
        verb_on: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        bright: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        trem_on: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
        verb_type: DelightTypeSpec,
        trem_rate: RateSpec,
        verb_volume: f32,
        volume: f32,
        bass_db: f32,
        treble_db: f32,
        trem_depth: f32,
        trem_sag: f32,
    },
    SurroundPanner {
        offset_x: f32,
        offset_y: f32,
        distance: f32,
        azimuth: f32,
        size: f32,
        divergence: f32,
        lfe_db: f32,
        gain: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        polar: bool,
    },
    Superfast100 {
        channel: SuperfastChannelSpec,
        gain: f32,
        master: f32,
        bass_db: f32,
        mid_db: f32,
        treble_db: f32,
        presence_db: f32,
        depth_db: f32,
        output_db: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        bright: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
    },
    Chainsaw {
        drive: f32,
        low: f32,
        high: f32,
        level: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
    },
    EpPreamps {
        model: EpPreampModelSpec,
        trem_rate: RateSpec,
        eq_mode: u8,
        trem_mode: u8,
        trem_wave: u8,
        drive: f32,
        bass_db: f32,
        mid_db: f32,
        treble_db: f32,
        passive_bass_db: f32,
        brilliant_db: f32,
        trem_depth: f32,
        trem_width: f32,
        output_db: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        stereo_pan: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
    },
    Fuzz {
        gain: f32,
        tone: f32,
        bass_db: f32,
        treble_db: f32,
        bias: f32,
        level: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
    },
    BigFuzz {
        sustain: f32,
        tone: f32,
        bass_db: f32,
        treble_db: f32,
        level: f32,
        mix: f32,
        #[serde(default, skip_serializing_if = "is_false")]
        bass_boost: bool,
        #[serde(default, skip_serializing_if = "is_false")]
        mono: bool,
    },
    Other {},
    OtherWet {},
}

/// A full effect unit (`kind` + `bypass` + `output` + `dry`), wire-compatible
/// with v1 `[[graph.effects]]` entries and used across all racks and graphs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectSpec {
    #[serde(flatten)]
    pub kind: EffectKindSpec,
    #[serde(default, skip_serializing_if = "is_false")]
    pub bypass: bool,
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    pub output: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub dry: f32,
}

/// Backwards-compatible alias for v1 callers referencing `GraphEffectSpec`.
pub type GraphEffectSpec = EffectSpec;

/// One occupied slot inside a slotted effect rack (avoids `None` entries in TOML arrays).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EffectSlotSpec {
    pub slot: u16,
    #[serde(flatten)]
    pub effect: EffectSpec,
}

/// Translates an [`EffectSpec`] into an [`ir::Effect`] (exhaustive over all 56 variants).
pub(crate) fn map_effect(spec: &EffectSpec, notes: &mut Notes) -> ir::Effect {
    let kind = match &spec.kind {
        EffectKindSpec::Gain { gain } => ir::EffectKind::Gain(*gain),
        EffectKindSpec::Invert { phase, swap } => ir::EffectKind::Invert {
            phase: *phase,
            swap: *swap,
        },
        EffectKindSpec::Stereo { width, pan } => ir::EffectKind::Stereo {
            width: *width,
            pan: *pan,
        },
        EffectKindSpec::Matrix { rows } => ir::EffectKind::Matrix(*rows),
        EffectKindSpec::Eq {
            bands,
            hp_hz,
            lp_hz,
        } => {
            let bands = bands.map(map_bell);
            if hp_hz.is_some() || lp_hz.is_some() {
                ir::EffectKind::EqPass {
                    bands,
                    hp_hz: *hp_hz,
                    lp_hz: *lp_hz,
                }
            } else {
                ir::EffectKind::Eq(bands)
            }
        }
        EffectKindSpec::EqPass {
            bands,
            hp_hz,
            lp_hz,
        } => ir::EffectKind::EqPass {
            bands: bands.map(map_bell),
            hp_hz: *hp_hz,
            lp_hz: *lp_hz,
        },
        EffectKindSpec::Filter {
            pass,
            hz,
            stages,
            ladder,
            damping,
            gain,
            band_2v1,
            octaves,
            q_octaves,
        } => ir::EffectKind::Filter(ir::Filter {
            pass: map_pass(*pass),
            hz: *hz,
            stages: *stages,
            ladder: ladder.map(map_ladder),
            damping: *damping,
            gain: *gain,
            band_2v1: *band_2v1,
            octaves: *octaves,
            q_octaves: *q_octaves,
        }),
        EffectKindSpec::Formant {
            talk,
            sharp,
            size,
            set,
        } => ir::EffectKind::Formant(ir::Formant {
            talk: *talk,
            sharp: *sharp,
            size: *size,
            set: match set {
                VowelSetSpec::First => ir::VowelSet::First,
                VowelSetSpec::Second => ir::VowelSet::Second,
            },
        }),
        EffectKindSpec::Cascade {
            hz,
            gain,
            shifts,
            stages,
        } => ir::EffectKind::Cascade(ir::Cascade {
            hz: *hz,
            gain: *gain,
            shifts: *shifts,
            stages: stages.map(|s| ir::CascadeStage {
                q: s.q,
                limit: s.limit,
                peak: s.peak,
                morph: s.morph,
                wet: s.wet,
            }),
        }),
        EffectKindSpec::Clocked {
            shape,
            cutoff,
            resonance,
        } => ir::EffectKind::Clocked(ir::Clocked {
            shape: match shape {
                ClockedShapeSpec::Allpass => ir::ClockedShape::Allpass,
                ClockedShapeSpec::VowelLow => ir::ClockedShape::VowelLow,
                ClockedShapeSpec::VowelHigh => ir::ClockedShape::VowelHigh,
            },
            cutoff: *cutoff,
            resonance: *resonance,
        }),
        EffectKindSpec::Shaper {
            pre_lowpass_hz,
            curve,
            lowpass_hz,
            highpass_hz,
            sections,
        } => ir::EffectKind::Shaper(map_shaper(
            &ShaperSpec {
                pre_lowpass_hz: *pre_lowpass_hz,
                curve: curve.clone(),
                lowpass_hz: *lowpass_hz,
                highpass_hz: *highpass_hz,
                sections: sections.clone(),
            },
            notes,
        )),
        EffectKindSpec::Crush {
            rate,
            bits,
            noise,
            noise_tone,
            converter,
        } => ir::EffectKind::Crush(ir::Crush {
            rate: *rate,
            bits: *bits,
            noise: *noise,
            noise_tone: *noise_tone,
            converter: converter.map(|c| ir::Converter {
                clock_hz: c.clock_hz,
                jitter: c.jitter,
                pre_hz: c.pre_hz,
                post_hz: c.post_hz,
                highpass_hz: c.highpass_hz,
                step: c.step,
                mu: c.mu,
                dither: c.dither,
                drive_in: c.drive_in,
                drive_out: c.drive_out,
                soft: c.soft,
                trim: c.trim,
                wet: c.wet,
                dry: c.dry,
                midrise: c.midrise,
            }),
        }),
        EffectKindSpec::Overdrive {
            split_hz,
            smooth_hz,
            drive,
            mix,
            level,
            curve,
        } => ir::EffectKind::Overdrive(ir::Overdrive {
            split_hz: *split_hz,
            smooth_hz: *smooth_hz,
            drive: *drive,
            mix: *mix,
            level: *level,
            curve: Cow::Owned(curve.clone()),
        }),
        EffectKindSpec::Clipper {
            drive,
            limit,
            tone_hz,
            coupling_hz,
            saturation,
            slope,
            asymmetry,
            dc_hz,
            mono,
        } => ir::EffectKind::Clipper(ir::Clipper {
            drive: *drive,
            limit: *limit,
            tone_hz: *tone_hz,
            coupling_hz: *coupling_hz,
            saturation: *saturation,
            slope: *slope,
            asymmetry: *asymmetry,
            dc_hz: *dc_hz,
            mono: *mono,
        }),
        EffectKindSpec::RingMod {
            hz,
            spread,
            bias,
            quadrature,
            drive,
            highpass_hz,
            feedback,
            wet,
            dry,
            gate,
            source,
        } => ir::EffectKind::RingMod(ir::RingMod {
            hz: *hz,
            spread: *spread,
            bias: *bias,
            quadrature: *quadrature,
            drive: *drive,
            highpass_hz: *highpass_hz,
            feedback: *feedback,
            wet: *wet,
            dry: *dry,
            gate: *gate,
            source: match *source {
                RingSourceSpec::Oscillator => ir::RingSource::Oscillator,
                RingSourceSpec::Sidechain {
                    contour,
                    attack,
                    release,
                    bandpass_hz,
                } => ir::RingSource::Sidechain {
                    contour,
                    attack,
                    release,
                    bandpass_hz,
                },
                RingSourceSpec::Radio {
                    gain,
                    tuned_hz,
                    damping,
                    makeup,
                    product,
                    noise,
                } => ir::RingSource::Radio {
                    gain,
                    tuned_hz,
                    damping,
                    makeup,
                    product,
                    noise,
                },
                RingSourceSpec::Modulated {
                    edge,
                    fm_ms,
                    lfo_rate,
                    lfo_depth,
                    lfo_square,
                } => ir::RingSource::Modulated {
                    edge,
                    fm_ms,
                    lfo_rate: map_rate(lfo_rate),
                    lfo_depth,
                    lfo_square,
                },
            },
        }),
        EffectKindSpec::Sends { levels } => ir::EffectKind::Sends(*levels),
        EffectKindSpec::Convolution { impulse } => {
            ir::EffectKind::Convolution { impulse: *impulse }
        }
        EffectKindSpec::Reverb {
            seconds,
            size,
            network,
            damping,
            diffusion,
            predelay_ms,
            high_cut_hz,
            low_shelf_db,
            stereo,
            modulation_ms,
            modulation_hz,
        } => ir::EffectKind::Reverb(ir::Reverb {
            seconds: *seconds,
            size: *size,
            network: network.as_ref().map(map_reverb_network),
            damping: *damping,
            diffusion: *diffusion,
            predelay_ms: *predelay_ms,
            high_cut_hz: *high_cut_hz,
            low_shelf_db: *low_shelf_db,
            stereo: *stereo,
            modulation_ms: *modulation_ms,
            modulation_hz: *modulation_hz,
        }),
        EffectKindSpec::Compressor {
            threshold_db,
            ratio,
            knee_db,
            attack_ms,
            release_ms,
            makeup_db,
            makeup_slope,
            link,
            link_mode,
            mix,
            detector,
            sidechain_hz,
            sidechain_bus,
        } => ir::EffectKind::Compressor(map_compressor(CompressorSpec {
            threshold_db: *threshold_db,
            ratio: *ratio,
            knee_db: *knee_db,
            attack_ms: *attack_ms,
            release_ms: *release_ms,
            makeup_db: *makeup_db,
            makeup_slope: *makeup_slope,
            link: *link,
            link_mode: *link_mode,
            mix: *mix,
            detector: *detector,
            sidechain_hz: *sidechain_hz,
            sidechain_bus: *sidechain_bus,
        })),
        EffectKindSpec::Strip { compressor, shaper } => ir::EffectKind::Strip(ir::Strip {
            compressor: map_compressor(*compressor),
            shaper: map_shaper(shaper, notes),
        }),
        EffectKindSpec::Limiter {
            input_db,
            ceiling_db,
            release_ms,
            knee_db,
            attack_ms,
            smooth_ms,
            slow,
            lookahead_ms,
            clip,
        } => ir::EffectKind::Limiter(ir::Limiter {
            input_db: *input_db,
            ceiling_db: *ceiling_db,
            release_ms: *release_ms,
            knee_db: *knee_db,
            attack_ms: *attack_ms,
            smooth_ms: *smooth_ms,
            slow: *slow,
            lookahead_ms: *lookahead_ms,
            clip: *clip,
        }),
        EffectKindSpec::Delay {
            time,
            depth_ms,
            second_head,
            input,
            feedback,
            output_matrix,
            damping_hz,
            low_cut_hz,
            steep_low_cut,
            body,
            triangle_s,
            shape,
            noise,
            high_shelf,
            spread_ms,
            rate,
            phase,
            direct,
        } => ir::EffectKind::Delay(ir::Delay {
            time: map_delay_time(*time),
            depth_ms: *depth_ms,
            second_head: *second_head,
            input: *input,
            feedback: *feedback,
            output: *output_matrix,
            damping_hz: *damping_hz,
            low_cut_hz: *low_cut_hz,
            steep_low_cut: *steep_low_cut,
            body: Cow::Owned(body.iter().copied().map(map_section).collect()),
            triangle_s: *triangle_s,
            shape: Cow::Owned(shape.clone()),
            noise: *noise,
            high_shelf: high_shelf.map(map_bell),
            spread_ms: *spread_ms,
            rate: map_rate(*rate),
            phase: *phase,
            direct: *direct,
        }),
        EffectKindSpec::Scanner {
            sections,
            henry,
            farad,
            last_farad,
            load_ohm,
            hz,
            lead,
            split_hz,
            high,
            blend,
            mix,
            shunt_ohm,
            taps,
        } => ir::EffectKind::Scanner(ir::Scanner {
            sections: *sections,
            henry: *henry,
            farad: *farad,
            last_farad: *last_farad,
            load_ohm: *load_ohm,
            hz: *hz,
            lead: *lead,
            split_hz: *split_hz,
            high: *high,
            blend: *blend,
            mix: *mix,
            shunt_ohm: *shunt_ohm,
            taps: *taps,
        }),
        EffectKindSpec::Shifter {
            time,
            right,
            feedback,
            cross,
            speed,
        } => ir::EffectKind::Shifter(ir::Shifter {
            time: map_delay_time(*time),
            right: *right,
            feedback: *feedback,
            cross: *cross,
            speed: *speed,
        }),
        EffectKindSpec::Phaser {
            stages,
            triangle,
            hz,
            spread_hz,
            exponent,
            feedback,
            phase,
            rate,
        } => ir::EffectKind::Phaser(ir::Phaser {
            stages: *stages,
            triangle: *triangle,
            hz: *hz,
            spread_hz: *spread_hz,
            exponent: *exponent,
            feedback: *feedback,
            phase: *phase,
            rate: map_rate(*rate),
        }),
        EffectKindSpec::Notches {
            stages,
            hz,
            octaves,
            spread,
            spread_swing,
            spread_limit,
            feedback,
            loop_width,
            loop_top,
            rounding,
            depth,
            warp,
            phase,
            mix,
            low_cut_hz,
            internal_hz,
            rate,
            polarity,
        } => ir::EffectKind::Notches(ir::Notches {
            stages: *stages,
            hz: *hz,
            octaves: *octaves,
            spread: *spread,
            spread_swing: *spread_swing,
            spread_limit: *spread_limit,
            feedback: *feedback,
            loop_width: *loop_width,
            loop_top: *loop_top,
            rounding: *rounding,
            depth: *depth,
            warp: *warp,
            phase: *phase,
            mix: *mix,
            low_cut_hz: *low_cut_hz,
            internal_hz: *internal_hz,
            rate: map_rate(*rate),
            polarity: map_polarity(*polarity),
        }),
        EffectKindSpec::Ensemble {
            voices,
            span,
            hz,
            sweep,
            levels,
            angles,
            scatter,
            feedback,
            polarity,
            input,
            wet,
            direct,
            shelf,
        } => ir::EffectKind::Ensemble(ir::Ensemble {
            voices: ir::Shared::owned(ir::EnsembleVoices {
                delay: voices.delay,
                rate: voices.rate,
                start: voices.start,
                bend: voices.bend,
                wobble_rate: voices.wobble_rate,
                wobble: voices.wobble,
                smooth_hz: voices.smooth_hz,
                filter: voices.filter.map(map_section),
            }),
            span: *span,
            hz: *hz,
            sweep: *sweep,
            levels: *levels,
            angles: *angles,
            scatter: *scatter,
            feedback: *feedback,
            polarity: map_polarity(*polarity),
            input: *input,
            wet: *wet,
            direct: *direct,
            shelf: map_section(*shelf),
        }),
        EffectKindSpec::CombBank {
            root_hz,
            lowest_hz,
            feedback,
            voices,
            damping,
            depth,
            offset,
            scan_depth,
            width,
            mix,
            ratio,
            detune,
            rate,
            polarity,
            mode,
            scan_shape,
        } => ir::EffectKind::CombBank(ir::CombBank {
            root_hz: *root_hz,
            lowest_hz: *lowest_hz,
            feedback: *feedback,
            voices: *voices,
            damping: *damping,
            depth: *depth,
            offset: *offset,
            scan_depth: *scan_depth,
            width: *width,
            mix: *mix,
            ratio: *ratio,
            detune: *detune,
            rate: map_rate(*rate),
            polarity: map_polarity(*polarity),
            mode: match mode {
                CombModeSpec::Standard => ir::CombMode::Standard,
                CombModeSpec::ThruZero => ir::CombMode::ThruZero,
                CombModeSpec::Scan => ir::CombMode::Scan,
            },
            scan_shape: match scan_shape {
                ScanShapeSpec::Triangle => ir::ScanShape::Triangle,
                ScanShapeSpec::SawUp => ir::ScanShape::SawUp,
                ScanShapeSpec::SawDown => ir::ScanShape::SawDown,
            },
        }),
        EffectKindSpec::Comb {
            hz,
            feedback,
            octaves,
            forward,
        } => ir::EffectKind::Comb(ir::Comb {
            hz: *hz,
            feedback: *feedback,
            octaves: *octaves,
            forward: *forward,
        }),
        EffectKindSpec::Transient {
            attack,
            sustain,
            gain_db,
            clip,
            sidechain_bus,
        } => ir::EffectKind::Transient(ir::Transient {
            attack: *attack,
            sustain: *sustain,
            gain_db: *gain_db,
            clip: *clip,
            sidechain_bus: *sidechain_bus,
        }),
        EffectKindSpec::Rotary {
            fast,
            horn_slow_hz,
            horn_fast_hz,
            drum_slow_hz,
            drum_fast_hz,
            accel_hi,
            accel_lo,
            crossover_hz,
            balance,
            distance,
            mix,
        } => ir::EffectKind::Rotary(ir::Rotary {
            fast: *fast,
            horn_slow_hz: *horn_slow_hz,
            horn_fast_hz: *horn_fast_hz,
            drum_slow_hz: *drum_slow_hz,
            drum_fast_hz: *drum_fast_hz,
            accel_hi: *accel_hi,
            accel_lo: *accel_lo,
            crossover_hz: *crossover_hz,
            balance: *balance,
            distance: *distance,
            mix: *mix,
        }),
        EffectKindSpec::Gater {
            rate,
            shape,
            noise,
            mix,
            stutter,
            mute_input,
            active,
        } => ir::EffectKind::Gater(ir::Gater {
            rate: map_rate(*rate),
            shape: *shape,
            noise: *noise,
            mix: *mix,
            stutter: *stutter,
            mute_input: *mute_input,
            active: *active,
        }),
        EffectKindSpec::BeatMasher {
            length_beats,
            rotate,
            gate,
            mix,
            reverse,
            wrap,
            mash,
        } => ir::EffectKind::BeatMasher(ir::BeatMasher {
            length_beats: *length_beats,
            rotate: *rotate,
            gate: *gate,
            mix: *mix,
            reverse: *reverse,
            wrap: *wrap,
            mash: *mash,
        }),
        EffectKindSpec::BeatSlicer {
            bars,
            pattern,
            style,
            buzz,
            mix,
            gate,
            slice,
        } => ir::EffectKind::BeatSlicer(ir::BeatSlicer {
            bars: *bars,
            pattern: *pattern,
            style: *style,
            buzz: *buzz,
            mix: *mix,
            gate: *gate,
            slice: *slice,
        }),
        EffectKindSpec::ReverseGrain {
            speed,
            grain_ms,
            pitch_ratio,
            mix,
            forward,
            invert_grains,
            reverse,
        } => ir::EffectKind::ReverseGrain(ir::ReverseGrain {
            speed: *speed,
            grain_ms: *grain_ms,
            pitch_ratio: *pitch_ratio,
            mix: *mix,
            forward: *forward,
            invert_grains: *invert_grains,
            reverse: *reverse,
        }),
        EffectKindSpec::TransposeStretch {
            semitones,
            amount,
            grain_ms,
            mix,
            stretch,
            grain_mode,
            bars,
        } => ir::EffectKind::TransposeStretch(ir::TransposeStretch {
            semitones: *semitones,
            amount: *amount,
            grain_ms: *grain_ms,
            mix: *mix,
            stretch: *stretch,
            grain_mode: *grain_mode,
            bars: *bars,
        }),
        EffectKindSpec::DualDelay {
            predelay_l,
            predelay_r,
            time_l,
            time_r,
            feedback_l,
            feedback_r,
            cross_feedback,
            level_l,
            level_r,
            width,
        } => ir::EffectKind::DualDelay(ir::DualDelay {
            predelay_l: map_delay_time(*predelay_l),
            predelay_r: map_delay_time(*predelay_r),
            time_l: map_delay_time(*time_l),
            time_r: map_delay_time(*time_r),
            feedback_l: *feedback_l,
            feedback_r: *feedback_r,
            cross_feedback: *cross_feedback,
            level_l: *level_l,
            level_r: *level_r,
            width: *width,
        }),
        EffectKindSpec::StereoDetune {
            split_hz,
            ratio,
            spread,
            mix,
        } => ir::EffectKind::StereoDetune(ir::StereoDetune {
            split_hz: *split_hz,
            ratio: *ratio,
            spread: *spread,
            mix: *mix,
        }),
        EffectKindSpec::Wah {
            peak_hz,
            peak_q,
            peak_gain,
            low_hz,
            low_gain,
            mid_hz,
            mid_gain,
            high_hz,
            high_gain,
            mono,
        } => ir::EffectKind::Wah(ir::Wah {
            peak_hz: *peak_hz,
            peak_q: *peak_q,
            peak_gain: *peak_gain,
            low_hz: *low_hz,
            low_gain: *low_gain,
            mid_hz: *mid_hz,
            mid_gain: *mid_gain,
            high_hz: *high_hz,
            high_gain: *high_gain,
            mono: *mono,
        }),
        EffectKindSpec::AmpStack {
            voicing,
            preamp_gain,
            alt_preamp_gain,
            drive,
            master,
            bass_db,
            mid_db,
            mid_hz,
            treble_db,
            presence_db,
            resonance_db,
            tone_cut_hz,
            tremolo_hz,
            tremolo_depth,
            geq_gain_db,
            high_gain,
            bright,
            low_boost,
            high_boost,
            geq_enabled,
            mono,
            geq_db,
        } => ir::EffectKind::AmpStack(ir::AmpStack {
            voicing: match *voicing {
                AmpVoicingSpec::CleanCombo => ir::AmpVoicing::CleanCombo,
                AmpVoicingSpec::BritishHighGain => ir::AmpVoicing::BritishHighGain,
                AmpVoicingSpec::ModernHighGain => ir::AmpVoicing::ModernHighGain,
                AmpVoicingSpec::ClassACombo => ir::AmpVoicing::ClassACombo,
                AmpVoicingSpec::LeadHighGain => ir::AmpVoicing::LeadHighGain,
                AmpVoicingSpec::HardClipPedal => ir::AmpVoicing::HardClipPedal,
                AmpVoicingSpec::BassTube => ir::AmpVoicing::BassTube,
                AmpVoicingSpec::BassInvader => ir::AmpVoicing::BassInvader,
                AmpVoicingSpec::MidOverdrive { variant } => ir::AmpVoicing::MidOverdrive(variant),
            },
            preamp_gain: *preamp_gain,
            alt_preamp_gain: *alt_preamp_gain,
            drive: *drive,
            master: *master,
            bass_db: *bass_db,
            mid_db: *mid_db,
            mid_hz: *mid_hz,
            treble_db: *treble_db,
            presence_db: *presence_db,
            resonance_db: *resonance_db,
            tone_cut_hz: *tone_cut_hz,
            tremolo_hz: *tremolo_hz,
            tremolo_depth: *tremolo_depth,
            geq_gain_db: *geq_gain_db,
            high_gain: *high_gain,
            bright: *bright,
            low_boost: *low_boost,
            high_boost: *high_boost,
            geq_enabled: *geq_enabled,
            mono: *mono,
            geq_db: *geq_db,
        }),
        EffectKindSpec::Cabinet {
            model,
            size,
            air,
            bass_db,
            treble_db,
        } => ir::EffectKind::Cabinet(ir::Cabinet {
            model: *model,
            size: *size,
            air: *air,
            bass_db: *bass_db,
            treble_db: *treble_db,
        }),
        EffectKindSpec::ColorSat {
            character,
            boost,
            drive,
            boost_db,
            bass_saver,
            lpf_hz,
            hpf_hz,
            bass_db,
            mid_db,
            mid_hz,
            mid_q,
            treble_db,
            mix,
        } => ir::EffectKind::ColorSat(ir::ColorSat {
            character: *character,
            boost: *boost,
            drive: *drive,
            boost_db: *boost_db,
            bass_saver: *bass_saver,
            lpf_hz: *lpf_hz,
            hpf_hz: *hpf_hz,
            bass_db: *bass_db,
            mid_db: *mid_db,
            mid_hz: *mid_hz,
            mid_q: *mid_q,
            treble_db: *treble_db,
            mix: *mix,
        }),
        EffectKindSpec::SpectralMorph {
            morph,
            amount,
            bank,
            tracking,
            fingerprints,
        } => ir::EffectKind::SpectralMorph(ir::SpectralMorph {
            morph: *morph,
            amount: *amount,
            bank: *bank,
            tracking: *tracking,
            fingerprints: fingerprints
                .as_ref()
                .map(|fp| Arc::<[[f32; 16]]>::from(fp.as_slice())),
        }),
        EffectKindSpec::Gate {
            threshold_db,
            exp_threshold_db,
            ratio,
            range_db,
            hysteresis_db,
            attack_ms,
            hold_ms,
            release_ms,
            mix,
            sc_hpf_hz,
            sc_lpf_hz,
            link,
            sidechain_bus,
        } => ir::EffectKind::Gate(ir::Gate {
            threshold_db: *threshold_db,
            exp_threshold_db: *exp_threshold_db,
            ratio: *ratio,
            range_db: *range_db,
            hysteresis_db: *hysteresis_db,
            attack_ms: *attack_ms,
            hold_ms: *hold_ms,
            release_ms: *release_ms,
            mix: *mix,
            sc_hpf_hz: *sc_hpf_hz,
            sc_lpf_hz: *sc_lpf_hz,
            link: *link,
            sidechain_bus: *sidechain_bus,
        }),
        EffectKindSpec::AutoWah {
            base_hz,
            depth,
            sensitivity,
            attack_ms,
            release_ms,
            resonance,
            level_db,
            mix,
            rate,
            mode,
            invert,
        } => ir::EffectKind::AutoWah(ir::AutoWah {
            base_hz: *base_hz,
            depth: *depth,
            sensitivity: *sensitivity,
            attack_ms: *attack_ms,
            release_ms: *release_ms,
            resonance: *resonance,
            level_db: *level_db,
            mix: *mix,
            rate: map_rate(*rate),
            mode: match mode {
                AutoWahModeSpec::LowPass => ir::AutoWahMode::LowPass,
                AutoWahModeSpec::BandPass => ir::AutoWahMode::BandPass,
                AutoWahModeSpec::HighPass => ir::AutoWahMode::HighPass,
                AutoWahModeSpec::Peak => ir::AutoWahMode::Peak,
            },
            invert: *invert,
        }),
        EffectKindSpec::Tremolo {
            shape,
            rate,
            depth,
            stereo_phase_deg,
            smooth,
            gain,
        } => ir::EffectKind::Tremolo(ir::Tremolo {
            shape: match shape {
                TremoloShapeSpec::Sine => ir::TremoloShape::Sine,
                TremoloShapeSpec::Triangle => ir::TremoloShape::Triangle,
                TremoloShapeSpec::Saw => ir::TremoloShape::Saw,
                TremoloShapeSpec::Square => ir::TremoloShape::Square,
            },
            rate: map_rate(*rate),
            depth: *depth,
            stereo_phase_deg: *stereo_phase_deg,
            smooth: *smooth,
            gain: *gain,
        }),
        EffectKindSpec::MultibandComp {
            low_hz,
            high_hz,
            output_db,
            mix,
            bands,
            sidechain_hz,
            sidechain_bus,
        } => ir::EffectKind::MultibandComp(ir::MultibandComp {
            low_hz: *low_hz,
            high_hz: *high_hz,
            output_db: *output_db,
            mix: *mix,
            bands: bands.map(|b| ir::MultibandBand {
                threshold_db: b.threshold_db,
                ratio: b.ratio,
                knee_db: b.knee_db,
                attack_ms: b.attack_ms,
                release_ms: b.release_ms,
                makeup_db: b.makeup_db,
                gain_db: b.gain_db,
                upward_threshold_db: b.upward_threshold_db,
                upward_ratio: b.upward_ratio,
                upward_max_gain_db: b.upward_max_gain_db,
                bypass: b.bypass,
                solo: b.solo,
            }),
            sidechain_hz: *sidechain_hz,
            sidechain_bus: *sidechain_bus,
        }),
        EffectKindSpec::ReverbDelight {
            verb_on,
            bright,
            trem_on,
            mono,
            verb_type,
            trem_rate,
            verb_volume,
            volume,
            bass_db,
            treble_db,
            trem_depth,
            trem_sag,
        } => ir::EffectKind::ReverbDelight(ir::ReverbDelight {
            verb_on: *verb_on,
            bright: *bright,
            trem_on: *trem_on,
            mono: *mono,
            verb_type: match verb_type {
                DelightTypeSpec::SpringA => ir::DelightType::SpringA,
                DelightTypeSpec::SpringB => ir::DelightType::SpringB,
            },
            trem_rate: map_rate(*trem_rate),
            verb_volume: *verb_volume,
            volume: *volume,
            bass_db: *bass_db,
            treble_db: *treble_db,
            trem_depth: *trem_depth,
            trem_sag: *trem_sag,
        }),
        EffectKindSpec::SurroundPanner {
            offset_x,
            offset_y,
            distance,
            azimuth,
            size,
            divergence,
            lfe_db,
            gain,
            polar,
        } => ir::EffectKind::SurroundPanner(ir::SurroundPanner {
            offset_x: *offset_x,
            offset_y: *offset_y,
            distance: *distance,
            azimuth: *azimuth,
            size: *size,
            divergence: *divergence,
            lfe_db: *lfe_db,
            gain: *gain,
            polar: *polar,
        }),
        EffectKindSpec::Superfast100 {
            channel,
            gain,
            master,
            bass_db,
            mid_db,
            treble_db,
            presence_db,
            depth_db,
            output_db,
            bright,
            mono,
        } => ir::EffectKind::Superfast100(ir::Superfast100 {
            channel: match channel {
                SuperfastChannelSpec::Normal => ir::SuperfastChannel::Normal,
                SuperfastChannelSpec::Crunch => ir::SuperfastChannel::Crunch,
                SuperfastChannelSpec::Overdrive => ir::SuperfastChannel::Overdrive,
            },
            gain: *gain,
            master: *master,
            bass_db: *bass_db,
            mid_db: *mid_db,
            treble_db: *treble_db,
            presence_db: *presence_db,
            depth_db: *depth_db,
            output_db: *output_db,
            bright: *bright,
            mono: *mono,
        }),
        EffectKindSpec::Chainsaw {
            drive,
            low,
            high,
            level,
            mix,
            mono,
        } => ir::EffectKind::Chainsaw(ir::Chainsaw {
            drive: *drive,
            low: *low,
            high: *high,
            level: *level,
            mix: *mix,
            mono: *mono,
        }),
        EffectKindSpec::EpPreamps {
            model,
            trem_rate,
            eq_mode,
            trem_mode,
            trem_wave,
            drive,
            bass_db,
            mid_db,
            treble_db,
            passive_bass_db,
            brilliant_db,
            trem_depth,
            trem_width,
            output_db,
            stereo_pan,
            mono,
        } => ir::EffectKind::EpPreamps(ir::EpPreamps {
            model: match model {
                EpPreampModelSpec::Suitcase => ir::EpPreampModel::Suitcase,
                EpPreampModelSpec::Mk1 => ir::EpPreampModel::Mk1,
                EpPreampModelSpec::Wurli => ir::EpPreampModel::Wurli,
                EpPreampModelSpec::Tube => ir::EpPreampModel::Tube,
            },
            trem_rate: map_rate(*trem_rate),
            eq_mode: *eq_mode,
            trem_mode: *trem_mode,
            trem_wave: *trem_wave,
            drive: *drive,
            bass_db: *bass_db,
            mid_db: *mid_db,
            treble_db: *treble_db,
            passive_bass_db: *passive_bass_db,
            brilliant_db: *brilliant_db,
            trem_depth: *trem_depth,
            trem_width: *trem_width,
            output_db: *output_db,
            stereo_pan: *stereo_pan,
            mono: *mono,
        }),
        EffectKindSpec::Fuzz {
            gain,
            tone,
            bass_db,
            treble_db,
            bias,
            level,
            mix,
            mono,
        } => ir::EffectKind::Fuzz(ir::Fuzz {
            gain: *gain,
            tone: *tone,
            bass_db: *bass_db,
            treble_db: *treble_db,
            bias: *bias,
            level: *level,
            mix: *mix,
            mono: *mono,
        }),
        EffectKindSpec::BigFuzz {
            sustain,
            tone,
            bass_db,
            treble_db,
            level,
            mix,
            bass_boost,
            mono,
        } => ir::EffectKind::BigFuzz(ir::BigFuzz {
            sustain: *sustain,
            tone: *tone,
            bass_db: *bass_db,
            treble_db: *treble_db,
            level: *level,
            mix: *mix,
            bass_boost: *bass_boost,
            mono: *mono,
        }),
        EffectKindSpec::Other {} => ir::EffectKind::Other,
        EffectKindSpec::OtherWet {} => ir::EffectKind::OtherWet,
    };
    ir::Effect {
        kind,
        bypass: spec.bypass,
        output: spec.output,
        dry: spec.dry,
    }
}

/// Losslessly translates any [`ir::Effect`] into an [`EffectSpec`] (exhaustive over all 56 variants).
pub(crate) fn unmap_effect(effect: &ir::Effect) -> EffectSpec {
    let kind = match &effect.kind {
        ir::EffectKind::Gain(gain) => EffectKindSpec::Gain { gain: *gain },
        ir::EffectKind::Invert { phase, swap } => EffectKindSpec::Invert {
            phase: *phase,
            swap: *swap,
        },
        ir::EffectKind::Stereo { width, pan } => EffectKindSpec::Stereo {
            width: *width,
            pan: *pan,
        },
        ir::EffectKind::Matrix(rows) => EffectKindSpec::Matrix { rows: *rows },
        ir::EffectKind::Eq(bands) => EffectKindSpec::Eq {
            bands: bands.map(unmap_bell),
            hp_hz: None,
            lp_hz: None,
        },
        ir::EffectKind::EqPass {
            bands,
            hp_hz,
            lp_hz,
        } => EffectKindSpec::EqPass {
            bands: bands.map(unmap_bell),
            hp_hz: *hp_hz,
            lp_hz: *lp_hz,
        },
        ir::EffectKind::Filter(f) => EffectKindSpec::Filter {
            pass: unmap_pass(f.pass),
            hz: f.hz,
            stages: f.stages,
            ladder: f.ladder.map(unmap_ladder),
            damping: f.damping,
            gain: f.gain,
            band_2v1: f.band_2v1,
            octaves: f.octaves,
            q_octaves: f.q_octaves,
        },
        ir::EffectKind::Formant(f) => EffectKindSpec::Formant {
            talk: f.talk,
            sharp: f.sharp,
            size: f.size,
            set: match f.set {
                ir::VowelSet::First => VowelSetSpec::First,
                ir::VowelSet::Second => VowelSetSpec::Second,
            },
        },
        ir::EffectKind::Cascade(c) => EffectKindSpec::Cascade {
            hz: c.hz,
            gain: c.gain,
            shifts: c.shifts,
            stages: c.stages.map(|s| CascadeStageSpec {
                q: s.q,
                limit: s.limit,
                peak: s.peak,
                morph: s.morph,
                wet: s.wet,
            }),
        },
        ir::EffectKind::Clocked(c) => EffectKindSpec::Clocked {
            shape: match c.shape {
                ir::ClockedShape::Allpass => ClockedShapeSpec::Allpass,
                ir::ClockedShape::VowelLow => ClockedShapeSpec::VowelLow,
                ir::ClockedShape::VowelHigh => ClockedShapeSpec::VowelHigh,
            },
            cutoff: c.cutoff,
            resonance: c.resonance,
        },
        ir::EffectKind::Shaper(s) => {
            let sp = unmap_shaper(s);
            EffectKindSpec::Shaper {
                pre_lowpass_hz: sp.pre_lowpass_hz,
                curve: sp.curve,
                lowpass_hz: sp.lowpass_hz,
                highpass_hz: sp.highpass_hz,
                sections: sp.sections,
            }
        }
        ir::EffectKind::Crush(c) => EffectKindSpec::Crush {
            rate: c.rate,
            bits: c.bits,
            noise: c.noise,
            noise_tone: c.noise_tone,
            converter: c.converter.map(|cv| ConverterSpec {
                clock_hz: cv.clock_hz,
                jitter: cv.jitter,
                pre_hz: cv.pre_hz,
                post_hz: cv.post_hz,
                highpass_hz: cv.highpass_hz,
                step: cv.step,
                mu: cv.mu,
                dither: cv.dither,
                drive_in: cv.drive_in,
                drive_out: cv.drive_out,
                soft: cv.soft,
                trim: cv.trim,
                wet: cv.wet,
                dry: cv.dry,
                midrise: cv.midrise,
            }),
        },
        ir::EffectKind::Overdrive(o) => EffectKindSpec::Overdrive {
            split_hz: o.split_hz,
            smooth_hz: o.smooth_hz,
            drive: o.drive,
            mix: o.mix,
            level: o.level,
            curve: o.curve.to_vec(),
        },
        ir::EffectKind::Clipper(c) => EffectKindSpec::Clipper {
            drive: c.drive,
            limit: c.limit,
            tone_hz: c.tone_hz,
            coupling_hz: c.coupling_hz,
            saturation: c.saturation,
            slope: c.slope,
            asymmetry: c.asymmetry,
            dc_hz: c.dc_hz,
            mono: c.mono,
        },
        ir::EffectKind::RingMod(r) => EffectKindSpec::RingMod {
            hz: r.hz,
            spread: r.spread,
            bias: r.bias,
            quadrature: r.quadrature,
            drive: r.drive,
            highpass_hz: r.highpass_hz,
            feedback: r.feedback,
            wet: r.wet,
            dry: r.dry,
            gate: r.gate,
            source: match r.source {
                ir::RingSource::Oscillator => RingSourceSpec::Oscillator,
                ir::RingSource::Sidechain {
                    contour,
                    attack,
                    release,
                    bandpass_hz,
                } => RingSourceSpec::Sidechain {
                    contour,
                    attack,
                    release,
                    bandpass_hz,
                },
                ir::RingSource::Radio {
                    gain,
                    tuned_hz,
                    damping,
                    makeup,
                    product,
                    noise,
                } => RingSourceSpec::Radio {
                    gain,
                    tuned_hz,
                    damping,
                    makeup,
                    product,
                    noise,
                },
                ir::RingSource::Modulated {
                    edge,
                    fm_ms,
                    lfo_rate,
                    lfo_depth,
                    lfo_square,
                } => RingSourceSpec::Modulated {
                    edge,
                    fm_ms,
                    lfo_rate: unmap_rate(lfo_rate),
                    lfo_depth,
                    lfo_square,
                },
            },
        },
        ir::EffectKind::Sends(levels) => EffectKindSpec::Sends { levels: *levels },
        ir::EffectKind::Convolution { impulse } => {
            EffectKindSpec::Convolution { impulse: *impulse }
        }
        ir::EffectKind::Reverb(r) => EffectKindSpec::Reverb {
            seconds: r.seconds,
            size: r.size,
            network: r.network.as_ref().map(unmap_reverb_network),
            damping: r.damping,
            diffusion: r.diffusion,
            predelay_ms: r.predelay_ms,
            high_cut_hz: r.high_cut_hz,
            low_shelf_db: r.low_shelf_db,
            stereo: r.stereo,
            modulation_ms: r.modulation_ms,
            modulation_hz: r.modulation_hz,
        },
        ir::EffectKind::Compressor(c) => {
            let cs = unmap_compressor(*c);
            EffectKindSpec::Compressor {
                threshold_db: cs.threshold_db,
                ratio: cs.ratio,
                knee_db: cs.knee_db,
                attack_ms: cs.attack_ms,
                release_ms: cs.release_ms,
                makeup_db: cs.makeup_db,
                makeup_slope: cs.makeup_slope,
                link: cs.link,
                link_mode: cs.link_mode,
                mix: cs.mix,
                detector: cs.detector,
                sidechain_hz: cs.sidechain_hz,
                sidechain_bus: cs.sidechain_bus,
            }
        }
        ir::EffectKind::Strip(st) => EffectKindSpec::Strip {
            compressor: unmap_compressor(st.compressor),
            shaper: unmap_shaper(&st.shaper),
        },
        ir::EffectKind::Limiter(l) => EffectKindSpec::Limiter {
            input_db: l.input_db,
            ceiling_db: l.ceiling_db,
            release_ms: l.release_ms,
            knee_db: l.knee_db,
            attack_ms: l.attack_ms,
            smooth_ms: l.smooth_ms,
            slow: l.slow,
            lookahead_ms: l.lookahead_ms,
            clip: l.clip,
        },
        ir::EffectKind::Delay(d) => EffectKindSpec::Delay {
            time: unmap_delay_time(d.time),
            depth_ms: d.depth_ms,
            second_head: d.second_head,
            input: d.input,
            feedback: d.feedback,
            output_matrix: d.output,
            damping_hz: d.damping_hz,
            low_cut_hz: d.low_cut_hz,
            steep_low_cut: d.steep_low_cut,
            body: d.body.iter().copied().map(unmap_section).collect(),
            triangle_s: d.triangle_s,
            shape: d.shape.to_vec(),
            noise: d.noise,
            high_shelf: d.high_shelf.map(unmap_bell),
            spread_ms: d.spread_ms,
            rate: unmap_rate(d.rate),
            phase: d.phase,
            direct: d.direct,
        },
        ir::EffectKind::Scanner(s) => EffectKindSpec::Scanner {
            sections: s.sections,
            henry: s.henry,
            farad: s.farad,
            last_farad: s.last_farad,
            load_ohm: s.load_ohm,
            hz: s.hz,
            lead: s.lead,
            split_hz: s.split_hz,
            high: s.high,
            blend: s.blend,
            mix: s.mix,
            shunt_ohm: s.shunt_ohm,
            taps: s.taps,
        },
        ir::EffectKind::Shifter(s) => EffectKindSpec::Shifter {
            time: unmap_delay_time(s.time),
            right: s.right,
            feedback: s.feedback,
            cross: s.cross,
            speed: s.speed,
        },
        ir::EffectKind::Phaser(p) => EffectKindSpec::Phaser {
            stages: p.stages,
            triangle: p.triangle,
            hz: p.hz,
            spread_hz: p.spread_hz,
            exponent: p.exponent,
            feedback: p.feedback,
            phase: p.phase,
            rate: unmap_rate(p.rate),
        },
        ir::EffectKind::Notches(n) => EffectKindSpec::Notches {
            stages: n.stages,
            hz: n.hz,
            octaves: n.octaves,
            spread: n.spread,
            spread_swing: n.spread_swing,
            spread_limit: n.spread_limit,
            feedback: n.feedback,
            loop_width: n.loop_width,
            loop_top: n.loop_top,
            rounding: n.rounding,
            depth: n.depth,
            warp: n.warp,
            phase: n.phase,
            mix: n.mix,
            low_cut_hz: n.low_cut_hz,
            internal_hz: n.internal_hz,
            rate: unmap_rate(n.rate),
            polarity: unmap_polarity(n.polarity),
        },
        ir::EffectKind::Ensemble(e) => EffectKindSpec::Ensemble {
            voices: Box::new(EnsembleVoicesSpec {
                delay: e.voices.delay,
                rate: e.voices.rate,
                start: e.voices.start,
                bend: e.voices.bend,
                wobble_rate: e.voices.wobble_rate,
                wobble: e.voices.wobble,
                smooth_hz: e.voices.smooth_hz,
                filter: e.voices.filter.map(unmap_section),
            }),
            span: e.span,
            hz: e.hz,
            sweep: e.sweep,
            levels: e.levels,
            angles: e.angles,
            scatter: e.scatter,
            feedback: e.feedback,
            polarity: unmap_polarity(e.polarity),
            input: e.input,
            wet: e.wet,
            direct: e.direct,
            shelf: unmap_section(e.shelf),
        },
        ir::EffectKind::CombBank(cb) => EffectKindSpec::CombBank {
            root_hz: cb.root_hz,
            lowest_hz: cb.lowest_hz,
            feedback: cb.feedback,
            voices: cb.voices,
            damping: cb.damping,
            depth: cb.depth,
            offset: cb.offset,
            scan_depth: cb.scan_depth,
            width: cb.width,
            mix: cb.mix,
            ratio: cb.ratio,
            detune: cb.detune,
            rate: unmap_rate(cb.rate),
            polarity: unmap_polarity(cb.polarity),
            mode: match cb.mode {
                ir::CombMode::Standard => CombModeSpec::Standard,
                ir::CombMode::ThruZero => CombModeSpec::ThruZero,
                ir::CombMode::Scan => CombModeSpec::Scan,
            },
            scan_shape: match cb.scan_shape {
                ir::ScanShape::Triangle => ScanShapeSpec::Triangle,
                ir::ScanShape::SawUp => ScanShapeSpec::SawUp,
                ir::ScanShape::SawDown => ScanShapeSpec::SawDown,
            },
        },
        ir::EffectKind::Comb(c) => EffectKindSpec::Comb {
            hz: c.hz,
            feedback: c.feedback,
            octaves: c.octaves,
            forward: c.forward,
        },
        ir::EffectKind::Transient(t) => EffectKindSpec::Transient {
            attack: t.attack,
            sustain: t.sustain,
            gain_db: t.gain_db,
            clip: t.clip,
            sidechain_bus: t.sidechain_bus,
        },
        ir::EffectKind::Rotary(r) => EffectKindSpec::Rotary {
            fast: r.fast,
            horn_slow_hz: r.horn_slow_hz,
            horn_fast_hz: r.horn_fast_hz,
            drum_slow_hz: r.drum_slow_hz,
            drum_fast_hz: r.drum_fast_hz,
            accel_hi: r.accel_hi,
            accel_lo: r.accel_lo,
            crossover_hz: r.crossover_hz,
            balance: r.balance,
            distance: r.distance,
            mix: r.mix,
        },
        ir::EffectKind::Gater(g) => EffectKindSpec::Gater {
            rate: unmap_rate(g.rate),
            shape: g.shape,
            noise: g.noise,
            mix: g.mix,
            stutter: g.stutter,
            mute_input: g.mute_input,
            active: g.active,
        },
        ir::EffectKind::BeatMasher(bm) => EffectKindSpec::BeatMasher {
            length_beats: bm.length_beats,
            rotate: bm.rotate,
            gate: bm.gate,
            mix: bm.mix,
            reverse: bm.reverse,
            wrap: bm.wrap,
            mash: bm.mash,
        },
        ir::EffectKind::BeatSlicer(bs) => EffectKindSpec::BeatSlicer {
            bars: bs.bars,
            pattern: bs.pattern,
            style: bs.style,
            buzz: bs.buzz,
            mix: bs.mix,
            gate: bs.gate,
            slice: bs.slice,
        },
        ir::EffectKind::ReverseGrain(rg) => EffectKindSpec::ReverseGrain {
            speed: rg.speed,
            grain_ms: rg.grain_ms,
            pitch_ratio: rg.pitch_ratio,
            mix: rg.mix,
            forward: rg.forward,
            invert_grains: rg.invert_grains,
            reverse: rg.reverse,
        },
        ir::EffectKind::TransposeStretch(ts) => EffectKindSpec::TransposeStretch {
            semitones: ts.semitones,
            amount: ts.amount,
            grain_ms: ts.grain_ms,
            mix: ts.mix,
            stretch: ts.stretch,
            grain_mode: ts.grain_mode,
            bars: ts.bars,
        },
        ir::EffectKind::DualDelay(dd) => EffectKindSpec::DualDelay {
            predelay_l: unmap_delay_time(dd.predelay_l),
            predelay_r: unmap_delay_time(dd.predelay_r),
            time_l: unmap_delay_time(dd.time_l),
            time_r: unmap_delay_time(dd.time_r),
            feedback_l: dd.feedback_l,
            feedback_r: dd.feedback_r,
            cross_feedback: dd.cross_feedback,
            level_l: dd.level_l,
            level_r: dd.level_r,
            width: dd.width,
        },
        ir::EffectKind::StereoDetune(sd) => EffectKindSpec::StereoDetune {
            split_hz: sd.split_hz,
            ratio: sd.ratio,
            spread: sd.spread,
            mix: sd.mix,
        },
        ir::EffectKind::Wah(w) => EffectKindSpec::Wah {
            peak_hz: w.peak_hz,
            peak_q: w.peak_q,
            peak_gain: w.peak_gain,
            low_hz: w.low_hz,
            low_gain: w.low_gain,
            mid_hz: w.mid_hz,
            mid_gain: w.mid_gain,
            high_hz: w.high_hz,
            high_gain: w.high_gain,
            mono: w.mono,
        },
        ir::EffectKind::AmpStack(a) => EffectKindSpec::AmpStack {
            voicing: match a.voicing {
                ir::AmpVoicing::CleanCombo => AmpVoicingSpec::CleanCombo,
                ir::AmpVoicing::BritishHighGain => AmpVoicingSpec::BritishHighGain,
                ir::AmpVoicing::ModernHighGain => AmpVoicingSpec::ModernHighGain,
                ir::AmpVoicing::ClassACombo => AmpVoicingSpec::ClassACombo,
                ir::AmpVoicing::LeadHighGain => AmpVoicingSpec::LeadHighGain,
                ir::AmpVoicing::HardClipPedal => AmpVoicingSpec::HardClipPedal,
                ir::AmpVoicing::BassTube => AmpVoicingSpec::BassTube,
                ir::AmpVoicing::BassInvader => AmpVoicingSpec::BassInvader,
                ir::AmpVoicing::MidOverdrive(variant) => AmpVoicingSpec::MidOverdrive { variant },
            },
            preamp_gain: a.preamp_gain,
            alt_preamp_gain: a.alt_preamp_gain,
            drive: a.drive,
            master: a.master,
            bass_db: a.bass_db,
            mid_db: a.mid_db,
            mid_hz: a.mid_hz,
            treble_db: a.treble_db,
            presence_db: a.presence_db,
            resonance_db: a.resonance_db,
            tone_cut_hz: a.tone_cut_hz,
            tremolo_hz: a.tremolo_hz,
            tremolo_depth: a.tremolo_depth,
            geq_gain_db: a.geq_gain_db,
            high_gain: a.high_gain,
            bright: a.bright,
            low_boost: a.low_boost,
            high_boost: a.high_boost,
            geq_enabled: a.geq_enabled,
            mono: a.mono,
            geq_db: a.geq_db,
        },
        ir::EffectKind::Cabinet(c) => EffectKindSpec::Cabinet {
            model: c.model,
            size: c.size,
            air: c.air,
            bass_db: c.bass_db,
            treble_db: c.treble_db,
        },
        ir::EffectKind::ColorSat(cs) => EffectKindSpec::ColorSat {
            character: cs.character,
            boost: cs.boost,
            drive: cs.drive,
            boost_db: cs.boost_db,
            bass_saver: cs.bass_saver,
            lpf_hz: cs.lpf_hz,
            hpf_hz: cs.hpf_hz,
            bass_db: cs.bass_db,
            mid_db: cs.mid_db,
            mid_hz: cs.mid_hz,
            mid_q: cs.mid_q,
            treble_db: cs.treble_db,
            mix: cs.mix,
        },
        ir::EffectKind::SpectralMorph(sm) => EffectKindSpec::SpectralMorph {
            morph: sm.morph,
            amount: sm.amount,
            bank: sm.bank,
            tracking: sm.tracking,
            fingerprints: sm.fingerprints.as_ref().map(|fp| fp.to_vec()),
        },
        ir::EffectKind::Gate(g) => EffectKindSpec::Gate {
            threshold_db: g.threshold_db,
            exp_threshold_db: g.exp_threshold_db,
            ratio: g.ratio,
            range_db: g.range_db,
            hysteresis_db: g.hysteresis_db,
            attack_ms: g.attack_ms,
            hold_ms: g.hold_ms,
            release_ms: g.release_ms,
            mix: g.mix,
            sc_hpf_hz: g.sc_hpf_hz,
            sc_lpf_hz: g.sc_lpf_hz,
            link: g.link,
            sidechain_bus: g.sidechain_bus,
        },
        ir::EffectKind::AutoWah(aw) => EffectKindSpec::AutoWah {
            base_hz: aw.base_hz,
            depth: aw.depth,
            sensitivity: aw.sensitivity,
            attack_ms: aw.attack_ms,
            release_ms: aw.release_ms,
            resonance: aw.resonance,
            level_db: aw.level_db,
            mix: aw.mix,
            rate: unmap_rate(aw.rate),
            mode: match aw.mode {
                ir::AutoWahMode::LowPass => AutoWahModeSpec::LowPass,
                ir::AutoWahMode::BandPass => AutoWahModeSpec::BandPass,
                ir::AutoWahMode::HighPass => AutoWahModeSpec::HighPass,
                ir::AutoWahMode::Peak => AutoWahModeSpec::Peak,
            },
            invert: aw.invert,
        },
        ir::EffectKind::Tremolo(t) => EffectKindSpec::Tremolo {
            shape: match t.shape {
                ir::TremoloShape::Sine => TremoloShapeSpec::Sine,
                ir::TremoloShape::Triangle => TremoloShapeSpec::Triangle,
                ir::TremoloShape::Saw => TremoloShapeSpec::Saw,
                ir::TremoloShape::Square => TremoloShapeSpec::Square,
            },
            rate: unmap_rate(t.rate),
            depth: t.depth,
            stereo_phase_deg: t.stereo_phase_deg,
            smooth: t.smooth,
            gain: t.gain,
        },
        ir::EffectKind::MultibandComp(mc) => EffectKindSpec::MultibandComp {
            low_hz: mc.low_hz,
            high_hz: mc.high_hz,
            output_db: mc.output_db,
            mix: mc.mix,
            bands: mc.bands.map(|b| MultibandBandSpec {
                threshold_db: b.threshold_db,
                ratio: b.ratio,
                knee_db: b.knee_db,
                attack_ms: b.attack_ms,
                release_ms: b.release_ms,
                makeup_db: b.makeup_db,
                gain_db: b.gain_db,
                upward_threshold_db: b.upward_threshold_db,
                upward_ratio: b.upward_ratio,
                upward_max_gain_db: b.upward_max_gain_db,
                bypass: b.bypass,
                solo: b.solo,
            }),
            sidechain_hz: mc.sidechain_hz,
            sidechain_bus: mc.sidechain_bus,
        },
        ir::EffectKind::ReverbDelight(rd) => EffectKindSpec::ReverbDelight {
            verb_on: rd.verb_on,
            bright: rd.bright,
            trem_on: rd.trem_on,
            mono: rd.mono,
            verb_type: match rd.verb_type {
                ir::DelightType::SpringA => DelightTypeSpec::SpringA,
                ir::DelightType::SpringB => DelightTypeSpec::SpringB,
            },
            trem_rate: unmap_rate(rd.trem_rate),
            verb_volume: rd.verb_volume,
            volume: rd.volume,
            bass_db: rd.bass_db,
            treble_db: rd.treble_db,
            trem_depth: rd.trem_depth,
            trem_sag: rd.trem_sag,
        },
        ir::EffectKind::SurroundPanner(sp) => EffectKindSpec::SurroundPanner {
            offset_x: sp.offset_x,
            offset_y: sp.offset_y,
            distance: sp.distance,
            azimuth: sp.azimuth,
            size: sp.size,
            divergence: sp.divergence,
            lfe_db: sp.lfe_db,
            gain: sp.gain,
            polar: sp.polar,
        },
        ir::EffectKind::Superfast100(sf) => EffectKindSpec::Superfast100 {
            channel: match sf.channel {
                ir::SuperfastChannel::Normal => SuperfastChannelSpec::Normal,
                ir::SuperfastChannel::Crunch => SuperfastChannelSpec::Crunch,
                ir::SuperfastChannel::Overdrive => SuperfastChannelSpec::Overdrive,
            },
            gain: sf.gain,
            master: sf.master,
            bass_db: sf.bass_db,
            mid_db: sf.mid_db,
            treble_db: sf.treble_db,
            presence_db: sf.presence_db,
            depth_db: sf.depth_db,
            output_db: sf.output_db,
            bright: sf.bright,
            mono: sf.mono,
        },
        ir::EffectKind::Chainsaw(ch) => EffectKindSpec::Chainsaw {
            drive: ch.drive,
            low: ch.low,
            high: ch.high,
            level: ch.level,
            mix: ch.mix,
            mono: ch.mono,
        },
        ir::EffectKind::EpPreamps(ep) => EffectKindSpec::EpPreamps {
            model: match ep.model {
                ir::EpPreampModel::Suitcase => EpPreampModelSpec::Suitcase,
                ir::EpPreampModel::Mk1 => EpPreampModelSpec::Mk1,
                ir::EpPreampModel::Wurli => EpPreampModelSpec::Wurli,
                ir::EpPreampModel::Tube => EpPreampModelSpec::Tube,
            },
            trem_rate: unmap_rate(ep.trem_rate),
            eq_mode: ep.eq_mode,
            trem_mode: ep.trem_mode,
            trem_wave: ep.trem_wave,
            drive: ep.drive,
            bass_db: ep.bass_db,
            mid_db: ep.mid_db,
            treble_db: ep.treble_db,
            passive_bass_db: ep.passive_bass_db,
            brilliant_db: ep.brilliant_db,
            trem_depth: ep.trem_depth,
            trem_width: ep.trem_width,
            output_db: ep.output_db,
            stereo_pan: ep.stereo_pan,
            mono: ep.mono,
        },
        ir::EffectKind::Fuzz(fz) => EffectKindSpec::Fuzz {
            gain: fz.gain,
            tone: fz.tone,
            bass_db: fz.bass_db,
            treble_db: fz.treble_db,
            bias: fz.bias,
            level: fz.level,
            mix: fz.mix,
            mono: fz.mono,
        },
        ir::EffectKind::BigFuzz(bf) => EffectKindSpec::BigFuzz {
            sustain: bf.sustain,
            tone: bf.tone,
            bass_db: bf.bass_db,
            treble_db: bf.treble_db,
            level: bf.level,
            mix: bf.mix,
            bass_boost: bf.bass_boost,
            mono: bf.mono,
        },
        ir::EffectKind::Other => EffectKindSpec::Other {},
        ir::EffectKind::OtherWet => EffectKindSpec::OtherWet {},
    };
    EffectSpec {
        kind,
        bypass: effect.bypass,
        output: effect.output,
        dry: effect.dry,
    }
}

/// Converts a sparse list of [`EffectSlotSpec`] entries and optional explicit
/// slot count into `Vec<Option<ir::Effect>>`.
pub(crate) fn map_rack(
    slots: &[EffectSlotSpec],
    explicit_len: Option<usize>,
    notes: &mut Notes,
) -> Vec<Option<ir::Effect>> {
    let max_needed = slots
        .iter()
        .map(|s| usize::from(s.slot).saturating_add(1))
        .max()
        .unwrap_or(0);
    let len = explicit_len.unwrap_or(0).max(max_needed);
    let mut out = vec![None; len];
    for entry in slots {
        if let Some(target) = out.get_mut(usize::from(entry.slot)) {
            *target = Some(map_effect(&entry.effect, notes));
        }
    }
    out
}

/// Converts `Vec<Option<ir::Effect>>` into `(slots, explicit_len)` where
/// `explicit_len` is `Some(len)` only when trailing `None` slots exist.
pub(crate) fn unmap_rack(rack: &[Option<ir::Effect>]) -> (Vec<EffectSlotSpec>, Option<usize>) {
    let mut slots = Vec::new();
    let mut max_end = 0usize;
    for (idx, item) in rack.iter().enumerate() {
        if let Some(fx) = item
            && let Ok(slot) = u16::try_from(idx)
        {
            slots.push(EffectSlotSpec {
                slot,
                effect: unmap_effect(fx),
            });
            max_end = idx + 1;
        }
    }
    let explicit_len = (rack.len() > max_end).then_some(rack.len());
    (slots, explicit_len)
}
