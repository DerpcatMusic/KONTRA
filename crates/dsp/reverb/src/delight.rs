//! Dispersive dual-tank Spring A / Spring B reverb with combo EQ, bright switch,
//! and sagged bias tremolo.

use kontra_dsp_core::math::{fast_sin_cos_cycles_f32, fast_tanh_f32};
use kontra_dsp_core::{Biquad, DelayLine, Side, Smoother, flush_f32, peak, shelf};

const SMOOTH_TAU_S: f32 = 0.008;
const CHIRP_STAGES: usize = 24;
const MAX_STRETCH: usize = 3;
const MAX_SPRING_MS: f32 = 65.0;

/// Spring tank selection for [`ReverbDelight`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DelightType {
    /// Large 4-spring combo tank: deeper dispersion, warmer damping, longer tail.
    #[default]
    SpringA,
    /// Compact bright spring tank: tighter echoes, snappier dispersion, brighter tail.
    SpringB,
}

/// Parameters for [`ReverbDelight`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbDelightSettings {
    pub verb_on: bool,
    pub verb_type: DelightType,
    pub verb_volume: f32,
    pub volume: f32,
    pub bass_db: f32,
    pub treble_db: f32,
    pub bright: bool,
    pub trem_on: bool,
    pub trem_speed_hz: f32,
    pub trem_depth: f32,
    pub trem_sag: f32,
    pub mono: bool,
}

impl Default for ReverbDelightSettings {
    fn default() -> Self {
        Self {
            verb_on: true,
            verb_type: DelightType::SpringA,
            verb_volume: 0.45,
            volume: 1.0,
            bass_db: 0.0,
            treble_db: 0.0,
            bright: false,
            trem_on: false,
            trem_speed_hz: 4.5,
            trem_depth: 0.5,
            trem_sag: 0.25,
            mono: false,
        }
    }
}

#[derive(Clone, Copy)]
struct TankProfile {
    lengths_ms: [[f32; 2]; 2],
    stretch: usize,
    disp_a: f32,
    feedback: f32,
    lp_hz: f32,
    hp_hz: f32,
}

fn profile_for(kind: DelightType) -> TankProfile {
    match kind {
        DelightType::SpringA => TankProfile {
            lengths_ms: [[41.3, 53.7], [43.1, 56.3]],
            stretch: 3,
            disp_a: 0.72,
            feedback: 0.78,
            lp_hz: 3_600.0,
            hp_hz: 150.0,
        },
        DelightType::SpringB => TankProfile {
            lengths_ms: [[23.7, 31.9], [25.1, 33.7]],
            stretch: 2,
            disp_a: 0.62,
            feedback: 0.70,
            lp_hz: 6_400.0,
            hp_hz: 240.0,
        },
    }
}

/// Cascaded stretched 1st-order allpass dispersion chain + dual spring return lines.
struct SpringChannel {
    ap_x: [[f32; MAX_STRETCH]; CHIRP_STAGES],
    ap_y: [[f32; MAX_STRETCH]; CHIRP_STAGES],
    ap_pos: usize,
    lines: [DelayLine; 2],
    lp: [f32; 2],
    hp: [f32; 2],
}

impl SpringChannel {
    fn new(max_frames: usize) -> Self {
        Self {
            ap_x: [[0.0; MAX_STRETCH]; CHIRP_STAGES],
            ap_y: [[0.0; MAX_STRETCH]; CHIRP_STAGES],
            ap_pos: 0,
            lines: [DelayLine::new(max_frames), DelayLine::new(max_frames)],
            lp: [0.0; 2],
            hp: [0.0; 2],
        }
    }

    fn reset(&mut self) {
        self.ap_x = [[0.0; MAX_STRETCH]; CHIRP_STAGES];
        self.ap_y = [[0.0; MAX_STRETCH]; CHIRP_STAGES];
        self.ap_pos = 0;
        for line in &mut self.lines {
            line.reset();
        }
        self.lp = [0.0; 2];
        self.hp = [0.0; 2];
    }

