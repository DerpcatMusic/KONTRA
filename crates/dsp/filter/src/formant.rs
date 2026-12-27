//! A vowel formant filter: three resonant band-passes in parallel, their
//! centres, radii and levels read from a vowel table by `talk` and scaled by
//! `size` and `sharp`. Each band is `g(1 − z⁻²)/((1 + g) − 2cos(ω)z⁻¹ + (1 − g)z⁻²)`
//! with `g = sin(ω)(1 − r)`.

use kontra_dsp_core::{finite_clamp, flush};

#[rustfmt::skip]
const HZ: [[f32; 3]; 10] = [
    [233., 326., 1914.], [317., 451., 2270.], [726., 1190., 2383.],
    [429., 1920., 2987.], [370., 2578., 4731.],
    [247., 698., 2055.], [165., 830., 2082.], [632., 1095., 2463.],
    [695., 1760., 2470.], [165., 2160., 3235.],
];
#[rustfmt::skip]
const RADII: [[f32; 3]; 10] = [
    [0.9039, 0.9233, 0.9785], [0.9039, 0.9233, 0.9339], [0.9436, 0.9613, 0.9132],
    [0.9573, 0.9573, 0.9556], [0.9436, 0.9706, 0.9666],
    [0.9039, 0.9233, 0.9785], [0.9039, 0.9233, 0.9344], [0.9436, 0.9613, 0.9132],
    [0.9573, 0.9573, 0.9556], [0.9436, 0.973, 0.975],
];
#[rustfmt::skip]
const LEVELS: [[f32; 3]; 10] = [
    [0.44669, 0.044976, 0.029107], [0.21727, 0.27102, 0.10339], [0.5176, 0.4384, 0.3303],
    [0.56235, 0.71781, 0.37498], [0.45, 0.6675, 0.5295],
    [0.153, 0.2353, 0.3523], [0.11831, 0.38681, 0.5389], [0.25792, 0.69024, 0.58885],
    [0.40272, 0.68783, 0.77625], [0.16481, 0.63096, 0.56235],
];

/// Which five vowels of the table `talk` sweeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VowelSet {
    First,
    Second,
}

/// Knobs 0..=1; `set` picks the five vowels `talk` sweeps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vowels {
    pub talk: f32,
    pub sharp: f32,
    pub size: f32,
    pub set: VowelSet,
}

type Bands = [[f64; 3]; 3];

/// Band-pass biquad specialized for `b1 = 0` and `b2 = -b0`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Band {
    b0: f64,
    a1: f64,
    a2: f64,
    z: [[f64; 2]; 2],
}

impl Band {
    #[inline]
    fn coeffs([w, r, level]: [f64; 3]) -> (f64, f64, f64) {
        let (sin_w, cos_w) = w.sin_cos();
        let g = sin_w * (1.0 - r);
        let inv_a0 = 1.0 / (1.0 + g);
        (
            g * inv_a0 * level,
            -2.0 * cos_w * inv_a0,
            (1.0 - g) * inv_a0,
        )
    }

    fn new(p: [f64; 3]) -> Self {
        let (b0, a1, a2) = Self::coeffs(p);
        Self {
            b0,
            a1,
            a2,
            z: [[0.0; 2]; 2],
        }
    }

    #[inline]
    fn retune(&mut self, p: [f64; 3]) {
        (self.b0, self.a1, self.a2) = Self::coeffs(p);
    }

    fn is_silent(&self) -> bool {
        self.z.iter().flatten().all(|v| v.abs() < 1e-10)
    }
}

fn targets(v: Vowels, rate: u32) -> Bands {
    let [talk, sharp, size] = [v.talk, v.sharp, v.size].map(|x| finite_clamp(x, 0.0, 1.0, 0.5));
    let at = (match v.set {
        VowelSet::First => 0.0,
        VowelSet::Second => 5.0,
    } + 4.0 * talk)
        .min(9.0);
    let row = at as usize;
    let t = at - row as f32;
    let read = |table: &[[f32; 3]; 10], band: usize| {
        let a = table.get(row).and_then(|r| r.get(band)).copied();
        let b = table.get(row + 1).and_then(|r| r.get(band)).copied();
        match (a, b) {
            (Some(a), Some(b)) => a + (b - a) * t,
            (a, _) => a.unwrap_or(0.0),
        }
    };
    let sharpness = (2.0 - sharp) * sharp;
    let radius = 0.9 + 0.1 * sharpness;
    let level = (1.0 + sharpness * sharpness) * 5.0;
    let scale = std::f32::consts::TAU / rate.max(1) as f32 * (size + size.max(0.5));
    [0, 1, 2].map(|band| {
        let w = f64::from(read(&HZ, band) * scale).clamp(0.0, 0.99 * std::f64::consts::PI);
        let r = f64::from(read(&RADII, band) * radius).clamp(0.0, 0.9995);
        [w, r, f64::from(read(&LEVELS, band) * level)]
    })
}

/// A stereo formant filter with its band states and glide.
#[derive(Clone, Debug, PartialEq)]
pub struct Formant {
    bands: [Band; 3],
    now: Bands,
    target: Bands,
    step: Bands,
    left: u32,
    glide: u32,
    phase: u32,
}

