//! Specialized sampler source-mode processors (vintage DAC/filter modes,
//! beat-slice shaping, tone synthesis, and time/formant OLA engines).
//! All processing is zero-allocation and real-time safe.

use kontra_stream::{Decoded, Mix, StreamClient};
use kontra_voice::{
    BeatMachineSpec, BeatSlice, HookCtx, HookState, Region, SourceHookFn, SourceModeSpec,
    TimeMachine1Spec, TimeMachine2Spec, TimeMachineProSpec, ToneMachineSpec, VintageDacSpec,
    VintageModel, Voice,
};

const PI: f64 = std::f64::consts::PI;
const EP: &[u8] = b"$ENGINE_";

/// Kontakt exponential millisecond law: `e^(x / k + c) - 2` (inverse of `source_pars.rs`).
#[inline]
fn kontakt_exp_ms(x: f64, c: f64, k: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    ((x / k + c).exp() - 2.0).max(0.0)
}

const fn fnv_step(mut h: u32, mut bytes: &[u8]) -> u32 {
    while let Some((&b, rest)) = bytes.split_first() {
        h ^= b.to_ascii_uppercase() as u32;
        h = h.wrapping_mul(0x0100_0193);
        bytes = rest;
    }
    h
}

pub(crate) const fn held_hash(a: &[u8], b: &[u8]) -> u32 {
    fnv_step(fnv_step(0x811c_9dc5u32, a), b)
}

pub const KEY_VOICE_GROUP: u32 = held_hash(EP, b"PAR_VOICE_GROUP");
pub const KEY_POST_FX_SLOT: u32 = held_hash(EP, b"PAR_POST_FX_SLOT");

pub const KEY_SOURCE_MODE: u32 = held_hash(EP, b"PAR_SOURCE_MODE");
pub const KEY_HQI_MODE: u32 = held_hash(EP, b"PAR_HQI_MODE");
pub const KEY_TM_LEGATO: u32 = held_hash(EP, b"PAR_TM_LEGATO");
pub const KEY_TMPRO_KEEP_FORMANTS: u32 = held_hash(EP, b"PAR_TMPRO_KEEP_FORMANTS");
pub const KEY_SMOOTH: u32 = held_hash(EP, b"PAR_SMOOTH");
pub const KEY_FORMANT: u32 = held_hash(EP, b"PAR_FORMANT");
pub const KEY_GRAIN_LENGTH: u32 = held_hash(EP, b"PAR_GRAIN_LENGTH");
pub const KEY_ENVELOPE_ORDER: u32 = held_hash(EP, b"PAR_ENVELOPE_ORDER");
pub const KEY_FORMANT_SHIFT: u32 = held_hash(EP, b"PAR_FORMANT_SHIFT");
pub const KEY_SLICE_ATTACK: u32 = held_hash(EP, b"PAR_SLICE_ATTACK");
pub const KEY_SLICE_RELEASE: u32 = held_hash(EP, b"PAR_SLICE_RELEASE");
pub const KEY_S1200_FILTER_MODE: u32 = held_hash(EP, b"PAR_S1200_FILTER_MODE");
pub const KEY_TRANSIENT_SIZE: u32 = held_hash(EP, b"PAR_TRANSIENT_SIZE");

/// Returns whether `key` is one of the source-mode group parameters.
#[must_use]
pub const fn is_source_mode_key(key: u32) -> bool {
    matches!(
        key,
        KEY_SOURCE_MODE
            | KEY_HQI_MODE
            | KEY_TM_LEGATO
            | KEY_TMPRO_KEEP_FORMANTS
            | KEY_SMOOTH
            | KEY_FORMANT
            | KEY_GRAIN_LENGTH
            | KEY_ENVELOPE_ORDER
            | KEY_FORMANT_SHIFT
            | KEY_SLICE_ATTACK
            | KEY_SLICE_RELEASE
            | KEY_S1200_FILTER_MODE
            | KEY_TRANSIENT_SIZE
    )
}

/// Sampler engine mode (indices match format source-mode IDs 0..=9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum SourceMode {
    #[default]
    Plain = 0,
    ToneMachine = 1,
    Wavetable = 2,
    Tm1 = 3,
    Dfd = 4,
    BeatMachine = 5,
    Tm2 = 6,
    S1200 = 7,
    Mp60 = 8,
    TmPro = 9,
}

impl SourceMode {
    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        match id {
            1 => Self::ToneMachine,
            2 => Self::Wavetable,
            3 => Self::Tm1,
            4 => Self::Dfd,
            5 => Self::BeatMachine,
            6 => Self::Tm2,
            7 => Self::S1200,
            8 => Self::Mp60,
            9 => Self::TmPro,
            _ => Self::Plain,
        }
    }

    #[must_use]
    pub const fn uses_custom_dsp(self) -> bool {
        matches!(
            self,
            Self::ToneMachine
                | Self::Tm1
                | Self::BeatMachine
                | Self::Tm2
                | Self::S1200
                | Self::Mp60
                | Self::TmPro
        )
    }
}

/// Interpolation quality selector (`HQI_MODE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum HqiMode {
    #[default]
    Standard = 0,
    High = 1,
    Perfect = 2,
}

impl HqiMode {
    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        match id {
            1 => Self::High,
            2 => Self::Perfect,
            _ => Self::Standard,
        }
    }
}

/// Output reconstruction filter for S1200 vintage sampler mode (`1..=5`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum VintageFilter {
    #[default]
    None = 1,
    Low = 2,
    LowMid = 3,
    HighMid = 4,
    High = 5,
}

impl VintageFilter {
    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        match id {
            2 => Self::Low,
            3 => Self::LowMid,
            4 => Self::HighMid,
            5 => Self::High,
            _ => Self::None,
        }
    }
}

/// Live per-voice modulation deltas for sampler source-mode parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceModDeltas {
    /// Additive formant shift delta (`-1..=1` normalized knob space).
    pub formant_shift: f32,
    /// Additive grain overlap / smoothing delta (`-1..=1`).
    pub overlap: f32,
    /// Additive grain size delta (`-1..=1`).
    pub grain_size: f32,
    /// Additive playback speed delta (`1.0 + grain_speed`, clamped `0.05..=4.0`).
    pub grain_speed: f32,
    /// Whether any `grainSpeed` route or musical speed-unit override is active.
    pub has_grain_speed: bool,
    /// Musical tempo-sync speed multiplier from `$ENGINE_PAR_SPEED_UNIT` (`1.0` when ABS/free).
    pub speed_unit_scale: f64,
    /// Playback direction modulation (`>= 0.5` flips reverse direction).
    pub play_direction: f32,
    /// Whether any `playDirection` modulation route is active on this group.
    pub has_play_direction: bool,
}

