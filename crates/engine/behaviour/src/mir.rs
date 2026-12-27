//! Acoustic heuristic classifiers for sample type, drum piece, and
//! melodic instrument family.

use std::f64::consts::PI;

pub const SAMPLE_INSTRUMENT: i32 = 0;
pub const SAMPLE_DRUM: i32 = 1;

pub const DRUM_KICK: i32 = 0;
pub const DRUM_SNARE: i32 = 1;
pub const DRUM_CLOSED_HH: i32 = 2;
pub const DRUM_OPEN_HH: i32 = 3;
pub const DRUM_TOM: i32 = 4;
pub const DRUM_CYMBAL: i32 = 5;
pub const DRUM_CLAP: i32 = 6;
pub const DRUM_SHAKER: i32 = 7;
pub const DRUM_PERC_DRUM: i32 = 8;
pub const DRUM_PERC_OTHER: i32 = 9;

pub const INST_BASS: i32 = 0;
pub const INST_BOWED_STRING: i32 = 1;
pub const INST_BRASS: i32 = 2;
pub const INST_FLUTE: i32 = 3;
pub const INST_GUITAR: i32 = 4;
pub const INST_KEYBOARD: i32 = 5;
pub const INST_MALLET: i32 = 6;
pub const INST_ORGAN: i32 = 7;
pub const INST_PLUCKED_STRING: i32 = 8;
pub const INST_REED: i32 = 9;
pub const INST_SYNTH: i32 = 10;
pub const INST_VOCAL: i32 = 11;

struct Features {
    duration_s: f64,
    crest: f64,
    attack_s: f64,
    decay_s: f64,
    sustain_ratio: f64,
    low_ratio: f64,
    high_ratio: f64,
    zcr_hz: f64,
    periodicity: f64,
    f0_hz: f64,
    onset_spikes: u32,
}

