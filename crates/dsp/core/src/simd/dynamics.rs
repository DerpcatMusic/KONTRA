//! Runtime-dispatched SIMD dynamics kernels (Compressor, Transient, Limiter),
//! written once per family and compiled for every CPU tier via
//! [`moose_simd::vectorize`] (SSE2, SSE4.2, AVX2+FMA, AVX-512 on x86_64;
//! NEON+FMA on AArch64; scalar elsewhere).

use std::f32::consts::{FRAC_1_SQRT_2, LN_2, LOG2_10, LOG2_E, LOG10_2};

use moose_simd::{Vectorize, vectorize};

const DB_TO_LOG2: f32 = LOG2_10 * 0.05;
const LOG2_TO_DB: f32 = 20.0 * LOG10_2;

/// Branchless auto-vectorizing `2^x` for finite `x` (clamps underflow `<= -126.99999`
/// and `NaN` to `0.0`, overflow `> 127.0` to `2^127`). Strict IEEE `+`/`-` is used
/// for the `ROUND`/`POW2` bit trick so LLVM never reassociates `(c + ROUND) - ROUND`.
#[inline(always)]
fn fast_exp2_branchless(x: f32) -> f32 {
    const ROUND: f32 = 12_582_912.0;
    const POW2: f32 = ROUND + 127.0;
    let valid = x > -126.999_99;
    let hi = if x < 127.0 { x } else { 127.0 };
    let clamped = if hi > -126.0 { hi } else { -126.0 };
    let n_f = (clamped + ROUND) - ROUND;
    let f = clamped - n_f;
    let f2 = f.algebraic_mul(f);
    let f4 = f2.algebraic_mul(f2);
    let p01 = f.algebraic_mul(LN_2).algebraic_add(1.0);
    let p23 = f.algebraic_mul(0.055_504_11).algebraic_add(0.240_226_5);
    let p45 = f
        .algebraic_mul(0.001_333_355_8)
        .algebraic_add(0.009_618_129);
    let p456 = f2.algebraic_mul(0.000_154_035_3).algebraic_add(p45);
    let p0123 = f2.algebraic_mul(p23).algebraic_add(p01);
    let poly = f4.algebraic_mul(p456).algebraic_add(p0123);
    let exp_bits = (n_f + POW2).to_bits().wrapping_shl(23);
    let res = poly.algebraic_mul(f32::from_bits(exp_bits));
    if valid { res } else { 0.0 }
}

/// Branchless auto-vectorizing `log2(x)` for positive finite normal `x`.
/// Matches `crate::math::fast_log2_f32` minimax polynomial (`< 4e-7` error).
#[inline(always)]
fn fast_log2_pos_branchless(x: f32) -> f32 {
    let bits = x.to_bits();
    let e_int = ((bits >> 23) as i32).wrapping_sub(126);
    let mut e = e_int as f32;
    let mut m = f32::from_bits((bits & 0x007f_ffff) | 0x3f00_0000);
    let lt = m < FRAC_1_SQRT_2;
    m = if lt { m.algebraic_add(m) } else { m };
    e = if lt { e.algebraic_sub(1.0) } else { e };
    let u = m.algebraic_sub(1.0) / m.algebraic_add(1.0);
    let u2 = u.algebraic_mul(u);
    let u4 = u2.algebraic_mul(u2);
    let p_lo = u2.algebraic_mul(1.0 / 3.0).algebraic_add(1.0);
    let p_hi = u2.algebraic_mul(1.0 / 7.0).algebraic_add(1.0 / 5.0);
    let ln_m = u
        .algebraic_add(u)
        .algebraic_mul(u4.algebraic_mul(p_hi).algebraic_add(p_lo));
    ln_m.algebraic_mul(LOG2_E).algebraic_add(e)
}

