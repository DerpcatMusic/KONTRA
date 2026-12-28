//! The Hadamard network: its mid band falls at the seconds it is set to, and
//! the low band at its own decay.
#![cfg(test)]

use kontra_dsp_reverb::{Hadamard, Settings};
use kontra_law::HadamardNetwork;

const RATE: u32 = 48_000;

fn law(decay_low: f32) -> HadamardNetwork {
    HadamardNetwork {
        lines: 8,
        shape: 0.0,
        diffusers: true,
        diffuser_ms: 5.0,
        decay_low,
        decay_high: 1.0,
        low_hz: 250.0,
        high_hz: 12_000.0,
        low_cut: false,
        high_cut: false,
        freeze: false,
    }
}

fn settings(seconds: f32) -> Settings {
    Settings {
        seconds,
        size: 20.0 / 340.0,
        damping: 0.0,
        diffusion: 0.618,
        predelay_ms: 0.0,
        high_cut_hz: 20_000.0,
        low_shelf_db: 0.0,
        stereo: 1.0,
        modulation_ms: 0.5,
        modulation_hz: 1.06,
    }
}

/// Left-channel energy in dB of each 0.2 s window after an impulse.
fn windows(law: HadamardNetwork, seconds: f32, count: usize) -> Vec<f32> {
    let mut h = Hadamard::new(law, settings(seconds), RATE);
    let window = RATE as usize / 5;
    let mut io = vec![[0.0f32; 2]; window * count];
    io[0] = [1.0, 1.0];
    for block in io.chunks_mut(256) {
        h.process(block);
    }
    io.chunks(window)
        .map(|w| 10.0 * w.iter().map(|f| f[0] * f[0]).sum::<f32>().log10())
        .collect()
}

#[test]
fn the_tail_falls_sixty_db_in_its_seconds() {
    for lines in [8, 16] {
        let db = windows(HadamardNetwork { lines, ..law(1.0) }, 2.0, 10);
        // 1 s apart: 30 dB down.
        let drop = db[2] - db[7];
        assert!((drop - 30.0).abs() < 3.0, "{lines}: {db:?}");
    }
}

#[test]
fn a_short_low_decay_thins_the_tail() {
    let even = windows(law(1.0), 2.0, 8);
    let thin = windows(law(0.169), 2.0, 8);
    assert!(thin[6] < even[6] - 3.0, "{even:?} {thin:?}");
    assert!(thin[0].is_finite() && thin[0] > -40.0, "{thin:?}");
}

