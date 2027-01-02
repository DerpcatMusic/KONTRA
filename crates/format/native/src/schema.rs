//! Declarative, versioned schema for open `.kontra` instrument patches (v1 through v3).
//!
//! Serializes cleanly to human-readable TOML, JSON, binary envelopes, unpacked
//! creator folders (`*.kontra.d/`), and 4 KiB-aligned seekable `.kontra` v2
//! bundles while remaining 100% vendor-neutral.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use crate::effects_schema::{
    AmpVoicingSpec, ArModeSpec, AutoWahModeSpec, BellSpec, CascadeStageSpec, ClockedShapeSpec,
    CombModeSpec, CombNetworkSpec, CompLinkModeSpec, CompressorSpec, ConverterSpec, DelayTimeSpec,
    DelightTypeSpec, DetectorSpec, DriveCurveSpec, EffectKindSpec, EffectSlotSpec, EffectSpec,
    EnsembleVoicesSpec, EpPreampModelSpec, EqShapeSpec, GraphEffectSpec, HadamardNetworkSpec,
    LadderSpec, MonarkModeSpec, MultibandBandSpec, PassSpec, PolaritySpec, RateSpec, RaumModeSpec,
    RaumSpec, ReverbInputTapSpec, ReverbNetworkKindSpec, ReverbNetworkSpec, ReverbOutputTapSpec,
    RingSourceSpec, ScanShapeSpec, SectionSpec, ShaperSectionSpec, ShaperSpec, StageSpec,
    SuperfastChannelSpec, SvDualModeSpec, TremoloShapeSpec, VowelSetSpec,
};
pub use crate::generators_schema::{
    AttractorSpec, FormShaperSpec, GeneratorSpec, InharmonicSpec, ModOscKindSpec, ModOscSpec,
    OscWaveSpec, QualitySpec, SideSpec, TuneUnitSpec, WarpShapeSpec, WarpSpec, WavetableSpec,
};
pub use crate::mods_schema::{
    BlendSpec, BreakpointSpec, BreakpointsSpec, ClockSpec, CurveSpec, EffectParamSpec,
    EnvStageSpec, EnvelopeFollowerSpec, FactorSpec, LfoParamSpec, LfoSpec, ModKindSpec,
    ModRouteSpec, ModSpec, NoteExprSpec, ParamAddrSpec, RouteLawSpec, RoutesSpec, SourceParamSpec,
    SourceSpec, TableValueSpec, TermSpec, TimeScaleSpec, TransferSpec, ZoneEnvelopeSpec,
    ZonePointSpec,
};
pub use crate::ui_schema::NativeUiSpec;

/// Current native `.kontra` schema version.
pub const FORMAT_VERSION: u16 = 3;
/// Continue writing v2 for ordinary instruments without authoring rules.
pub(crate) const DATA_VERSION: u16 = 2;

/// Legacy v1 binary envelope magic (`"KTRA"` + version `1` LE).
pub const BINARY_MAGIC: &[u8; 6] = b"KTRA\x01\x00";

/// Seekable v2 4 KiB-aligned bundle magic (`"KTRA"` + version `2` LE).
pub const BUNDLE_MAGIC: &[u8; 6] = b"KTRA\x02\x00";

const fn default_version() -> u16 {
    DATA_VERSION
}

const fn default_voices() -> u16 {
    64
}

const fn default_true() -> bool {
    true
}

const fn default_steal_fade_ms() -> f32 {
    10.0
}

const fn default_one_f32() -> f32 {
    1.0
}

const fn default_one_f64() -> f64 {
    1.0
}

const fn default_release_s() -> f32 {
    0.001_3
}

const fn default_keys() -> [u8; 2] {
    [0, 127]
}

const fn default_velocities() -> [u8; 2] {
    [1, 127]
}

const fn default_root() -> u8 {
    60
}

const fn default_hirand() -> u16 {
    10_000
}

const fn default_amp_split() -> u8 {
    u8::MAX
}

