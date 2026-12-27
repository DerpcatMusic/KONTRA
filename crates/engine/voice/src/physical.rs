//! Zero-allocation real-time physical modeling synthesis cores for [`crate::Oscillator`].

use std::f32::consts::{PI, TAU};

use crate::oscillator::OSC_PERIOD;
use crate::synth_cores::{
    DELAY_LEN, MODAL_COUNT, RESONATOR_BANDS, RenderCtx, pan_lr, soft_clip, svf_step,
};

const DELAY_MASK: usize = DELAY_LEN - 1;

#[inline(always)]
fn read_delay(buf: &[f32; DELAY_LEN], wpos: usize, delay: f32) -> f32 {
    let d = delay.clamp(2.0, (DELAY_LEN - 4) as f32);
    let di = d.floor() as usize;
    let i0 = wpos.wrapping_sub(di) & DELAY_MASK;
    let s0 = buf.get(i0).copied().unwrap_or(0.0);
    let s1 = buf
        .get(i0.wrapping_sub(1) & DELAY_MASK)
        .copied()
        .unwrap_or(0.0);
    s0 + (s1 - s0) * (d - di as f32)
}

#[inline(always)]
fn step_mode(re: &mut f32, im: &mut f32, w: f32, r: f32, ex_re: f32, ex_im: f32) -> f32 {
    let (sw, cw) = w.sin_cos();
    let nr = (r * (*re * cw - *im * sw) + ex_re).clamp(-3.0, 3.0);
    let ni = (r * (*re * sw + *im * cw) + ex_im).clamp(-3.0, 3.0);
    (*re, *im) = (nr, ni);
    nr
}

#[inline(always)]
fn step_string(buf: &[f32; DELAY_LEN], wpos: usize, cfg: [f32; 4], st: [&mut f32; 3]) -> f32 {
    let [per, damp_lp, ap_c, lg] = cfg;
    let [lp, ap_x, ap_y] = st;
    *lp += (read_delay(buf, wpos, per) - *lp) * damp_lp;
    let ap = if ap_c > 1e-6 {
        let v = ap_c * (*lp - *ap_y) + *ap_x;
        (*ap_x, *ap_y) = (*lp, v);
        v
    } else {
        *lp
    };
    ap * lg
}

#[inline(always)]
fn loop_filter_phase_delay(dt: f32, damp_lp: f32, ap_c: f32) -> f32 {
    let w = (TAU * dt).max(1e-6);
    let (sw, cw) = w.sin_cos();
    let one_m_a = 1.0 - damp_lp;
    let lp_lag = (one_m_a * sw).atan2(1.0 - one_m_a * cw) / w;
    let ap_lag = if ap_c > 1e-6 {
        (sw.atan2(ap_c + cw) - (ap_c * sw).atan2(1.0 + ap_c * cw)) / w
    } else {
        0.0
    };
    lp_lag + ap_lag
}

