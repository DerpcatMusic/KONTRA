//! Amplitude envelope: attack, hold, decay, sustain, release.
//!
//! Every moving stage is one segment of a fixed length shaped
//! `expm1(k·t)/expm1(k)` over t in 0..=1, one multiply per frame, reaching its
//! target exactly at the end. Formats choose k (0 is linear), and a lag: an
//! attack stays silent that many frames and then runs in the frames left, so
//! full level still comes on time. Without an attack there is no lag.

/// Envelope settings in frames and linear gain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ahdsr {
    pub attack: u32,
    pub hold: u32,
    pub decay: u32,
    pub sustain: f32,
    pub release: u32,
    pub attack_shape: f32,
    pub decay_shape: f32,
    pub release_shape: f32,
    pub lag: u32,
    pub delay: u32,
    pub release_delay: u32,
    pub floor: f32,
    pub depth: f32,
    pub one_shot: bool,
}
impl Ahdsr {
    pub const GATE: Self = Self {
        attack: 0,
        hold: 0,
        decay: 0,
        sustain: 1.0,
        release: 64,
        attack_shape: 0.0,
        decay_shape: 0.0,
        release_shape: 0.0,
        lag: 0,
        delay: 0,
        release_delay: 0,
        floor: 0.0,
        depth: 1.0,
        one_shot: false,
    };
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Delay(u32),
    Attack,
    RetriggerAttack,
    Hold(u32),
    Decay,
    Sustain,
    SustainGlide,
    ReleaseDelay(u32),
    Release,
    Off,
}
#[derive(Clone, Copy, Debug)]
struct Segment {
    from: f32,
    to: f32,
    scale: f64,
    state: f64,
    step: f64,
    left: u32,
}
impl Segment {
    const IDLE: Self = Self {
        from: 0.0,
        to: 0.0,
        scale: 0.0,
        state: 1.0,
        step: 1.0,
        left: 0,
    };
    fn new(from: f32, to: f32, frames: u32, shape: f32) -> Self {
        let k = if shape.abs() < 1e-6 {
            1e-6
        } else {
            f64::from(shape)
        };
        Self {
            from,
            to,
            scale: f64::from(to - from) / k.exp_m1(),
            state: 1.0,
            step: (k / f64::from(frames.max(1))).exp(),
            left: frames,
        }
    }
    fn next(&mut self) -> (f32, bool) {
        self.left = self.left.saturating_sub(1);
        if self.left == 0 {
            return (self.to, true);
        }
        self.state *= self.step;
        (
            (f64::from(self.from) + self.scale * (self.state - 1.0)) as f32,
            false,
        )
    }
}
/// A running amplitude envelope: one gain per frame.
#[derive(Clone, Copy, Debug)]
pub struct Envelope {
    settings: Ahdsr,
    stage: Stage,
    level: f32,
    segment: Segment,
    wait: u32,
}
const SUSTAIN_GLIDE_FRAMES: u32 = 64;
#[inline]
fn effective_lag(s: Ahdsr) -> u32 {
    if s.attack > s.lag { s.lag } else { 0 }
}
#[inline]
fn rescale_left(left: u32, new_total: u32, old_total: u32) -> u32 {
    ((f64::from(left) * f64::from(new_total) / f64::from(old_total.max(1))).round() as u32).max(1)
}
#[inline]
fn resize_left(left: u32, new: u32, old: u32) -> u32 {
    new.saturating_sub(old.saturating_sub(left))
}