const fn default_volume_tau_ms() -> f32 {
    37.5
}

const fn default_pan_slew_ms() -> f32 {
    50.0
}

const fn default_impulse_size() -> [f32; 2] {
    [1.0, 1.0]
}

fn is_zero_u8(v: &u8) -> bool {
    *v == 0
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

fn is_one_f32(v: &f32) -> bool {
    (*v - 1.0).abs() == 0.0
}

fn is_amp_split_default(v: &u8) -> bool {
    *v == u8::MAX
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_true(v: &bool) -> bool {
    *v
}

fn is_default_output(v: &OutputSpec) -> bool {
    *v == OutputSpec::default()
}

fn is_default_exp2(v: &Exp2Spec) -> bool {
    matches!(v, Exp2Spec::Exact)
}

/// A list written as one number or as a list of numbers.
fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<usize>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(usize),
        Many(Vec<usize>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(v) => vec![v],
        OneOrMany::Many(v) => v,
    })
}

/// Optional microtonal Scala tuning files (`.scl` / `.kbm`) and reference pitch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TuningSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scl_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scl_inline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kbm_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kbm_inline: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_hz: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_key: Option<u8>,
}

/// Rich creator metadata, tags, artwork, and optional Scala microtonal tuning.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InstrumentMetadataSpec {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tuning: Option<TuningSpec>,
}

/// Typed override value inside a [`DeltaPresetSpec`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DeltaValueSpec {
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
}

/// Per-script-slot saved state override inside a [`DeltaPresetSpec`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptSavedOverrideSpec {
    pub slot: usize,
    #[serde(default)]
    pub saved: Vec<String>,
}

/// Non-destructive delta preset referencing a base `.kontra` instrument with
/// sparse semantic-ID macro and parameter overrides.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeltaPresetSpec {
    #[serde(default = "default_version")]
    pub version: u16,
    pub name: String,
    /// Relative path, URI, or identifier of the base `.kontra` / `.kontra.d` instrument.
    pub base_instrument: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Sparse semantic-ID macro overrides (`macro.id -> normalized value`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub macros: BTreeMap<String, f32>,
    /// Sparse semantic-ID parameter overrides (e.g. `"group.0.volume_db"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, DeltaValueSpec>,
    /// Optional per-script-slot persistent state overrides.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub script_saved: Vec<ScriptSavedOverrideSpec>,
}

impl DeltaPresetSpec {
    /// Serializes this delta preset to pretty TOML.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string_pretty(self)
    }

    /// Parses a delta preset from TOML.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Serializes this delta preset to pretty JSON.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Parses a delta preset from JSON.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Applies macro overrides from this preset onto a [`NativeUiSpec`] in place,
    /// returning the count of applied overrides.
    pub fn apply_to_ui(&self, ui: &mut NativeUiSpec) -> usize {
        let mut applied = 0usize;
        for m in &mut ui.macros {
            if let Some(&val) = self.macros.get(&m.id) {
                m.default = val.clamp(0.0, 1.0);
                applied += 1;
            }
        }
        applied
    }

    /// Applies supported semantic-ID parameter and script-saved overrides onto
    /// a cloned/mutable [`InstrumentSpec`], returning keys that did not match.
    pub fn apply_to_spec(&self, spec: &mut InstrumentSpec) -> Vec<String> {
        let mut unmatched = Vec::new();
        for (key, val) in &self.params {
            if !apply_semantic_param(spec, key, val) {
                unmatched.push(key.clone());
            }
        }
        for ov in &self.script_saved {
            if let Some(script) = spec.scripts.iter_mut().find(|s| s.slot == ov.slot) {
                script.saved = ov.saved.clone();
            } else {
                unmatched.push(format!("script.{}.saved", ov.slot));
            }
        }
        unmatched
    }
}

fn delta_as_f32(v: &DeltaValueSpec) -> Option<f32> {
    match *v {
        DeltaValueSpec::Float(f) => Some(f as f32),
        DeltaValueSpec::Int(i) => Some(i as f32),
        _ => None,
    }
}