/// Independent f64 reference model for the Hadamard FDN core (FWHT, wet tap sum,
/// 1st-order low/high shelves, 1 Hz DC blocker, and feedback injection) verifying
/// that the SIMD 8-line and 16-line kernels stay within `< 1e-5` across varied
/// block sizes, silence, denormals, and modulation.
#[test]
fn hadamard_simd_matches_f64_oracle_and_block_size_invariance() {
    use kontra_dsp_core::simd::reverb::{
        HadamardSoaState, hadamard_fdn_block_8, hadamard_fdn_block_16,
    };

    fn fwht_f64(y: &mut [f64]) {
        let mut step = 1usize;
        while step < y.len() {
            for chunk in y.chunks_exact_mut(step * 2) {
                let (a, b) = chunk.split_at_mut(step);
                for (x, z) in a.iter_mut().zip(b.iter_mut()) {
                    let (u, v) = (*x, *z);
                    *x = u + v;
                    *z = u - v;
                }
            }
            step *= 2;
        }
    }

    fn verify_core<const N: usize>(
        run_simd: impl Fn(&mut [[f32; N]], &[[f32; 2]], &mut [[f32; 2]], &mut HadamardSoaState<'_, N>),
    ) {
        let low_b0: [f32; N] = std::array::from_fn(|i| 0.85 + 0.005 * i as f32);
        let low_b1: [f32; N] = std::array::from_fn(|i| -0.78 + 0.003 * i as f32);
        let low_a1: [f32; N] = std::array::from_fn(|i| -0.92 + 0.002 * i as f32);
        let high_b0: [f32; N] = std::array::from_fn(|i| 0.62 - 0.004 * i as f32);
        let high_b1: [f32; N] = std::array::from_fn(|i| -0.21 + 0.003 * i as f32);
        let high_a1: [f32; N] = std::array::from_fn(|i| -0.45 + 0.005 * i as f32);
        let keep = 1.0 - (-std::f32::consts::TAU / 48_000.0).exp();
        let out_weights = [[0.31f32, 0.14], [0.14, 0.31]];

        for len in [1usize, 3, 7, 16, 31, 64] {
            let mut taps_simd: Vec<[f32; N]> = (0..len)
                .map(|k| {
                    std::array::from_fn(|i| {
                        let t = (k * 17 + i * 31) as f32 * 0.07;
                        t.sin() * 0.15
                    })
                })
                .collect();
            let fed: Vec<[f32; 2]> = (0..len)
                .map(|k| [(k as f32 * 0.11).cos() * 0.2, (k as f32 * 0.19).sin() * 0.2])
                .collect();
            let mut wet_simd = vec![[0.0f32; 2]; len];
            let mut lx1 = [0.0f32; N];
            let mut ly1 = [0.0f32; N];
            let mut hx1 = [0.0f32; N];
            let mut hy1 = [0.0f32; N];
            let mut dc = [0.0f32; N];

            let mut taps_ref: Vec<[f64; N]> =
                taps_simd.iter().map(|row| row.map(f64::from)).collect();
            let mut wet_ref = vec![[0.0f64; 2]; len];
            let (mut rlx1, mut rly1, mut rhx1, mut rhy1, mut rdc) = (
                [0.0f64; N],
                [0.0f64; N],
                [0.0f64; N],
                [0.0f64; N],
                [0.0f64; N],
            );

            let mut st = HadamardSoaState {
                low_b0: &low_b0,
                low_b1: &low_b1,
                low_a1: &low_a1,
                low_x1: &mut lx1,
                low_y1: &mut ly1,
                high_b0: &high_b0,
                high_b1: &high_b1,
                high_a1: &high_a1,
                high_x1: &mut hx1,
                high_y1: &mut hy1,
                dc: &mut dc,
                keep,
                out_weights,
            };
            run_simd(&mut taps_simd, &fed, &mut wet_simd, &mut st);

            for ((taps_row, wet_slot), fed_row) in taps_ref.iter_mut().zip(&mut wet_ref).zip(&fed) {
                fwht_f64(taps_row);
                let mut w = [0.0f64; 2];
                for (i, &t) in taps_row.iter().enumerate() {
                    let wt = if i & 1 == 0 {
                        out_weights[0]
                    } else {
                        out_weights[1]
                    };
                    w[0] += t * f64::from(wt[0]);
                    w[1] += t * f64::from(wt[1]);
                }
                *wet_slot = w;
                for (i, slot) in taps_row.iter_mut().enumerate() {
                    let x = *slot;
                    let (lb0, lb1, la1) = (
                        f64::from(low_b0.get(i).copied().unwrap_or(0.0)),
                        f64::from(low_b1.get(i).copied().unwrap_or(0.0)),
                        f64::from(low_a1.get(i).copied().unwrap_or(0.0)),
                    );
                    let (hb0, hb1, ha1) = (
                        f64::from(high_b0.get(i).copied().unwrap_or(0.0)),
                        f64::from(high_b1.get(i).copied().unwrap_or(0.0)),
                        f64::from(high_a1.get(i).copied().unwrap_or(0.0)),
                    );
                    let (Some(lx), Some(ly), Some(hx), Some(hy), Some(d)) = (
                        rlx1.get_mut(i),
                        rly1.get_mut(i),
                        rhx1.get_mut(i),
                        rhy1.get_mut(i),
                        rdc.get_mut(i),
                    ) else {
                        continue;
                    };
                    let lo = lb0 * x + lb1 * *lx - la1 * *ly;
                    *lx = x;
                    *ly = lo;
                    let hi = hb0 * lo + hb1 * *hx - ha1 * *hy;
                    *hx = lo;
                    *hy = hi;
                    *d += f64::from(keep) * (hi - *d);
                    let f_in = if i & 1 == 0 { fed_row[0] } else { fed_row[1] };
                    *slot = hi - *d + f64::from(f_in);
                }
            }

            let mut max_wet_err = 0.0f64;
            let mut max_fb_err = 0.0f64;
            for ((ws, wr), (ts, tr)) in wet_simd
                .iter()
                .zip(&wet_ref)
                .zip(taps_simd.iter().zip(&taps_ref))
            {
                max_wet_err = max_wet_err
                    .max((f64::from(ws[0]) - wr[0]).abs())
                    .max((f64::from(ws[1]) - wr[1]).abs());
                for (&s, &r) in ts.iter().zip(tr) {
                    max_fb_err = max_fb_err.max((f64::from(s) - r).abs());
                }
            }
            assert!(
                max_wet_err < 1e-5 && max_fb_err < 1e-5,
                "N={N} len={len}: wet_err={max_wet_err:e}, fb_err={max_fb_err:e}"
            );
        }
    }

    verify_core::<8>(hadamard_fdn_block_8);
    verify_core::<16>(hadamard_fdn_block_16);

    // End-to-end Hadamard::process across block sizes, freeze, cut modes, silence, and denormals.
    for (lines, low_cut, high_cut, freeze, size) in [
        (16, false, false, false, 1.0),
        (16, true, true, false, 0.35),
        (16, false, false, true, 0.5),
        (8, false, false, false, 0.06),
        (16, false, false, false, 0.0005), // forces scalar tiny-room fallback
    ] {
        let mut s = settings(2.4);
        s.size = size;
        s.high_cut_hz = 11_000.0;
        s.predelay_ms = 8.0;
        let l = HadamardNetwork {
            lines,
            low_cut,
            high_cut,
            freeze,
            ..law(1.15)
        };
        let mut h_a = Hadamard::new(l, s, RATE);
        let mut h_b = Hadamard::new(l, s, RATE);
        let src: Vec<[f32; 2]> = (0..512)
            .map(|i| {
                if i < 64 {
                    [(i as f32 * 0.13).sin() * 0.4, (i as f32 * 0.17).cos() * 0.4]
                } else if i == 128 {
                    [1e-39, -1e-39] // subnormal injection
                } else {
                    [0.0; 2]
                }
            })
            .collect();
        let mut out_a = src.clone();
        let mut out_b = src;
        for blk in out_a.chunks_mut(64) {
            h_a.process(blk);
        }
        for blk in out_b.chunks_mut(256) {
            h_b.process(blk);
        }
        let max_diff = out_a
            .iter()
            .zip(&out_b)
            .map(|(a, b)| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()))
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-6,
            "lines={lines} size={size}: block-size mismatch {max_diff:e}"
        );
        assert!(
            out_a.iter().all(|f| f[0].is_finite() && f[1].is_finite()),
            "non-finite sample"
        );
    }
}

mod common;

#[test]
fn space_reset_clears_the_tail() {
    for rate in [44_100, 192_000] {
        common::check_reset(
            kontra_dsp_reverb::Space::hadamard(law(1.0), settings(2.0), rate),
            rate,
        );
    }
}