impl Default for SourceModDeltas {
    fn default() -> Self {
        Self {
            formant_shift: 0.0,
            overlap: 0.0,
            grain_size: 0.0,
            grain_speed: 0.0,
            has_grain_speed: false,
            speed_unit_scale: 1.0,
            play_direction: 0.0,
            has_play_direction: false,
        }
    }
}

/// Maps Kontakt `$ENGINE_PAR_SPEED_UNIT` (`$NI_SYNC_UNIT_*`, `5..=22`) to beats per cycle.
/// Returns `None` for `$NI_SYNC_UNIT_ABS` (`0`) or unrecognized values.
#[must_use]
pub const fn speed_unit_beats(unit: u8) -> Option<f64> {
    match unit {
        5 => Some(4.0),         // WHOLE
        6 => Some(8.0 / 3.0),   // WHOLE_TRIPLET
        7 => Some(2.0),         // HALF
        8 => Some(4.0 / 3.0),   // HALF_TRIPLET
        9 => Some(1.0),         // QUARTER
        10 => Some(2.0 / 3.0),  // QUARTER_TRIPLET
        11 => Some(0.75),       // DOTTED_8TH
        12 => Some(0.5),        // 8TH
        13 => Some(1.0 / 3.0),  // 8TH_TRIPLET
        14 => Some(0.375),      // DOTTED_16TH
        15 => Some(0.25),       // 16TH
        16 => Some(1.0 / 6.0),  // 16TH_TRIPLET
        17 => Some(0.125),      // 32ND
        18 => Some(1.0 / 12.0), // 32ND_TRIPLET
        19 => Some(0.0625),     // 64TH
        20 => Some(1.0 / 24.0), // 64TH_TRIPLET
        21 => Some(0.015625),   // 256TH
        22 => Some(1.0),        // ZONE (1 beat reference)
        _ => None,
    }
}

/// Applies `$ENGINE_PAR_SPEED_UNIT` tempo-sync scaling onto `deltas` using the
/// zone's natural duration (`slice_frames / rate`) and host `tempo_bpm`.
pub fn apply_speed_unit(
    deltas: &mut SourceModDeltas,
    unit: u8,
    tempo_bpm: f64,
    slice_frames: u64,
    rate: u32,
) {
    if let Some(beats) = speed_unit_beats(unit) {
        let target_sec = (beats * 60.0 / tempo_bpm.max(1.0)).max(1e-4);
        let natural_sec = (slice_frames.max(1) as f64) / f64::from(rate.max(1));
        deltas.speed_unit_scale = (natural_sec / target_sec).clamp(0.05, 4.0);
        deltas.has_grain_speed = true;
    }
}

/// Group/voice source-mode DSP parameters (normalized `0.0..=1.0` where continuous).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceConfig {
    pub mode: SourceMode,
    pub hqi: HqiMode,
    /// Whether an explicit interpolation quality mode was configured for standard/streaming playback.
    pub hqi_explicit: bool,
    pub legato: bool,
    pub keep_formants: bool,
    pub smooth: f32,
    pub formant: f32,
    pub grain_length: f32,
    pub envelope_order: f32,
    pub formant_shift: f32,
    pub slice_attack: f32,
    pub slice_release: f32,
    pub transient_size: f32,
    pub speed_scale: f64,
    pub s1200_filter: VintageFilter,
    pub slice_frames: u64,
    pub out_rate: f32,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            mode: SourceMode::Plain,
            hqi: HqiMode::Standard,
            hqi_explicit: false,
            legato: false,
            keep_formants: false,
            smooth: 0.5,
            formant: 0.5,
            grain_length: 0.5,
            envelope_order: 0.0,
            formant_shift: 0.5,
            slice_attack: 0.0,
            slice_release: 0.5,
            transient_size: 0.5,
            speed_scale: 1.0,
            s1200_filter: VintageFilter::None,
            slice_frames: 0,
            out_rate: 48_000.0,
        }
    }
}

impl SourceConfig {
    /// Builds a `SourceConfig` from `(slot, key, value)` held-parameter entries.
    #[must_use]
    pub fn from_held(out_rate: f32, slice_frames: u64, held: &[(i8, u32, i32)]) -> Self {
        let mut cfg = Self {
            out_rate,
            slice_frames,
            ..Self::default()
        };
        let norm = |v: i32| (v as f32 / 1_000_000.0).clamp(0.0, 1.0);
        for &(slot, key, val) in held {
            if slot != -1 {
                continue;
            }
            match key {
                KEY_SOURCE_MODE => cfg.mode = SourceMode::from_id(val),
                KEY_HQI_MODE => {
                    cfg.hqi_explicit = true;
                    cfg.hqi = match val {
                        0 => HqiMode::Standard,
                        1 => HqiMode::High,
                        2 => HqiMode::Perfect,
                        _ if val > 750_000 => HqiMode::Perfect,
                        _ if val > 250_000 => HqiMode::High,
                        _ => HqiMode::Standard,
                    };
                }
                KEY_TM_LEGATO => cfg.legato = val != 0,
                KEY_TMPRO_KEEP_FORMANTS => cfg.keep_formants = val != 0,
                KEY_SMOOTH => cfg.smooth = norm(val),
                KEY_FORMANT => cfg.formant = norm(val),
                KEY_GRAIN_LENGTH => cfg.grain_length = norm(val),
                KEY_ENVELOPE_ORDER => cfg.envelope_order = norm(val),
                KEY_FORMANT_SHIFT => cfg.formant_shift = norm(val),
                KEY_SLICE_ATTACK => cfg.slice_attack = norm(val),
                KEY_SLICE_RELEASE => cfg.slice_release = norm(val),
                KEY_S1200_FILTER_MODE => cfg.s1200_filter = VintageFilter::from_id(val),
                KEY_TRANSIENT_SIZE => cfg.transient_size = norm(val),
                _ => {}
            }
        }
        cfg
    }
}

// Packing into Voice hook arrays ([f64; 6], [f32; 20], [u64; 3]):
// d: [anchor, grain_pos0, grain_pos1, grain_phase, zoh_phase, unused]
// f: [smooth, formant, grain_length, envelope_order, formant_shift, slice_attack, slice_release, out_rate,
//     zoh_hold0, zoh_hold1, lp00, lp01, lp10, lp11, flp00, flp01, unused..]
// u: [rendered_frames, slice_frames, packed_flags]
// packed_flags bits: 0..8 mode, 8..16 hqi, 16..24 s1200_filter, bit24 legato, bit25 keep_formants, bit26 init