impl Formant {
    #[must_use]
    pub fn new(v: Vowels, rate: u32) -> Self {
        let now = targets(v, rate);
        let ticks = (0.015 * rate as f32 / 32.0).round().max(1.0) as u32;
        Self {
            bands: now.map(Band::new),
            now,
            target: now,
            step: [[0.0; 3]; 3],
            left: 0,
            glide: ticks * 32,
            phase: 0,
        }
    }

    pub fn set(&mut self, v: Vowels, rate: u32) {
        let target = targets(v, rate);
        if target == self.target {
            return;
        }
        let inv_frames = 1.0 / f64::from(self.glide);
        for ((s, t), n) in self.step.iter_mut().zip(&target).zip(&self.now) {
            for ((s, t), n) in s.iter_mut().zip(t).zip(n) {
                *s = (t - n) * inv_frames;
            }
        }
        (self.target, self.left, self.phase) = (target, self.glide, 0);
    }

    pub fn process(&mut self, mut io: &mut [[f32; 2]]) {
        while self.left > 0 && !io.is_empty() {
            if self.phase == 0 {
                let n = self.left.min(4);
                self.left -= n;
                if self.left == 0 {
                    self.now = self.target;
                } else {
                    let nf = f64::from(n);
                    for (now, step) in self.now.iter_mut().zip(&self.step) {
                        for (x, s) in now.iter_mut().zip(step) {
                            *x += s * nf;
                        }
                    }
                }
                for (b, now) in self.bands.iter_mut().zip(self.now) {
                    b.retune(now);
                }
                self.phase = n;
            }
            let (chunk, rest) = io.split_at_mut((self.phase as usize).min(io.len()));
            self.phase -= chunk.len() as u32;
            self.run(chunk);
            io = rest;
        }
        self.run(io);
    }

    fn run(&mut self, io: &mut [[f32; 2]]) {
        if io.is_empty() {
            return;
        }
        let [b0, b1, b2] = &mut self.bands;
        let (c0_b0, c0_a1, c0_a2) = (b0.b0, b0.a1, b0.a2);
        let (c1_b0, c1_a1, c1_a2) = (b1.b0, b1.a1, b1.a2);
        let (c2_b0, c2_a1, c2_a2) = (b2.b0, b2.a1, b2.a2);
        let [[mut z0_1l, mut z0_2l], [mut z0_1r, mut z0_2r]] = b0.z;
        let [[mut z1_1l, mut z1_2l], [mut z1_1r, mut z1_2r]] = b1.z;
        let [[mut z2_1l, mut z2_2l], [mut z2_1r, mut z2_2r]] = b2.z;
        for frame in io {
            let xl = f64::from(kontra_dsp_core::flush_f32(frame[0]));
            let xr = f64::from(kontra_dsp_core::flush_f32(frame[1]));

            let b0xl = c0_b0.algebraic_mul(xl);
            let b0xr = c0_b0.algebraic_mul(xr);
            let l0 = b0xl + z0_1l;
            let r0 = b0xr + z0_1r;
            z0_1l = z0_2l - c0_a1.algebraic_mul(l0);
            z0_1r = z0_2r - c0_a1.algebraic_mul(r0);
            z0_2l = -b0xl - c0_a2.algebraic_mul(l0);
            z0_2r = -b0xr - c0_a2.algebraic_mul(r0);

            let b1xl = c1_b0.algebraic_mul(xl);
            let b1xr = c1_b0.algebraic_mul(xr);
            let l1 = b1xl + z1_1l;
            let r1 = b1xr + z1_1r;
            z1_1l = z1_2l - c1_a1.algebraic_mul(l1);
            z1_1r = z1_2r - c1_a1.algebraic_mul(r1);
            z1_2l = -b1xl - c1_a2.algebraic_mul(l1);
            z1_2r = -b1xr - c1_a2.algebraic_mul(r1);

            let b2xl = c2_b0.algebraic_mul(xl);
            let b2xr = c2_b0.algebraic_mul(xr);
            let l2 = b2xl + z2_1l;
            let r2 = b2xr + z2_1r;
            z2_1l = z2_2l - c2_a1.algebraic_mul(l2);
            z2_1r = z2_2r - c2_a1.algebraic_mul(r2);
            z2_2l = -b2xl - c2_a2.algebraic_mul(l2);
            z2_2r = -b2xr - c2_a2.algebraic_mul(r2);

            frame[0] = (l0 + l1 + l2) as f32;
            frame[1] = (r0 + r1 + r2) as f32;
        }
        b0.z = [[z0_1l, z0_2l], [z0_1r, z0_2r]];
        b1.z = [[z1_1l, z1_2l], [z1_1r, z1_2r]];
        b2.z = [[z2_1l, z2_2l], [z2_1r, z2_2r]];
        for b in &mut self.bands {
            flush(b.z.as_flattened_mut());
        }
    }

    #[must_use]
    pub fn is_silent(&self) -> bool {
        self.bands.iter().all(Band::is_silent)
    }
}
