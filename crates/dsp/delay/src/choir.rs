//! [`CHOIR_VOICES`] swept stereo delay lines that feed back into one
use crate::{fract, sine};
use kontra_dsp_core::{Biquad, Section, bilinear};
use moose_dsp::time::coeff;
pub const CHOIR_VOICES: usize = 7;
const V: usize = CHOIR_VOICES;
pub const CHOIR_MAX_S: f32 = 0.5;
const GLIDE_S: f32 = 0.015;
const SETTLE: f32 = 12.0;
type Row = [f32; V];
#[derive(Debug, Clone, Copy)]
struct Live {
    rest: Row,
    swing: Row,
    turn: [Row; 2],
    gain: f32,
}
impl Live {
    #[inline]
    fn settled_at(&self, other: &Self) -> bool {
        let eq_f32 =
            |a: f32, b: f32| a.to_bits() == b.to_bits() && a.to_bits() != (-0.0f32).to_bits();
        let eq_row = |a: &Row, b: &Row| a.iter().zip(b).all(|(&x, &y)| eq_f32(x, y));
        eq_row(&self.rest, &other.rest)
            && eq_row(&self.swing, &other.swing)
            && eq_row(&self.turn[0], &other.turn[0])
            && eq_row(&self.turn[1], &other.turn[1])
            && eq_f32(self.gain, other.gain)
    }
}
#[inline(always)]
fn at(r: &Row, v: usize) -> f32 {
    r.get(v).copied().unwrap_or(0.0)
}
#[inline(always)]
fn row(f: impl FnMut(usize) -> f32) -> Row {
    std::array::from_fn(f)
}
fn compute_aim(s: &ChoirSettings, rate: f32) -> Live {
    Live {
        rest: s.delay_s.map(|d| d * rate),
        swing: s.swing_s.map(|d| d * rate),
        turn: [f32::cos, f32::sin].map(|f| row(|v| at(&s.level, v) * f(at(&s.angle, v)))),
        gain: s.gain,
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChoirSettings {
    pub delay_s: Row,
    pub swing_s: Row,
    pub lfo_hz: Row,
    pub start: Row,
    pub bend: Row,
    pub wobble_hz: Row,
    pub wobble: Row,
    pub smooth_hz: Row,
    pub filter: [Section; V],
    pub loop_gain: Row,
    pub scatter: Row,
    pub sign: f32,
    pub input: f32,
    pub level: Row,
    pub angle: Row,
    pub bus: Section,
    pub gain: f32,
}
#[derive(Debug)]
pub struct Choir {
    s: ChoirSettings,
    rate: f32,
    ring: Box<[[f32; 2]]>,
    len: usize,
    at: usize,
    live: Option<Live>,
    aim: Live,
    glide: f32,
    mix: [Row; V],
    mix_aim: [Row; V],
    mix_left: u32,
    alpha: Row,
    step: [[f64; V]; 2],
    cycle: [[f64; V]; 2],
    sweep: Row,
    read: [Row; 2],
    c: [Row; 5],
    z: [[Row; 2]; 2],
    bus: Biquad,
    written: f32,
}
impl Choir {
    #[must_use]
    pub fn new(s: ChoirSettings, rate: u32) -> Self {
        let len = ((CHOIR_MAX_S * rate as f32) as usize + 8).next_power_of_two();
        let rate_f = rate as f32;
        let aim = compute_aim(&s, rate_f);
        let mut c = Self {
            s,
            rate: rate_f,
            ring: vec![[0.0; 2]; len * V].into(),
            len,
            at: 0,
            live: None,
            aim,
            glide: coeff(GLIDE_S * rate_f),
            mix: [[0.0; V]; V],
            mix_aim: [[0.0; V]; V],
            mix_left: 0,
            alpha: [0.0; V],
            step: [[0.0; V]; 2],
            cycle: [[0.0; V]; 2],
            sweep: [0.0; V],
            read: [[0.0; V]; 2],
            c: [[0.0; V]; 5],
            z: [[[0.0; V]; 2]; 2],
            bus: Biquad::analog(s.bus, rate),
            written: 0.0,
        };
        c.set(s);
        c
    }
    pub fn set(&mut self, s: ChoirSettings) {
        self.s = s;
        let rate = self.rate as u32;
        self.aim = compute_aim(&s, self.rate);
        self.mix_aim = std::array::from_fn(|i| {
            row(|k| s.sign * at(&s.loop_gain, i) * at(&s.scatter, (k + V - i) % V))
        });
        match self.live {
            None => (self.mix, self.mix_left) = (self.mix_aim, 0),
            Some(_) => self.mix_left = (SETTLE * GLIDE_S * self.rate) as u32,
        }
        self.alpha = s
            .smooth_hz
            .map(|hz| (-std::f32::consts::TAU * hz / self.rate).exp());
        self.step = [s.lfo_hz, s.wobble_hz].map(|r| r.map(|hz| f64::from(hz / self.rate)));
        let filters = s.filter.map(|f| bilinear(f, rate));
        self.c = std::array::from_fn(|k| {
            let k = if k < 3 { k } else { k + 1 };
            row(|v| {
                let f = filters.get(v).copied().unwrap_or_default();
                (f.get(k).copied().unwrap_or(0.0) / f.get(3).copied().unwrap_or(1.0)) as f32
            })
        });
        self.bus.retune(&Biquad::analog(s.bus, rate));
    }
    #[must_use]
    pub fn memory(&self) -> usize {
        self.len
    }
    #[must_use]
    pub fn written(&self) -> f32 {
        self.written
    }
    pub fn idle(&mut self, frames: usize) {
        self.live = Some(self.aim);
        (self.mix, self.mix_left) = (self.mix_aim, 0);
        self.at = (self.at + frames) & (self.len - 1);
        for (cycle, step) in self.cycle.iter_mut().zip(&self.step) {
            for (c, s) in cycle.iter_mut().zip(step) {
                *c = fract(*c + s * frames as f64);
            }
        }
        self.sweep = self.shape();
    }
    #[inline(always)]
    fn shape(&self) -> Row {
        let s = &self.s;
        let [p1, p2] = &self.cycle;
        row(|v| {
            let phase = fract(p1.get(v).copied().unwrap_or(0.0) + f64::from(at(&s.start, v)));
            let u = 1.0 - (1.0 - 2.0 * phase).abs() as f32;
            let bend = at(&s.bend, v);
            let wobble = at(&s.wobble, v);
            let cos = match wobble == 0.0 {
                true => 0.0,
                false => {
                    let p = p2.get(v).copied().unwrap_or(0.0);
                    (1.0 - 0.5 * sine(p + 0.25) as f32) * wobble
                }
            };
            (1.0 - bend) * u + bend * u * u + cos
        })
    }
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        let s = self.s;
        let aim = self.aim;
        let mut live = self.live.unwrap_or(aim);
        let live_settled = live.settled_at(&aim);
        let mut state = kontra_dsp_core::simd::fx::ChoirBlockState {
            ring: &mut self.ring,
            len: self.len,
            at: &mut self.at,
            mix: &mut self.mix,
            mix_aim: &self.mix_aim,
            mix_left: &mut self.mix_left,
            rest: &mut live.rest,
            swing: &mut live.swing,
            turn: &mut live.turn,
            gain: &mut live.gain,
            aim_rest: aim.rest,
            aim_swing: aim.swing,
            aim_turn: aim.turn,
            aim_gain: aim.gain,
            live_settled,
            glide: self.glide,
            sign: s.sign,
            input: s.input,
            start: s.start,
            bend: s.bend,
            wobble: s.wobble,
            alpha: self.alpha,
            step: self.step,
            cycle: &mut self.cycle,
            sweep: &mut self.sweep,
            read: &mut self.read,
            c: self.c,
            z: &mut self.z,
            bus: &mut self.bus,
        };
        self.written = kontra_dsp_core::simd::fx::choir_voices_block(&mut state, io);
        self.live = Some(live);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_back_at_its_rest_delay_and_feeds_back_through_the_circulant() {
        let flat = Section {
            hz: 1000.0,
            num: [1.0, 1.0, 1.0],
            den: [1.0, 1.0, 1.0],
        };
        let mut level = [0.0; V];
        level[0] = 1.0;
        let s = ChoirSettings {
            // Line 1 is half as long as the others.
            delay_s: [0.01, 0.005, 0.01, 0.01, 0.01, 0.01, 0.01],
            swing_s: [0.0; V],
            lfo_hz: [0.0; V],
            start: [0.0; V],
            bend: [0.0; V],
            wobble_hz: [0.0; V],
            wobble: [0.0; V],
            smooth_hz: [f32::INFINITY; V],
            filter: [flat; V],
            loop_gain: [0.5; V],
            // Line 0 takes line 1's read only.
            scatter: [0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            sign: 1.0,
            input: 1.0,
            level,
            angle: [0.0; V],
            bus: flat,
            gain: 1.0,
        };
        let mut c = Choir::new(s, 48_000);
        let mut io = vec![[0.0f32; 2]; 1200];
        io[0] = [1.0, 0.0];
        c.process(&mut io);
        // Straight through; line 1's read fed back into line 0 at half
        // (240 frames); line 0's own read (480); then both again (720).
        let left: Vec<_> = io.iter().map(|f| f[0]).collect();
        for (at, v) in [(0, 1.0), (240, 0.5), (480, 1.0), (720, 0.75)] {
            assert!((left[at] - v).abs() < 1e-5, "{at}: {}", left[at]);
        }
        let rest: f32 = left.iter().map(|v| v.abs()).sum::<f32>() - 3.25;
        assert!(rest.abs() < 1e-4, "{rest}");

        // A knob glides: the gain set to nothing is still there a frame on.
        c.idle(c.memory());
        c.set(ChoirSettings { gain: 0.0, ..s });
        let mut one = [[1.0f32, 0.0]];
        c.process(&mut one);
        assert!(one[0][0] > 0.99, "{}", one[0][0]);

        // Woken, a slowly rounded sweep stands where its clock does.
        c.set(ChoirSettings {
            lfo_hz: [1.0; V],
            smooth_hz: [0.01; V],
            ..s
        });
        c.idle(12_000);
        assert!((c.sweep[0] - 0.5).abs() < 1e-3, "{}", c.sweep[0]);
    }
}
