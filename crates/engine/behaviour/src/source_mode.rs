//! Specialized sampler source-mode processors (vintage DAC/filter modes,
//! beat-slice shaping, tone synthesis, and time/formant OLA engines).
//! All processing is zero-allocation and real-time safe.

use kontra_stream::{Decoded, Mix, StreamClient};
use kontra_voice::{HookCtx, HookState, Region, SourceHookFn, Voice};

const TWO_PI: f64 = std::f64::consts::TAU;
const PI: f64 = std::f64::consts::PI;
const EP: &[u8] = b"$ENGINE_";

/// Kontakt exponential millisecond law: `e^(x / k + c) - 2` (inverse of `source_pars.rs`).
#[inline]
fn kontakt_exp_ms(x: f64, c: f64, k: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    ((x / k + c).exp() - 2.0).max(0.0)
}

/// 2nd-order TPT SVF bandpass/peaking step for formant envelope shaping (zero-alloc).
#[inline]
fn svf_peak_step(x: f32, g: f32, k: f32, a: f32, ic1: &mut f32, ic2: &mut f32) -> f32 {
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    let v3 = x - *ic2;
    let v1 = a1 * *ic1 + a2 * v3;
    let v2 = *ic2 + a2 * *ic1 + a3 * v3;
    *ic1 = 2.0 * v1 - *ic1;
    *ic2 = 2.0 * v2 - *ic2;
    x + a * (k * v1)
}

const fn fnv_step(mut h: u32, mut bytes: &[u8]) -> u32 {
    while let Some((&b, rest)) = bytes.split_first() {
        h ^= b.to_ascii_uppercase() as u32;
        h = h.wrapping_mul(0x0100_0193);
        bytes = rest;
    }
    h
}

const fn held_hash(a: &[u8], b: &[u8]) -> u32 {
    fnv_step(fnv_step(0x811c_9dc5u32, a), b)
}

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

    const fn cutoff_hz(self) -> Option<f32> {
        match self {
            Self::None => None,
            Self::Low => Some(3_500.0),
            Self::LowMid => Some(5_500.0),
            Self::HighMid => Some(8_500.0),
            Self::High => Some(11_500.0),
        }
    }
}

/// Group/voice source-mode DSP parameters (normalized `0.0..=1.0` where continuous).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SourceConfig {
    pub mode: SourceMode,
    pub hqi: HqiMode,
    pub legato: bool,
    pub keep_formants: bool,
    pub smooth: f32,
    pub formant: f32,
    pub grain_length: f32,
    pub envelope_order: f32,
    pub formant_shift: f32,
    pub slice_attack: f32,
    pub slice_release: f32,
    pub s1200_filter: VintageFilter,
    pub slice_frames: u64,
    pub out_rate: f32,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            mode: SourceMode::Plain,
            hqi: HqiMode::Standard,
            legato: false,
            keep_formants: false,
            smooth: 0.5,
            formant: 0.5,
            grain_length: 0.5,
            envelope_order: 0.0,
            formant_shift: 0.5,
            slice_attack: 0.0,
            slice_release: 0.5,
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
}

