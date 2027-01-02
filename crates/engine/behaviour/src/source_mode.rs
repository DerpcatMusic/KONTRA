//! Specialized sampler source-mode processors (vintage DAC/filter modes,
//! beat-slice shaping, tone synthesis, and time/formant OLA engines).
//! All processing is zero-allocation and real-time safe.

use kontra_plan::Zone;
use kontra_stream::{Decoded, Mix, StreamClient};
use kontra_voice::{
    BeatMachineSpec, BeatSlice, HookCtx, HookState, Region, SampleInterpolation, SourceHookFn,
    SourceModeSpec, TimeMachine1Spec, TimeMachine2Spec, TimeMachineProSpec, ToneMachineSpec,
    VintageDacSpec, VintageModel, Voice,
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

/// Internal group-held slot carrying saved source-mode metadata that has no
/// direct script parameter key (never collides with group slot `-1` or FX slots `0..`).
pub const SOURCE_META_SLOT: i8 = -2;
/// Internal group-held slot carrying one Beat Machine slice marker
/// `(BEAT_SLICE_SLOT, start_frame_u32, beat_offset_micro_i32)`.
pub const BEAT_SLICE_SLOT: i8 = -3;
/// Internal group-held slot closing one zone's Beat Machine slice run
/// `(BEAT_SLICE_END_SLOT, end_frame_u32, slice_count_i32)`.
pub const BEAT_SLICE_END_SLOT: i8 = -4;

pub const META_STANDARD_LAGRANGE: u32 = kontra_ir::held_key("SRC_META_STANDARD_LAGRANGE");
pub const META_SAVED_SPEED: u32 = kontra_ir::held_key("SRC_META_SAVED_SPEED");
pub const META_TM2_GRAIN_MS: u32 = kontra_ir::held_key("SRC_META_TM2_GRAIN_MS");
pub const META_TM2_TRANSIENT_COPY: u32 = kontra_ir::held_key("SRC_META_TM2_TRANSIENT_COPY");
pub const META_TMPRO_HQ: u32 = kontra_ir::held_key("SRC_META_TMPRO_HQ");
pub const META_TONE_DC_FILTER: u32 = kontra_ir::held_key("SRC_META_TONE_DC_FILTER");
pub const META_SLICE_GATE_SYNC: u32 = kontra_ir::held_key("SRC_META_SLICE_GATE_SYNC");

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

/// `$NI_SYNC_UNIT_ZONE`: the speed follows the tempo each zone was saved with.
pub const SPEED_UNIT_ZONE: u8 = 22;

/// Maps Kontakt `$ENGINE_PAR_SPEED_UNIT` (`$NI_SYNC_UNIT_*`, `5..=21`) to beats per cycle.
/// Returns `None` for `$NI_SYNC_UNIT_ABS` (`0`), [`SPEED_UNIT_ZONE`] or unrecognized values.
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
        _ => None,
    }
}

/// Applies `$ENGINE_PAR_SPEED_UNIT` tempo-sync scaling onto `deltas` at the host's
/// `tempo_bpm`: a note unit fits the zone's played length to that note,
/// [`SPEED_UNIT_ZONE`] moves the zone from its own tempo to the host's.
pub fn apply_speed_unit(deltas: &mut SourceModDeltas, unit: u8, tempo_bpm: f64, zone: &Zone) {
    let tempo = tempo_bpm.max(1.0);
    let scale = if unit == SPEED_UNIT_ZONE {
        let own = zone.tempo();
        if own <= 0.0 {
            return;
        }
        tempo / own
    } else if let Some(beats) = speed_unit_beats(unit) {
        let frames = zone.region.end.saturating_sub(zone.region.start).max(1);
        // Speed 1 plays the sample at its own rate, whatever the engine's.
        let natural_sec = frames as f64 / f64::from(zone.sample_rate.max(1));
        natural_sec / (beats * 60.0 / tempo).max(1e-4)
    } else {
        return;
    };
    deltas.speed_unit_scale = scale.clamp(0.05, 4.0);
    deltas.has_grain_speed = true;
}