pub(crate) fn render_pluck(
    ctx: &mut RenderCtx<'_>,
    step_at: impl Fn(u64) -> f64,
    out: &mut [[f32; 2]],
) {
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let (decay, bright) = (c.v(0, 0.0, 1.0, 0.7), c.v(1, 0.0, 1.0, 0.7));
    let (n_vol, coupling) = (c.v(4, 0.0, 1.0, 0.85), c.v(7, 0.0, 1.0, 0.15));
    let det_r = 2.0f32.powf(c.v(8, -1.0, 1.0, 0.08) / 12.0);
    let ap_c = (c.v(9, 0.0, 1.0, 0.0) * 0.55).clamp(0.0, 0.55);
    let hf_loss = (c.v(11, 0.0, 1.0, 0.15) + c.v(10, 0.0, 1.0, 0.15) * 0.5).min(1.0);
    let (stereo, dual, sustained) = (
        c.v(12, 0.0, 1.0, 0.35),
        c.u[0] >= 2 || coupling > 0.01,
        c.u[1] != 0,
    );

    if !w.sc.init {
        for ch in &mut w.delay {
            ch.fill(0.0);
        }
        let dt0 = (step_at(0) / OSC_PERIOD).clamp(1.0 / (DELAY_LEN - 8) as f64, 0.4) as f32;
        let p_len = ((1.0 / dt0).round() as usize).clamp(4, DELAY_LEN - 8);
        let lag = ((p_len as f32 * c.v(5, 0.03, 0.95, 0.25)).round() as usize).clamp(1, p_len - 1);
        let pick_d = c.v(6, 0.0, 1.0, 0.65);
        let cut_a = ((TAU * c.v(3, 120.0, 20_000.0, 8000.0) / sr).clamp(0.02, 0.99)
            * (0.2 + 0.8 * c.v(2, 0.0, 1.0, 0.75)))
        .min(1.0);
        for (ch, buf) in w.delay.iter_mut().enumerate() {
            let (mut lp, mut mean) = (0.0f32, 0.0f32);
            let mut s = w.seed ^ (ch as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            for (idx, slot) in buf.iter_mut().take(p_len).enumerate() {
                s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let rnd = ((s >> 40) as u32) as f32 * (1.0 / 8_388_608.0) - 1.0;
                let pulse = (idx as f32 / p_len as f32 * TAU).sin() * (1.0 - n_vol);
                lp += (rnd * n_vol + pulse - lp) * cut_a;
                *slot = lp;
                mean += lp;
            }
            (w.seed, mean) = (s | 1, mean / p_len as f32);
            for idx in (0..p_len).rev() {
                let cur = buf.get(idx).copied().unwrap_or(0.0) - mean;
                let prev = idx
                    .checked_sub(lag)
                    .and_then(|j| buf.get(j).copied())
                    .map_or(0.0, |v| v - mean);
                if let Some(slot) = buf.get_mut(idx) {
                    *slot = (cur - pick_d * prev) * 0.9;
                }
            }
        }
        (w.sc.wpos, w.sc.init) = (p_len & DELAY_MASK, true);
    }

    let base_damp = (0.08 + 0.88 * bright * (1.0 - 0.55 * hf_loss)).clamp(0.05, 0.98);
    let damp_lp = (1.0 - (1.0 - base_damp).powf(48_000.0 / sr)).clamp(0.01, 0.995);
    let dec_s = 0.08 + 5.5 * decay * decay;
    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) / OSC_PERIOD).clamp(1.0 / (DELAY_LEN - 8) as f64, 0.4) as f32;
        let nom_per = (1.0 / dt).clamp(4.0, (DELAY_LEN - 8) as f32);
        let filter_lag = loop_filter_phase_delay(dt, damp_lp, ap_c);
        let per = (nom_per - filter_lag).clamp(2.0, (DELAY_LEN - 8) as f32);
        let lg = (-3.0 * nom_per / (dec_s * sr)).exp().clamp(0.75, 0.9992);
        let [lp0, lp1, ..] = &mut w.sc.lp;
        let [ax0, ax1, ay0, ay1] = &mut w.sc.ap;
        let mut na = step_string(
            &w.delay[0],
            w.sc.wpos,
            [per, damp_lp, ap_c, lg],
            [lp0, ax0, ay0],
        );
        let mut ob = na;
        if dual {
            let dt_b = (dt * det_r).clamp(1.0 / (DELAY_LEN - 8) as f32, 0.4);
            let pb = (1.0 / dt_b - loop_filter_phase_delay(dt_b, damp_lp, ap_c))
                .clamp(2.0, (DELAY_LEN - 8) as f32);
            let mut nb = step_string(
                &w.delay[1],
                w.sc.wpos,
                [pb, damp_lp, ap_c, lg],
                [lp1, ax1, ay1],
            );
            let cc = coupling * 0.06;
            (na, nb) = (na + cc * (nb - na), nb + cc * (na - nb));
            if sustained {
                nb += w.next_rand() * 0.012;
            }
            if let Some(s) = w.delay[1].get_mut(w.sc.wpos) {
                *s = soft_clip(nb);
            }
            ob = nb;
        }
        if sustained {
            na += w.next_rand() * 0.012;
        }
        if let Some(s) = w.delay[0].get_mut(w.sc.wpos) {
            *s = soft_clip(na);
        }
        w.sc.wpos = (w.sc.wpos + 1) & DELAY_MASK;
        let (mid, side) = (0.5 * (na + ob), 0.5 * (na - ob) * stereo);
        *frame = [soft_clip(mid + side), soft_clip(mid - side)];
    }
}