fn pack_flags(cfg: &SourceConfig, init: bool) -> u64 {
    (cfg.mode as u64)
        | ((cfg.hqi as u64) << 8)
        | ((cfg.s1200_filter as u64) << 16)
        | (u64::from(cfg.legato) << 24)
        | (u64::from(cfg.keep_formants) << 25)
        | (u64::from(init) << 26)
        | (u64::from(cfg.hqi_explicit) << 27)
}

fn unpack_config(f: &[f32; 20], u: &[u64; 3]) -> (SourceConfig, bool) {
    let flags = u[2];
    let cfg = SourceConfig {
        mode: SourceMode::from_id((flags & 0xff) as i32),
        hqi: HqiMode::from_id(((flags >> 8) & 0xff) as i32),
        hqi_explicit: (flags & (1 << 27)) != 0,
        s1200_filter: VintageFilter::from_id(((flags >> 16) & 0xff) as i32),
        legato: (flags & (1 << 24)) != 0,
        keep_formants: (flags & (1 << 25)) != 0,
        smooth: f[0],
        formant: f[1],
        grain_length: f[2],
        envelope_order: f[3],
        formant_shift: f[4],
        slice_attack: f[5],
        slice_release: f[6],
        transient_size: 0.5,
        speed_scale: 1.0,
        out_rate: f[7],
        slice_frames: u[1],
    };
    let init = (flags & (1 << 26)) != 0;
    (cfg, init)
}

fn write_cfg(cfg: &SourceConfig, f: &mut [f32; 20], u: &mut [u64; 3], init: bool) {
    f[0] = cfg.smooth;
    f[1] = cfg.formant;
    f[2] = cfg.grain_length;
    f[3] = cfg.envelope_order;
    f[4] = cfg.formant_shift;
    f[5] = cfg.slice_attack;
    f[6] = cfg.slice_release;
    f[7] = cfg.out_rate;
    u[1] = cfg.slice_frames;
    u[2] = pack_flags(cfg, init);
}

/// Attaches or updates `cfg` on a `Voice` (routes specialized modes to `Voice`'s
/// pre-allocated zero-RT-alloc `SourceModeEngine`, and explicit HQI on `Plain`/`Dfd`
/// to `render_sampler_hqi`).
pub fn apply_to_voice(voice: &mut Voice, cfg: SourceConfig) {
    apply_to_voice_ex(voice, cfg, 0, cfg.slice_frames, 120.0, false);
}

fn apply_to_voice_ex(
    voice: &mut Voice,
    cfg: SourceConfig,
    region_start: u64,
    region_end: u64,
    tempo_bpm: f64,
    live_update: bool,
) {
    let out_rate = cfg.out_rate.max(8_000.0).round() as u32;
    if cfg.mode.uses_custom_dsp() {
        voice.set_source_hook(None);
        match cfg.mode {
            SourceMode::BeatMachine => {
                let smooth_min_ms = cfg.smooth.clamp(0.0, 1.0) * 4.0;
                let atk_ms = (if cfg.slice_attack <= 0.0 {
                    0.0
                } else {
                    kontakt_exp_ms(f64::from(cfg.slice_attack), 0.717_839_8, 0.363_914_76) as f32
                })
                .max(smooth_min_ms);
                let rel_ms =
                    (kontakt_exp_ms(f64::from(cfg.slice_release), 0.916_290_8, 0.297_585_8) as f32)
                        .max(smooth_min_ms.max(0.5));
                let slice = BeatSlice {
                    start_frame: region_start,
                    end_frame: region_end,
                    beat_offset: 0.0,
                };
                let mut bm = BeatMachineSpec::from_slices(
                    &[slice],
                    (tempo_bpm * cfg.speed_scale).clamp(10.0, 960.0),
                    out_rate,
                );
                bm.attack_ms = atk_ms;
                bm.release_ms = rel_ms;
                if live_update {
                    voice.update_beat_machine(&bm);
                } else {
                    voice.configure_beat_machine(&bm);
                }
            }
            SourceMode::Tm1 => {
                let spec = SourceModeSpec::TimeMachine1(TimeMachine1Spec {
                    speed: cfg.speed_scale,
                    grain_ms: 12.0 + cfg.grain_length.clamp(0.0, 1.0) * 80.0,
                    smooth: cfg.smooth.clamp(0.0, 1.0),
                    out_rate,
                });
                if live_update {
                    voice.update_source_mode(Some(&spec));
                } else {
                    voice.configure_source_mode(Some(&spec));
                }
            }
            SourceMode::Tm2 => {
                // Blend `grain_length` and `transient_size` into TM2 window length and transient copy.
                let grain_ms = 8.0
                    + cfg.grain_length.clamp(0.0, 1.0) * 80.0
                    + (cfg.transient_size.clamp(0.0, 1.0) - 0.5) * 12.0;
                let spec = SourceModeSpec::TimeMachine2(TimeMachine2Spec {
                    speed: cfg.speed_scale,
                    grain_ms: grain_ms.clamp(4.0, 120.0),
                    transient_copy: cfg.transient_size > 0.01,
                    out_rate,
                });
                if live_update {
                    voice.update_source_mode(Some(&spec));
                } else {
                    voice.configure_source_mode(Some(&spec));
                }
            }
            SourceMode::TmPro => {
                let spec = SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
                    speed: cfg.speed_scale,
                    keep_formants: cfg.keep_formants,
                    formant_shift: (cfg.formant_shift.clamp(0.0, 1.0) - 0.5) * 4.0,
                    envelope_order: cfg.envelope_order.clamp(0.0, 1.0),
                    out_rate,
                });
                if live_update {
                    voice.update_source_mode(Some(&spec));
                } else {
                    voice.configure_source_mode(Some(&spec));
                }
            }
            SourceMode::ToneMachine => {
                let spec = SourceModeSpec::ToneMachine(ToneMachineSpec {
                    speed: cfg.speed_scale,
                    formant: (cfg.formant.clamp(0.0, 1.0) - 0.5) * 4.0,
                    smooth: cfg.smooth.clamp(0.0, 1.0),
                    dc_filter: true,
                    out_rate,
                });
                if live_update {
                    voice.update_source_mode(Some(&spec));
                } else {
                    voice.configure_source_mode(Some(&spec));
                }
            }
            SourceMode::S1200 => {
                let spec = SourceModeSpec::Vintage(VintageDacSpec {
                    model: VintageModel::S1200,
                    filter_mode: cfg.s1200_filter as u8,
                    out_rate,
                });
                if live_update {
                    voice.update_source_mode(Some(&spec));
                } else {
                    voice.configure_source_mode(Some(&spec));
                }
            }
            SourceMode::Mp60 => {
                let filter_mode = if cfg.s1200_filter == VintageFilter::None {
                    5
                } else {
                    cfg.s1200_filter as u8
                };
                let spec = SourceModeSpec::Vintage(VintageDacSpec {
                    model: VintageModel::Mp60,
                    filter_mode,
                    out_rate,
                });
                if live_update {
                    voice.update_source_mode(Some(&spec));
                } else {
                    voice.configure_source_mode(Some(&spec));
                }
            }
            SourceMode::Plain | SourceMode::Dfd | SourceMode::Wavetable => {}
        }
        return;
    }

    voice.configure_source_mode(None);
    if !cfg.hqi_explicit {
        voice.set_source_hook(None);
        return;
    }
    if let Some((_, f, u)) = voice.source_hook_mut() {
        let init = (u[2] & (1 << 26)) != 0;
        write_cfg(&cfg, f, u, init);
        return;
    }
    let d = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let mut f = [0.0f32; 20];
    let mut u = [0u64; 3];
    write_cfg(&cfg, &mut f, &mut u, false);
    voice.set_source_hook(Some((render_hook as SourceHookFn, (d, f, u))));
}