/// Branchless auto-vectorizing `0.7 * x^0.1` (returns `0.0` for `x <= 0.0` or `NaN`).
#[inline(always)]
fn fast_pow_0_1_scaled_branchless(x: f32) -> f32 {
    let pos = x > 0.0;
    let safe_x = if pos { x } else { 1.0 };
    let log2_x = fast_log2_pos_branchless(safe_x);
    let pow01 = fast_exp2_branchless(log2_x.algebraic_mul(0.1));
    if pos { pow01.algebraic_mul(0.7) } else { 0.0 }
}

/// Runtime-dispatched feed-forward stereo-linked compressor block.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn compressor_ff_linked_block(
    io: &mut [[f32; 2]],
    red: &mut f32,
    keyed: &mut [[f32; 2]; 2],
    hp_p: f32,
    lin_knee_lo: f32,
    thresh_db: f32,
    half_w: f32,
    inv_2w: f32,
    slope: f32,
    attack: f32,
    release: f32,
    dry: f32,
    wet_makeup: f32,
) {
    struct Work<'a> {
        io: &'a mut [[f32; 2]],
        red_out: &'a mut f32,
        keyed: &'a mut [[f32; 2]; 2],
        hp_p: f32,
        lin_knee_lo: f32,
        thresh_db: f32,
        half_w: f32,
        inv_2w: f32,
        slope: f32,
        attack: f32,
        release: f32,
        dry: f32,
        wet_makeup: f32,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn run_mode<const HAS_HP: bool>(
                io: &mut [[f32; 2]],
                red_out: &mut f32,
                keyed: &mut [[f32; 2]; 2],
                hp_p: f32,
                lin_knee_lo: f32,
                thresh_db: f32,
                half_w: f32,
                inv_2w: f32,
                slope: f32,
                attack: f32,
                release: f32,
                dry: f32,
                wet_makeup: f32,
            ) {
                const CHUNK: usize = 64;
                let mut red = *red_out;
                let hp_b = 0.5 * (1.0 + hp_p);
                let [[mut x1l, mut y1l], [mut x1r, mut y1r]] = *keyed;

                if io.len() < 8 {
                    for frame in io.iter_mut() {
                        let [fl, fr] = *frame;
                        let level = if HAS_HP {
                            let yl = hp_b
                                .algebraic_mul(fl - x1l)
                                .algebraic_add(hp_p.algebraic_mul(y1l));
                            let yr = hp_b
                                .algebraic_mul(fr - x1r)
                                .algebraic_add(hp_p.algebraic_mul(y1r));
                            y1l = if yl.abs() < 1e-20 { 0.0 } else { yl };
                            y1r = if yr.abs() < 1e-20 { 0.0 } else { yr };
                            (x1l, x1r) = (fl, fr);
                            y1l.abs().max(y1r.abs())
                        } else {
                            fl.abs().max(fr.abs())
                        };
                        let target = if level <= lin_knee_lo {
                            0.0
                        } else {
                            let safe = if level > 1e-9 { level } else { 1e-9 };
                            let over = fast_log2_pos_branchless(safe)
                                .algebraic_mul(LOG2_TO_DB)
                                .algebraic_sub(thresh_db);
                            let into = if over <= -half_w {
                                0.0
                            } else if over < half_w {
                                let t = over.algebraic_add(half_w);
                                t.algebraic_mul(t).algebraic_mul(inv_2w)
                            } else {
                                over
                            };
                            into.algebraic_mul(slope)
                        };
                        let k = if target > red { attack } else { release };
                        red = red.algebraic_add((target - red).algebraic_mul(k));
                        if red < 1e-6 {
                            red = 0.0;
                        }
                        let gr = if red == 0.0 {
                            1.0
                        } else {
                            fast_exp2_branchless((-red).algebraic_mul(DB_TO_LOG2))
                        };
                        let total_g = dry.algebraic_add(wet_makeup.algebraic_mul(gr));
                        *frame = [fl.algebraic_mul(total_g), fr.algebraic_mul(total_g)];
                    }
                    *red_out = red;
                    if HAS_HP {
                        *keyed = [[x1l, y1l], [x1r, y1r]];
                    }
                    return;
                }

                let mut buf = [0.0f32; CHUNK];
                let mut red_buf = [0.0f32; CHUNK];
                let unity_g = dry.algebraic_add(wet_makeup);

                for chunk in io.chunks_mut(CHUNK) {
                    let n = chunk.len();
                    let (Some(lvl_s), Some(red_s)) = (buf.get_mut(..n), red_buf.get_mut(..n))
                    else {
                        continue;
                    };

                    // Pass 1: Sidechain HPF + peak level
                    let mut any_above = false;
                    for (frame, lvl_o) in chunk.iter().zip(lvl_s.iter_mut()) {
                        let [fl, fr] = *frame;
                        let level = if HAS_HP {
                            let yl = hp_b
                                .algebraic_mul(fl - x1l)
                                .algebraic_add(hp_p.algebraic_mul(y1l));
                            let yr = hp_b
                                .algebraic_mul(fr - x1r)
                                .algebraic_add(hp_p.algebraic_mul(y1r));
                            y1l = if yl.abs() < 1e-20 { 0.0 } else { yl };
                            y1r = if yr.abs() < 1e-20 { 0.0 } else { yr };
                            (x1l, x1r) = (fl, fr);
                            y1l.abs().max(y1r.abs())
                        } else {
                            fl.abs().max(fr.abs())
                        };
                        any_above |= level > lin_knee_lo;
                        *lvl_o = level;
                    }

                    // Pass 2: Vectorized gain_to_db + soft knee -> target reduction in place
                    if any_above {
                        let neg_hw = -half_w;
                        for v in lvl_s.iter_mut() {
                            let level = *v;
                            let above = level > lin_knee_lo;
                            let safe = if level > 1e-9 { level } else { 1e-9 };
                            let over = fast_log2_pos_branchless(safe)
                                .algebraic_mul(LOG2_TO_DB)
                                .algebraic_sub(thresh_db);
                            let t = over.algebraic_add(half_w);
                            let quad = t.algebraic_mul(t).algebraic_mul(inv_2w);
                            let into = if over <= neg_hw {
                                0.0
                            } else if over < half_w {
                                quad
                            } else {
                                over
                            };
                            *v = if above {
                                into.algebraic_mul(slope)
                            } else {
                                0.0
                            };
                        }
                    }

                    // Pass 3: Envelope follower
                    let mut any_red = false;
                    if any_above {
                        for (&target, r_o) in lvl_s.iter().zip(red_s.iter_mut()) {
                            let k = if target > red { attack } else { release };
                            red = red.algebraic_add((target - red).algebraic_mul(k));
                            if red < 1e-6 {
                                red = 0.0;
                            }
                            any_red |= red != 0.0;
                            *r_o = red;
                        }
                    } else if red != 0.0 {
                        let keep = 1.0 - release;
                        for r_o in red_s.iter_mut() {
                            red = red.algebraic_mul(keep);
                            if red < 1e-6 {
                                red = 0.0;
                            }
                            any_red |= red != 0.0;
                            *r_o = red;
                        }
                    }

                    // Pass 4: Vectorized db_to_gain + stereo output gain
                    if any_red {
                        for r in red_s.iter_mut() {
                            let rv = *r;
                            let gr = if rv == 0.0 {
                                1.0
                            } else {
                                fast_exp2_branchless((-rv).algebraic_mul(DB_TO_LOG2))
                            };
                            *r = dry.algebraic_add(wet_makeup.algebraic_mul(gr));
                        }
                        for (frame, &g) in chunk.iter_mut().zip(red_s.iter()) {
                            *frame = [frame[0].algebraic_mul(g), frame[1].algebraic_mul(g)];
                        }
                    } else {
                        for frame in chunk.iter_mut() {
                            *frame = [
                                frame[0].algebraic_mul(unity_g),
                                frame[1].algebraic_mul(unity_g),
                            ];
                        }
                    }
                }
                *red_out = red;
                if HAS_HP {
                    *keyed = [[x1l, y1l], [x1r, y1r]];
                }
            }
            if self.hp_p != 0.0 {
                run_mode::<true>(
                    self.io,
                    self.red_out,
                    self.keyed,
                    self.hp_p,
                    self.lin_knee_lo,
                    self.thresh_db,
                    self.half_w,
                    self.inv_2w,
                    self.slope,
                    self.attack,
                    self.release,
                    self.dry,
                    self.wet_makeup,
                );
            } else {
                run_mode::<false>(
                    self.io,
                    self.red_out,
                    self.keyed,
                    self.hp_p,
                    self.lin_knee_lo,
                    self.thresh_db,
                    self.half_w,
                    self.inv_2w,
                    self.slope,
                    self.attack,
                    self.release,
                    self.dry,
                    self.wet_makeup,
                );
            }
        }
    }
    vectorize(Work {
        io,
        red_out: red,
        keyed,
        hp_p,
        lin_knee_lo,
        thresh_db,
        half_w,
        inv_2w,
        slope,
        attack,
        release,
        dry,
        wet_makeup,
    });
}