fn delta_as_f64(v: &DeltaValueSpec) -> Option<f64> {
    match *v {
        DeltaValueSpec::Float(f) => Some(f),
        DeltaValueSpec::Int(i) => Some(i as f64),
        _ => None,
    }
}

fn delta_as_bool(v: &DeltaValueSpec) -> Option<bool> {
    match *v {
        DeltaValueSpec::Bool(b) => Some(b),
        _ => None,
    }
}

fn apply_semantic_param(spec: &mut InstrumentSpec, key: &str, val: &DeltaValueSpec) -> bool {
    let parts: Vec<&str> = key.split('.').collect();
    match parts.as_slice() {
        ["instrument", "voices"] => {
            if let DeltaValueSpec::Int(n) = *val
                && let Ok(v) = u16::try_from(n)
            {
                spec.voices = v;
                return true;
            }
            false
        }
        ["instrument", "output", "volume_db"] => {
            if let Some(v) = delta_as_f32(val) {
                spec.output.volume_db = v;
                return true;
            }
            false
        }
        ["instrument", "output", "pan"] => {
            if let Some(v) = delta_as_f32(val) {
                spec.output.pan = v.clamp(-1.0, 1.0);
                return true;
            }
            false
        }
        ["group", idx_s, field] => {
            let Ok(idx) = idx_s.parse::<usize>() else {
                return false;
            };
            let Some(g) = spec.groups.get_mut(idx) else {
                return false;
            };
            match *field {
                "volume_db" => delta_as_f32(val).is_some_and(|v| {
                    g.volume_db = v;
                    true
                }),
                "pan" => delta_as_f32(val).is_some_and(|v| {
                    g.pan = v.clamp(-1.0, 1.0);
                    true
                }),
                "tune" => delta_as_f64(val).is_some_and(|v| {
                    g.tune = v;
                    true
                }),
                "muted" => delta_as_bool(val).is_some_and(|v| {
                    g.muted = v;
                    true
                }),
                "purged" => delta_as_bool(val).is_some_and(|v| {
                    g.purged = v;
                    true
                }),
                _ => false,
            }
        }
        ["bus", idx_s, field] => {
            let Ok(idx) = idx_s.parse::<usize>() else {
                return false;
            };
            let Some(b) = spec.buses.get_mut(idx) else {
                return false;
            };
            match *field {
                "volume_db" => delta_as_f32(val).is_some_and(|v| {
                    b.volume_db = v;
                    true
                }),
                "pan" => delta_as_f32(val).is_some_and(|v| {
                    b.pan = v.clamp(-1.0, 1.0);
                    true
                }),
                "muted" => delta_as_bool(val).is_some_and(|v| {
                    b.muted = v;
                    true
                }),
                "solo" => delta_as_bool(val).is_some_and(|v| {
                    b.solo = v;
                    true
                }),
                _ => false,
            }
        }
        _ => false,
    }
}

/// A v3 project opts in explicitly. Folder entries are resolved before translation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuilderSpec {
    Source(String),
    Entry(String),
}

/// Top-level native instrument, backwards-compatible with v1 and v2.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstrumentSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builder: Option<BuilderSpec>,
    #[serde(default = "default_version")]
    pub version: u16,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<InstrumentMetadataSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui: Option<NativeUiSpec>,
    #[serde(default = "default_voices")]
    pub voices: u16,
    #[serde(default)]
    pub steal: StealSpec,
    #[serde(default = "default_true")]
    pub steal_released_first: bool,
    #[serde(default = "default_steal_fade_ms")]
    pub steal_fade_ms: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_keyswitch: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub steal_whole_groups: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub recalled: bool,
    #[serde(default, skip_serializing_if = "is_default_exp2")]
    pub route_pitch: Exp2Spec,
    #[serde(default, skip_serializing_if = "is_default_output")]
    pub output: OutputSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub voice_groups: Vec<VoiceGroupSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<BusSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<EffectSlotSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserts_len: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<EffectSlotSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sends_len: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub main: Vec<EffectSlotSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_len: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impulses: Vec<ImpulseSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub responses: Vec<ResponseSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<ScriptSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knob_mods: Vec<KnobModSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knob_blends: Vec<BlendSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knob_lfos: Vec<LfoSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hat_control: Option<HatControlSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<AudioGraphSpec>,
    #[serde(default)]
    pub groups: Vec<GroupSpec>,
}