/// Current custom-mode OLA grain phase (`0.0..1.0`), if attached.
#[must_use]
pub fn voice_phase(voice: &Voice) -> f64 {
    if voice.is_source_mode_active() {
        voice.source_mode_phase()
    } else {
        voice.source_hook().map_or(0.0, |(d, _, _)| d[3])
    }
}

/// Seeds custom-mode OLA grain phase (for legato handoff).
pub fn set_voice_phase(voice: &mut Voice, phase: f64) {
    if voice.is_source_mode_active() {
        voice.set_source_mode_phase(phase);
    } else if let Some((d, _, _)) = voice.source_hook_mut() {
        d[3] = phase.rem_euclid(1.0);
    }
}

/// Applies group held source-mode parameters to `voice` (with optional legato phase from `prev`).
#[allow(clippy::too_many_arguments)]
pub fn attach_group_mode(
    voice: &mut Voice,
    rate: u32,
    region_start: u64,
    region_end: u64,
    held: &[(i8, u32, i32)],
    prev_phase: Option<f64>,
    tempo_bpm: f64,
    live_update: bool,
) {
    attach_group_mode_with_mods(
        voice,
        rate,
        region_start,
        region_end,
        held,
        prev_phase,
        tempo_bpm,
        live_update,
        false,
        SourceModDeltas::default(),
    );
}

/// Applies group held source-mode parameters plus live modulation deltas to `voice`.
#[allow(clippy::too_many_arguments)]
pub fn attach_group_mode_with_mods(
    voice: &mut Voice,
    rate: u32,
    region_start: u64,
    region_end: u64,
    held: &[(i8, u32, i32)],
    prev_phase: Option<f64>,
    tempo_bpm: f64,
    live_update: bool,
    base_reverse: bool,
    deltas: SourceModDeltas,
) {
    let slice_frames = region_end.saturating_sub(region_start);
    let mut cfg = SourceConfig::from_held(rate as f32, slice_frames, held);
    cfg.formant_shift = (cfg.formant_shift + deltas.formant_shift).clamp(0.0, 1.0);
    cfg.formant = (cfg.formant + deltas.formant_shift).clamp(0.0, 1.0);
    cfg.smooth = (cfg.smooth + deltas.overlap).clamp(0.0, 1.0);
    cfg.grain_length = (cfg.grain_length + deltas.grain_size).clamp(0.0, 1.0);
    cfg.speed_scale =
        (deltas.speed_unit_scale * (1.0 + f64::from(deltas.grain_speed))).clamp(0.05, 4.0);
    apply_to_voice_ex(voice, cfg, region_start, region_end, tempo_bpm, live_update);
    if !cfg.mode.uses_custom_dsp() && deltas.has_grain_speed {
        voice.set_speed(cfg.speed_scale);
    }
    if deltas.has_play_direction {
        voice.set_reverse(base_reverse ^ (deltas.play_direction >= 0.5));
    }
    if !live_update
        && cfg.legato
        && let Some(ph) = prev_phase
    {
        set_voice_phase(voice, ph);
    }
}

fn render_hook(
    (d, f, u): &mut HookState,
    ctx: HookCtx<'_>,
    step_start: f64,
    step_inc: f64,
    out: &mut [[f32; 2]],
) -> (u32, usize, bool) {
    let HookCtx {
        region,
        client,
        mix,
        decoded,
        win,
        speed,
        ..
    } = ctx;
    if out.is_empty() || region.end <= region.start {
        return (0, 0, true);
    }
    let (cfg, init) = unpack_config(f, u);
    if !init {
        let origin = if region.reverse {
            region.end.saturating_sub(1) as f64
        } else {
            region.start as f64
        };
        d[0] = origin;
        d[1] = origin;
        d[2] = origin;
        u[2] |= 1 << 26;
    }
    match cfg.mode {
        SourceMode::Plain | SourceMode::Dfd if cfg.hqi_explicit => render_sampler_hqi(
            &cfg, d, region, client, mix, decoded, win, speed, step_start, step_inc, out,
        ),
        _ => (0, 0, false),
    }
}

/// 8-point Lanczos-4 windowed sinc interpolation (`k = -3..=4`) for upsampling
/// and unity-rate fractional shifts; downsampling (`step > 1.0`) delegates to
/// `kontra_voice::resample_frame`'s anti-aliased Kaiser-windowed `SincBank`.
#[inline]
fn read_perfect_sinc(buf: &[[f32; 2]], x: f64, step: f64) -> [f32; 2] {
    if buf.is_empty() || !x.is_finite() {
        return [0.0; 2];
    }
    if step > 1.0 {
        return kontra_voice::resample_frame(buf, x, Some(step));
    }
    let idx = x.floor() as i64;
    let frac = x - idx as f64;
    if frac.abs() < 1e-9 {
        return usize::try_from(idx)
            .ok()
            .and_then(|i| buf.get(i))
            .copied()
            .unwrap_or([0.0; 2]);
    }
    let mut sum_l = 0.0f64;
    let mut sum_r = 0.0f64;
    let mut w_sum = 0.0f64;
    for k in -3i64..=4i64 {
        let dist = k as f64 - frac;
        let w = if dist.abs() < 1e-9 {
            1.0
        } else if dist.abs() >= 4.0 {
            0.0
        } else {
            let arg = PI * dist;
            let win_arg = arg * 0.25;
            (arg.sin() / arg) * (win_arg.sin() / win_arg)
        };
        let sample = usize::try_from(idx + k)
            .ok()
            .and_then(|i| buf.get(i))
            .copied()
            .unwrap_or([0.0; 2]);
        sum_l += f64::from(sample[0]) * w;
        sum_r += f64::from(sample[1]) * w;
        w_sum += w;
    }
    if w_sum.abs() > 1e-9 {
        [(sum_l / w_sum) as f32, (sum_r / w_sum) as f32]
    } else {
        read_linear(buf, x)
    }
}