/// Runtime-dispatched transient shaper block.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn transient_process_block(
    io: &mut [[f32; 2]],
    k: [f32; 9],
    dc: [f32; 3],
    sub: [f32; 3],
    e: &mut [f32; 6],
    attack_hp: &mut [f32; 2],
    detect: &mut [[f32; 2]; 2],
    out: &mut [[f32; 2]; 2],
    attack_coef: f32,
    sustain: f32,
    gain_db: f32,
    clip: bool,
) {
    struct Work<'a> {
        io: &'a mut [[f32; 2]],
        k: [f32; 9],
        dc: [f32; 3],
        sub: [f32; 3],
        e: &'a mut [f32; 6],
        attack_hp: &'a mut [f32; 2],
        detect: &'a mut [[f32; 2]; 2],
        out: &'a mut [[f32; 2]; 2],
        attack_coef: f32,
        sustain: f32,
        gain_db: f32,
        clip: bool,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            const CHUNK: usize = 64;
            const DB_TO_LOG2: f32 = LOG2_10 * 0.05;

            #[inline(always)]
            fn step(env: f32, target: f32, up: f32, down: f32) -> f32 {
                let d = target - env;
                (if d > 0.0 { up } else { down })
                    .algebraic_mul(d)
                    .algebraic_add(env)
            }

            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn run_mode<const CLIP: bool>(
                io: &mut [[f32; 2]],
                [k1u, k1d, k2u, k2d, k3d, k4d, k5u, k6u, k6d]: [f32; 9],
                [c0, c1, c2]: [f32; 3],
                [h0, h1, h2]: [f32; 3],
                e: &mut [f32; 6],
                attack_hp: &mut [f32; 2],
                detect: &mut [[f32; 2]; 2],
                out: &mut [[f32; 2]; 2],
                attack_coef: f32,
                sustain: f32,
                gain_db: f32,
            ) {
                let [mut e0, mut e1, mut e2, mut e3, mut e4, mut e5] = *e;
                let [mut ah0, mut ah1] = *attack_hp;
                let [[dl0, dl1], [dr0, dr1]] = *detect;
                let [[ol0, ol1], [or0, or1]] = *out;

                let mut d_x = [dl0, dr0];
                let mut d_y = [dl1, dr1];
                let mut o_x = [ol0, or0];
                let mut o_y = [ol1, or1];

                let mut det_buf = [0.0f32; CHUNK];
                let mut db_buf = [0.0f32; CHUNK];

                for chunk in io.chunks_mut(CHUNK) {
                    let n = chunk.len();
                    let (Some(det_s), Some(db_s)) = (det_buf.get_mut(..n), db_buf.get_mut(..n))
                    else {
                        continue;
                    };

                    // Pass 1: Stereo detect HPF
                    for (frame, det_o) in chunk.iter().zip(det_s.iter_mut()) {
                        let mut y = [0.0f32; 2];
                        for ch in 0..2 {
                            let x = frame[ch];
                            y[ch] = x
                                .algebraic_mul(c0)
                                .algebraic_add(c1.algebraic_mul(d_x[ch]))
                                .algebraic_sub(c2.algebraic_mul(d_y[ch]));
                            d_x[ch] = x;
                            d_y[ch] = y[ch];
                        }
                        *det_o = y[0].abs().max(y[1].abs());
                    }

                    // Pass 2: Vectorized 0.7 * det^0.1 in place
                    for v in det_s.iter_mut() {
                        *v = fast_pow_0_1_scaled_branchless(*v);
                    }

                    // Pass 3: 6 envelope followers + attack HPF
                    for (&l, db_o) in det_s.iter().zip(db_s.iter_mut()) {
                        e0 = step(e0, l, k1u, k1d);
                        e1 = step(e1, l, k2u, k2d);
                        let mut v = e0 - e1;
                        if v > 0.0744 {
                            v = v.algebraic_mul(1.1417);
                        }
                        let w = (v - 0.0504).clamp(0.0, 0.12);
                        let y = h1
                            .algebraic_mul(ah0)
                            .algebraic_add(w.algebraic_mul(h0))
                            .algebraic_sub(h2.algebraic_mul(ah1));
                        (ah0, ah1) = (w, y);
                        let ya = y.abs();
                        let d2 = ya - e2;
                        e2 = if d2 <= 0.0 {
                            d2.algebraic_mul(k3d).algebraic_add(e2)
                        } else {
                            ya
                        };
                        let d3 = l - e3;
                        e3 = if d3 <= 0.0 {
                            d3.algebraic_mul(k4d).algebraic_add(e3)
                        } else {
                            l
                        };
                        e4 = step(e4, l, k5u, k4d);
                        let held = (e3 - e4 - 0.04).clamp(0.0, 10_000.0);
                        e5 = step(e5, l, k6u, k6d);
                        let sus = (e5 - e4 - held).clamp(0.0, 10_000.0);
                        *db_o = sus
                            .algebraic_mul(sustain)
                            .algebraic_add(e2.algebraic_mul(attack_coef))
                            .algebraic_add(gain_db);
                    }

                    // Pass 4: Vectorized db_to_gain in place
                    for v in db_s.iter_mut() {
                        *v = fast_exp2_branchless((*v).algebraic_mul(DB_TO_LOG2));
                    }

                    // Pass 5: Stereo gain + output HPF + optional clip
                    for (frame, &g) in chunk.iter_mut().zip(db_s.iter()) {
                        let mut out_f = [0.0f32; 2];
                        for ch in 0..2 {
                            let u = frame[ch].algebraic_mul(g);
                            let y = u
                                .algebraic_mul(c0)
                                .algebraic_add(c1.algebraic_mul(o_x[ch]))
                                .algebraic_sub(c2.algebraic_mul(o_y[ch]));
                            o_x[ch] = u;
                            o_y[ch] = y;
                            out_f[ch] = if CLIP {
                                let lo = if y > -0.9999 { y } else { -0.9999 };
                                if lo < 0.9999 { lo } else { 0.9999 }
                            } else {
                                y
                            };
                        }
                        *frame = out_f;
                    }
                }

                *e = [e0, e1, e2, e3, e4, e5];
                *attack_hp = [ah0, ah1];
                *detect = [[d_x[0], d_y[0]], [d_x[1], d_y[1]]];
                *out = [[o_x[0], o_y[0]], [o_x[1], o_y[1]]];
            }

            if self.clip {
                run_mode::<true>(
                    self.io,
                    self.k,
                    self.dc,
                    self.sub,
                    self.e,
                    self.attack_hp,
                    self.detect,
                    self.out,
                    self.attack_coef,
                    self.sustain,
                    self.gain_db,
                );
            } else {
                run_mode::<false>(
                    self.io,
                    self.k,
                    self.dc,
                    self.sub,
                    self.e,
                    self.attack_hp,
                    self.detect,
                    self.out,
                    self.attack_coef,
                    self.sustain,
                    self.gain_db,
                );
            }
        }
    }
    vectorize(Work {
        io,
        k,
        dc,
        sub,
        e,
        attack_hp,
        detect,
        out,
        attack_coef,
        sustain,
        gain_db,
        clip,
    });
}