pub(crate) fn render_bowed_modal(
    ctx: &mut RenderCtx<'_>,
    step_at: impl Fn(u64) -> f64,
    out: &mut [[f32; 2]],
) {
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let (b_force, b_vel) = (c.v(0, 0.02, 1.0, 0.55), c.v(1, 0.02, 1.0, 0.55));
    let (b_pos, b_vol) = (c.v(2, 0.04, 0.48, 0.14), c.v(3, 0.0, 1.0, 0.35));
    let (br_vol, absorb) = (c.v(4, 0.0, 1.0, 0.85), c.v(5, 0.0, 1.0, 0.2));
    let (air_abs, decay) = (c.v(6, 0.0, 1.0, 0.2), c.v(7, 0.0, 1.0, 0.65));
    let fric_s = 1.5 + 4.5 * c.v(8, 0.05, 1.0, 0.5);
    let base_hyst = (1.0 - c.v(9, 0.0, 0.95, 0.25) * 0.85).clamp(0.05, 1.0);
    let hyst_a = if base_hyst >= 0.9999 {
        1.0
    } else {
        (1.0 - (1.0 - base_hyst).powf(48_000.0 / sr)).clamp(0.01, 1.0)
    };
    let (inharm, tension) = (c.v(10, 0.0, 1.0, 0.02), c.v(11, 0.25, 4.0, 1.0).sqrt());
    let stroke_hz = c.v(12, 0.0, 16.0, 0.0);
    let body_hz = match c.u[0] {
        1 => 340.0,
        2 => 220.0,
        3 => 130.0,
        _ => 460.0,
    };
    let body_g = (PI * body_hz / sr).tan().min(1.5);
    if !w.sc.init {
        (w.sc.re[0], w.sc.re[1], w.sc.init) = (0.04 * b_force, -0.02 * b_force, true);
    }
    let mut mc = [0.0f32; MODAL_COUNT];
    for (k, s) in mc.iter_mut().enumerate() {
        let idx = (k + 1) as f32;
        *s = (PI * idx * b_pos).sin() / idx.sqrt();
    }
    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) / OSC_PERIOD).clamp(1e-5, 0.4) as f32;
        let f0 = (dt * sr * tension).clamp(25.0, sr * 0.35);
        let stroke = if stroke_hz > 0.01 {
            let s = (w.sc.lfo * TAU).sin().abs();
            w.sc.lfo = (w.sc.lfo + stroke_hz / sr).fract();
            0.35 + 0.65 * s
        } else {
            1.0
        };
        let v_str: f32 = mc.iter().zip(&w.sc.im).map(|(&cc, &im)| cc * im).sum();
        let dv = (b_vel * stroke * 1.4 - v_str).clamp(-4.0, 4.0);
        let stick = dv * (-(dv * dv * fric_s)).exp() + 0.18 * soft_clip(dv);
        let raw_f = b_force * (0.42 * stick + w.next_rand() * 0.035 * b_force * b_vel);
        w.sc.fb[0] += (raw_f - w.sc.fb[0]) * hyst_a;
        let force = w.sc.fb[0];
        let mut bridge = 0.0f32;
        let it = w.sc.re.iter_mut().zip(&mut w.sc.im).zip(&mc).enumerate();
        for (k, ((re, im), &cc)) in it {
            let idx = (k + 1) as f32;
            let fk = f0 * idx * (1.0 + inharm * 0.012 * idx * idx).sqrt();
            if fk < sr * 0.46 {
                let d = (1.0 - 0.85 * decay) * 6.0 + absorb * 18.0 + air_abs * 3.5 * idx * idx;
                let r = (-d / sr).exp().clamp(0.92, 0.9996);
                let ex = cc * force * (0.12 / idx.sqrt());
                bridge += step_mode(re, im, TAU * fk / sr, r, 0.0, ex) / idx.powf(0.65);
            }
        }
        let (bp, _) = svf_step(bridge, &mut w.sc.ic, body_g, 0.9);
        let y = soft_clip(br_vol * (0.65 * bridge + 0.55 * bp) * 0.75 + b_vol * force * 0.9);
        *frame = [y, y];
    }
}