/// Standard/streaming sampler playback with selectable interpolation quality:
/// `Standard` = 2-pt Linear, `High` = 4-pt Cubic Hermite, `Perfect` = 8-pt Windowed Sinc.
#[allow(clippy::too_many_arguments)]
fn render_sampler_hqi(
    cfg: &SourceConfig,
    d: &mut [f64; 6],
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    win: &mut [[f32; 2]],
    speed: f64,
    step_start: f64,
    step_inc: f64,
    out: &mut [[f32; 2]],
) -> (u32, usize, bool) {
    if win.len() < 16 {
        return (0, 0, true);
    }
    let dir = if region.reverse { -1.0 } else { 1.0 };
    let spd = if speed.is_finite() && speed > 0.0 {
        speed
    } else {
        1.0
    };
    let active_loop = playing_loop(region);
    let (floor, ceil) = playing_bounds(region, active_loop);
    let mut pos = d[0];
    // Integral unity reads need no interpolation taps. Stay inside both
    // bounds so loop crossings and partial final blocks use the usual path.
    if step_inc == 0.0
        && step_start * spd == 1.0
        && pos.fract() == 0.0
        && pos >= floor
        && pos < ceil
        && !out.is_empty()
    {
        let last = pos + dir * out.len().saturating_sub(1) as f64;
        let lo = pos.min(last);
        let hi = pos.max(last);
        if lo >= floor
            && hi < ceil
            && active_loop.is_none_or(|lp| {
                if region.reverse {
                    lo >= lp.start as f64
                } else {
                    hi < lp.end as f64
                }
            })
        {
            let read = region
                .sample
                .read_cached(client, lo as u64, out, mix, Some(decoded));
            if region.reverse {
                out.reverse();
            }
            d[0] = pos + dir * out.len() as f64;
            return (read.missing, out.len(), false);
        }
    }
    let mut missing = 0u32;
    let mut rendered = 0usize;
    let mut ended = false;
    // A linear step ramp reaches its maximum at an endpoint. Keep both
    // four-frame margins and two guard frames for fractional positions.
    // A full scratch read would repeatedly decode the next compressed block
    // and evict the current one from this voice's one-block cache.
    let win = if cfg.hqi == HqiMode::Perfect {
        win
    } else {
        let travel = out.len().saturating_sub(1) as f64;
        let peak = step_start.max(step_start + step_inc * travel).max(0.0) * spd;
        let needed = ((peak * travel).ceil() as usize).saturating_add(10).max(16);
        let len = win.len().min(needed);
        win.split_at_mut(len).0
    };
    let win_len = win.len() as i64;
    // Monotone playback needs only one bounds and loop decision per span.
    // Generate the positions by addition, preserving fractional pitch ramps
    // exactly even for long samples. The scalar path handles all boundaries.
    if cfg.hqi != HqiMode::Perfect
        && out.len() <= 64
        && pos < (1u64 << 52) as f64
        && pos >= floor
        && pos < ceil
    {
        let mut positions = [0.0; 64];
        let mut next = pos;
        let mut last = pos;
        let first = if region.reverse {
            pos.floor() as i64 + 6 - win_len
        } else {
            pos.floor() as i64 - 4
        };
        for (i, x) in positions.iter_mut().take(out.len()).enumerate() {
            last = next;
            *x = next - first as f64;
            next += dir * ((step_start + step_inc * i as f64) * spd).max(1e-6);
        }
        let (lo, hi) = (pos.min(last), pos.max(last));
        if lo >= floor
            && hi < ceil
            && lo >= (first + 4) as f64
            && hi < (first + win_len - 5) as f64
            && active_loop.is_none_or(|lp| {
                if region.reverse {
                    lo >= lp.start as f64
                } else {
                    hi < lp.end as f64
                }
            })
        {
            let missing = fill_window_looped(region, active_loop, client, mix, decoded, first, win);
            if cfg.hqi == HqiMode::Standard {
                for (frame, x) in out.iter_mut().zip(positions) {
                    let i = x as usize;
                    let t = (x - i as f64) as f32;
                    if let Some([a, b]) = win.get(i..).and_then(|w| w.first_chunk::<2>()) {
                        *frame = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                    }
                }
            } else {
                for (frame, x) in out.iter_mut().zip(positions) {
                    *frame = kontra_voice::resample_frame(win, x, None);
                }
            }
            d[0] = next;
            return (missing, out.len(), false);
        }
    }
    let mut win_first = i64::MIN;

    for (i, frame) in out.iter_mut().enumerate() {
        wrap_loop(&mut pos, region.reverse, active_loop);
        if pos < floor || pos >= ceil {
            ended = true;
            break;
        }
        let step = ((step_start + step_inc * i as f64) * spd).max(1e-6);
        let cur = pos.floor() as i64;
        let margin = if cfg.hqi == HqiMode::Perfect && step > 1.0 {
            ((4.0 * step).ceil() as i64 + 6).min(win_len / 4)
        } else {
            4
        };
        let need_lo = cur - margin;
        let need_hi = cur + margin + 1;
        if win_first == i64::MIN || need_lo < win_first || need_hi >= win_first + win_len {
            win_first = if region.reverse {
                (cur + margin + 2) - win_len
            } else {
                cur - margin
            };
            missing +=
                fill_window_looped(region, active_loop, client, mix, decoded, win_first, win);
        }
        let rel = pos - win_first as f64;
        *frame = match cfg.hqi {
            HqiMode::Standard => read_linear(win, rel),
            HqiMode::High => kontra_voice::resample_frame(win, rel, None),
            HqiMode::Perfect => read_perfect_sinc(win, rel, step),
        };
        pos += dir * step;
        rendered = i + 1;
    }
    d[0] = pos;
    (missing, rendered, ended)
}