fn extract(frames: &[[f32; 2]], rate: u32) -> Option<Features> {
    if frames.is_empty() || rate == 0 {
        return None;
    }
    let sr = f64::from(rate);
    let n = frames.len();
    let mut peak = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut prev = 0.0f64;
    let mut zcr = 0u64;

    // 1-pole crossover probes: low (<220 Hz) and high (>4200 Hz).
    let lp_a = 1.0 - (-2.0 * PI * 220.0 / sr).exp();
    let hp_a = (-2.0 * PI * 4200.0 / sr).exp();
    let mut lp = 0.0f64;
    let mut hp = 0.0f64;
    let mut hp_prev = 0.0f64;
    let mut low_sq = 0.0f64;
    let mut high_sq = 0.0f64;

    for (i, &[l, r]) in frames.iter().enumerate() {
        let m = 0.5 * (f64::from(l) + f64::from(r));
        let abs = m.abs();
        if abs > peak {
            peak = abs;
        }
        sum_sq += m * m;
        if i > 0 && ((m >= 0.0 && prev < 0.0) || (m < 0.0 && prev >= 0.0)) {
            zcr += 1;
        }
        lp += lp_a * (m - lp);
        hp = hp_a * (hp + m - hp_prev);
        hp_prev = m;
        low_sq += lp * lp;
        high_sq += hp * hp;
        prev = m;
    }
    if peak < 1e-6 || sum_sq <= 1e-18 {
        return None;
    }

    let rms = (sum_sq / n as f64).sqrt();
    let crest = peak / rms.max(1e-9);
    let duration_s = n as f64 / sr;
    let low_ratio = (low_sq / sum_sq).clamp(0.0, 1.0);
    let high_ratio = (high_sq / sum_sq).clamp(0.0, 1.0);
    let zcr_hz = (zcr as f64 / 2.0) / duration_s.max(1e-4);

    // 5 ms envelope blocks for attack, decay, sustain, and multi-spike onset count.
    let win = ((sr * 0.005) as usize).max(1);
    let mut peak_pos = 0usize;
    let mut onset_pos = 0usize;
    let mut found_onset = false;
    let mut peak_block = 0usize;
    let mut peak_env = 0.0f64;
    let mut prev_env = 0.0f64;
    let mut rising = false;
    let mut last_spike = None::<usize>;
    let mut onset_spikes = 0u32;
    let spike_window_blocks = ((0.090 / 0.005) as usize).max(1);
    let block_count = n.div_ceil(win);

    for b in 0..block_count {
        let start = b * win;
        let end = (start + win).min(n);
        let mut blk_sq = 0.0f64;
        for (idx, &[l, r]) in frames.get(start..end).into_iter().flatten().enumerate() {
            let m = 0.5 * (f64::from(l) + f64::from(r));
            let abs = m.abs();
            blk_sq += m * m;
            if !found_onset && abs >= peak * 0.10 {
                found_onset = true;
                onset_pos = start + idx;
            }
            if abs >= peak * 0.90 && peak_pos == 0 {
                peak_pos = start + idx;
            }
        }
        let env = (blk_sq / (end - start).max(1) as f64).sqrt();
        if env > peak_env {
            peak_env = env;
            peak_block = b;
        }
        if b <= spike_window_blocks {
            if env > prev_env {
                rising = true;
            } else if rising && prev_env >= peak * 0.25 {
                let far_enough = last_spike.is_none_or(|p| b.saturating_sub(p) >= 2);
                if far_enough {
                    onset_spikes += 1;
                    last_spike = Some(b);
                }
                rising = false;
            }
            prev_env = env;
        }
    }

    let attack_s = peak_pos.saturating_sub(onset_pos) as f64 / sr;
    let decay_thresh = peak_env * 0.10;
    let mut decay_block = block_count.saturating_sub(1);
    for b in peak_block..block_count {
        let start = b * win;
        let end = (start + win).min(n);
        let mut blk_sq = 0.0f64;
        for &[l, r] in frames.get(start..end).into_iter().flatten() {
            let m = 0.5 * (f64::from(l) + f64::from(r));
            blk_sq += m * m;
        }
        let env = (blk_sq / (end - start).max(1) as f64).sqrt();
        if env <= decay_thresh {
            decay_block = b;
            break;
        }
    }
    let decay_s = (decay_block.saturating_sub(peak_block) * win) as f64 / sr;

    let half = n / 2;
    let tail_sq: f64 = frames
        .get(half..)
        .into_iter()
        .flatten()
        .map(|&[l, r]| {
            let m = 0.5 * (f64::from(l) + f64::from(r));
            m * m
        })
        .sum();
    let tail_rms = (tail_sq / n.saturating_sub(half).max(1) as f64).sqrt();
    let sustain_ratio = (tail_rms / peak_env.max(1e-9)).clamp(0.0, 2.0);

    // Normalized lag autocorrelation across ~40..1600 Hz over a steady analysis window.
    let seg_start = peak_pos.min(n.saturating_sub(1));
    let seg_len = n.saturating_sub(seg_start).min((sr * 0.12) as usize);
    let min_lag = ((sr / 1600.0) as usize).max(4);
    let max_lag = ((sr / 40.0) as usize).min(seg_len / 2);
    let (mut periodicity, mut f0_hz) = (0.0f64, zcr_hz.clamp(40.0, 2000.0));
    if max_lag > min_lag && seg_len >= max_lag * 2 {
        let slice = frames.get(seg_start..seg_start + seg_len).unwrap_or(&[]);
        let eval_len = seg_len - max_lag;
        let mut energy = 0.0f64;
        for &[l, r] in slice.iter().take(eval_len) {
            let m = 0.5 * (f64::from(l) + f64::from(r));
            energy += m * m;
        }
        if energy > 1e-12 {
            let mut corrs = [0.0f64; 1280];
            let cap_lag = max_lag.min(corrs.len() - 1);
            let mut max_corr = 0.0f64;
            for lag in min_lag..=cap_lag {
                let mut acc = 0.0f64;
                let mut lag_e = 0.0f64;
                for i in 0..eval_len {
                    let Some(&[l0, r0]) = slice.get(i) else {
                        break;
                    };
                    let Some(&[l1, r1]) = slice.get(i + lag) else {
                        break;
                    };
                    let a = 0.5 * (f64::from(l0) + f64::from(r0));
                    let b = 0.5 * (f64::from(l1) + f64::from(r1));
                    acc += a * b;
                    lag_e += b * b;
                }
                let denom = (energy * lag_e).sqrt().max(1e-12);
                let corr = acc / denom;
                if let Some(slot) = corrs.get_mut(lag) {
                    *slot = corr;
                }
                if corr > max_corr {
                    max_corr = corr;
                }
            }
            periodicity = max_corr;
            let thresh = (max_corr * 0.96).max(0.5);
            let mut best_lag = min_lag;
            for lag in (min_lag + 1)..cap_lag {
                let c = corrs.get(lag).copied().unwrap_or(0.0);
                let prev_c = corrs.get(lag - 1).copied().unwrap_or(0.0);
                let next_c = corrs.get(lag + 1).copied().unwrap_or(0.0);
                if c >= thresh && c >= prev_c && c >= next_c {
                    best_lag = lag;
                    break;
                }
            }
            if best_lag == min_lag && max_corr > 0.0 {
                best_lag = (min_lag..=cap_lag)
                    .max_by(|&a, &b| {
                        corrs
                            .get(a)
                            .copied()
                            .unwrap_or(0.0)
                            .total_cmp(&corrs.get(b).copied().unwrap_or(0.0))
                    })
                    .unwrap_or(min_lag);
            }
            f0_hz = sr / best_lag as f64;
        }
    }

    Some(Features {
        duration_s,
        crest,
        attack_s,
        decay_s,
        sustain_ratio,
        low_ratio,
        high_ratio,
        zcr_hz,
        periodicity,
        f0_hz,
        onset_spikes,
    })
}