pub(crate) fn render_harmonic_resonator(
    ctx: &mut RenderCtx<'_>,
    step_at: impl Fn(u64) -> f64,
    out: &mut [[f32; 2]],
) {
    let (c, w, sr) = (ctx.c, &mut *ctx.w, ctx.sr);
    let (atk_f, dec_s) = (
        (c.v(24, 0.001, 2.0, 0.008) * sr).max(8.0),
        c.v(25, 0.03, 8.0, 0.9),
    );
    let (dec_sc, gn) = (c.v(26, -1.0, 1.0, 0.0), c.v(27, 0.0, 2.0, 0.5));
    let (gt, gx) = (c.v(28, 0.0, 2.0, 0.8), c.v(29, 0.0, 2.0, 0.25));
    let n_a = (TAU * c.v(30, 120.0, 18_000.0, 4500.0) / sr).clamp(0.02, 0.99);
    let (damp_t, tilt) = (
        0.55 + 0.45 * c.v(31, 0.0, 1.0, 0.65),
        c.v(32, -1.0, 1.0, 0.0),
    );
    let (mix, width) = (c.v(33, 0.0, 1.0, 0.85), c.v(34, 0.0, 1.0, 0.5));
    let (noise_on, tr_dec) = (c.u[6] != 0, (-1.0 / (0.012 * sr)).exp());

    for (i, frame) in out.iter_mut().enumerate() {
        let dt = (step_at(i as u64) / OSC_PERIOD).clamp(1e-5, 0.4) as f32;
        let f0 = (dt * sr).clamp(25.0, sr * 0.35);
        w.sc.count = w.sc.count.saturating_add(1);
        let env_atk = (w.sc.count as f32 / atk_f).min(1.0);
        let tb = w.sc.env;
        w.sc.env *= tr_dec;
        let rn = w.next_rand();
        w.sc.lp[0] += (rn - w.sc.lp[0]) * n_a;
        let tex = (w.sc.ph[0] * TAU).sin() * 0.5;
        w.sc.ph[0] = (w.sc.ph[0] + dt).rem_euclid(1.0);
        let n_gain = if noise_on { env_atk * 0.4 } else { tb * 0.65 };
        let exc = gt * tb * (0.65 + 0.35 * w.sc.lp[0])
            + gn * w.sc.lp[0] * n_gain
            + gx * env_atk * tex * 0.25;

        let (mut wl, mut wr) = (0.0f32, 0.0f32);
        let it =
            w.sc.re
                .iter_mut()
                .zip(&mut w.sc.im)
                .take(RESONATOR_BANDS)
                .enumerate();
        for (b, (re, im)) in it {
            let bg = c.v(12 + b, 0.0, 2.0, 0.0);
            if c.u.get(b).copied().unwrap_or(1) == 0 || bg <= 1e-5 {
                continue;
            }
            let semi = c.v(b, -24.0, 48.0, 0.0) + c.v(6 + b, -100.0, 100.0, 0.0) * 0.01;
            let fb = f0 * 2.0f32.powf(semi / 12.0);
            if fb >= sr * 0.46 || fb < 20.0 {
                continue;
            }
            let f_sc = (fb / f0).clamp(0.25, 8.0).powf(dec_sc * 0.5);
            let bd = (dec_s * (0.25 + 1.25 * c.v(18 + b, 0.0, 1.0, 0.5)) / f_sc).clamp(0.02, 12.0);
            let r = (-3.0 / (bd * sr * damp_t)).exp().clamp(0.90, 0.9997);
            let m = step_mode(re, im, TAU * fb / sr, r, exc * (1.0 - r).sqrt() * 2.2, 0.0);
            let s = m * bg * (1.0 + tilt * ((b as f32 - 2.5) * 0.25)).clamp(0.2, 2.0) * 0.45;
            let (gl, gr) = pan_lr((b as f32 / 2.5 - 1.0) * width);
            (wl, wr) = (wl + s * gl, wr + s * gr);
        }
        let dry = exc * (1.0 - mix) * 0.5;
        *frame = [soft_clip(dry + mix * wl), soft_clip(dry + mix * wr)];
    }
}