fn unpack_config(f: &[f32; 20], u: &[u64; 3]) -> (SourceConfig, bool) {
    let flags = u[2];
    let cfg = SourceConfig {
        mode: SourceMode::from_id((flags & 0xff) as i32),
        hqi: HqiMode::from_id(((flags >> 8) & 0xff) as i32),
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

/// Attaches or updates `cfg` on a `Voice` (clears the hook if `cfg.mode` uses standard playback).
pub fn apply_to_voice(voice: &mut Voice, cfg: SourceConfig) {
    if !cfg.mode.uses_custom_dsp() {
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
    voice.source_hook().map_or(0.0, |(d, _, _)| d[3])
}

/// Seeds custom-mode OLA grain phase (for legato handoff).
pub fn set_voice_phase(voice: &mut Voice, phase: f64) {
    if let Some((d, _, _)) = voice.source_hook_mut() {
        d[3] = phase.rem_euclid(1.0);
    }
}

/// Applies group held source-mode parameters to `voice` (with optional legato phase from `prev`).
pub fn attach_group_mode(
    voice: &mut Voice,
    rate: u32,
    slice_frames: u64,
    held: &[(i8, u32, i32)],
    prev_phase: Option<f64>,
) {
    let cfg = SourceConfig::from_held(rate as f32, slice_frames, held);
    apply_to_voice(voice, cfg);
    if cfg.legato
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
        rate_ratio,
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
        SourceMode::S1200 | SourceMode::Mp60 => render_vintage(
            &cfg, d, f, u, region, client, mix, decoded, win, step_start, step_inc, out,
        ),
        SourceMode::BeatMachine => render_beat(
            &cfg, d, u, region, client, mix, decoded, win, step_start, step_inc, out,
        ),
        SourceMode::ToneMachine | SourceMode::Tm1 | SourceMode::Tm2 | SourceMode::TmPro => {
            render_ola(
                &cfg, d, f, u, region, client, mix, decoded, win, speed, rate_ratio, step_start,
                step_inc, out,
            )
        }
        _ => (0, 0, false),
    }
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

#[inline]
fn quantize_12bit(x: f32, levels: f32) -> f32 {
    (x.clamp(-1.0, 1.0) * levels).round() / levels
}

#[inline]
fn one_pole_alpha(fc: f32, rate: f32) -> f32 {
    let w = (TWO_PI * f64::from(fc) / f64::from(rate.max(1.0))).clamp(0.0, 3.0);
    (1.0 - (-w).exp()) as f32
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

#[allow(clippy::too_many_arguments)]
fn render_vintage(
    cfg: &SourceConfig,
    d: &mut [f64; 6],
    f: &mut [f32; 20],
    u: &mut [u64; 3],
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    win: &mut [[f32; 2]],
    step_start: f64,
    step_inc: f64,
    out: &mut [[f32; 2]],
) -> (u32, usize, bool) {
    let dir = if region.reverse { -1.0 } else { 1.0 };
    let max_travel =
        (step_start.abs() + step_inc.abs() * out.len() as f64) * out.len() as f64 + 8.0;
    let span = (max_travel.ceil() as usize + 8).min(win.len());
    let Some(win_slice) = win.get_mut(..span).filter(|s| !s.is_empty()) else {
        return (0, 0, false);
    };
    let end_pos = d[0] + dir * step_start * out.len() as f64;
    let lo = d[0].min(end_pos).floor() as i64 - 2;
    let missing = fill_window(region, client, mix, decoded, lo, win_slice);
    let origin = lo as f64;

    let out_rate = f64::from(cfg.out_rate.max(8_000.0));
    let (dac_hz, levels, fc) = if cfg.mode == SourceMode::S1200 {
        (26_040.0, 2048.0_f32, cfg.s1200_filter.cutoff_hz())
    } else {
        (40_000.0, 2047.0_f32, Some(16_500.0))
    };
    let zoh_inc = (dac_hz / out_rate).clamp(0.05, 1.0);
    let alpha = fc.map(|c| one_pole_alpha(c, cfg.out_rate));
    let soft_mp60 = cfg.mode == SourceMode::Mp60;

    let mut finished = false;
    let mut written = 0usize;
    let (r_lo, r_hi) = (region.start as f64, region.end as f64);
    for (i, frame) in out.iter_mut().enumerate() {
        wrap_loop(&mut d[0], region);
        if d[0] < r_lo || d[0] >= r_hi {
            *frame = [0.0; 2];
            finished = true;
            break;
        }
        d[4] += zoh_inc;
        if d[4] >= 1.0 {
            d[4] -= d[4].floor();
            let raw = read_linear(win_slice, d[0] - origin);
            if soft_mp60 {
                f[8] = quantize_12bit((raw[0] * 1.15).tanh(), levels);
                f[9] = quantize_12bit((raw[1] * 1.15).tanh(), levels);
            } else {
                f[8] = quantize_12bit(raw[0], levels);
                f[9] = quantize_12bit(raw[1], levels);
            }
        }
        let mut s = [f[8], f[9]];
        if let Some(a) = alpha {
            f[10] += a * (s[0] - f[10]);
            f[11] += a * (s[1] - f[11]);
            if cfg.mode == SourceMode::S1200 {
                f[12] += a * (f[10] - f[12]);
                f[13] += a * (f[11] - f[13]);
                s = [f[12], f[13]];
            } else {
                s = [f[10], f[11]];
            }
        }
        *frame = s;
        written += 1;
        d[0] += dir * (step_start + step_inc * i as f64);
        u[0] += 1;
    }
    (missing, written, finished)
}

#[allow(clippy::too_many_arguments)]
fn render_beat(
    cfg: &SourceConfig,
    d: &mut [f64; 6],
    u: &mut [u64; 3],
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    win: &mut [[f32; 2]],
    step_start: f64,
    step_inc: f64,
    out: &mut [[f32; 2]],
) -> (u32, usize, bool) {
    let dir = if region.reverse { -1.0 } else { 1.0 };
    let max_travel =
        (step_start.abs() + step_inc.abs() * out.len() as f64) * out.len() as f64 + 16.0;
    let span = (max_travel.ceil() as usize + 16).min(win.len());
    let Some(win_slice) = win.get_mut(..span).filter(|s| !s.is_empty()) else {
        return (0, 0, false);
    };
    let end_pos = d[0] + dir * step_start * out.len() as f64;
    let lo = d[0].min(end_pos).floor() as i64 - 4;
    let missing = fill_window(region, client, mix, decoded, lo, win_slice);
    let origin = lo as f64;

    let rate = f64::from(cfg.out_rate.max(8_000.0));
    let smooth_min = (f64::from(cfg.smooth.clamp(0.0, 1.0)) * 0.004 * rate).round() as u64;
    // Exact Kontakt Beat Machine exponential ms curves (matching `format/kontakt/src/source_pars.rs`):
    // Attack:  0.0..30.0 ms (`c = 0.717_839_8, k = 0.363_914_76`)
    // Release: 0.5..70.0 ms (`c = 0.916_290_8, k = 0.297_585_8`)
    let atk_ms = if cfg.slice_attack <= 0.0 {
        0.0
    } else {
        kontakt_exp_ms(f64::from(cfg.slice_attack), 0.717_839_8, 0.363_914_76)
    };
    let attack_frames = ((atk_ms * 0.001 * rate).round() as u64).max(smooth_min);
    let slice_len = if cfg.slice_frames > 0 {
        cfg.slice_frames
    } else {
        region.end.saturating_sub(region.start)
    };
    let rel_ms = kontakt_exp_ms(f64::from(cfg.slice_release), 0.916_290_8, 0.297_585_8);
    let fade_frames = ((rel_ms * 0.001 * rate).round() as u64)
        .max(smooth_min.max(8))
        .min(slice_len);
    let gate_end = slice_len;

    let (r_lo, r_hi) = (region.start as f64, region.end as f64);
    let mut finished = false;
    let mut written = 0usize;
    for (i, frame) in out.iter_mut().enumerate() {
        if d[0] < r_lo || d[0] >= r_hi || u[0] >= gate_end {
            *frame = [0.0; 2];
            finished = true;
            break;
        }
        let s = kontra_voice::resample_frame(win_slice, d[0] - origin, None);
        let atk_gain = if attack_frames > 0 && u[0] < attack_frames {
            u[0] as f32 / attack_frames as f32
        } else {
            1.0
        };
        let rem = gate_end.saturating_sub(u[0]);
        let rel_gain = if rem < fade_frames && fade_frames > 0 {
            rem as f32 / fade_frames as f32
        } else {
            1.0
        };
        let g = atk_gain * rel_gain;
        *frame = [s[0] * g, s[1] * g];
        written += 1;
        d[0] += dir * (step_start + step_inc * i as f64);
        u[0] += 1;
    }
    (missing, written, finished)
}

fn snap_zero_crossing(win: &[[f32; 2]], origin: f64, centre: f64, radius: usize) -> f64 {
    let base = (centre - origin).round() as isize;
    let lo = (base - radius as isize).max(1) as usize;
    let hi = ((base + radius as isize) as usize).min(win.len().saturating_sub(2));
    let mut best = None;
    let mut best_dist = usize::MAX;
    let mid = base.max(0) as usize;
    for k in lo..=hi {
        if let (Some(prev), Some(cur)) = (win.get(k - 1), win.get(k)) {
            let m0 = prev[0] + prev[1];
            let m1 = cur[0] + cur[1];
            if m0 <= 0.0 && m1 > 0.0 {
                let d = k.abs_diff(mid);
                if d < best_dist {
                    best_dist = d;
                    best = Some(origin + k as f64);
                }
            }
        }
    }
    best.unwrap_or(centre)
}

#[allow(clippy::too_many_arguments)]
fn render_ola(
    cfg: &SourceConfig,
    d: &mut [f64; 6],
    f: &mut [f32; 20],
    u: &mut [u64; 3],
    region: &Region,
    client: &StreamClient,
    mix: Option<&Mix>,
    decoded: &mut Decoded,
    win: &mut [[f32; 2]],
    speed: f64,
    rate_ratio: f64,
    step_start: f64,
    step_inc: f64,
    out: &mut [[f32; 2]],
) -> (u32, usize, bool) {
    let cap = win.len();
    if cap < 256 {
        return (0, 0, false);
    }
    let rate = f64::from(cfg.out_rate.max(8_000.0));
    let rate_ratio = if rate_ratio.is_finite() && rate_ratio > 0.0 {
        rate_ratio.clamp(0.05, 16.0)
    } else {
        1.0
    };
    let voice_speed = if speed.is_finite() {
        speed.clamp(0.0, 8.0)
    } else {
        1.0
    };
    let smooth = f64::from(cfg.smooth.clamp(0.0, 1.0));
    let grain_ms = match cfg.mode {
        SourceMode::ToneMachine => 12.0 + 18.0 * smooth,
        SourceMode::Tm1 => {
            kontakt_exp_ms(f64::from(cfg.grain_length), 0.832_909_1, 0.263_708_65).clamp(4.0, 100.0)
        }
        SourceMode::Tm2 => 16.0 + 64.0 * f64::from(cfg.grain_length.clamp(0.0, 1.0)),
        SourceMode::TmPro => 18.0 + 50.0 * f64::from(cfg.grain_length.clamp(0.0, 1.0)),
        _ => 24.0,
    };
    let f_val = if cfg.mode == SourceMode::TmPro {
        cfg.formant_shift
    } else {
        0.5 + (cfg.formant - 0.5) + (cfg.formant_shift - 0.5)
    };
    let formant_st = (f64::from(f_val.clamp(0.0, 1.0)) - 0.5) * 48.0;
    let formant_ratio = (formant_st / 12.0).exp2();

    let dir = if region.reverse { -1.0 } else { 1.0 };
    let step_mid = (step_start + step_inc * (out.len() as f64 * 0.5)).clamp(0.05, 8.0);
    let pitch_ratio = (step_mid / rate_ratio).clamp(0.05, 8.0);
    let (grain_step, phase_rate_mul) = match cfg.mode {
        SourceMode::ToneMachine => ((rate_ratio * formant_ratio).clamp(0.05, 8.0), pitch_ratio),
        SourceMode::TmPro if cfg.keep_formants => {
            ((rate_ratio * formant_ratio).clamp(0.05, 8.0), pitch_ratio)
        }
        SourceMode::Tm1 | SourceMode::Tm2 | SourceMode::TmPro => {
            ((step_mid * formant_ratio).clamp(0.05, 8.0), 1.0)
        }
        _ => (step_mid, 1.0),
    };
    let max_grain = ((cap.saturating_sub(out.len() + 64)) as f64 / grain_step.max(1.0))
        .clamp(48.0, (cap / 2).max(64) as f64);
    let grain_len = ((grain_ms * 0.001 * rate).round()).clamp(48.0, max_grain);
    let phase_rate = phase_rate_mul / grain_len;
    // Timeline advance: real Voice::speed * (sample_rate / host_rate).
    // `$ENGINE_PAR_SMOOTH` controls grain crossfade smoothing, NEVER speed!
    let anchor_step = match cfg.mode {
        SourceMode::ToneMachine => rate_ratio * voice_speed,
        _ => voice_speed * rate_ratio,
    };
    // Crossfade taper controlled by `$ENGINE_PAR_SMOOTH` (unity-sum C1 raised-cosine).
    let xfade_taper = if cfg.mode == SourceMode::ToneMachine {
        1.0
    } else {
        0.25 + 0.75 * smooth
    };

    let anchor_end = d[0] + dir * anchor_step * out.len() as f64;
    let grain_travel = (grain_len * grain_step.max(1.0))
        .max(out.len() as f64 * grain_step)
        .ceil() as usize;
    let min_pos = d[0].min(anchor_end).min(d[1]).min(d[2]);
    let max_pos = d[0].max(anchor_end).max(d[1]).max(d[2]);
    let lo_pad = if dir < 0.0 { grain_travel + 32 } else { 32 };
    let hi_pad = if dir > 0.0 { grain_travel + 32 } else { 32 };
    let lo = min_pos.floor() as i64 - lo_pad as i64;
    let need = ((max_pos.ceil() as i64 - lo) as usize + hi_pad + 32).min(cap);
    let Some(win_slice) = win.get_mut(..need) else {
        return (0, 0, false);
    };
    let missing = fill_window(region, client, mix, decoded, lo, win_slice);
    let origin = lo as f64;

    let hq_step = (matches!(cfg.mode, SourceMode::Tm2 | SourceMode::TmPro)
        && cfg.hqi != HqiMode::Standard
        && grain_step > 1.01)
        .then_some(grain_step);
    let zcr_scale = 0.75 + 0.5 * smooth;
    let zcr_radius = match cfg.mode {
        SourceMode::ToneMachine => (grain_len * 0.30) as usize,
        SourceMode::Tm1 => (grain_len * 0.15 * zcr_scale) as usize,
        SourceMode::Tm2 => (grain_len * 0.25 * zcr_scale) as usize,
        SourceMode::TmPro if cfg.hqi == HqiMode::Perfect => (grain_len * 0.45 * zcr_scale) as usize,
        SourceMode::TmPro => (grain_len * 0.30 * zcr_scale) as usize,
        _ => 0,
    };

    let (r_lo, r_hi) = (region.start as f64, region.end as f64);
    let reg_len = (r_hi - r_lo).max(1.0);
    // TmPro 3-band TPT SVF formant envelope shaper driven by `$ENGINE_PAR_ENVELOPE_ORDER`
    // and `$ENGINE_PAR_FORMANT_SHIFT` (replaces naive 1-pole RC lowpass).
    let env_order = cfg.envelope_order.clamp(0.0, 1.0);
    let use_formant_bank = cfg.mode == SourceMode::TmPro && env_order > 0.01;
    let nyq_lim = 0.42 * rate as f32;
    let f_shift = formant_ratio as f32;
    let q_formant = 0.8 + 2.4 * env_order;
    let k_formant = 1.0 / q_formant;
    let g1 = (PI as f32 * (550.0 * f_shift).clamp(160.0, nyq_lim) / rate as f32).tan();
    let g2 = (PI as f32 * (1_450.0 * f_shift).clamp(400.0, nyq_lim) / rate as f32).tan();
    let g3 = (PI as f32 * (2_800.0 * f_shift).clamp(800.0, nyq_lim) / rate as f32).tan();
    let pitch_log = (pitch_ratio as f32).max(0.125).log2();
    let shift_log = f_shift.max(0.125).log2();
    // Compensate pitch-induced spectral tilt when keeping formants and accentuate shifted formant bands.
    let preserve_tilt = if cfg.keep_formants {
        -pitch_log * 0.35
    } else {
        0.0
    };
    let a1 = (env_order * (0.28 + preserve_tilt * 0.5 - shift_log * 0.25)).clamp(-0.65, 1.25);
    let a2 = (env_order * (0.36 + shift_log * 0.20)).clamp(-0.65, 1.25);
    let a3 = (env_order * (0.24 - preserve_tilt * 0.4 + shift_log * 0.45)).clamp(-0.65, 1.25);

    let mut finished = false;
    let mut written = 0usize;

    for (i, frame) in out.iter_mut().enumerate() {
        wrap_loop(&mut d[0], region);
        if d[0] < r_lo || d[0] >= r_hi {
            *frame = [0.0; 2];
            finished = true;
            break;
        }
        let step_i = (step_start + step_inc * i as f64).clamp(0.05, 8.0);
        let p_inc = match cfg.mode {
            SourceMode::ToneMachine => (step_i / rate_ratio) / grain_len,
            SourceMode::TmPro if cfg.keep_formants => (step_i / rate_ratio) / grain_len,
            _ => phase_rate,
        };
        let prev_p = d[3];
        let next_p = prev_p + p_inc;
        if next_p >= 1.0 {
            let tgt = if zcr_radius > 0 {
                snap_zero_crossing(win_slice, origin, d[0], zcr_radius)
            } else {
                d[0]
            };
            d[1] = tgt.clamp(r_lo, r_hi - 1.0);
            d[3] = next_p - next_p.floor();
        } else {
            if prev_p < 0.5 && next_p >= 0.5 {
                let tgt = if zcr_radius > 0 {
                    snap_zero_crossing(win_slice, origin, d[0], zcr_radius)
                } else {
                    d[0]
                };
                d[2] = tgt.clamp(r_lo, r_hi - 1.0);
            }
            d[3] = next_p;
        }

        let ph_a = d[3];
        let tri = if ph_a < 0.5 {
            ph_a * 2.0
        } else {
            (1.0 - ph_a) * 2.0
        };
        let s_taper = ((tri - 0.5) / xfade_taper + 0.5).clamp(0.0, 1.0);
        let w_a = (0.5 - 0.5 * (PI * s_taper).cos()) as f32;
        let w_b = 1.0 - w_a;

        let s_a = kontra_voice::resample_frame(win_slice, d[1] - origin, hq_step);
        let s_b = kontra_voice::resample_frame(win_slice, d[2] - origin, hq_step);
        let mut mixed = [s_a[0] * w_a + s_b[0] * w_b, s_a[1] * w_a + s_b[1] * w_b];
        if use_formant_bank {
            let (mut l, mut r) = (mixed[0], mixed[1]);
            let (mut l1, mut l2) = (f[8], f[9]);
            l = svf_peak_step(l, g1, k_formant, a1, &mut l1, &mut l2);
            (f[8], f[9]) = (l1, l2);
            let (mut r1, mut r2) = (f[10], f[11]);
            r = svf_peak_step(r, g1, k_formant, a1, &mut r1, &mut r2);
            (f[10], f[11]) = (r1, r2);

            let (mut l3, mut l4) = (f[12], f[13]);
            l = svf_peak_step(l, g2, k_formant, a2, &mut l3, &mut l4);
            (f[12], f[13]) = (l3, l4);
            let (mut r3, mut r4) = (f[14], f[15]);
            r = svf_peak_step(r, g2, k_formant, a2, &mut r3, &mut r4);
            (f[14], f[15]) = (r3, r4);

            let (mut l5, mut l6) = (f[16], f[17]);
            l = svf_peak_step(l, g3, k_formant, a3, &mut l5, &mut l6);
            (f[16], f[17]) = (l5, l6);
            let (mut r5, mut r6) = (f[18], f[19]);
            r = svf_peak_step(r, g3, k_formant, a3, &mut r5, &mut r6);
            (f[18], f[19]) = (r5, r6);

            mixed = [l, r];
        }
        *frame = mixed;
        written += 1;

        for pos in &mut d[1..=2] {
            *pos += dir * grain_step;
            if *pos >= r_hi {
                *pos = r_lo + (*pos - r_lo) % reg_len;
            } else if *pos < r_lo {
                *pos = r_hi - (r_lo - *pos) % reg_len;
            }
        }
        d[0] += dir * anchor_step;
        u[0] += 1;
    }
    (missing, written, finished)
}