/// Classifies a sample as drum (`1`) or tonal instrument (`0`), or `None` if silent.
#[must_use]
pub fn sample_type(frames: &[[f32; 2]], rate: u32) -> Option<i32> {
    let f = extract(frames, rate)?;
    let impulsive = f.crest > 4.5 && f.sustain_ratio < 0.35;
    let unpitched_perc = f.periodicity < 0.62 && f.attack_s < 0.025;
    let short_hit = f.duration_s < 0.65 && f.decay_s < 0.28 && f.crest > 2.8;
    if impulsive || unpitched_perc || short_hit {
        Some(SAMPLE_DRUM)
    } else {
        Some(SAMPLE_INSTRUMENT)
    }
}

/// Classifies a drum sample into one of the standard drum categories (`0..=9`).
#[must_use]
pub fn drum_type(frames: &[[f32; 2]], rate: u32) -> Option<i32> {
    let f = extract(frames, rate)?;
    if f.high_ratio > 0.42 || f.zcr_hz > 3400.0 {
        if f.duration_s > 0.75 || f.decay_s > 0.55 {
            return Some(DRUM_CYMBAL);
        }
        if f.attack_s > 0.015 || (f.crest < 3.6 && f.sustain_ratio > 0.25) {
            return Some(DRUM_SHAKER);
        }
        return Some(if f.decay_s < 0.14 && f.duration_s < 0.35 {
            DRUM_CLOSED_HH
        } else {
            DRUM_OPEN_HH
        });
    }
    if f.low_ratio > 0.48 && f.zcr_hz < 320.0 {
        return Some(
            if f.f0_hz > 125.0 && f.decay_s > 0.12 && f.periodicity > 0.85 {
                DRUM_TOM
            } else {
                DRUM_KICK
            },
        );
    }
    if f.onset_spikes >= 2 && f.zcr_hz > 750.0 {
        return Some(DRUM_CLAP);
    }
    if f.periodicity > 0.72 && f.f0_hz < 380.0 {
        return Some(if f.low_ratio > 0.25 {
            DRUM_TOM
        } else {
            DRUM_PERC_DRUM
        });
    }
    if f.zcr_hz > 450.0 {
        return Some(DRUM_SNARE);
    }
    Some(DRUM_PERC_OTHER)
}

/// Classifies a tonal instrument sample into one of the instrument families (`0..=11`).
#[must_use]
pub fn instrument_type(frames: &[[f32; 2]], rate: u32) -> Option<i32> {
    let f = extract(frames, rate)?;
    if f.f0_hz < 165.0 && f.low_ratio > 0.30 {
        return Some(INST_BASS);
    }
    let decaying = f.sustain_ratio < 0.38 || f.decay_s < f.duration_s * 0.75;
    if decaying && f.attack_s < 0.025 {
        if f.high_ratio < 0.05 && f.periodicity > 0.75 {
            return Some(INST_MALLET);
        }
        if f.f0_hz < 420.0 && f.low_ratio > 0.12 {
            return Some(INST_GUITAR);
        }
        if f.periodicity > 0.78 {
            return Some(INST_KEYBOARD);
        }
        return Some(INST_PLUCKED_STRING);
    }
    if f.attack_s >= 0.030 {
        if f.high_ratio < 0.08 && f.zcr_hz < f.f0_hz * 1.4 {
            return Some(INST_FLUTE);
        }
        if f.high_ratio > 0.12 {
            return Some(INST_BRASS);
        }
        if f.periodicity > 0.85 && f.f0_hz >= 180.0 && f.f0_hz <= 650.0 {
            return Some(INST_VOCAL);
        }
        return Some(INST_BOWED_STRING);
    }
    if f.periodicity > 0.90 && f.sustain_ratio > 0.70 {
        return Some(if f.high_ratio > 0.15 {
            INST_SYNTH
        } else {
            INST_ORGAN
        });
    }
    if f.zcr_hz > f.f0_hz * 1.6 {
        return Some(INST_REED);
    }
    Some(INST_SYNTH)
}