    #[inline(always)]
    fn tick(&mut self, input: f32, a: f32, stretch: usize, fb: f32, lp_c: f32, hp_c: f32) -> f32 {
        let mut x = input;
        let idx = self.ap_pos % stretch;
        for (bx, by) in self.ap_x.iter_mut().zip(&mut self.ap_y) {
            let x_del = bx.get(idx).copied().unwrap_or(0.0);
            let y_del = by.get(idx).copied().unwrap_or(0.0);
            let y = flush_f32(-a * x + x_del + a * y_del);
            if let Some(slot) = bx.get_mut(idx) {
                *slot = x;
            }
            if let Some(slot) = by.get_mut(idx) {
                *slot = y;
            }
            x = y;
        }
        self.ap_pos = (idx + 1) % stretch;

        let d0 = self.lines[0].read_len();
        let d1 = self.lines[1].read_len();
        let mut outs = [d0, d1];
        for ((v, lp), hp) in outs.iter_mut().zip(&mut self.lp).zip(&mut self.hp) {
            *lp = flush_f32(*lp + (*v - *lp) * lp_c);
            *hp = flush_f32(*hp + (*lp - *hp) * hp_c);
            *v = *lp - *hp;
        }
        let fb0 = fast_tanh_f32(x + fb * (0.82 * outs[0] - 0.18 * outs[1]));
        let fb1 = fast_tanh_f32(x + fb * (0.82 * outs[1] + 0.18 * outs[0]));
        self.lines[0].push(flush_f32(fb0));
        self.lines[1].push(flush_f32(fb1));
        0.5 * (outs[0] + outs[1]) + 0.25 * x
    }
}

/// Dispersive Spring A / Spring B reverb with combo EQ, bright switch, and sagged tremolo.
pub struct ReverbDelight {
    s: ReverbDelightSettings,
    rate: u32,
    tanks: [SpringChannel; 2],
    disp_a: f32,
    stretch: usize,
    fb: f32,
    lp_c: f32,
    hp_c: f32,
    bass_eq: Biquad,
    treble_eq: Biquad,
    bright_eq: Biquad,
    verb_vol: Smoother,
    out_vol: Smoother,
    trem_depth: Smoother,
    verb_vol_target: f32,
    out_vol_target: f32,
    trem_depth_target: f32,
    trem_phase: f64,
    trem_step: f64,
    sag_env: f32,
    sag_att: f32,
    sag_rel: f32,
}