macro_rules! drive_envelope {
    ($self:expr, $total:expr,
     off: |$w_off:ident| $on_off:expr,
     delay: |$w_del:ident, $t_del:ident| $on_delay:expr,
     constant: |$w_c:ident, $t_c:ident, $e_c:ident| $on_const:expr,
     geom: |$w_g:ident, $n_g:ident, $base:ident, $scale:ident, $step:ident, $state:ident| $on_geom:expr,
     single: |$w_s:ident, $e_s:ident| $on_single:expr $(,)?) => {{
        let total: usize = $total;
        let mut written = 0;
        while written < total {
            let s = &$self.settings;
            let rem_len = total - written;
            match $self.stage {
                Stage::Off => {
                    std::hint::cold_path();
                    let $w_off = written;
                    return ($on_off, true);
                }
                Stage::Delay(left) => {
                    let $t_del = (left as usize).min(rem_len);
                    let $w_del = written;
                    $on_delay;
                    written += $t_del;
                    match left - $t_del as u32 {
                        0 => $self.enter_attack(),
                        rem => $self.stage = Stage::Delay(rem),
                    }
                }
                Stage::Attack if $self.wait > 0 => {
                    let $t_c = ($self.wait as usize).min(rem_len);
                    let ($w_c, $e_c) = (written, s.floor + s.depth * $self.level);
                    $on_const;
                    written += $t_c;
                    $self.wait -= $t_c as u32;
                }
                Stage::Sustain if $self.wait == 0 => {
                    $self.level = s.sustain;
                    let ($w_c, $t_c, $e_c) = (written, rem_len, s.floor + s.depth * s.sustain);
                    $on_const;
                    written += rem_len;
                }
                Stage::Hold(left) if $self.wait == 0 => {
                    let $t_c = (left as usize).min(rem_len);
                    $self.level = 1.0;
                    let ($w_c, $e_c) = (written, s.floor + s.depth);
                    $on_const;
                    written += $t_c;
                    match left - $t_c as u32 {
                        0 => $self.enter_decay(),
                        rem => $self.stage = Stage::Hold(rem),
                    }
                }
                Stage::ReleaseDelay(left) => {
                    let $t_c = (left as usize).min(rem_len);
                    let ($w_c, $e_c) = (written, $self.level);
                    $on_const;
                    written += $t_c;
                    match left - $t_c as u32 {
                        0 => $self.start_release(),
                        rem => $self.stage = Stage::ReleaseDelay(rem),
                    }
                }
                Stage::Attack
                | Stage::Decay
                | Stage::SustainGlide
                | Stage::Release
                | Stage::RetriggerAttack
                    if ($self.stage == Stage::Release || $self.wait == 0)
                        && $self.segment.left > 1 =>
                {
                    let $n_g = (($self.segment.left - 1) as usize).min(rem_len);
                    let direct = matches!($self.stage, Stage::Release | Stage::RetriggerAttack);
                    let seg = &mut $self.segment;
                    let ($base, $scale) = if direct {
                        (f64::from(seg.from) - seg.scale, seg.scale)
                    } else {
                        (
                            f64::from(s.floor)
                                + f64::from(s.depth) * (f64::from(seg.from) - seg.scale),
                            f64::from(s.depth) * seg.scale,
                        )
                    };
                    let $step = seg.step;
                    let mut st = seg.state;
                    let $state = &mut st;
                    let $w_g = written;
                    $on_geom;
                    seg.state = st;
                    seg.left -= $n_g as u32;
                    $self.level = if direct {
                        ($base + $scale * st) as f32
                    } else {
                        (f64::from(seg.from) + seg.scale * (st - 1.0)) as f32
                    };
                    written += $n_g;
                }
                _ => {
                    std::hint::cold_path();
                    let $e_s = $self.tick();
                    let $w_s = written;
                    $on_single;
                    written += 1;
                    if $self.stage == Stage::Off {
                        return (written, true);
                    }
                }
            }
        }
        (written, $self.stage == Stage::Off)
    }};
}

impl Envelope {
    /// Starts an envelope at its attack. Times in `settings` are frames. When
    /// `attack > lag`, `lag` silent frames precede the curve so full level still
    /// lands on time; when `0 < attack <= lag`, the curve runs without lag so
    /// sub-millisecond attacks are not crushed into silence plus a 1-frame step.
    pub fn new(settings: Ahdsr) -> Self {
        let mut env = Self {
            settings,
            stage: Stage::Attack,
            level: 0.0,
            segment: Segment::IDLE,
            wait: 0,
        };
        env.begin();
        env
    }

    fn begin(&mut self) {
        match self.settings.delay {
            0 => self.enter_attack(),
            delay => self.stage = Stage::Delay(delay),
        }
    }

    /// Updates envelope parameters smoothly from the current level without clicks.
    pub fn update_params(&mut self, settings: Ahdsr) {
        if self.settings == settings {
            return;
        }
        let old = self.settings;
        self.settings = settings;
        match self.stage {
            Stage::Delay(left) => match resize_left(left, settings.delay, old.delay) {
                0 => self.enter_attack(),
                left => self.stage = Stage::Delay(left),
            },
            Stage::Attack | Stage::RetriggerAttack if settings.attack == 0 => {
                self.wait = 0;
                self.level = 1.0;
                self.enter_after_attack();
            }
            Stage::Attack => {
                let new_lag = effective_lag(settings);
                let new_total = settings.attack.saturating_sub(new_lag).max(1);
                let frames = if self.wait > 0 {
                    self.wait = self.wait.min(new_lag);
                    new_total
                } else {
                    let old_total = old.attack.saturating_sub(effective_lag(old)).max(1);
                    rescale_left(self.segment.left, new_total, old_total)
                };
                self.segment = Segment::new(self.level, 1.0, frames, settings.attack_shape);
            }
            Stage::RetriggerAttack => {
                let frames = rescale_left(self.segment.left, settings.attack.max(1), old.attack);
                let peak_gain = settings.floor + settings.depth;
                self.segment = Segment::new(self.level, peak_gain, frames, settings.attack_shape);
            }
            Stage::Hold(left) => match resize_left(left, settings.hold, old.hold) {
                0 => self.enter_decay(),
                left => self.stage = Stage::Hold(left),
            },
            Stage::Decay => {
                let target = if settings.one_shot {
                    0.0
                } else {
                    settings.sustain
                };
                if settings.decay == 0 {
                    self.finish_decay(target, settings.one_shot);
                } else {
                    let frames = rescale_left(self.segment.left, settings.decay, old.decay);
                    self.segment = Segment::new(self.level, target, frames, settings.decay_shape);
                }
            }
            Stage::Sustain | Stage::SustainGlide => {
                if settings.one_shot {
                    self.enter_decay();
                } else if (self.stage == Stage::Sustain
                    && (settings.sustain - self.level).abs() > 1e-6)
                    || (self.stage == Stage::SustainGlide && settings.sustain != old.sustain)
                {
                    self.segment =
                        Segment::new(self.level, settings.sustain, SUSTAIN_GLIDE_FRAMES, 0.0);
                    self.stage = Stage::SustainGlide;
                }
            }
            Stage::ReleaseDelay(left) => {
                match resize_left(left, settings.release_delay, old.release_delay) {
                    0 => self.start_release(),
                    left => self.stage = Stage::ReleaseDelay(left),
                }
            }
            Stage::Release
                if settings.release != old.release
                    || settings.release_shape != old.release_shape =>
            {
                let frames = rescale_left(self.segment.left, settings.release.max(1), old.release);
                self.segment = Segment::new(self.level, 0.0, frames, settings.release_shape);
            }
            Stage::Release | Stage::Off => {}
        }
    }