/// Runtime-dispatched lookahead limiter block.
#[inline]
#[allow(clippy::too_many_arguments)]
pub fn limiter_process_block(
    io: &mut [[f32; 2]],
    delay: &mut [[f32; 2]],
    delay_pos: &mut usize,
    maxima: &mut std::collections::VecDeque<(usize, f32)>,
    frame_idx: &mut usize,
    held: &mut f32,
    smooth: &mut [f32; 3],
    input_gain: f32,
    ceiling: f32,
    ceiling_db: f32,
    knee: f32,
    knee_floor: f32,
    step: f32,
    attack: f32,
    fast: f32,
    slow: f32,
    blend: f32,
    clip: bool,
) {
    struct Work<'a> {
        io: &'a mut [[f32; 2]],
        delay: &'a mut [[f32; 2]],
        delay_pos: &'a mut usize,
        maxima: &'a mut std::collections::VecDeque<(usize, f32)>,
        frame_idx: &'a mut usize,
        held: &'a mut f32,
        smooth: &'a mut [f32; 3],
        input_gain: f32,
        ceiling: f32,
        ceiling_db: f32,
        knee: f32,
        knee_floor: f32,
        step: f32,
        attack: f32,
        fast: f32,
        slow: f32,
        blend: f32,
        clip: bool,
    }
    impl Vectorize for Work<'_> {
        type Output = ();
        #[inline(always)]
        fn run(self) {
            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn run_mode<const CLIP: bool>(
                io: &mut [[f32; 2]],
                delay: &mut [[f32; 2]],
                delay_pos_ref: &mut usize,
                maxima: &mut std::collections::VecDeque<(usize, f32)>,
                frame_idx_ref: &mut usize,
                held_ref: &mut f32,
                smooth: &mut [f32; 3],
                input_gain: f32,
                c: f32,
                ceiling_db: f32,
                knee: f32,
                knee_floor: f32,
                step: f32,
                attack: f32,
                fast_c: f32,
                slow_c: f32,
                blend: f32,
            ) {
                const CHUNK: usize = 64;
                let window = delay.len();
                let inv_4k = if knee > 0.0 { 0.25 / knee } else { 0.0 };
                let mut dpos = *delay_pos_ref;
                let mut fidx = *frame_idx_ref;
                let mut held = *held_ref;
                let [mut s_fast, mut s_slow, mut s_out] = *smooth;

                if io.len() < 8 {
                    for frame in io.iter_mut() {
                        let x = [
                            frame[0].algebraic_mul(input_gain),
                            frame[1].algebraic_mul(input_gain),
                        ];
                        let level = x[0].abs().max(x[1].abs());
                        let over = if level <= knee_floor {
                            0.0
                        } else {
                            let safe = if level > 1e-10 { level } else { 1e-10 };
                            let ov = fast_log2_pos_branchless(safe)
                                .algebraic_mul(LOG2_TO_DB)
                                .algebraic_sub(ceiling_db);
                            if ov <= -knee {
                                0.0
                            } else if ov < knee {
                                let t = ov.algebraic_add(knee);
                                t.algebraic_mul(t).algebraic_mul(inv_4k)
                            } else {
                                ov
                            }
                        };
                        held = over.max(held - step);
                        let r = if held == 0.0 && s_fast == 0.0 && s_slow == 0.0 {
                            s_out = 0.0;
                            0.0
                        } else {
                            let (cf, cs) = if held >= s_out {
                                (attack, attack)
                            } else {
                                (fast_c, slow_c)
                            };
                            s_fast = cf
                                .algebraic_mul(s_fast)
                                .algebraic_add((1.0 - cf).algebraic_mul(held));
                            s_slow = cs
                                .algebraic_mul(s_slow)
                                .algebraic_add((1.0 - cs).algebraic_mul(held));
                            if s_fast < 1e-6 {
                                s_fast = 0.0;
                            }
                            if s_slow < 1e-6 {
                                s_slow = 0.0;
                            }
                            s_out = s_fast.algebraic_add((s_slow - s_fast).algebraic_mul(blend));
                            s_out
                        };
                        while maxima.back().is_some_and(|&(_, v)| v <= r) {
                            maxima.pop_back();
                        }
                        maxima.push_back((fidx, r));
                        if maxima.front().is_some_and(|&(t, _)| t + window < fidx) {
                            maxima.pop_front();
                        }
                        let r_win = maxima.front().map_or(0.0, |&(_, v)| v);
                        let delayed = if let Some(slot) = delay.get_mut(dpos) {
                            dpos += 1;
                            if dpos == window {
                                dpos = 0;
                            }
                            std::mem::replace(slot, x)
                        } else {
                            x
                        };
                        fidx += 1;
                        let g = if r_win > 0.0 {
                            fast_exp2_branchless((-r_win).algebraic_mul(DB_TO_LOG2))
                        } else {
                            1.0
                        };
                        let (l, r_ch) = (delayed[0].algebraic_mul(g), delayed[1].algebraic_mul(g));
                        *frame = if CLIP {
                            [l.clamp(-c, c), r_ch.clamp(-c, c)]
                        } else {
                            [l, r_ch]
                        };
                    }
                    *delay_pos_ref = dpos;
                    *frame_idx_ref = fidx;
                    *held_ref = held;
                    *smooth = [s_fast, s_slow, s_out];
                    return;
                }

                let mut lvl_buf = [0.0f32; CHUNK];
                let mut rwin_buf = [0.0f32; CHUNK];
                let mut del_buf = [[0.0f32; 2]; CHUNK];

                for chunk in io.chunks_mut(CHUNK) {
                    let n = chunk.len();
                    let (Some(lvl_s), Some(rwin_s), Some(del_s)) = (
                        lvl_buf.get_mut(..n),
                        rwin_buf.get_mut(..n),
                        del_buf.get_mut(..n),
                    ) else {
                        continue;
                    };

                    // Pass 1: Input gain, peak level, and lookahead ring buffer
                    let mut any_above = false;
                    for ((frame, lvl_o), del_o) in
                        chunk.iter().zip(lvl_s.iter_mut()).zip(del_s.iter_mut())
                    {
                        let x = [
                            frame[0].algebraic_mul(input_gain),
                            frame[1].algebraic_mul(input_gain),
                        ];
                        let level = x[0].abs().max(x[1].abs());
                        any_above |= level > knee_floor;
                        *lvl_o = level;
                        *del_o = if let Some(slot) = delay.get_mut(dpos) {
                            dpos += 1;
                            if dpos == window {
                                dpos = 0;
                            }
                            std::mem::replace(slot, x)
                        } else {
                            x
                        };
                    }

                    // Pass 2: Vectorized gain_to_db + knee -> overshoot in place
                    if any_above {
                        let neg_knee = -knee;
                        for v in lvl_s.iter_mut() {
                            let level = *v;
                            let above = level > knee_floor;
                            let safe = if level > 1e-10 { level } else { 1e-10 };
                            let ov = fast_log2_pos_branchless(safe)
                                .algebraic_mul(LOG2_TO_DB)
                                .algebraic_sub(ceiling_db);
                            let t = ov.algebraic_add(knee);
                            let quad = t.algebraic_mul(t).algebraic_mul(inv_4k);
                            let over = if ov <= neg_knee {
                                0.0
                            } else if ov < knee {
                                quad
                            } else {
                                ov
                            };
                            *v = if above { over } else { 0.0 };
                        }
                    } else {
                        lvl_s.fill(0.0);
                    }

                    // Pass 3: Peak hold + dual-release smoother + monotonic max window
                    let mut any_r = false;
                    for (&over, rw_o) in lvl_s.iter().zip(rwin_s.iter_mut()) {
                        held = over.max(held - step);
                        let r = if held == 0.0 && s_fast == 0.0 && s_slow == 0.0 {
                            s_out = 0.0;
                            0.0
                        } else {
                            let (cf, cs) = if held >= s_out {
                                (attack, attack)
                            } else {
                                (fast_c, slow_c)
                            };
                            s_fast = cf
                                .algebraic_mul(s_fast)
                                .algebraic_add((1.0 - cf).algebraic_mul(held));
                            s_slow = cs
                                .algebraic_mul(s_slow)
                                .algebraic_add((1.0 - cs).algebraic_mul(held));
                            if s_fast < 1e-6 {
                                s_fast = 0.0;
                            }
                            if s_slow < 1e-6 {
                                s_slow = 0.0;
                            }
                            s_out = s_fast.algebraic_add((s_slow - s_fast).algebraic_mul(blend));
                            s_out
                        };
                        while maxima.back().is_some_and(|&(_, v)| v <= r) {
                            maxima.pop_back();
                        }
                        maxima.push_back((fidx, r));
                        if maxima.front().is_some_and(|&(t, _)| t + window < fidx) {
                            maxima.pop_front();
                        }
                        let r_win = maxima.front().map_or(0.0, |&(_, v)| v);
                        any_r |= r_win > 0.0;
                        *rw_o = r_win;
                        fidx += 1;
                    }

                    // Pass 4: Vectorized db_to_gain + stereo output + optional clip
                    if any_r {
                        for r in rwin_s.iter_mut() {
                            let rv = *r;
                            *r = if rv > 0.0 {
                                fast_exp2_branchless((-rv).algebraic_mul(DB_TO_LOG2))
                            } else {
                                1.0
                            };
                        }
                        for ((frame, del), &g) in
                            chunk.iter_mut().zip(del_s.iter()).zip(rwin_s.iter())
                        {
                            let l = del[0].algebraic_mul(g);
                            let r_ch = del[1].algebraic_mul(g);
                            *frame = if CLIP {
                                let lo_l = if l > -c { l } else { -c };
                                let lo_r = if r_ch > -c { r_ch } else { -c };
                                [
                                    if lo_l < c { lo_l } else { c },
                                    if lo_r < c { lo_r } else { c },
                                ]
                            } else {
                                [l, r_ch]
                            };
                        }
                    } else if CLIP {
                        for (frame, del) in chunk.iter_mut().zip(del_s.iter()) {
                            let lo_l = if del[0] > -c { del[0] } else { -c };
                            let lo_r = if del[1] > -c { del[1] } else { -c };
                            *frame = [
                                if lo_l < c { lo_l } else { c },
                                if lo_r < c { lo_r } else { c },
                            ];
                        }
                    } else {
                        chunk.copy_from_slice(del_s);
                    }
                }
                *delay_pos_ref = dpos;
                *frame_idx_ref = fidx;
                *held_ref = held;
                *smooth = [s_fast, s_slow, s_out];
            }

            if self.clip {
                run_mode::<true>(
                    self.io,
                    self.delay,
                    self.delay_pos,
                    self.maxima,
                    self.frame_idx,
                    self.held,
                    self.smooth,
                    self.input_gain,
                    self.ceiling,
                    self.ceiling_db,
                    self.knee,
                    self.knee_floor,
                    self.step,
                    self.attack,
                    self.fast,
                    self.slow,
                    self.blend,
                );
            } else {
                run_mode::<false>(
                    self.io,
                    self.delay,
                    self.delay_pos,
                    self.maxima,
                    self.frame_idx,
                    self.held,
                    self.smooth,
                    self.input_gain,
                    self.ceiling,
                    self.ceiling_db,
                    self.knee,
                    self.knee_floor,
                    self.step,
                    self.attack,
                    self.fast,
                    self.slow,
                    self.blend,
                );
            }
        }
    }
    vectorize(Work {
        io,
        delay,
        delay_pos,
        maxima,
        frame_idx,
        held,
        smooth,
        input_gain,
        ceiling,
        ceiling_db,
        knee,
        knee_floor,
        step,
        attack,
        fast,
        slow,
        blend,
        clip,
    });
}