impl Default for InstrumentSpec {
    fn default() -> Self {
        Self {
            version: DATA_VERSION,
            builder: None,
            name: String::new(),
            metadata: None,
            ui: None,
            voices: default_voices(),
            steal: StealSpec::default(),
            steal_released_first: true,
            steal_fade_ms: default_steal_fade_ms(),
            default_keyswitch: None,
            steal_whole_groups: false,
            recalled: false,
            route_pitch: Exp2Spec::default(),
            output: OutputSpec::default(),
            voice_groups: Vec::new(),
            buses: Vec::new(),
            inserts: Vec::new(),
            inserts_len: None,
            sends: Vec::new(),
            sends_len: None,
            main: Vec::new(),
            main_len: None,
            impulses: Vec::new(),
            responses: Vec::new(),
            scripts: Vec::new(),
            knob_mods: Vec::new(),
            knob_blends: Vec::new(),
            knob_lfos: Vec::new(),
            hat_control: None,
            graph: None,
            groups: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BalanceSpec {
    #[default]
    Linear,
    Cosine,
    HalfSine,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputControllersSpec {
    pub volume: u8,
    pub pan: u8,
    pub top_db: f32,
    pub power: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OutputSpec {
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub volume_db: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pan: f32,
    #[serde(default)]
    pub balance: BalanceSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mono: Option<BalanceSpec>,
    #[serde(default = "default_volume_tau_ms")]
    pub volume_tau_ms: f32,
    #[serde(default = "default_pan_slew_ms")]
    pub pan_slew_ms: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controllers: Option<OutputControllersSpec>,
}

impl Default for OutputSpec {
    fn default() -> Self {
        Self {
            volume_db: 0.0,
            pan: 0.0,
            balance: BalanceSpec::Linear,
            mono: None,
            volume_tau_ms: default_volume_tau_ms(),
            pan_slew_ms: default_pan_slew_ms(),
            controllers: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(tag = "exp2", rename_all = "snake_case")]
pub enum Exp2Spec {
    #[default]
    Exact,
    Quadratic {
        c: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EnergyChannelsSpec {
    Loudest,
    Mean,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct NormalizeSpec {
    pub energy: f32,
    pub max_gain: f32,
    pub floor: f32,
    pub channels: EnergyChannelsSpec,
    #[serde(default, skip_serializing_if = "is_false")]
    pub after_resample: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpulseCutsSpec {
    pub early: [f32; 2],
    pub late: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crossover: Option<f32>,
}

/// Convolution impulse response specification ([`kontra_ir::Impulse`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImpulseSpec {
    pub sample: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub reverse: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normalize: Option<NormalizeSpec>,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub predelay_ms: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuts: Option<ImpulseCutsSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope: Option<[[f32; 2]; 8]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mix: Option<[[f32; 2]; 2]>,
    #[serde(default = "default_impulse_size")]
    pub size: [f32; 2],
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    pub length: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub window_whole: bool,
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    pub rate_divisor: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub er_lr_boundary: Option<f32>,
}

/// Named convolution response entry ([`kontra_ir::Instrument::responses`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseSpec {
    pub name: String,
    pub sample: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialectSpec {
    #[default]
    Lua,
    Ksp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "control_kind", rename_all = "snake_case")]
pub enum LinkedSpec {
    Knob { index: u16 },
    Slider { index: u16 },
    Switch { index: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CcLinkSpec {
    pub cc: u8,
    pub control: LinkedSpec,
    pub from: f32,
    pub to: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GroupKnobSpec {
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    InsertOutput,
}

/// A controller that moves a group's knob ([`kontra_ir::KnobLink`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnobLinkSpec {
    pub cc: u8,
    pub knob: GroupKnobSpec,
    pub slot: u8,
    pub from: f32,
    pub to: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptDataSpec {
    pub name: String,
    /// Lowercase hexadecimal payload bytes.
    pub data_hex: String,
}

/// Instrument script slot ([`kontra_ir::Script`]), supporting inline or
/// external `.luau` / `.ksp` files in unpacked `.kontra.d/` folders.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScriptSpec {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub slot: usize,
    #[serde(default)]
    pub dialect: DialectSpec,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    /// Optional path to script file relative to the instrument folder (e.g. `"scripts/00_main.luau"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<ScriptDataSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<CcLinkSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub player: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub midi_channel: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnobModSpec {
    pub script: usize,
    pub name: String,
    pub source: SourceSpec,
    #[serde(default, skip_serializing_if = "is_false")]
    pub scale: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HatCurveSpec {
    pub lo: u8,
    pub hi: u8,
    pub lim: u8,
    pub gamma: f32,
    pub high_is_closed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HatControlSpec {
    pub cc: u8,
    pub curve: HatCurveSpec,
    pub transmute_enabled: bool,
    pub transmute_crossfade_ms: f32,
    pub transmute_loss_db: f32,
    pub transmute_match_phase: bool,
    pub chick_enabled: bool,
    pub chick_key: u8,
    pub closed_threshold: u8,
    pub splash_enabled: bool,
    pub splash_key: u8,
    pub splash_sensitivity: f32,
    pub held_grab_threshold: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelLayoutSpec {
    Mono,
    #[default]
    Stereo,
    Multi {
        channels: u8,
    },
    Surround51,
    Surround71,
    Ambisonics {
        order: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GraphNodeSpec {
    GroupInput {
        group: u16,
    },
    Bus {
        #[serde(default)]
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        effects: Vec<u32>,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        gain_db: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        pan: f32,
        #[serde(default)]
        layout: ChannelLayoutSpec,
        #[serde(default = "default_true")]
        to_main: bool,
    },
    Rack {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        effects: Vec<u32>,
        #[serde(default)]
        layout: ChannelLayoutSpec,
    },
    Split {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pre_amp: Vec<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        post_amp: Vec<u32>,
        #[serde(default = "default_one_f32")]
        amp_gain: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        amp_pan: f32,
    },
    Mix {
        #[serde(default = "default_one_f32")]
        gain: f32,
        #[serde(default, skip_serializing_if = "is_zero_f32")]
        pan: f32,
    },
    Output {
        #[serde(default)]
        bus_index: u8,
        #[serde(default)]
        layout: ChannelLayoutSpec,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GraphEdgeSpec {
    pub from: u16,
    pub to: u16,
    #[serde(default = "default_one_f32")]
    pub gain: f32,
    #[serde(default = "default_true")]
    pub post_fader: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sidechain: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioGraphSpec {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<GraphNodeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<GraphEdgeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectSpec>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StealSpec {
    #[default]
    Oldest,
    Newest,
    Highest,
    Lowest,
    Quietest,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoiceGroupSpec {
    #[serde(default = "default_voices")]
    pub voices: u16,
    #[serde(default)]
    pub steal: StealSpec,
    #[serde(default = "default_true")]
    pub prefer_released: bool,
    #[serde(default = "default_steal_fade_ms")]
    pub fade_ms: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusive: Option<u8>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub per_note: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub legato: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub returns: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub per_key: Option<u16>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub quieter_only: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub release: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BusSendSpec {
    pub bus: usize,
    #[serde(default = "default_one_f32")]
    pub level: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub post_fader: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub pre_fx: bool,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pan: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BusSpec {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub volume_db: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pan: f32,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub to_main: bool,
    /// The stem it plays on (`ir::Bus::output`); 0 the main.
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub output: u8,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub solo_safe: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<EffectSlotSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserts_len: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sends: Vec<BusSendSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<ModRouteSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blends: Vec<BlendSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lfos: Vec<LfoSpec>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerSpec {
    #[default]
    Attack,
    Release,
    First,
    Legato,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinSpec {
    #[default]
    And,
    AndNot,
    Or,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RrScopeSpec {
    #[default]
    Global,
    Key,
    Group,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StartRuleKindSpec {
    Keyswitch {
        range: [u8; 2],
    },
    Controller {
        cc: u8,
        range: [u8; 2],
    },
    RoundRobin {
        #[serde(default)]
        scope: RrScopeSpec,
        position: u8,
        length: u8,
        #[serde(default)]
        random: bool,
        #[serde(default)]
        no_repeat: bool,
        #[serde(default)]
        release_redraws: bool,
    },
    Cycle {
        #[serde(default)]
        random: bool,
    },
    Random {
        #[serde(default)]
        lo: u16,
        #[serde(default = "default_hirand")]
        hi: u16,
    },
    Recent {
        group: usize,
        ms: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRuleSpec {
    #[serde(default)]
    pub join: JoinSpec,
    #[serde(flatten)]
    pub rule: StartRuleKindSpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnvelopeSpec {
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub delay: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub attack: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub hold: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub decay: f32,
    #[serde(default = "default_one_f32")]
    pub sustain: f32,
    #[serde(default = "default_release_s")]
    pub release: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub release_delay: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub attack_shape: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub decay_shape: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub release_shape: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub lag: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub floor: f32,
    #[serde(default = "default_one_f32", skip_serializing_if = "is_one_f32")]
    pub depth: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub one_shot: bool,
}

impl Default for EnvelopeSpec {
    fn default() -> Self {
        Self {
            delay: 0.0,
            attack: 0.0,
            hold: 0.0,
            decay: 0.0,
            sustain: 1.0,
            release: default_release_s(),
            release_delay: 0.0,
            attack_shape: 0.0,
            decay_shape: 0.0,
            release_shape: 0.0,
            lag: 0.0,
            floor: 0.0,
            depth: 1.0,
            one_shot: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamSpec {
    pub bytes_per_channel: u32,
    pub grain: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlideSpec {
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub scope: u16,
    #[serde(default = "default_one_f32")]
    pub depth: f32,
    pub range: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub from_heard: bool,
    pub seconds: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub per_semitone: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub legato: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub resume: bool,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub curve: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldMetaSpec {
    pub slot: i8,
    pub key: u32,
    pub value: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CrossfadeLawSpec {
    #[default]
    Linear,
    EqualPower,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "control", rename_all = "snake_case")]
pub enum CrossfadeControlSpec {
    Velocity,
    Key,
    Cc { cc: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossfadeSpec {
    #[serde(flatten)]
    pub control: CrossfadeControlSpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_in: Option<[i16; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade_out: Option<[i16; 2]>,
    #[serde(default)]
    pub law: CrossfadeLawSpec,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoopSpec {
    pub start: u64,
    pub end: u64,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub crossfade: u64,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub count: u32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub alternating: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub until_release: bool,
    #[serde(default = "default_one_f32")]
    pub tune_ratio: f32,
}

/// One sample-frame slice boundary inside a tempo-synced beat-sliced zone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SliceMarkerSpec {
    pub start_frame: u64,
    pub end_frame: u64,
    pub beat_offset: f64,
}

/// Tempo-synced beat-slice grid attached to a zone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BeatSliceGridSpec {
    pub grid_frames: u64,
    pub original_bpm: f64,
    pub total_beats: f64,
    #[serde(default)]
    pub attack_ms: f32,
    #[serde(default)]
    pub release_ms: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slices: Vec<SliceMarkerSpec>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoneSpec {
    /// Author metadata consumed before playback.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tags: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u32>,
    #[serde(default)]
    pub sample: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_len: Option<u64>,
    #[serde(default = "default_keys")]
    pub keys: [u8; 2],
    #[serde(default = "default_velocities")]
    pub velocities: [u8; 2],
    #[serde(default = "default_root")]
    pub root: u8,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub tune: f64,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub volume_db: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pan: f32,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub start: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub start_mod: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub one_shot: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub reverse: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity_fade: Option<[u8; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_fade: Option<[u8; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loops: Vec<LoopSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slices: Option<BeatSliceGridSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crossfades: Vec<CrossfadeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mix: Vec<[f32; 2]>,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub slot: u16,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub envelopes: Vec<ZoneEnvelopeSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum RelayOnSpec {
    NoteOff,
    Aftertouch {
        #[serde(default)]
        threshold: u8,
    },
    Cc {
        cc: u8,
        low: u8,
        high: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<u32>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelaySpec {
    #[serde(flatten)]
    pub on: RelayOnSpec,
    pub key: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub velocity_scale: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GroupSpec {
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub volume_db: f32,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub pan: f32,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub tune: f64,
    #[serde(default = "default_one_f64")]
    pub keytrack: f64,
    #[serde(default)]
    pub trigger: TriggerSpec,
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub release_decay_db: f32,
    #[serde(default, skip_serializing_if = "is_false")]
    pub one_shot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure_stop: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_group: Option<u32>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub repeat_cuts: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub offset_limited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polyphony: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_group: Option<usize>,
    /// Voice groups whose starts stop this group's voices; a single index
    /// (the first schema's form) reads as a list of one.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "one_or_many"
    )]
    pub off_by: Vec<usize>,
    #[serde(default)]
    pub bus: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub purged: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub muted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<StreamSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wavetable: Option<WavetableSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<GeneratorSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<HeldMetaSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knob_links: Vec<KnobLinkSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycling: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glide: Option<GlideSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inserts: Vec<EffectSlotSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserts_len: Option<usize>,
    #[serde(
        default = "default_amp_split",
        skip_serializing_if = "is_amp_split_default"
    )]
    pub amp_split: u8,
    #[serde(default)]
    pub envelope: EnvelopeSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub envelopes: Vec<BreakpointsSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lfos: Vec<LfoSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shapers: Vec<TransferSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blends: Vec<BlendSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub followers: Vec<EnvelopeFollowerSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<RoutesSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub start: Vec<StartRuleSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mods: Vec<ModSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relays: Vec<RelaySpec>,
    #[serde(default)]
    pub zones: Vec<ZoneSpec>,
}

impl Default for GroupSpec {
    fn default() -> Self {
        Self {
            name: String::new(),
            volume_db: 0.0,
            pan: 0.0,
            tune: 0.0,
            keytrack: 1.0,
            trigger: TriggerSpec::default(),
            release_decay_db: 0.0,
            one_shot: false,
            pressure_stop: None,
            release_group: None,
            repeat_cuts: false,
            offset_limited: false,
            polyphony: None,
            voice_group: None,
            off_by: Vec::new(),
            bus: 0,
            purged: false,
            muted: false,
            stream: None,
            wavetable: None,
            generator: None,
            speed: None,
            knob_links: Vec::new(),
            held: Vec::new(),
            cycling: None,
            glide: None,
            inserts: Vec::new(),
            inserts_len: None,
            amp_split: u8::MAX,
            envelope: EnvelopeSpec::default(),
            envelopes: Vec::new(),
            lfos: Vec::new(),
            shapers: Vec::new(),
            blends: Vec::new(),
            followers: Vec::new(),
            routes: Vec::new(),
            start: Vec::new(),
            mods: Vec::new(),
            relays: Vec::new(),
            zones: Vec::new(),
        }
    }
}