#[inline]
fn read_linear(buf: &[[f32; 2]], x: f64) -> [f32; 2] {
    if buf.is_empty() || !x.is_finite() {
        return [0.0; 2];
    }
    let idx = x.floor() as i64;
    let t = (x - idx as f64) as f32;
    let a = usize::try_from(idx)
        .ok()
        .and_then(|i| buf.get(i))
        .copied()
        .unwrap_or([0.0; 2]);
    let b = usize::try_from(idx + 1)
        .ok()
        .and_then(|i| buf.get(i))
        .copied()
        .unwrap_or(a);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn fill_window(
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    first: i64,
    win: &mut [[f32; 2]],
) -> u32 {
    let len = win.len();
    let map = |frame: u64| {
        usize::try_from(
            i64::try_from(frame)
                .unwrap_or(i64::MAX)
                .saturating_sub(first),
        )
        .unwrap_or(0)
        .min(len)
    };
    let (from, to) = (map(region.start), map(region.end));
    let (head, rest) = win.split_at_mut(from);
    head.fill([0.0; 2]);
    let (body, tail) = rest.split_at_mut(to.saturating_sub(from));
    tail.fill([0.0; 2]);
    if body.is_empty() {
        return 0;
    }
    let source = u64::try_from(first.saturating_add(from as i64)).unwrap_or(0);
    region
        .sample
        .read_cached(client, source, body, mix, Some(decoded))
        .missing
}

/// Fills `win` starting at `first`, wrapping taps that extend past an active loop's
/// `end` back to `start` (and before `start` back to `end` in reverse) so multi-tap
/// Cubic/Sinc interpolators never read post-loop garbage or zeros at loop wrap.
fn fill_window_looped(
    region: &Region,
    active_loop: Option<&kontra_voice::Loop>,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    first: i64,
    win: &mut [[f32; 2]],
) -> u32 {
    let Some(lp) = active_loop.filter(|lp| lp.end > lp.start && lp.end <= i64::MAX as u64) else {
        return fill_window(region, client, mix, decoded, first, win);
    };
    let start = lp.start as i64;
    let end = lp.end as i64;
    let len = end - start;
    let last = first.saturating_add(win.len() as i64);
    // Never decode a page only to overwrite it with wrapped taps. In
    // particular, the streamer need not make post-loop pages resident.
    let (mut wrapped, mut offset, mut missing) = if starts_inside(region, lp) {
        (win, (first - start).rem_euclid(len), 0)
    } else if !region.reverse && first < end && end < last {
        let (body, tail) = win.split_at_mut((end - first) as usize);
        (
            tail,
            0,
            fill_window(region, client, mix, decoded, first, body),
        )
    } else if region.reverse && first < start && start < last {
        let (head, body) = win.split_at_mut((start - first) as usize);
        (
            head,
            (first - start).rem_euclid(len),
            fill_window(region, client, mix, decoded, start, body),
        )
    } else {
        return fill_window(region, client, mix, decoded, first, win);
    };
    while !wrapped.is_empty() {
        let n = usize::try_from(len - offset)
            .unwrap_or(usize::MAX)
            .min(wrapped.len());
        let (head, tail) = wrapped.split_at_mut(n);
        missing += region
            .sample
            .read_cached(client, lp.start + offset as u64, head, mix, Some(decoded))
            .missing;
        wrapped = tail;
        offset = 0;
    }
    missing
}

/// The region's loop, if playback from its start reaches the loop's end.
fn playing_loop(region: &Region) -> Option<&kontra_voice::Loop> {
    region.loops_slice().first().filter(|l| {
        l.end > l.start
            && if region.reverse {
                l.start < region.end
                    && l.start >= region.start
                    && l.end <= region.sample.frames().max(region.end)
            } else {
                l.end > region.start && l.end <= region.end
            }
    })
}

fn starts_inside(region: &Region, lp: &kontra_voice::Loop) -> bool {
    if region.reverse {
        region.end < lp.end
    } else {
        region.start > lp.start
    }
}

/// The frames playback may reach: a start inside the loop wraps back past it.
fn playing_bounds(region: &Region, active_loop: Option<&kontra_voice::Loop>) -> (f64, f64) {
    let (start, end) = active_loop
        .filter(|lp| starts_inside(region, lp))
        .map_or((region.start, region.end), |lp| {
            (region.start.min(lp.start), region.end.max(lp.end))
        });
    (start as f64, end as f64)
}

#[inline]
fn wrap_loop(anchor: &mut f64, reverse: bool, active_loop: Option<&kontra_voice::Loop>) {
    if let Some(lp) = active_loop {
        let (l_lo, l_hi) = (lp.start as f64, lp.end as f64);
        let l_span = (l_hi - l_lo).max(1.0);
        if !reverse && *anchor >= l_hi {
            *anchor = l_lo + (*anchor - l_lo) % l_span;
        } else if reverse && *anchor < l_lo {
            let past = (l_lo - *anchor) % l_span;
            *anchor = if past == 0.0 { l_lo } else { l_hi - past };
        }
    }
}

/// Returns the `(held_key, setter_law)` pair for a group source parameter.
#[must_use]
pub const fn source_par_key(sp: kontra_ir::SourcePar) -> (u32, kontra_ir::HeldSet) {
    use kontra_ir::{HeldSet as H, SourcePar as SP};
    const UNIT_CLAMP: H = H::Clamp(0, 1_000_000);
    match sp {
        SP::Mode => (KEY_SOURCE_MODE, H::Clamp(0, 9)),
        SP::HqiMode => (KEY_HQI_MODE, H::Clamp(0, 2)),
        SP::TmLegato => (KEY_TM_LEGATO, H::Switch),
        SP::TmProKeepFormants => (KEY_TMPRO_KEEP_FORMANTS, H::Switch),
        SP::Smooth => (KEY_SMOOTH, H::Unit),
        SP::Formant => (KEY_FORMANT, UNIT_CLAMP),
        SP::GrainLength => (KEY_GRAIN_LENGTH, UNIT_CLAMP),
        SP::EnvelopeOrder => (KEY_ENVELOPE_ORDER, H::Unit),
        SP::FormantShift => (KEY_FORMANT_SHIFT, H::Unit),
        SP::SliceAttack => (KEY_SLICE_ATTACK, UNIT_CLAMP),
        SP::SliceRelease => (KEY_SLICE_RELEASE, UNIT_CLAMP),
        SP::S1200FilterMode => (KEY_S1200_FILTER_MODE, H::Clamp(1, 5)),
        SP::TransientSize => (KEY_TRANSIENT_SIZE, UNIT_CLAMP),
    }
}

/// Reads a group source parameter from its `held` table (default `0`).
#[must_use]
pub fn source_par_get(held: &[(i8, u32, i32)], sp: kontra_ir::SourcePar) -> i32 {
    let (key, _) = source_par_key(sp);
    held.iter()
        .find(|h| h.0 == -1 && h.1 == key)
        .map_or(0, |h| h.2)
}

/// Writes a group source parameter into `held`, honoring read-only saved mode entries.
pub fn source_par_set(
    held: &mut Vec<(i8, u32, i32)>,
    orig_held: &[(i8, u32, i32)],
    sp: kontra_ir::SourcePar,
    value: i32,
) -> bool {
    let (key, set) = source_par_key(sp);
    if sp == kontra_ir::SourcePar::Mode && orig_held.iter().any(|h| h.0 == -1 && h.1 == key) {
        return true;
    }
    let Some(v) = set.apply(value) else {
        return true;
    };
    if let Some(h) = held.iter_mut().find(|h| h.0 == -1 && h.1 == key) {
        h.2 = v;
    } else if held.len() < held.capacity() {
        held.push((-1, key, v));
    }
    true
}

/// Folds active `ParamAddr::SourceParam` routes into a `SourceModDeltas` bundle.
pub fn fold_source_mod_deltas(
    mods: &[kontra_ir::Mod],
    mut eval: impl FnMut(kontra_ir::Source) -> Option<f32>,
) -> Option<SourceModDeltas> {
    let mut deltas = SourceModDeltas::default();
    let mut any = false;
    for m in mods.iter().filter(|m| !m.bypass) {
        let r = m.route;
        let kontra_ir::ParamAddr::SourceParam(sp) = r.target else {
            continue;
        };
        any = true;
        let Some(raw) = eval(r.source) else {
            continue;
        };
        let v = raw * r.depth;
        match sp {
            kontra_ir::SourceParam::FormantShift => deltas.formant_shift += v,
            kontra_ir::SourceParam::Overlap => deltas.overlap += v,
            kontra_ir::SourceParam::GrainSize => deltas.grain_size += v,
            kontra_ir::SourceParam::GrainSpeed => {
                deltas.has_grain_speed = true;
                deltas.grain_speed += v;
            }
            kontra_ir::SourceParam::PlayDirection => {
                deltas.has_play_direction = true;
                let u = if r.source.is_bipolar() {
                    (raw + 1.0) * 0.5
                } else {
                    raw
                };
                deltas.play_direction += u * r.depth;
            }
        }
    }
    any.then_some(deltas)
}

/// Folds active `ParamAddr::SidechainLevel` routes into bus and program sidechain gains.
pub fn fold_sidechain_mods(
    mods: &[kontra_ir::Mod],
    bus_gains: &mut [f32; 16],
    pgm_gain: &mut f32,
    mut eval: impl FnMut(kontra_ir::Source) -> Option<f32>,
) {
    for m in mods.iter().filter(|m| !m.bypass) {
        let r = m.route;
        let kontra_ir::ParamAddr::SidechainLevel { bus } = r.target else {
            continue;
        };
        let mut x = eval(r.source).unwrap_or(0.0);
        if r.law == kontra_ir::RouteLaw::Unipolar && r.source.is_bipolar() {
            x = (x + 1.0) * 0.5;
        }
        let factor = (1.0 + x * r.depth).clamp(0.0, 4.0);
        match bus {
            Some(b) => {
                if let Some(bg) = bus_gains.get_mut(usize::from(b)) {
                    *bg *= factor;
                }
            }
            None => *pgm_gain *= factor,
        }
    }
}

#[cfg(test)]
mod window_tests {
    use super::*;
    use kontra_stream::{BlobKey, Encoding, MemSource, SampleFmt, Store, StoreConfig};
    use std::sync::Arc;

    #[test]
    fn loops_do_not_read_discarded_pages() {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let key = BlobKey {
            file: "window".into(),
            offset: 0,
            fmt,
        };
        let bytes = (0..3072)
            .flat_map(|n| (n as f32 / 4096.0).to_le_bytes())
            .collect();
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(fmt, bytes)),
                3072,
                std::slice::from_ref(&(1024..2048)),
            )
            .unwrap();
        let mut region = Region {
            sample,
            start: 0,
            end: 3072,
            loops: None,
            reverse: false,
            mix: None,
            table: None,
        };
        let mut decoded = Decoded::new();
        for reverse in [false, true] {
            region.reverse = reverse;
            for hqi in [HqiMode::Standard, HqiMode::High] {
                let cfg = SourceConfig {
                    hqi,
                    ..Default::default()
                };
                for (step, inc) in [(0.73, 0.0), (1.29, -0.004), (1.1, 0.006)] {
                    let mut state = [0.0; 6];
                    state[0] = 1500.375;
                    let mut out = [[0.0; 2]; 64];
                    let status = render_sampler_hqi(
                        &cfg,
                        &mut state,
                        &region,
                        &store.client(),
                        None,
                        &mut decoded,
                        &mut [[0.0; 2]; 512],
                        1.0,
                        step,
                        inc,
                        &mut out,
                    );
                    assert_eq!(status, (0, 64, false));
                    let mut pos = 1500.375;
                    for (i, frame) in out.iter().enumerate() {
                        assert!((frame[0] - (pos / 4096.0) as f32).abs() < 1e-6);
                        assert_eq!(frame[0], frame[1]);
                        pos += (if reverse { -1.0 } else { 1.0 }) * (step + inc * i as f64);
                    }
                    assert_eq!(state[0], pos);
                }
            }
        }
        for reverse in [false, true] {
            region.reverse = reverse;
            for hqi in [HqiMode::Standard, HqiMode::High, HqiMode::Perfect] {
                let cfg = SourceConfig {
                    hqi,
                    ..Default::default()
                };
                let mut state = [0.0; 6];
                state[0] = if reverse { 2047.0 } else { 1024.0 };
                let mut out = [[0.0; 2]; 64];
                let status = render_sampler_hqi(
                    &cfg,
                    &mut state,
                    &region,
                    &store.client(),
                    None,
                    &mut decoded,
                    &mut [[0.0; 2]; 512],
                    1.0,
                    1.0,
                    0.0,
                    &mut out,
                );
                assert_eq!(status, (0, 64, false));
                assert_eq!(state[0], if reverse { 1983.0 } else { 1088.0 });
                for (i, frame) in out.iter().enumerate() {
                    let pos = if reverse { 2047 - i } else { 1024 + i };
                    assert_eq!(*frame, [pos as f32 / 4096.0; 2]);
                }
            }
        }
        for (reverse, start, first) in [(false, 2040, 2044), (true, 1024, 1004)] {
            region.reverse = reverse;
            let lp = kontra_voice::Loop {
                start,
                end: start + 8,
                ..Default::default()
            };
            let mut win = [[0.0; 2]; 24];
            let missing = fill_window_looped(
                &region,
                Some(&lp),
                &store.client(),
                None,
                &mut decoded,
                first,
                &mut win,
            );
            for (i, frame) in win.iter().enumerate() {
                let position = start as i64 + (first + i as i64 - start as i64).rem_euclid(8);
                assert_eq!(*frame, [position as f32 / 4096.0; 2]);
            }
            assert_eq!(missing, 0);
        }
    }

    fn region_with_loop(start: u64, end: u64, lp: (u64, u64), reverse: bool) -> (Store, Region) {
        let fmt = SampleFmt {
            encoding: Encoding::F32,
            channels: 1,
        };
        let mut store = Store::new(StoreConfig::DEFAULT).unwrap();
        let key = BlobKey {
            file: "loop".into(),
            offset: 0,
            fmt,
        };
        let bytes = (0..3072)
            .flat_map(|n| (n as f32 / 4096.0).to_le_bytes())
            .collect();
        let sample = store
            .load(
                &key,
                Arc::new(MemSource::new(fmt, bytes)),
                3072,
                std::slice::from_ref(&(0..3072)),
            )
            .unwrap();
        let region = Region {
            sample,
            start,
            end,
            loops: Region::pack_loops([kontra_voice::Loop {
                start: lp.0,
                end: lp.1,
                ..Default::default()
            }]),
            reverse,
            mix: None,
            table: None,
        };
        (store, region)
    }

    /// Plays up to `frames` in 64-frame blocks; stops where the voice ends.
    fn play(store: &Store, region: &Region, hqi: HqiMode, step: f64, frames: usize) -> Vec<f32> {
        let cfg = SourceConfig {
            hqi,
            ..Default::default()
        };
        let mut decoded = Decoded::new();
        let mut state = [0.0; 6];
        state[0] = if region.reverse {
            region.end - 1
        } else {
            region.start
        } as f64;
        let mut heard = Vec::new();
        while heard.len() < frames {
            let mut out = [[0.0; 2]; 64];
            let (missing, rendered, ended) = render_sampler_hqi(
                &cfg,
                &mut state,
                region,
                &store.client(),
                None,
                &mut decoded,
                &mut [[0.0; 2]; 512],
                1.0,
                step,
                0.0,
                &mut out,
            );
            assert_eq!(missing, 0);
            heard.extend(out[..rendered].iter().map(|f| f[0] * 4096.0));
            if ended {
                break;
            }
        }
        heard
    }

    const QUALITIES: [HqiMode; 3] = [HqiMode::Standard, HqiMode::High, HqiMode::Perfect];

    #[test]
    fn a_start_inside_the_loop_wraps_to_the_loops_start() {
        for (reverse, start, end) in [(false, 1500, 2048), (true, 1000, 1500)] {
            let (store, region) = region_with_loop(start, end, (1024, 2000), reverse);
            for hqi in QUALITIES {
                let heard = play(&store, &region, hqi, 1.0, 2560);
                assert_eq!(heard.len(), 2560, "{hqi:?} reverse {reverse} ended");
                for (i, &frame) in heard.iter().enumerate() {
                    let i = i as i64;
                    let want = if reverse {
                        1024 + (1499 - i - 1024).rem_euclid(976)
                    } else {
                        1024 + (1500 + i - 1024).rem_euclid(976)
                    };
                    assert!(
                        (frame - want as f32).abs() < 0.1,
                        "{hqi:?} reverse {reverse} frame {i}: {frame}, want {want}"
                    );
                }
                let pitched = play(&store, &region, hqi, 0.75, 2560);
                assert_eq!(pitched.len(), 2560, "{hqi:?} reverse {reverse} ended");
                assert!(pitched.iter().all(|&f| f > 800.0), "{hqi:?} went silent");
            }
        }
    }

    #[test]
    fn interpolation_wraps_at_both_ends_of_a_loop_started_inside() {
        for (reverse, start, end) in [(false, 1500, 2048), (true, 1000, 1500)] {
            let (store, region) = region_with_loop(start, end, (1024, 2000), reverse);
            for first in [1016, 1992] {
                let mut win = [[0.0; 2]; 16];
                let missing = fill_window_looped(
                    &region,
                    playing_loop(&region),
                    &store.client(),
                    None,
                    &mut Decoded::new(),
                    first,
                    &mut win,
                );
                assert_eq!(missing, 0);
                for (i, frame) in win.iter().enumerate() {
                    let want = 1024 + (first + i as i64 - 1024).rem_euclid(976);
                    assert_eq!(frame[0] * 4096.0, want as f32, "reverse {reverse}");
                }
            }
        }
    }

    #[test]
    fn a_reverse_loop_past_the_samples_end_does_not_play() {
        let (store, region) = region_with_loop(1000, 1500, (1024, 4024), true);
        for hqi in QUALITIES {
            let heard = play(&store, &region, hqi, 1.0, 2560);
            assert_eq!(heard.len(), 500, "{hqi:?}");
        }
    }

    #[test]
    fn a_reverse_step_of_a_whole_loop_lands_on_its_start() {
        let (store, region) = region_with_loop(0, 1025, (1024, 1026), true);
        for hqi in QUALITIES {
            let heard = play(&store, &region, hqi, 2.0, 256);
            assert_eq!(heard.len(), 256, "{hqi:?} ended");
        }
    }

    #[test]
    fn a_loop_the_start_is_past_does_not_play() {
        for (reverse, start, end) in [(false, 1500, 2048), (true, 1000, 1500)] {
            let lp = if reverse { (1600, 1900) } else { (1024, 1400) };
            let (store, region) = region_with_loop(start, end, lp, reverse);
            for hqi in QUALITIES {
                let heard = play(&store, &region, hqi, 1.0, 2560);
                assert_eq!(heard.len() as u64, end - start, "{hqi:?} {reverse}");
                for (i, &frame) in heard.iter().enumerate() {
                    let want = if reverse { 1499 - i } else { 1500 + i };
                    assert!((frame - want as f32).abs() < 0.1, "{hqi:?} frame {i}");
                }
            }
        }
    }
}