    #[inline(never)]
    fn enter_attack(&mut self) {
        let s = self.settings;
        if s.attack == 0 {
            self.level = 1.0;
            self.enter_after_attack();
        } else {
            self.wait = effective_lag(s);
            self.segment = Segment::new(0.0, 1.0, s.attack - self.wait, s.attack_shape);
            self.stage = Stage::Attack;
        }
    }

    fn enter_after_attack(&mut self) {
        if self.settings.hold > 0 {
            self.stage = Stage::Hold(self.settings.hold);
        } else {
            self.enter_decay();
        }
    }

    fn finish_decay(&mut self, target: f32, one_shot: bool) {
        self.level = target;
        self.stage = if one_shot { Stage::Off } else { Stage::Sustain };
    }

    #[inline(never)]
    fn enter_decay(&mut self) {
        let s = self.settings;
        let target = if s.one_shot { 0.0 } else { s.sustain };
        if s.decay == 0 || (!s.one_shot && s.sustain >= 1.0) {
            self.finish_decay(target, s.one_shot);
        } else {
            self.segment = Segment::new(self.level, target, s.decay, s.decay_shape);
            self.stage = Stage::Decay;
        }
    }

    pub(crate) fn stage_name(&self) -> &'static str {
        match self.stage {
            Stage::Delay(_) => "delay",
            Stage::Attack | Stage::RetriggerAttack => "attack",
            Stage::Hold(_) => "hold",
            Stage::Decay => "decay",
            Stage::Sustain | Stage::SustainGlide => "sustain",
            Stage::ReleaseDelay(_) | Stage::Release => "release",
            Stage::Off => "off",
        }
    }
    pub fn set_release(&mut self, frames: u32) {
        self.settings.release = frames;
    }
    pub fn release(&mut self) {
        if !self.settings.one_shot {
            self.force_release();
        }
    }
    pub fn retrigger(&mut self, settings: Ahdsr) {
        let current_gain = self.output_gain();
        self.settings = settings;
        self.wait = 0;
        if current_gain <= 1e-4 {
            self.level = 0.0;
            self.begin();
            return;
        }
        if settings.attack == 0 {
            self.level = 1.0;
            self.enter_after_attack();
        } else if settings.depth.abs() > 1e-6 && current_gain >= settings.floor {
            let from_level = ((current_gain - settings.floor) / settings.depth).clamp(0.0, 1.0);
            self.level = from_level;
            self.segment = Segment::new(from_level, 1.0, settings.attack, settings.attack_shape);
            self.stage = Stage::Attack;
        } else {
            let peak_gain = settings.floor + settings.depth;
            self.level = current_gain;
            self.segment = Segment::new(
                current_gain,
                peak_gain,
                settings.attack,
                settings.attack_shape,
            );
            self.stage = Stage::RetriggerAttack;
        }
    }
    #[inline(never)]
    fn start_release(&mut self) {
        let s = self.settings;
        self.wait = 0;
        self.segment = Segment::new(self.level, 0.0, s.release.max(1), s.release_shape);
        self.stage = Stage::Release;
    }
    pub(crate) fn force_release(&mut self) {
        if matches!(
            self.stage,
            Stage::Off | Stage::Release | Stage::ReleaseDelay(_)
        ) {
            return;
        }
        if matches!(self.stage, Stage::Delay(_)) {
            (self.wait, self.level, self.stage) = (0, 0.0, Stage::Off);
            return;
        }
        let s = self.settings;
        self.level = self.output_gain();
        self.wait = 0;
        if s.release_delay > 0 {
            self.stage = Stage::ReleaseDelay(s.release_delay);
        } else {
            self.start_release();
        }
    }
    #[inline(always)]
    pub(crate) fn level(&self) -> f32 {
        self.level
    }
    #[inline]
    pub(crate) fn output_gain(&self) -> f32 {
        match self.stage {
            Stage::Delay(_) | Stage::Off => 0.0,
            Stage::ReleaseDelay(_) | Stage::Release | Stage::RetriggerAttack => self.level,
            _ => self.settings.floor + self.settings.depth * self.level,
        }
    }
    #[inline(always)]
    pub(crate) fn is_off(&self) -> bool {
        self.stage == Stage::Off
    }
    pub(crate) fn is_releasing(&self) -> bool {
        self.stage == Stage::Release
    }
    #[inline]
    pub fn tick(&mut self) -> f32 {
        if let Stage::Delay(left) = self.stage {
            std::hint::cold_path();
            if left == 1 {
                self.enter_attack();
            } else {
                self.stage = Stage::Delay(left - 1);
            }
            return 0.0;
        }
        let s = self.settings;
        let level = self.step();
        if self.stage == Stage::Off {
            std::hint::cold_path();
            return 0.0;
        }
        if matches!(
            self.stage,
            Stage::ReleaseDelay(_) | Stage::Release | Stage::RetriggerAttack
        ) {
            level
        } else {
            s.floor + s.depth * level
        }
    }

    /// Moving lag gains need the exact rounding of tick (including the
    /// intermediate f32 level). Keep stage transitions on the scalar path.
    pub(crate) fn fill_ticks(&mut self, out: &mut [f32]) -> (usize, bool) {
        let stage = self.stage;
        if let Some(gain) = self.held() {
            self.skip_sustain(out.len());
            out.fill(gain);
            return (out.len(), false);
        }
        if self.wait == 0
            && matches!(
                stage,
                Stage::Attack
                    | Stage::RetriggerAttack
                    | Stage::Decay
                    | Stage::SustainGlide
                    | Stage::Release
            )
            && out.len() < self.segment.left as usize
        {
            let seg = &mut self.segment;
            seg.left -= out.len() as u32;
            let direct = matches!(stage, Stage::Release | Stage::RetriggerAttack);
            for v in out.iter_mut() {
                seg.state *= seg.step;
                self.level = (f64::from(seg.from) + seg.scale * (seg.state - 1.0)) as f32;
                *v = if direct {
                    self.level
                } else {
                    self.settings.floor + self.settings.depth * self.level
                };
            }
            return (out.len(), false);
        }
        for (i, v) in out.iter_mut().enumerate() {
            *v = self.tick();
            if self.is_off() {
                return (i + 1, true);
            }
        }
        (out.len(), false)
    }
    pub fn fill_levels(&mut self, out: &mut [f32]) -> (usize, bool) {
        drive_envelope!(
            self, out.len(),
            off: |w| out.get_mut(w).map_or(w, |d| { *d = 0.0; w + 1 }),
            delay: |w, t| if let Some(c) = out.get_mut(w..w + t) { c.fill(0.0); },
            constant: |w, t, e| if let Some(c) = out.get_mut(w..w + t) { c.fill(e); },
            geom: |w, n, base, scale, step, state| if let Some(c) = out.get_mut(w..w + n) {
                fill_geom_4(c, base, scale, step, state);
            },
            single: |w, e| if let Some(d) = out.get_mut(w) { *d = e; },
        )
    }
    #[cfg(not(feature = "trace"))]
    #[inline]
    pub(crate) fn mix_stereo_diag(
        &mut self,
        dst: &mut [[f32; 2]],
        src: &[[f32; 2]],
        gl: f32,
        gr: f32,
    ) -> (usize, bool) {
        let total = dst.len().min(src.len());
        drive_envelope!(
            self, total,
            off: |w| w + 1,
            delay: |_w, _t| {},
            constant: |w, t, e| if let (Some(dc), Some(sc)) = (dst.get_mut(w..w + t), src.get(w..w + t)) {
                kontra_dsp_core::simd::mix_scaled_stereo(dc, sc, e * gl, e * gr);
            },
            geom: |w, n, base, scale, step, state| if let (Some(dc), Some(sc)) = (dst.get_mut(w..w + n), src.get(w..w + n)) {
                kontra_dsp_core::simd::mix_geom_env_stereo(dc, sc, [base, scale, step], state, [gl, gr]);
            },
            single: |w, e| if let (Some(d), Some(&[sl, sr])) = (dst.get_mut(w), src.get(w)) {
                d[0] = d[0].algebraic_add(sl.algebraic_mul(e.algebraic_mul(gl)));
                d[1] = d[1].algebraic_add(sr.algebraic_mul(e.algebraic_mul(gr)));
            },
        )
    }
    #[cfg(not(feature = "trace"))]
    #[inline]
    pub(crate) fn fill_stereo_diag(
        &mut self,
        dst: &mut [[f32; 2]],
        gl: f32,
        gr: f32,
    ) -> (usize, bool) {
        let total = dst.len();
        drive_envelope!(
            self, total,
            off: |w| dst.get_mut(w).map_or(w, |d| { *d = [0.0, 0.0]; w + 1 }),
            delay: |w, t| if let Some(dc) = dst.get_mut(w..w + t) { dc.fill([0.0, 0.0]); },
            constant: |w, t, e| if let Some(dc) = dst.get_mut(w..w + t) {
                dc.fill([e * gl, e * gr]);
            },
            geom: |w, n, base, scale, step, state| if let Some(dc) = dst.get_mut(w..w + n) {
                kontra_dsp_core::simd::fill_geom_env_stereo(dc, [base, scale, step], state, [gl, gr]);
            },
            single: |w, e| if let Some(d) = dst.get_mut(w) { *d = [e * gl, e * gr]; },
        )
    }
    #[inline(always)]
    pub fn held(&self) -> Option<f32> {
        let s = self.settings;
        (self.stage == Stage::Sustain && self.wait == 0).then_some(s.floor + s.depth * s.sustain)
    }
    #[inline(always)]
    pub fn skip_sustain(&mut self, frames: usize) -> bool {
        if self.stage != Stage::Sustain {
            return false;
        }
        let frames = u32::try_from(frames).unwrap_or(u32::MAX);
        if frames > self.wait {
            self.level = self.settings.sustain;
        }
        self.wait = self.wait.saturating_sub(frames);
        true
    }
    #[inline(always)]
    fn step(&mut self) -> f32 {
        if self.wait > 0 && self.stage != Stage::Release {
            self.wait -= 1;
            return self.level;
        }
        match self.stage {
            Stage::Attack
            | Stage::RetriggerAttack
            | Stage::Decay
            | Stage::SustainGlide
            | Stage::Release => {
                let (level, ended) = self.segment.next();
                self.level = level;
                if ended {
                    self.finish_segment();
                }
            }
            Stage::Hold(left) => {
                self.level = 1.0;
                if left > 1 {
                    self.stage = Stage::Hold(left - 1);
                } else {
                    self.enter_decay();
                }
            }
            Stage::ReleaseDelay(left) => {
                if left > 1 {
                    self.stage = Stage::ReleaseDelay(left - 1);
                } else {
                    self.start_release();
                }
            }
            Stage::Sustain => self.level = self.settings.sustain,
            Stage::Off | Stage::Delay(_) => self.level = 0.0,
        }
        self.level
    }
    #[inline(never)]
    fn finish_segment(&mut self) {
        match self.stage {
            Stage::Attack => self.enter_after_attack(),
            Stage::RetriggerAttack => {
                self.level = 1.0;
                self.enter_after_attack();
            }
            Stage::Decay if self.settings.one_shot => self.stage = Stage::Off,
            Stage::Decay | Stage::SustainGlide => self.stage = Stage::Sustain,
            _ => self.stage = Stage::Off,
        }
    }
}
#[inline]
fn fill_geom_4(chunk: &mut [f32], base: f64, scale: f64, step: f64, state: &mut f64) {
    let mut st = *state;
    let (quads, tail) = chunk.as_chunks_mut::<4>();
    for quad in quads {
        let a = st * step;
        let b = a * step;
        let c = b * step;
        st = c * step;
        *quad = [a, b, c, st].map(|v| (base + scale * v) as f32);
    }
    for d in tail {
        st *= step;
        *d = (base + scale * st) as f32;
    }
    *state = st;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_lag_ticks_match_scalar_at_stage_boundaries() {
        for rate in [44_100, 48_000, 96_000, 192_000] {
            for block in [1, 64, 128, 512] {
                let settings = Ahdsr {
                    delay: 3,
                    lag: 13,
                    attack: rate / 40,
                    hold: 31,
                    decay: rate / 36,
                    sustain: 0.42,
                    floor: 0.15,
                    depth: 0.85,
                    release_delay: 11,
                    release: rate / 30,
                    attack_shape: -0.7,
                    release_shape: 5.0,
                    ..Ahdsr::GATE
                };
                let mut env = Envelope::new(settings);
                for phase in 0..3 {
                    if phase == 1 {
                        env.retrigger(settings);
                    }
                    if phase == 2 {
                        env.release();
                    }
                    let mut reference = env;
                    let mut levels = [0.0; 512];
                    for chunk in (0..rate / 15).step_by(block) {
                        let (written, ended) = env.fill_ticks(&mut levels[..block]);
                        for &level in levels.iter().take(written) {
                            assert_eq!(
                                level.to_bits(),
                                reference.tick().to_bits(),
                                "{rate} {block} {chunk}"
                            );
                        }
                        assert_eq!(ended, reference.is_off());
                        assert_eq!(env.stage, reference.stage);
                        assert_eq!(env.level, reference.level);
                        if ended {
                            break;
                        }
                        assert_eq!(written, block);
                    }
                }
            }
        }
    }

    #[test]
    fn a_linear_attack_reaches_full_level_on_its_last_frame() {
        let mut env = Envelope::new(Ahdsr {
            attack: 4,
            ..Ahdsr::GATE
        });
        let levels: Vec<f32> = (0..5).map(|_| env.tick()).collect();
        for (got, want) in levels.iter().zip([0.25, 0.5, 0.75, 1.0, 1.0]) {
            assert!((got - want).abs() < 1e-5, "{levels:?}");
        }
    }

    /// A release shaped k = ln(3/43) is `1.075·(3/43)^t − 0.075` of the key-up
    /// level, silent exactly at the release time.
    #[test]
    fn a_shaped_release_follows_its_curve_and_ends_on_time() {
        let mut env = Envelope::new(Ahdsr {
            release: 1000,
            release_shape: (3.0f32 / 43.0).ln(),
            ..Ahdsr::GATE
        });
        env.tick();
        env.release();
        let levels: Vec<f32> = (0..1000).map(|_| env.tick()).collect();
        let half = 1.075 * (3.0f32 / 43.0).sqrt() - 0.075;
        assert!((levels[499] - half).abs() < 1e-4, "{}", levels[499]);
        assert_eq!(levels[999], 0.0);
        assert!(env.is_off());
    }

    #[test]
    fn decay_and_release_follow_independent_shapes() {
        let mut env = Envelope::new(Ahdsr {
            attack: 0,
            decay: 100,
            sustain: 0.5,
            release: 100,
            decay_shape: 4.0,
            release_shape: -4.0,
            ..Ahdsr::GATE
        });
        let decay: Vec<f32> = (0..100).map(|_| env.tick()).collect();
        env.release();
        let release: Vec<f32> = (0..100).map(|_| env.tick()).collect();
        // Positive shape starts slowly (stays high past midpoint); negative drops fast.
        let decay_mid = decay[49];
        let release_mid = release[49];
        assert!(
            decay_mid > 0.85,
            "expected concave decay > 0.85, got {decay_mid}"
        );
        assert!(
            release_mid < 0.15,
            "expected convex release < 0.15, got {release_mid}"
        );
        assert_eq!(release[99], 0.0);
    }

    /// Measured on Kontakt 8.13 (lag 33): an attack is silent 33 frames and
    /// still full on time; without an attack the first frame is full; a
    /// key-up releases at once.
    #[test]
    fn a_lag_squeezes_the_attack_but_not_full_level_or_the_release() {
        let lagged = |attack| {
            let mut env = Envelope::new(Ahdsr {
                attack,
                release: 4,
                lag: 3,
                ..Ahdsr::GATE
            });
            let mut out: Vec<f32> = (0..8).map(|_| env.tick()).collect();
            env.release();
            out.extend((0..8).map(|_| env.tick()));
            out
        };
        let want = [
            0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.75, 0.5, 0.25, 0.0, 0.0, 0.0, 0.0, 0.0,
        ];
        let got = lagged(4);
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5),
            "{got:?}"
        );
        assert_eq!(lagged(0)[0], 1.0);
    }

    /// A volume route at half intensity: scaled, the envelope tops out at
    /// 0.5; floored, it starts at 0.5. Both are silent once released.
    #[test]
    fn depth_and_floor_shape_the_gain() {
        let run = |floor, depth| {
            let mut env = Envelope::new(Ahdsr {
                attack: 2,
                release: 1,
                floor,
                depth,
                ..Ahdsr::GATE
            });
            let mut out: Vec<f32> = (0..3).map(|_| env.tick()).collect();
            env.release();
            out.extend((0..2).map(|_| env.tick()));
            out
        };
        let got = run(0.0, 0.5);
        assert!(
            got.iter()
                .zip([0.25, 0.5, 0.5, 0.0, 0.0])
                .all(|(g, w)| (g - w).abs() < 1e-5),
            "{got:?}"
        );
        let got = run(0.5, 0.5);
        assert!(
            got.iter()
                .zip([0.75, 1.0, 1.0, 0.0, 0.0])
                .all(|(g, w)| (g - w).abs() < 1e-5),
            "{got:?}"
        );
    }

    /// A key-up during the lag releases at once: silent, and off after the
    /// release time, without waiting out the rest of the attack.
    #[test]
    fn a_release_in_the_lag_ends_after_the_release_time() {
        let mut env = Envelope::new(Ahdsr {
            attack: 100,
            lag: 50,
            release: 4,
            ..Ahdsr::GATE
        });
        assert_eq!(env.tick(), 0.0);
        env.release();
        let levels: Vec<f32> = (0..4).map(|_| env.tick()).collect();
        assert_eq!(levels, [0.0; 4]);
        assert!(env.is_off());
    }

    #[test]
    fn decay_settles_on_sustain() {
        let mut env = Envelope::new(Ahdsr {
            decay: 100,
            sustain: 0.5,
            ..Ahdsr::GATE
        });
        for _ in 0..101 {
            env.tick();
        }
        assert_eq!(env.tick(), 0.5);
    }

    #[test]
    fn ahd_one_shot_ignores_release_and_sustain_and_ends_after_decay() {
        let mut env = Envelope::new(Ahdsr {
            attack: 2,
            hold: 2,
            decay: 4,
            sustain: 0.8,
            release: 100,
            one_shot: true,
            ..Ahdsr::GATE
        });
        let mut out = vec![env.tick(), env.tick(), env.tick()];
        // Key-up during Hold must be ignored in AHD one-shot mode.
        env.release();
        out.extend((0..6).map(|_| env.tick()));
        let want = [0.5, 1.0, 1.0, 1.0, 0.75, 0.5, 0.25, 0.0, 0.0];
        assert!(
            out.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5),
            "{out:?}"
        );
        assert!(env.is_off());
    }

    #[test]
    fn hold_duration_is_exact_including_zero() {
        let run = |hold| {
            let mut env = Envelope::new(Ahdsr {
                attack: 2,
                hold,
                decay: 4,
                sustain: 0.0,
                ..Ahdsr::GATE
            });
            (0..(6 + hold as usize))
                .map(|_| env.tick())
                .collect::<Vec<_>>()
        };
        let zero = run(0);
        let want_zero = [0.5, 1.0, 0.75, 0.5, 0.25, 0.0];
        assert!(
            zero.iter()
                .zip(want_zero)
                .all(|(g, w)| (g - w).abs() < 1e-5),
            "hold=0: {zero:?}"
        );
        let three = run(3);
        let want_three = [0.5, 1.0, 1.0, 1.0, 1.0, 0.75, 0.5, 0.25, 0.0];
        assert!(
            three
                .iter()
                .zip(want_three)
                .all(|(g, w)| (g - w).abs() < 1e-5),
            "hold=3: {three:?}"
        );
    }

    #[test]
    fn floor_above_zero_releases_smoothly_to_zero_without_click() {
        let mut env = Envelope::new(Ahdsr {
            attack: 2,
            release: 20,
            floor: 0.5,
            depth: 0.5,
            ..Ahdsr::GATE
        });
        assert!((env.tick() - 0.75).abs() < 1e-5);
        assert!((env.tick() - 1.0).abs() < 1e-5);
        env.release();
        let rel: Vec<f32> = (0..20).map(|_| env.tick()).collect();
        assert!(env.is_off());
        assert_eq!(*rel.last().unwrap(), 0.0);
        let mut prev = 1.0f32;
        for (i, &v) in rel.iter().enumerate() {
            assert!(v <= prev + 1e-6, "non-monotonic at {i}: {prev} -> {v}");
            assert!(
                (prev - v) <= 0.06,
                "release cliff at {i}: {prev} -> {v} ({rel:?})"
            );
            prev = v;
        }
    }

    #[test]
    fn short_attack_below_lag_ramps_smoothly_instead_of_crushing_to_step() {
        let mut env = Envelope::new(Ahdsr {
            attack: 10,
            lag: 33,
            ..Ahdsr::GATE
        });
        let out: Vec<f32> = (0..10).map(|_| env.tick()).collect();
        assert!(
            out[0] > 0.05,
            "first frame must ramp, not sit silent: {out:?}"
        );
        assert!((out[9] - 1.0).abs() < 1e-5, "{out:?}");
        assert!(out.windows(2).all(|w| w[1] > w[0] && (w[1] - w[0]) < 0.15));
    }

    #[test]
    fn retrigger_attack_hands_over_to_hold_without_gain_spike() {
        let s = Ahdsr {
            attack: 4,
            hold: 2,
            floor: 0.5,
            depth: 0.0,
            ..Ahdsr::GATE
        };
        let mut env = Envelope::new(Ahdsr {
            attack: 1,
            release: 100,
            floor: 0.0,
            depth: 1.0,
            ..Ahdsr::GATE
        });
        env.tick();
        env.release();
        (0..80).for_each(|_| {
            env.tick();
        });
        env.retrigger(s);
        let out: Vec<f32> = (0..8).map(|_| env.tick()).collect();
        assert!(out.iter().all(|g| *g <= 0.5 + 1e-5), "{out:?}");
        assert!((out[7] - 0.5).abs() < 1e-5, "{out:?}");
    }

    #[test]
    fn explicit_delay_is_silent_even_with_instant_attack() {
        let mut env = Envelope::new(Ahdsr {
            delay: 4800,
            floor: 0.25,
            depth: 0.75,
            ..Ahdsr::GATE
        });
        assert!((0..4800).all(|_| env.tick() == 0.0));
        assert_eq!(env.tick(), 1.0);
    }

    #[test]
    fn release_edit_does_not_interrupt_sustain_glide() {
        let base = Ahdsr {
            sustain: 0.8,
            ..Ahdsr::GATE
        };
        let mut env = Envelope::new(base);
        let new = Ahdsr {
            sustain: 0.2,
            ..base
        };
        env.update_params(new);
        let mut reference = env;
        for _ in 0..32 {
            env.tick();
            reference.tick();
        }
        env.update_params(Ahdsr {
            release: 128,
            ..new
        });
        for _ in 0..32 {
            assert_eq!(env.tick(), reference.tick());
        }
        assert_eq!(env.tick(), 0.2);
    }

    #[test]
    fn enabling_one_shot_in_sustain_decays_from_current_level_without_jumping() {
        let base = Ahdsr {
            decay: 4,
            sustain: 0.5,
            ..Ahdsr::GATE
        };
        let mut env = Envelope::new(base);
        for _ in 0..5 {
            env.tick();
        }
        assert!((env.tick() - 0.5).abs() < 1e-5);
        env.update_params(Ahdsr {
            one_shot: true,
            ..base
        });
        let out: Vec<f32> = (0..4).map(|_| env.tick()).collect();
        let want = [0.375, 0.25, 0.125, 0.0];
        assert!(
            out.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-5),
            "{out:?}"
        );
        assert!(env.is_off());
    }

    #[test]
    fn update_params_transitions_sustain_and_stages_smoothly() {
        let base = Ahdsr {
            attack: 0,
            decay: 0,
            sustain: 0.8,
            release: 100,
            ..Ahdsr::GATE
        };
        let mut env = Envelope::new(base);
        assert!((env.tick() - 0.8).abs() < 1e-5);
        env.update_params(Ahdsr {
            sustain: 0.2,
            ..base
        });
        let glide: Vec<f32> = (0..64).map(|_| env.tick()).collect();
        let mut prev = 0.8f32;
        for &v in &glide {
            assert!(
                (prev - v).abs() < 0.02,
                "step click in sustain glide: {prev} -> {v}"
            );
            prev = v;
        }
        assert!((glide[63] - 0.2).abs() < 1e-5, "{glide:?}");

        // Live attack duration change mid-attack continues from current level.
        let mut env = Envelope::new(Ahdsr {
            attack: 100,
            ..Ahdsr::GATE
        });
        for _ in 0..50 {
            env.tick();
        }
        let mid = env.level();
        env.update_params(Ahdsr {
            attack: 200,
            ..Ahdsr::GATE
        });
        let next = env.tick();
        assert!(
            next > mid && (next - mid) < 0.02,
            "mid-attack jump: {mid} -> {next}"
        );
    }

    #[test]
    fn retrigger_restarts_from_current_level_without_click_and_delay_release_ends_immediately() {
        let settings = Ahdsr {
            attack: 20,
            decay: 20,
            sustain: 0.5,
            release: 40,
            ..Ahdsr::GATE
        };
        let mut env = Envelope::new(settings);
        for _ in 0..45 {
            env.tick();
        }
        // Release briefly, then retrigger mid-release.
        env.release();
        let before = env.tick();
        assert!(before > 0.4 && before < 0.5, "before={before}");
        env.retrigger(settings);
        let after = env.tick();
        assert!(
            after >= before && (after - before) < 0.05,
            "retrigger jumped/clicked: {before} -> {after}"
        );
        // Reaches full level cleanly after attack frames.
        let mut peak = after;
        for _ in 0..20 {
            peak = peak.max(env.tick());
        }
        assert!((peak - 1.0).abs() < 1e-4, "peak={peak}");

        // A voice choked while still in pre-attack delay ends immediately.
        let mut delayed = Envelope::new(Ahdsr {
            delay: 500,
            release: 500,
            ..Ahdsr::GATE
        });
        assert_eq!(delayed.tick(), 0.0);
        delayed.release();
        assert!(delayed.is_off());
    }

    #[test]
    fn lagged_attack_and_release_keep_exact_levels_across_quad_boundaries() {
        let mut bulk = Envelope::new(Ahdsr {
            lag: 13,
            attack: 347,
            attack_shape: -2.16,
            floor: 0.15,
            depth: 0.85,
            release: 419,
            release_shape: -5.,
            ..Ahdsr::GATE
        });
        let mut single = bulk;
        for release in [false, true] {
            if release {
                bulk.release();
                single.release();
            }
            for n in [7, 9, 32, 64, 17, 1, 128, 65, 128] {
                let mut values = [0.; 128];
                let (written, ended) = bulk.fill_levels(&mut values[..n]);
                for &value in values.iter().take(written) {
                    let mut expected = 0.;
                    single.fill_levels(std::slice::from_mut(&mut expected));
                    assert_eq!(value.to_bits(), expected.to_bits());
                }
                assert_eq!(bulk.stage, single.stage);
                assert_eq!(bulk.level.to_bits(), single.level.to_bits());
                assert_eq!(ended, single.is_off());
                if ended {
                    break;
                }
            }
        }
        assert!(bulk.is_off());
    }

    #[test]
    fn fill_levels_matches_frame_by_frame_tick_across_all_stages() {
        let settings = Ahdsr {
            delay: 19,
            attack: 113,
            lag: 11,
            hold: 27,
            decay: 173,
            sustain: 0.42,
            release: 97,
            release_delay: 0,
            attack_shape: -0.6,
            decay_shape: 0.5,
            release_shape: -0.4,
            floor: 0.15,
            depth: 0.85,
            one_shot: false,
        };
        for chunk_size in [1usize, 7, 32, 64, 256] {
            let mut a = Envelope::new(settings);
            let mut b = Envelope::new(settings);
            let mut max_err = 0.0f32;
            let mut step = 0usize;
            while step < 700 {
                if step == 420 {
                    a.release();
                    b.release();
                }
                if step == 360 {
                    let moved = Ahdsr {
                        sustain: 0.65,
                        ..settings
                    };
                    a.update_params(moved);
                    b.update_params(moved);
                }
                let n = chunk_size.min(700 - step);
                let mut ref_buf = Vec::with_capacity(n);
                let mut ref_ended = false;
                for _ in 0..n {
                    ref_buf.push(a.tick());
                    if a.is_off() {
                        ref_ended = true;
                        break;
                    }
                }
                let mut bulk_buf = vec![0.0f32; n];
                let (written, bulk_ended) = b.fill_levels(&mut bulk_buf);
                assert_eq!(
                    written,
                    ref_buf.len(),
                    "chunk={chunk_size} step={step} len mismatch"
                );
                assert_eq!(bulk_ended, ref_ended, "chunk={chunk_size} step={step}");
                for (&x, &y) in ref_buf.iter().zip(bulk_buf.iter().take(written)) {
                    max_err = max_err.max((x - y).abs());
                }
                if ref_ended {
                    break;
                }
                step += n;
            }
            assert!(
                max_err < 1e-6,
                "chunk={chunk_size} fill_levels diverged by {max_err:e}"
            );
        }
    }
}