/// Group/voice source-mode DSP parameters (normalized `0.0..=1.0` where continuous).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceConfig {
    pub mode: SourceMode,
    pub hqi: HqiMode,
    /// Whether an explicit interpolation quality mode was configured for standard/streaming playback.
    pub hqi_explicit: bool,
    /// Source law for Standard only. The visible quality value remains zero.
    pub standard_lagrange: bool,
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
    /// Saved Beat Machine speed multiplier from source metadata (`1.0` default).
    pub saved_speed: f64,
    /// Explicit saved TM2 grain size in milliseconds, if provided by source metadata.
    pub tm2_grain_ms: Option<f32>,
    /// Explicit saved TM2 transient-copy switch, if provided by source metadata.
    pub tm2_transient_copy: Option<bool>,
    /// Saved Time Machine Pro HQ phase-locking switch (`true` default).
    pub tmpro_hq: bool,
    /// Saved Tone Machine DC-blocker switch (`true` default).
    pub tone_dc_filter: bool,
    /// Saved Beat Machine slice gate-sync flag (`false` default).
    pub slice_gate_sync: bool,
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
            standard_lagrange: false,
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
            saved_speed: 1.0,
            tm2_grain_ms: None,
            tm2_transient_copy: None,
            tmpro_hq: true,
            tone_dc_filter: true,
            slice_gate_sync: false,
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
        Self::for_slot(out_rate, slice_frames, held, None)
    }

    fn for_slot(
        out_rate: f32,
        slice_frames: u64,
        held: &[(i8, u32, i32)],
        player: Option<u16>,
    ) -> Self {
        let mut quality = None;
        let mut group_quality = None;
        let mut cfg = Self {
            out_rate,
            slice_frames,
            ..Self::default()
        };
        let norm = |v: i32| (v as f32 / 1_000_000.0).clamp(0.0, 1.0);
        for &(slot, key, val) in held {
            if slot == kontra_ir::SLOT_INTERPOLATION && player.map(u32::from) == Some(key) {
                quality = Some(val);
            }
            if slot == SOURCE_META_SLOT {
                match key {
                    META_STANDARD_LAGRANGE => cfg.standard_lagrange = val != 0,
                    META_SAVED_SPEED => {
                        let s = f64::from(val) / 1_000_000.0;
                        if s.is_finite() && s > 0.0 {
                            cfg.saved_speed = s.clamp(0.05, 8.0);
                        }
                    }
                    META_TM2_GRAIN_MS => {
                        let ms = val as f32 / 1_000.0;
                        if ms.is_finite() && ms > 0.0 {
                            cfg.tm2_grain_ms = Some(ms.clamp(4.0, 160.0));
                        }
                    }
                    META_TM2_TRANSIENT_COPY => cfg.tm2_transient_copy = Some(val != 0),
                    META_TMPRO_HQ => cfg.tmpro_hq = val != 0,
                    META_TONE_DC_FILTER => cfg.tone_dc_filter = val != 0,
                    META_SLICE_GATE_SYNC => cfg.slice_gate_sync = val != 0,
                    _ => {}
                }
                continue;
            }
            if slot != -1 {
                continue;
            }
            match key {
                KEY_SOURCE_MODE => cfg.mode = SourceMode::from_id(val),
                KEY_HQI_MODE => group_quality = Some(val),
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
        if let Some(raw) = quality.or(group_quality) {
            cfg.hqi_explicit = true;
            cfg.hqi = HqiMode::from_id(kontra_ir::Interpolation::from_raw(raw).as_raw());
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
        standard_lagrange: false, // Standard runs on the voice, outside this hook.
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
        saved_speed: 1.0,
        tm2_grain_ms: None,
        tm2_transient_copy: None,
        tmpro_hq: true,
        tone_dc_filter: true,
        slice_gate_sync: false,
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

/// Decodes saved Beat Machine slices from `held` into a fixed stack buffer with
/// zero heap allocation, selecting the slice run covering `region_start..=region_end`.
fn decode_beat_slices_from_held(
    held: &[(i8, u32, i32)],
    region_start: u64,
    region_end: u64,
    out: &mut [BeatSlice; kontra_voice::MAX_BEAT_SLICES],
) -> usize {
    let mut best_range: Option<(usize, usize, u64)> = None;
    let mut i = 0usize;
    while i < held.len() {
        if held.get(i).is_some_and(|e| e.0 == BEAT_SLICE_SLOT) {
            let start_idx = i;
            while i < held.len() && held.get(i).is_some_and(|e| e.0 == BEAT_SLICE_SLOT) {
                i += 1;
            }
            let end_idx = i;
            let run_end = if held.get(i).is_some_and(|e| e.0 == BEAT_SLICE_END_SLOT) {
                let e = u64::from(held.get(i).map_or(0, |x| x.1));
                i += 1;
                e
            } else {
                region_end
            };
            let run_start = u64::from(held.get(start_idx).map_or(0, |x| x.1));
            let overlaps = run_start < region_end && run_end > region_start;
            if overlaps {
                let exact = run_start == region_start && run_end == region_end;
                if exact || best_range.is_none() {
                    best_range = Some((start_idx, end_idx, run_end));
                    if exact {
                        break;
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    let Some((start_idx, end_idx, run_end)) = best_range else {
        out[0] = BeatSlice {
            start_frame: region_start,
            end_frame: region_end,
            beat_offset: 0.0,
        };
        return 1;
    };
    let mut count = 0usize;
    for k in start_idx..end_idx {
        if count >= kontra_voice::MAX_BEAT_SLICES {
            break;
        }
        let Some(&(_, start_raw, beat_micro)) = held.get(k) else {
            break;
        };
        let next_raw = if k + 1 < end_idx {
            held.get(k + 1)
                .map_or(run_end, |&(_, next_start, _)| u64::from(next_start))
        } else {
            run_end
        };
        let start_frame = u64::from(start_raw).clamp(region_start, region_end);
        let end_frame = next_raw.clamp(start_frame, region_end);
        if end_frame > start_frame
            && let Some(slot) = out.get_mut(count)
        {
            *slot = BeatSlice {
                start_frame,
                end_frame,
                beat_offset: (f64::from(beat_micro.max(0)) / 1_000_000.0),
            };
            count += 1;
        }
    }
    if count == 0 {
        out[0] = BeatSlice {
            start_frame: region_start,
            end_frame: region_end,
            beat_offset: 0.0,
        };
        1
    } else {
        count
    }
}

/// Attaches or updates `cfg` on a `Voice` (routes specialized modes to `Voice`'s
/// pre-allocated `SourceModeEngine`, Standard to the voice's native window,
/// and High/Perfect to `render_sampler_hqi`).
pub fn apply_to_voice(voice: &mut Voice, cfg: SourceConfig) {
    apply_to_voice_ex(voice, cfg, 0, cfg.slice_frames, &[], 120.0, false);
}

#[allow(clippy::too_many_arguments)]
fn apply_to_voice_ex(
    voice: &mut Voice,
    cfg: SourceConfig,
    region_start: u64,
    region_end: u64,
    held: &[(i8, u32, i32)],
    tempo_bpm: f64,
    live_update: bool,
) {
    let out_rate = cfg.out_rate.max(8_000.0).round() as u32;
    if cfg.mode.uses_custom_dsp() {
        voice.set_sample_interpolation(SampleInterpolation::Native);
        voice.set_source_hook(None);
        let apply_spec = |voice: &mut Voice, spec: &SourceModeSpec| {
            if live_update {
                voice.update_source_mode(Some(spec));
            } else {
                voice.configure_source_mode(Some(spec));
            }
        };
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
                let mut slices = [BeatSlice::default(); kontra_voice::MAX_BEAT_SLICES];
                let slice_count =
                    decode_beat_slices_from_held(held, region_start, region_end, &mut slices);
                let eff_bpm = (tempo_bpm * cfg.saved_speed * cfg.speed_scale).clamp(10.0, 960.0);
                let mut bm = BeatMachineSpec::from_slices(
                    slices.get(..slice_count).unwrap_or(&[]),
                    eff_bpm,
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
            SourceMode::Tm1 => apply_spec(
                voice,
                &SourceModeSpec::TimeMachine1(TimeMachine1Spec {
                    speed: cfg.speed_scale,
                    grain_ms: 12.0 + cfg.grain_length.clamp(0.0, 1.0) * 80.0,
                    smooth: cfg.smooth.clamp(0.0, 1.0),
                    out_rate,
                }),
            ),
            SourceMode::Tm2 => {
                let grain_ms = match cfg.tm2_grain_ms {
                    Some(saved_ms) => {
                        saved_ms
                            + (cfg.grain_length.clamp(0.0, 1.0) - 0.5) * 40.0
                            + (cfg.transient_size.clamp(0.0, 1.0) - 0.5) * 12.0
                    }
                    None => {
                        8.0 + cfg.grain_length.clamp(0.0, 1.0) * 80.0
                            + (cfg.transient_size.clamp(0.0, 1.0) - 0.5) * 12.0
                    }
                };
                let transient_copy = cfg.tm2_transient_copy.unwrap_or(cfg.transient_size > 0.01);
                apply_spec(
                    voice,
                    &SourceModeSpec::TimeMachine2(TimeMachine2Spec {
                        speed: cfg.speed_scale,
                        grain_ms: grain_ms.clamp(4.0, 160.0),
                        transient_copy,
                        out_rate,
                    }),
                );
            }
            SourceMode::TmPro => {
                apply_spec(
                    voice,
                    &SourceModeSpec::TimeMachinePro(TimeMachineProSpec {
                        speed: cfg.speed_scale,
                        keep_formants: cfg.keep_formants,
                        formant_shift: (cfg.formant_shift.clamp(0.0, 1.0) - 0.5) * 4.0,
                        envelope_order: cfg.envelope_order.clamp(0.0, 1.0),
                        out_rate,
                    }),
                );
                if let Some(eng) = voice.source_mode_engine_mut() {
                    eng.set_tmpro_hq(cfg.tmpro_hq);
                }
            }
            SourceMode::ToneMachine => apply_spec(
                voice,
                &SourceModeSpec::ToneMachine(ToneMachineSpec {
                    speed: cfg.speed_scale,
                    formant: (cfg.formant.clamp(0.0, 1.0) - 0.5) * 4.0,
                    smooth: cfg.smooth.clamp(0.0, 1.0),
                    dc_filter: cfg.tone_dc_filter,
                    out_rate,
                }),
            ),
            SourceMode::S1200 => apply_spec(
                voice,
                &SourceModeSpec::Vintage(VintageDacSpec {
                    model: VintageModel::S1200,
                    filter_mode: cfg.s1200_filter as u8,
                    out_rate,
                }),
            ),
            SourceMode::Mp60 => {
                let filter_mode = if cfg.s1200_filter == VintageFilter::None {
                    5
                } else {
                    cfg.s1200_filter as u8
                };
                apply_spec(
                    voice,
                    &SourceModeSpec::Vintage(VintageDacSpec {
                        model: VintageModel::Mp60,
                        filter_mode,
                        out_rate,
                    }),
                );
            }
            SourceMode::Plain | SourceMode::Dfd | SourceMode::Wavetable => {}
        }
        return;
    }

    voice.configure_source_mode(None);
    if !cfg.hqi_explicit {
        voice.set_sample_interpolation(SampleInterpolation::Native);
        voice.set_source_hook(None);
        return;
    }
    // Standard keeps the native cursor, loop crossfades and decode cache.
    // Higher qualities use the separate HQI hook.
    if matches!(cfg.mode, SourceMode::Plain | SourceMode::Dfd) && cfg.hqi == HqiMode::Standard {
        voice.set_sample_interpolation(if cfg.standard_lagrange {
            SampleInterpolation::Lagrange
        } else {
            SampleInterpolation::Linear
        });
        voice.set_source_hook(None);
        return;
    }
    voice.set_sample_interpolation(SampleInterpolation::Native);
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

/// Build the sinc table off the audio thread, including for initially bypassed players.
pub fn prepare_interpolation() {
    let _ = lanczos4_lut();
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
        None,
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
    player: Option<u16>,
    prev_phase: Option<f64>,
    tempo_bpm: f64,
    live_update: bool,
    base_reverse: bool,
    deltas: SourceModDeltas,
) {
    if held.is_empty() && !deltas.has_grain_speed && !deltas.has_play_direction {
        if voice.is_source_mode_active() {
            voice.configure_source_mode(None);
        }
        if voice.source_hook().is_some() {
            voice.set_source_hook(None);
        }
        voice.set_sample_interpolation(SampleInterpolation::Native);
        return;
    }
    let slice_frames = region_end.saturating_sub(region_start);
    let mut cfg = SourceConfig::for_slot(rate as f32, slice_frames, held, player);
    cfg.formant_shift = (cfg.formant_shift + deltas.formant_shift).clamp(0.0, 1.0);
    cfg.formant = (cfg.formant + deltas.formant_shift).clamp(0.0, 1.0);
    cfg.smooth = (cfg.smooth + deltas.overlap).clamp(0.0, 1.0);
    cfg.grain_length = (cfg.grain_length + deltas.grain_size).clamp(0.0, 1.0);
    cfg.speed_scale =
        (deltas.speed_unit_scale * (1.0 + f64::from(deltas.grain_speed))).clamp(0.05, 4.0);
    apply_to_voice_ex(
        voice,
        cfg,
        region_start,
        region_end,
        held,
        tempo_bpm,
        live_update,
    );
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

/// Phase density of the precomputed polyphase Lanczos-4 (8-tap) LUT.
/// 512 phases + 1 guard row (`513 × 8 × 4 = 16.4 KB`, fits in L1D) with linear
/// phase interpolation matches the exact `f64` Lanczos-4 oracle to `< 1e-5`.
const LANCZOS4_PHASES: usize = 512;

static LANCZOS4_LUT: std::sync::OnceLock<[[f32; 8]; LANCZOS4_PHASES + 1]> =
    std::sync::OnceLock::new();

#[inline]
fn lanczos4_lut() -> &'static [[f32; 8]; LANCZOS4_PHASES + 1] {
    LANCZOS4_LUT.get_or_init(|| {
        std::array::from_fn(|p| {
            let frac = p as f64 / LANCZOS4_PHASES as f64;
            let mut weights = [0.0f64; 8];
            let mut w_sum = 0.0f64;
            for (t, dst) in weights.iter_mut().enumerate() {
                let k = t as i64 - 3;
                let dist = k as f64 - frac;
                let w = if dist.abs() < 1e-12 {
                    1.0
                } else if dist.abs() >= 4.0 {
                    0.0
                } else {
                    let arg = PI * dist;
                    let win_arg = arg * 0.25;
                    (arg.sin() / arg) * (win_arg.sin() / win_arg)
                };
                *dst = w;
                w_sum += w;
            }
            let inv = if w_sum.abs() > 1e-12 {
                1.0 / w_sum
            } else {
                1.0
            };
            weights.map(|w| (w * inv) as f32)
        })
    })
}

/// 8-point Lanczos-4 windowed sinc interpolation (`k = -3..=4`) using a
/// precomputed 512-phase polyphase LUT with linear phase interpolation for
/// upsampling and unity-rate fractional shifts; downsampling (`step > 1.0`)
/// delegates to `kontra_voice::resample_frame`'s anti-aliased `SincBank`.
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
    let lut = lanczos4_lut();
    let scaled = frac * (LANCZOS4_PHASES as f64);
    let p = (scaled as usize).min(LANCZOS4_PHASES - 1);
    let alpha = (scaled - p as f64) as f32;
    let (Some(w0), Some(w1)) = (lut.get(p), lut.get(p + 1)) else {
        return read_linear(buf, x);
    };
    let mut sum_l = 0.0f32;
    let mut sum_r = 0.0f32;
    if idx >= 3
        && let Some(samples) = buf
            .get((idx as usize - 3)..)
            .and_then(|s| s.first_chunk::<8>())
    {
        for ((s, &a), &b) in samples.iter().zip(w0).zip(w1) {
            let w = a + (b - a) * alpha;
            sum_l += s[0] * w;
            sum_r += s[1] * w;
        }
        return [sum_l, sum_r];
    }
    for (t, (&a, &b)) in w0.iter().zip(w1).enumerate() {
        let w = a + (b - a) * alpha;
        if let Some(sample) = usize::try_from(idx + t as i64 - 3)
            .ok()
            .and_then(|i| buf.get(i))
        {
            sum_l += sample[0] * w;
            sum_r += sample[1] * w;
        }
    }
    [sum_l, sum_r]
}

/// HQI hook for High (Hermite) and Perfect (windowed sinc).
/// Standard normally uses the voice window with the source's selected law.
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
    let active_loop = region
        .loops
        .as_deref()
        .and_then(|ls| ls.first())
        .filter(|l| l.end > l.start);
    let start_floor_u64 = active_loop.map_or(region.start, |lp| region.start.min(lp.start));
    let end_ceil_u64 = active_loop.map_or(region.end, |lp| {
        region.end.max(lp.end).min(region.sample.frames())
    });
    let start_floor = start_floor_u64 as f64;
    let end_ceil = end_ceil_u64 as f64;
    let mut pos = d[0];
    // Integral unity reads need no interpolation taps. Stay inside both
    // bounds so loop crossings and partial final blocks use the usual path.
    if step_inc == 0.0
        && step_start * spd == 1.0
        && pos.fract() == 0.0
        && pos >= start_floor
        && pos < end_ceil
        && !out.is_empty()
    {
        let last = pos + dir * out.len().saturating_sub(1) as f64;
        let lo = pos.min(last);
        let hi = pos.max(last);
        if lo >= start_floor
            && hi < end_ceil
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
    // interpolation margins and guard frames for fractional positions so we
    // never read past the current compressed block and evict this voice's
    // one-block NCW decode cache.
    let travel = out.len().saturating_sub(1) as f64;
    let peak = step_start.max(step_start + step_inc * travel).max(0.0) * spd;
    let margin = if cfg.hqi == HqiMode::Perfect && peak > 1.0 {
        ((4.0 * peak).ceil() as usize + 6).min(win.len() / 4)
    } else {
        4
    };
    let needed = ((peak * travel).ceil() as usize)
        .saturating_add(2 * margin + 2)
        .max(16);
    let len = win.len().min(needed);
    let win = win.split_at_mut(len).0;
    let win_len = win.len() as i64;
    // Monotone playback needs only one bounds and loop decision per span.
    // Generate the positions by addition, preserving fractional pitch ramps
    // exactly even for long samples. The scalar path handles all boundaries.
    if (cfg.hqi != HqiMode::Perfect || peak <= 1.0)
        && out.len() <= 64
        && pos < (1u64 << 52) as f64
        && pos >= start_floor
        && pos < end_ceil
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
        if lo >= start_floor
            && hi < end_ceil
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
            match cfg.hqi {
                HqiMode::Standard => {
                    for (frame, x) in out.iter_mut().zip(positions) {
                        let i = x as usize;
                        let t = (x - i as f64) as f32;
                        if let Some([a, b]) = win.get(i..).and_then(|w| w.first_chunk::<2>()) {
                            *frame = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                        }
                    }
                }
                HqiMode::High => {
                    for (frame, x) in out.iter_mut().zip(positions) {
                        *frame = kontra_voice::resample_frame(win, x, None);
                    }
                }
                HqiMode::Perfect => {
                    for (frame, x) in out.iter_mut().zip(positions) {
                        *frame = read_perfect_sinc(win, x, 1.0);
                    }
                }
            }
            d[0] = next;
            return (missing, out.len(), false);
        }
    }
    let mut win_first = i64::MIN;

    for (i, frame) in out.iter_mut().enumerate() {
        wrap_loop(&mut pos, region);
        if pos < start_floor || pos >= end_ceil {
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
    (start_floor, end_ceil): (u64, u64),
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
    let (from, to) = (map(start_floor), map(end_ceil));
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
        return fill_window(
            region,
            (region.start, region.end),
            client,
            mix,
            decoded,
            first,
            win,
        );
    };
    let bounds = (
        region.start.min(lp.start),
        region.end.max(lp.end).min(region.sample.frames()),
    );
    let start = lp.start as i64;
    let end = lp.end as i64;
    let len = end - start;
    let last = first.saturating_add(win.len() as i64);
    // Never decode a page only to overwrite it with wrapped taps. In
    // particular, the streamer need not make post-loop pages resident.
    let (mut wrapped, mut offset, mut missing) = if !region.reverse && first < end && end < last {
        let (body, tail) = win.split_at_mut((end - first) as usize);
        (
            tail,
            0,
            fill_window(region, bounds, client, mix, decoded, first, body),
        )
    } else if region.reverse && first < start && start < last {
        let (head, body) = win.split_at_mut((start - first) as usize);
        (
            head,
            (first - start).rem_euclid(len),
            fill_window(region, bounds, client, mix, decoded, start, body),
        )
    } else {
        return fill_window(region, bounds, client, mix, decoded, first, win);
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

#[inline]
fn wrap_loop(anchor: &mut f64, region: &Region) {
    if let Some(lp) = region
        .loops
        .as_deref()
        .and_then(|ls| ls.first())
        .filter(|l| l.end > l.start)
    {
        let (l_lo, l_hi) = (lp.start as f64, lp.end as f64);
        let l_span = (l_hi - l_lo).max(1.0);
        if !region.reverse && *anchor >= l_hi {
            *anchor = l_lo + (*anchor - l_lo) % l_span;
        } else if region.reverse && *anchor < l_lo {
            *anchor = l_hi - (l_lo - *anchor) % l_span;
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
    fn live_source_refresh_keeps_the_selected_player_quality() {
        use kontra_ir::Interpolation::{High, Perfect, Standard};
        let mut group = kontra_ir::Group::DEFAULT;
        group.set_interpolation(Perfect);
        group.set_slot_interpolation(1, High);
        group.set_slot_interpolation(2, Standard);
        let mut voice = Voice::allocate();
        for (slot, live, expected) in [
            (1, false, Some(HqiMode::High)),
            (1, true, Some(HqiMode::High)),
            (2, false, None),
            (2, true, None),
            (0, false, Some(HqiMode::Perfect)),
        ] {
            attach_group_mode_with_mods(
                &mut voice,
                48_000,
                0,
                48_000,
                &group.held,
                Some(slot),
                None,
                120.0,
                live,
                false,
                SourceModDeltas::default(),
            );
            let mode = voice
                .source_hook()
                .map(|(_, f, u)| unpack_config(f, u).0.hqi);
            assert_eq!(mode, expected);
        }
    }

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

    #[test]
    fn saved_source_metadata_and_over_64_beat_slices_wire_into_voice_engine() {
        let mut voice = Voice::allocate();

        // 1. TM2 saved grain_ms=42.0 and transient_copy=false
        let held_tm2 = vec![
            (-1, KEY_SOURCE_MODE, SourceMode::Tm2 as i32),
            (SOURCE_META_SLOT, META_TM2_GRAIN_MS, 42_000),
            (SOURCE_META_SLOT, META_TM2_TRANSIENT_COPY, 0),
        ];
        attach_group_mode(&mut voice, 48_000, 0, 48_000, &held_tm2, None, 120.0, false);
        let eng = voice.source_mode_engine_mut().expect("tm2 active");
        match eng.active_spec() {
            Some(SourceModeSpec::TimeMachine2(spec)) => {
                assert!((spec.grain_ms - 42.0).abs() < 1e-4);
                assert!(!spec.transient_copy);
            }
            other => panic!("expected TM2 spec, got {other:?}"),
        }

        // 2. TMPro saved hq=false
        let held_tmpro = vec![
            (-1, KEY_SOURCE_MODE, SourceMode::TmPro as i32),
            (SOURCE_META_SLOT, META_TMPRO_HQ, 0),
        ];
        attach_group_mode(
            &mut voice,
            48_000,
            0,
            48_000,
            &held_tmpro,
            None,
            120.0,
            false,
        );
        let eng = voice.source_mode_engine_mut().expect("tmpro active");
        assert!(!eng.tmpro_hq());

        // 3. ToneMachine saved dc_filter=false
        let held_tone = vec![
            (-1, KEY_SOURCE_MODE, SourceMode::ToneMachine as i32),
            (SOURCE_META_SLOT, META_TONE_DC_FILTER, 0),
        ];
        attach_group_mode(
            &mut voice, 48_000, 0, 48_000, &held_tone, None, 120.0, false,
        );
        let eng = voice.source_mode_engine_mut().expect("tone active");
        match eng.active_spec() {
            Some(SourceModeSpec::ToneMachine(spec)) => assert!(!spec.dc_filter),
            other => panic!("expected ToneMachine spec, got {other:?}"),
        }

        // 4. BeatMachine saved speed=1.5 and 96 slices (> 64)
        let mut held_beat = vec![
            (-1, KEY_SOURCE_MODE, SourceMode::BeatMachine as i32),
            (SOURCE_META_SLOT, META_SAVED_SPEED, 1_500_000),
        ];
        for i in 0..96u32 {
            held_beat.push((BEAT_SLICE_SLOT, i * 500, (i as i32) * 125_000));
        }
        held_beat.push((BEAT_SLICE_END_SLOT, 96 * 500, 96));
        attach_group_mode(
            &mut voice,
            48_000,
            0,
            96 * 500,
            &held_beat,
            None,
            120.0,
            false,
        );
        let eng = voice.source_mode_engine_mut().expect("beat active");
        match eng.active_spec() {
            Some(SourceModeSpec::BeatMachine(spec)) => {
                assert_eq!(spec.slice_count, 96);
                assert!((spec.tempo_bpm - 180.0).abs() < 1e-6);
            }
            other => panic!("expected BeatMachine spec, got {other:?}"),
        }
    }

    /// Exact f64 Lanczos-4 differential oracle for `read_perfect_sinc`.
    fn oracle_lanczos4_f64(buf: &[[f32; 2]], x: f64) -> [f32; 2] {
        let idx = x.floor() as i64;
        let frac = x - idx as f64;
        if frac.abs() < 1e-9 {
            return usize::try_from(idx)
                .ok()
                .and_then(|i| buf.get(i))
                .copied()
                .unwrap_or([0.0; 2]);
        }
        let (mut sum_l, mut sum_r, mut w_sum) = (0.0f64, 0.0f64, 0.0f64);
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
            let s = usize::try_from(idx + k)
                .ok()
                .and_then(|i| buf.get(i))
                .copied()
                .unwrap_or([0.0; 2]);
            sum_l += f64::from(s[0]) * w;
            sum_r += f64::from(s[1]) * w;
            w_sum += w;
        }
        [(sum_l / w_sum) as f32, (sum_r / w_sum) as f32]
    }

    #[test]
    fn perfect_sinc_lut_matches_f64_lanczos4_oracle_across_ratios() {
        let buf: Vec<[f32; 2]> = (0..512)
            .map(|i| {
                let t = i as f64;
                let l = (0.17 * t).sin() * 0.6 + (0.43 * t + 0.3).cos() * 0.35;
                let r = (0.29 * t + 1.1).sin() * 0.5 + (0.11 * t).cos() * 0.45;
                [l as f32, r as f32]
            })
            .collect();
        for step in [0.5_f64, 0.73, 1.0, 1.37] {
            let mut max_err = 0.0f32;
            let mut pos = 12.137_f64;
            for _ in 0..256 {
                let got = read_perfect_sinc(&buf, pos, step);
                assert!(got[0].is_finite() && got[1].is_finite());
                if step <= 1.0 {
                    let want = oracle_lanczos4_f64(&buf, pos);
                    max_err = max_err
                        .max((got[0] - want[0]).abs())
                        .max((got[1] - want[1]).abs());
                } else {
                    let want = kontra_voice::resample_frame(&buf, pos, Some(step));
                    max_err = max_err
                        .max((got[0] - want[0]).abs())
                        .max((got[1] - want[1]).abs());
                }
                pos += step;
            }
            assert!(
                max_err < 1e-4,
                "Lanczos-4 LUT max error {max_err} exceeded 1e-4 at step={step}"
            );
        }
    }

    #[test]
    fn hqi_starting_inside_loop_wraps_before_region_start_without_ending() {
        let fmt = kontra_stream::SampleFmt {
            encoding: kontra_stream::Encoding::F32,
            channels: 1,
        };
        let frames = 2048u64;
        let bytes: Vec<u8> = (0..frames)
            .flat_map(|i| ((i as f32 + 100.0) / 4096.0).to_le_bytes())
            .collect();
        let mut store = kontra_stream::Store::new(kontra_stream::StoreConfig::DEFAULT).unwrap();
        let key = kontra_stream::BlobKey {
            file: "legato-loop".into(),
            offset: 0,
            fmt,
        };
        let sample = store
            .load(
                &key,
                Arc::new(kontra_stream::MemSource::new(fmt, bytes)),
                frames,
                std::slice::from_ref(&(0..frames)),
            )
            .unwrap();
        // Playback starts inside the loop (region.start = 1000, loop = 200..1100):
        // after 100 frames, wrap_loop sends pos to 200 (< region.start).
        let region = Region {
            sample,
            start: 1000,
            end: frames,
            loops: Region::pack_loops(vec![kontra_voice::Loop {
                start: 200,
                end: 1100,
                ..Default::default()
            }]),
            reverse: false,
            mix: None,
            table: None,
        };
        let mut decoded = Decoded::new();
        for hqi in [HqiMode::Standard, HqiMode::High, HqiMode::Perfect] {
            let cfg = SourceConfig {
                hqi,
                ..Default::default()
            };
            for step in [1.0_f64, 1.07_f64] {
                let mut state = [0.0; 6];
                state[0] = region.start as f64;
                let mut win = [[0.0; 2]; 512];
                for block in 0..8 {
                    let mut out = [[0.0; 2]; 64];
                    let (missing, rendered, ended) = render_sampler_hqi(
                        &cfg,
                        &mut state,
                        &region,
                        &store.client(),
                        None,
                        &mut decoded,
                        &mut win,
                        1.0,
                        step,
                        0.0,
                        &mut out,
                    );
                    assert_eq!(missing, 0);
                    assert_eq!(
                        rendered, 64,
                        "block {block} ended early (hqi={hqi:?}, step={step})"
                    );
                    assert!(
                        !ended,
                        "looping legato note must not end after wrap (block {block})"
                    );
                    // After block 2, playhead is in 200..1000 (< region.start); samples must be non-zero.
                    if block >= 2 {
                        let min_amp = out.iter().map(|f| f[0]).fold(f32::INFINITY, f32::min);
                        assert!(
                            min_amp > 0.05,
                            "wrapped pre-region.start frames were zeroed (hqi={hqi:?}, step={step}, block={block}, min={min_amp})"
                        );
                    }
                }
            }
        }

        // Reverse playback starting inside the loop (lp.start=200 < region.end=300 < lp.end=1100):
        // after 100 frames backwards, wrap_loop wraps to ~1100 (> region.end).
        let rev_region = Region {
            sample: region.sample,
            start: 0,
            end: 300,
            loops: Region::pack_loops(vec![kontra_voice::Loop {
                start: 200,
                end: 1100,
                ..Default::default()
            }]),
            reverse: true,
            mix: None,
            table: None,
        };
        for hqi in [HqiMode::Standard, HqiMode::High, HqiMode::Perfect] {
            let cfg = SourceConfig {
                hqi,
                ..Default::default()
            };
            let mut state = [0.0; 6];
            state[0] = (rev_region.end - 1) as f64;
            let mut win = [[0.0; 2]; 512];
            for block in 0..8 {
                let mut out = [[0.0; 2]; 64];
                let (missing, rendered, ended) = render_sampler_hqi(
                    &cfg,
                    &mut state,
                    &rev_region,
                    &store.client(),
                    None,
                    &mut decoded,
                    &mut win,
                    1.0,
                    1.07,
                    0.0,
                    &mut out,
                );
                assert_eq!(missing, 0);
                assert_eq!(
                    rendered, 64,
                    "reverse block {block} ended early (hqi={hqi:?})"
                );
                assert!(!ended, "reverse looping note must not end after wrap");
                if block >= 2 {
                    let min_amp = out.iter().map(|f| f[0]).fold(f32::INFINITY, f32::min);
                    assert!(
                        min_amp > 0.05,
                        "wrapped post-region.end frames were zeroed in reverse (hqi={hqi:?}, block={block}, min={min_amp})"
                    );
                }
            }
        }
    }
}