impl ReverbDelight {
    #[must_use]
    pub fn new(s: ReverbDelightSettings, rate: u32) -> Self {
        let rate = rate.max(8_000);
        let rate_f = rate as f32;
        let max_frames = (MAX_SPRING_MS * 0.001 * rate_f).ceil() as usize + 8;
        let verb_vol_target = if s.verb_on {
            s.verb_volume.clamp(0.0, 2.0)
        } else {
            0.0
        };
        let out_vol_target = s.volume.clamp(0.0, 2.0);
        let trem_depth_target = if s.trem_on {
            s.trem_depth.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let mut d = Self {
            s,
            rate,
            tanks: [
                SpringChannel::new(max_frames),
                SpringChannel::new(max_frames),
            ],
            disp_a: 0.72,
            stretch: 3,
            fb: 0.78,
            lp_c: 0.3,
            hp_c: 0.02,
            bass_eq: shelf(140.0, 0.0, 0.7, Side::Low, rate),
            treble_eq: shelf(3200.0, 0.0, 0.7, Side::High, rate),
            bright_eq: peak(4800.0, 0.85, 0.0, rate),
            verb_vol: Smoother::new(verb_vol_target, SMOOTH_TAU_S, rate_f),
            out_vol: Smoother::new(out_vol_target, SMOOTH_TAU_S, rate_f),
            trem_depth: Smoother::new(trem_depth_target, SMOOTH_TAU_S, rate_f),
            verb_vol_target,
            out_vol_target,
            trem_depth_target,
            trem_phase: 0.0,
            trem_step: f64::from(s.trem_speed_hz.clamp(0.0, 25.0)) / f64::from(rate_f),
            sag_env: 0.0,
            sag_att: 1.0 - (-1.0 / (0.008 * rate_f)).exp(),
            sag_rel: 1.0 - (-1.0 / (0.180 * rate_f)).exp(),
        };
        d.retune_tank();
        d.retune_eq();
        d
    }

    fn retune_tank(&mut self) {
        let p = profile_for(self.s.verb_type);
        let rate_f = self.rate as f32;
        let to_frames = |ms: f32| (ms * 0.001 * rate_f).round().max(4.0) as usize;
        for (tank, lens) in self.tanks.iter_mut().zip(p.lengths_ms) {
            tank.lines[0].set_len(to_frames(lens[0]));
            tank.lines[1].set_len(to_frames(lens[1]));
        }
        self.disp_a = p.disp_a;
        self.stretch = p.stretch;
        self.fb = p.feedback;
        self.lp_c = 1.0 - (-std::f32::consts::TAU * p.lp_hz / rate_f).exp();
        self.hp_c = 1.0 - (-std::f32::consts::TAU * p.hp_hz / rate_f).exp();
    }

    pub fn set(&mut self, s: ReverbDelightSettings) {
        if self.s == s {
            return;
        }
        let tank_dirty = self.s.verb_type != s.verb_type;
        self.s = s;
        if tank_dirty {
            self.retune_tank();
        }
        self.verb_vol_target = if s.verb_on {
            kontra_dsp_core::finite_clamp(s.verb_volume, 0.0, 2.0, 0.5)
        } else {
            0.0
        };
        self.out_vol_target = kontra_dsp_core::finite_clamp(s.volume, 0.0, 2.0, 0.5);
        self.trem_depth_target = if s.trem_on {
            kontra_dsp_core::finite_clamp(s.trem_depth, 0.0, 1.0, 0.0)
        } else {
            0.0
        };
        self.trem_step = f64::from(kontra_dsp_core::finite_clamp(
            s.trem_speed_hz,
            0.0,
            25.0,
            4.0,
        )) / f64::from(self.rate as f32);
        self.retune_eq();
    }

    pub fn set_verb_volume(&mut self, vol: f32) {
        self.s.verb_volume = vol;
        if self.s.verb_on {
            self.verb_vol_target = vol.clamp(0.0, 2.0);
        }
    }

    pub fn set_volume(&mut self, vol: f32) {
        self.s.volume = vol;
        self.out_vol_target = vol.clamp(0.0, 2.0);
    }

    pub fn set_trem_speed_hz(&mut self, hz: f32) {
        self.s.trem_speed_hz = hz;
        self.trem_step = f64::from(hz.clamp(0.0, 25.0)) / f64::from(self.rate as f32);
    }

    pub fn set_trem_depth(&mut self, depth: f32) {
        self.s.trem_depth = depth;
        if self.s.trem_on {
            self.trem_depth_target = depth.clamp(0.0, 1.0);
        }
    }

    fn retune_eq(&mut self) {
        self.bass_eq.retune(&shelf(
            140.0,
            self.s.bass_db.clamp(-15.0, 15.0),
            0.7,
            Side::Low,
            self.rate,
        ));
        self.treble_eq.retune(&shelf(
            3200.0,
            self.s.treble_db.clamp(-15.0, 15.0),
            0.7,
            Side::High,
            self.rate,
        ));
        self.bright_eq.retune(&peak(
            4800.0,
            0.85,
            if self.s.bright { 4.5 } else { 0.0 },
            self.rate,
        ));
    }

    pub fn reset(&mut self) {
        for tank in &mut self.tanks {
            tank.reset();
        }
        self.bass_eq.reset();
        self.treble_eq.reset();
        self.bright_eq.reset();
        self.verb_vol.snap(self.verb_vol_target);
        self.out_vol.snap(self.out_vol_target);
        self.trem_depth.snap(self.trem_depth_target);
        self.trem_phase = 0.0;
        self.sag_env = 0.0;
    }

    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let (a, stretch, fb, lp_c, hp_c) =
            (self.disp_a, self.stretch, self.fb, self.lp_c, self.hp_c);
        let sag_amt = kontra_dsp_core::finite_clamp(self.s.trem_sag, 0.0, 1.0, 0.0);
        for chunk in io.chunks_mut(64) {
            if self.s.mono {
                for f in chunk.iter_mut() {
                    let m = 0.5 * (f[0] + f[1]);
                    *f = [m, m];
                }
            }
            for frame in chunk.iter_mut() {
                let wl = self.tanks[0].tick(frame[0], a, stretch, fb, lp_c, hp_c);
                let wr = self.tanks[1].tick(frame[1], a, stretch, fb, lp_c, hp_c);
                let vv = self.verb_vol.tick(self.verb_vol_target);
                frame[0] = flush_f32(frame[0] + wl * vv);
                frame[1] = flush_f32(frame[1] + wr * vv);
            }
            self.bass_eq.process(chunk);
            self.treble_eq.process(chunk);
            if self.s.bright {
                self.bright_eq.process(chunk);
            }
            for frame in chunk.iter_mut() {
                let td = self.trem_depth.tick(self.trem_depth_target);
                let out = self.out_vol.tick(self.out_vol_target);
                let peak = frame[0].abs().max(frame[1].abs());
                let c = if peak > self.sag_env {
                    self.sag_att
                } else {
                    self.sag_rel
                };
                self.sag_env = flush_f32(self.sag_env + (peak - self.sag_env) * c);
                let trem_gain = if td > 1e-5 && self.trem_step > 0.0 {
                    let (_, cos_v) = fast_sin_cos_cycles_f32(self.trem_phase as f32);
                    let next = self.trem_phase + self.trem_step;
                    self.trem_phase = if next >= 1.0 { next - 1.0 } else { next };
                    let lfo = 0.5 * (1.0 - cos_v);
                    let sag_duck = 1.0 / (1.0 + 1.5 * sag_amt * self.sag_env);
                    (1.0 - td * lfo) * sag_duck
                } else {
                    1.0
                };
                frame[0] = flush_f32(frame[0] * trem_gain * out);
                frame[1] = flush_f32(frame[1] * trem_gain * out);
                if self.s.mono {
                    let m = 0.5 * (frame[0] + frame[1]);
                    *frame = [m, m];
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_a_and_spring_b_have_distinct_dispersive_responses() {
        let run = |kind| {
            let mut d = ReverbDelight::new(
                ReverbDelightSettings {
                    verb_type: kind,
                    verb_volume: 1.0,
                    ..ReverbDelightSettings::default()
                },
                48_000,
            );
            let mut io = vec![[0.0f32; 2]; 4096];
            io[0] = [1.0, 1.0];
            d.process(&mut io);
            io
        };
        let a = run(DelightType::SpringA);
        let b = run(DelightType::SpringB);
        let tail_a: f32 = a[64..].iter().map(|f| f[0] * f[0]).sum();
        let tail_b: f32 = b[64..].iter().map(|f| f[0] * f[0]).sum();
        let diff: f32 = a[64..]
            .iter()
            .zip(&b[64..])
            .map(|(x, y)| (x[0] - y[0]).abs())
            .sum();
        assert!(tail_a > 0.05 && tail_b > 0.05, "both springs ring");
        assert!(
            diff > 1.0,
            "Spring A and Spring B must differ measurably: {diff}"
        );
    }

    #[test]
    fn satisfies_dsp_contract() {
        kontra_dsp_core::contract::assert_block_invariant_and_finite(
            "ReverbDelight",
            || ReverbDelight::new(ReverbDelightSettings::default(), 48_000),
            1024,
            1e-5,
        );
    }
}
