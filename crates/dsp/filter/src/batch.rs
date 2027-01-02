//! Multi-voice lockstep SIMD batch runners for [`Svf`] (4-voice AVX2/NEON and 8-voice AVX-512).

use super::{Huovilainen, Kernel, Pass, Svf, cascade_gain, flush};
use kontra_dsp_core::simd::filter::{
    OnePoleVoiceParams, SvfFusedState, ladder_4voice_block, ladder_8voice_block,
    one_pole_4voice_block, one_pole_8voice_block, svf_4voice_fused_block, svf_8voice_fused_block,
};

macro_rules! impl_lp2_batch {
    ($fn_name:ident, $n:literal, $l:literal, $runner:ident, [$($b:ident),+]) => {
        #[inline]
        pub fn $fn_name(mut filters: [&mut Self; $n], mut io: [&mut [[f32; 2]]; $n]) {
            let both = filters.iter().all(|f| f.shape.stages == 2);
            let mut st = Self::pack_lp_fused::<$n, $l>(&filters, both);
            let mixed = !both && filters.iter().any(|f| f.shape.stages == 2);
            if mixed { st.has_gain = false; }
            let [$($b),+] = &mut io;
            if both { $runner::<true, true>(&mut st, [$($b),+]); }
            else { $runner::<false, true>(&mut st, [$($b),+]); }
            Self::finish_lp2_batch(&mut filters, &mut io, &st, both, mixed);
        }
    };
}

macro_rules! impl_full_batch {
    ($fn_name:ident, $n:literal, $l:literal, $runner:ident, [$($b:ident),+]) => {
        #[inline]
        pub fn $fn_name(mut filters: [&mut Self; $n], mut io: [&mut [[f32; 2]]; $n]) {
            let n = io.iter().map(|b| b.len()).min().unwrap_or(0);
            if n == 0 { return; }
            let ends = Self::prep_full_batch(&mut filters, &io, n);
            let both = filters.iter().all(|f| f.shape.stages == 2);
            let lp_only = filters.iter().all(|f| f.shape.pass == Pass::Low);
            let inline_gain = both || !filters.iter().any(|f| f.shape.stages == 2);
            let mut st = Self::pack_full_fused::<$n, $l>(&filters, &ends, both, lp_only, inline_gain);
            let [$($b),+] = &mut io;
            match (both, lp_only) {
                (false, true) => $runner::<false, true>(&mut st, [$($b),+]),
                (true, true) => $runner::<true, true>(&mut st, [$($b),+]),
                (false, false) => $runner::<false, false>(&mut st, [$($b),+]),
                (true, false) => $runner::<true, false>(&mut st, [$($b),+]),
            }
            Self::finish_full_batch(&mut filters, &mut io, &ends, &st, (n, both, inline_gain));
        }
    };
}

macro_rules! impl_kernel_batch {
    (one_pole $fn_name:ident, $n:literal, $runner:ident, [$($f:ident : $s:ident),+]) => {
        #[inline]
        pub fn $fn_name(filters: [&mut Self; $n], mut io: [&mut [[f32; 2]]; $n]) {
            let [$($f),+] = filters;
            let params = [$(Self::one_pole_params($f)),+];
            if let ($(Some(Kernel::OnePole($s))),+) = ($(&mut $f.ladder),+) {
                $runner(io, [$($s),+], params);
            } else {
                for (f, buf) in [$($f),+].into_iter().zip(io.iter_mut()) { f.process(buf); }
            }
        }
    };
    (explicit $fn_name:ident, $n:literal, $runner:ident, [$($f:ident : $l:ident),+]) => {
        #[inline]
        pub fn $fn_name(filters: [&mut Self; $n], mut io: [&mut [[f32; 2]]; $n]) {
            let [$($f),+] = filters;
            let gains = [$($f.tune_ladder()),+];
            if let ($(Some(Kernel::Explicit($l))),+) = ($(&mut $f.ladder),+) {
                Huovilainen::$runner([$($l),+], io, gains);
            } else {
                for (f, buf) in [$($f),+].into_iter().zip(io.iter_mut()) { f.process(buf); }
            }
        }
    };
    (zero_delay $fn_name:ident, $n:literal, $runner:ident, [$($f:ident : $l:ident : $g:ident : $p:ident : $s:ident),+]) => {
        #[inline]
        pub fn $fn_name(filters: [&mut Self; $n], mut io: [&mut [[f32; 2]]; $n]) {
            let [$($f),+] = filters;
            $(let $g = $f.tune_ladder();)+
            if let ($(Some(Kernel::ZeroDelay($l))),+) = ($(&mut $f.ladder),+) {
                $(let ($p, $s) = $l.batch_parts($g);)+
                $runner(io, [$($s),+], [$($p),+]);
            } else {
                for (f, buf) in [$($f),+].into_iter().zip(io.iter_mut()) { f.process(buf); }
            }
        }
    };
}

impl Svf {
    #[must_use]
    #[inline]
    pub fn is_lp2_simd_eligible(&self) -> bool {
        self.ladder.is_none()
            && matches!(self.shape.stages, 1 | 2)
            && self.shape.pass == Pass::Low
            && self.g > 0.0
            && (self.prev_g - self.g).abs() <= 1e-9
            && self.prev_damping == self.shape.damping
            && (self.prev_gain - self.shape.gain).abs() <= 1e-9
    }

    #[must_use]
    #[inline]
    pub fn lp_simd_stages(&self) -> u8 {
        if self.is_lp2_simd_eligible() {
            self.shape.stages
        } else {
            0
        }
    }

    #[must_use]
    #[inline]
    pub fn lp2_stage_state_coeffs(&self, stage: usize) -> ([f32; 2], [f32; 2], f32, f32) {
        let st = self.state.get(stage).copied().unwrap_or([[0.0; 2]; 2]);
        let k = self.shape.damping.get(stage).copied().unwrap_or(2.0);
        (
            [st[0][0] as f32, st[1][0] as f32],
            [st[0][1] as f32, st[1][1] as f32],
            self.g as f32,
            k,
        )
    }

    #[must_use]
    #[inline]
    pub fn lp2_state_coeffs(&self) -> ([f32; 2], [f32; 2], f32, f32) {
        self.lp2_stage_state_coeffs(0)
    }

    #[inline]
    pub fn set_lp2_stage_state(&mut self, stage: usize, ic1: [f32; 2], ic2: [f32; 2]) {
        if let Some(st) = self.state.get_mut(stage) {
            *st = [
                [f64::from(ic1[0]), f64::from(ic2[0])],
                [f64::from(ic1[1]), f64::from(ic2[1])],
            ];
            flush(st.as_flattened_mut());
        }
    }

    #[inline]
    pub fn set_lp2_state(&mut self, ic1: [f32; 2], ic2: [f32; 2]) {
        self.set_lp2_stage_state(0, ic1, ic2);
    }

    #[inline]
    fn write_pair<const L: usize>(dst: &mut [f32; L], base: usize, val: [f32; 2]) {
        if let Some(s) = dst.get_mut(base..base + 2) {
            s.copy_from_slice(&val);
        }
    }

    #[inline]
    fn pack_lp_stage<const N: usize, const L: usize>(
        filters: &[&mut Self; N],
        stage: usize,
        ic: [&mut [f32; L]; 2],
        a: [&mut [f32; L]; 3],
    ) {
        for (v, f) in filters.iter().enumerate() {
            let (c1, c2, _, k) = f.lp2_stage_state_coeffs(stage);
            let a1 = 1.0 / (1.0 + f.g * (f.g + f64::from(k)));
            let b = v * 2;
            Self::write_pair(ic[0], b, c1);
            Self::write_pair(ic[1], b, c2);
            Self::write_pair(a[0], b, [a1 as f32; 2]);
            Self::write_pair(a[1], b, [(f.g * a1) as f32; 2]);
            Self::write_pair(a[2], b, [(f.g * f.g * a1) as f32; 2]);
        }
    }

    #[inline]
    fn unpack_stage_lanes<const N: usize, const L: usize>(
        filters: &mut [&mut Self; N],
        stage: usize,
        ic1: &[f32; L],
        ic2: &[f32; L],
    ) {
        for (v, f) in filters.iter_mut().enumerate() {
            let b = v * 2;
            let pair = |a: &[f32; L]| {
                [
                    a.get(b).copied().unwrap_or(0.0),
                    a.get(b + 1).copied().unwrap_or(0.0),
                ]
            };
            f.set_lp2_stage_state(stage, pair(ic1), pair(ic2));
        }
    }

    #[inline]
    fn pack_lp_fused<const N: usize, const L: usize>(
        filters: &[&mut Self; N],
        two_stage: bool,
    ) -> SvfFusedState<L> {
        let mut st = SvfFusedState::<L>::default();
        Self::pack_lp_stage(
            filters,
            0,
            [&mut st.ic1, &mut st.ic2],
            [&mut st.a1, &mut st.a2, &mut st.a3],
        );
        if two_stage {
            Self::pack_lp_stage(
                filters,
                1,
                [&mut st.ic1_b, &mut st.ic2_b],
                [&mut st.a1_b, &mut st.a2_b, &mut st.a3_b],
            );
        }
        if filters.iter().any(|f| f.shape.gain != 1.0) {
            st.has_gain = true;
            for (v, f) in filters.iter().enumerate() {
                Self::write_pair(&mut st.gain, v * 2, [f.shape.gain; 2]);
            }
        }
        st
    }

    #[inline]
    fn finish_lp2_batch<const N: usize, const L: usize>(
        filters: &mut [&mut Self; N],
        io: &mut [&mut [[f32; 2]]; N],
        st: &SvfFusedState<L>,
        both: bool,
        mixed: bool,
    ) {
        Self::unpack_stage_lanes(filters, 0, &st.ic1, &st.ic2);
        if both {
            Self::unpack_stage_lanes(filters, 1, &st.ic1_b, &st.ic2_b);
        } else if mixed {
            for (f, buf) in filters.iter_mut().zip(io.iter_mut()) {
                if f.shape.stages == 2 {
                    Self::run_scalar_stage1(
                        f,
                        buf,
                        f.g,
                        f.shape.damping.get(1).copied().unwrap_or(2.0),
                    );
                }
                if f.shape.gain != 1.0 {
                    for frame in buf.iter_mut() {
                        *frame = [frame[0] * f.shape.gain, frame[1] * f.shape.gain];
                    }
                }
            }
        }
        for f in filters.iter_mut() {
            f.snap_prev();
        }
    }

    impl_lp2_batch!(
        process_4_lp2_batch,
        4,
        8,
        svf_4voice_fused_block,
        [b0, b1, b2, b3]
    );
    impl_lp2_batch!(
        process_8_lp2_batch,
        8,
        16,
        svf_8voice_fused_block,
        [b0, b1, b2, b3, b4, b5, b6, b7]
    );

    #[must_use]
    #[inline]
    pub fn is_full_simd_eligible(&self) -> bool {
        self.ladder.is_none() && matches!(self.shape.stages, 1 | 2) && self.g > 0.0
    }

    #[must_use]
    #[inline]
    pub fn full_simd_stages(&self) -> u8 {
        if self.is_full_simd_eligible() {
            self.shape.stages
        } else {
            0
        }
    }

    #[inline]
    fn full_stage_coeffs(pass: Pass, g: f64, k: f32) -> [f32; 6] {
        let a1 = 1.0 / (1.0 + g * (g + f64::from(k)));
        let (m0, m1, m2) = match pass {
            Pass::Low => (0.0, 0.0, 1.0),
            Pass::High => (1.0, -k, -1.0),
            Pass::Band => (0.0, 1.0, 0.0),
            Pass::Notch => (1.0, -k, 0.0),
        };
        [a1 as f32, (g * a1) as f32, (g * g * a1) as f32, m0, m1, m2]
    }

    #[inline]
    fn write_full_stage<const L: usize>(
        f: &Self,
        (stage, base, lp_only): (usize, usize, bool),
        (end_g, end_damping): (f64, [f32; 3]),
        dst_ic: [&mut [f32; L]; 2],
        dst_cur: [&mut [f32; L]; 6],
        dst_tgt: [&mut [f32; L]; 6],
    ) -> bool {
        let (ic1, ic2, _, k) = f.lp2_stage_state_coeffs(stage);
        let prev_k = f.prev_damping.get(stage).copied().unwrap_or(k);
        let prev_g = if f.prev_g > 0.0 { f.prev_g } else { f.g };
        let end_k = end_damping.get(stage).copied().unwrap_or(k);
        let (cur, tgt) = (
            Self::full_stage_coeffs(f.shape.pass, prev_g, prev_k),
            Self::full_stage_coeffs(f.shape.pass, end_g, end_k),
        );
        Self::write_pair(dst_ic[0], base, ic1);
        Self::write_pair(dst_ic[1], base, ic2);
        for ((dc, dt), (c, t)) in dst_cur
            .into_iter()
            .zip(dst_tgt)
            .zip(cur.into_iter().zip(tgt))
            .take(if lp_only { 3 } else { 6 })
        {
            Self::write_pair(dc, base, [c; 2]);
            Self::write_pair(dt, base, [t; 2]);
        }
        (prev_g - end_g).abs() > 1e-9 || prev_k != end_k
    }

    #[inline]
    fn pack_full_fused<const N: usize, const L: usize>(
        filters: &[&mut Self; N],
        ends: &[(f64, [f32; 3], f32, u32); N],
        two_stage: bool,
        lp_only: bool,
        inline_gain: bool,
    ) -> SvfFusedState<L> {
        let mut st = SvfFusedState::<L>::default();
        for (v, (f, &(eg, ed, end_gain, _))) in filters.iter().zip(ends.iter()).enumerate() {
            let b = v * 2;
            st.modulating |= Self::write_full_stage(
                f,
                (0, b, lp_only),
                (eg, ed),
                [&mut st.ic1, &mut st.ic2],
                [
                    &mut st.a1, &mut st.a2, &mut st.a3, &mut st.m0, &mut st.m1, &mut st.m2,
                ],
                [
                    &mut st.tgt_a1,
                    &mut st.tgt_a2,
                    &mut st.tgt_a3,
                    &mut st.tgt_m0,
                    &mut st.tgt_m1,
                    &mut st.tgt_m2,
                ],
            );
            if two_stage {
                st.modulating |= Self::write_full_stage(
                    f,
                    (1, b, lp_only),
                    (eg, ed),
                    [&mut st.ic1_b, &mut st.ic2_b],
                    [
                        &mut st.a1_b,
                        &mut st.a2_b,
                        &mut st.a3_b,
                        &mut st.m0_b,
                        &mut st.m1_b,
                        &mut st.m2_b,
                    ],
                    [
                        &mut st.tgt_a1_b,
                        &mut st.tgt_a2_b,
                        &mut st.tgt_a3_b,
                        &mut st.tgt_m0_b,
                        &mut st.tgt_m1_b,
                        &mut st.tgt_m2_b,
                    ],
                );
            }
            if inline_gain {
                let s = &f.shape;
                let prev = cascade_gain(s.pass, s.stages, f.prev_damping, f.prev_gain, s.band_2v1);
                let tgt = cascade_gain(s.pass, s.stages, ed, end_gain, s.band_2v1);
                let g_ramp = f.prev_g > 0.0 && (prev - tgt).abs() > 1e-12;
                Self::write_pair(&mut st.gain, b, [if g_ramp { prev } else { tgt } as f32; 2]);
                Self::write_pair(&mut st.tgt_gain, b, [tgt as f32; 2]);
                st.modulating |= g_ramp;
                st.has_gain |= g_ramp || tgt != 1.0;
            }
        }
        st
    }

    #[inline(never)]
    fn run_scalar_stage1(f: &mut Self, buf: &mut [[f32; 2]], end_g: f64, end_k: f32) {
        let Some(state) = f.state.get_mut(1) else {
            return;
        };
        if buf.is_empty() {
            return;
        }
        let prev_g = if f.prev_g > 0.0 { f.prev_g } else { end_g };
        let prev_k = f.prev_damping.get(1).copied().unwrap_or(end_k);
        let coeff = |gv: f64, kv: f32| {
            let k = f64::from(kv);
            let a1 = 1.0 / (1.0 + gv * (gv + k));
            [k, a1, gv * a1, gv * gv * a1]
        };
        let (mut cs, tgt) = (coeff(prev_g, prev_k), coeff(end_g, end_k));
        let ramp = (prev_g - end_g).abs() > 1e-9 || prev_k != end_k;
        let inv_n = if ramp {
            1.0 / buf.len().max(1) as f64
        } else {
            0.0
        };
        let dcs = [
            (tgt[0] - cs[0]) * inv_n,
            (tgt[1] - cs[1]) * inv_n,
            (tgt[2] - cs[2]) * inv_n,
            (tgt[3] - cs[3]) * inv_n,
        ];
        if !ramp {
            cs = tgt;
        }
        let (mut ic1, mut ic2) = ([state[0][0], state[1][0]], [state[0][1], state[1][1]]);
        for frame in buf.iter_mut() {
            if ramp {
                for (c, dc) in cs.iter_mut().zip(dcs) {
                    *c += dc;
                }
            }
            let v = super::svf_stage(
                f.shape.pass,
                [f64::from(frame[0]), f64::from(frame[1])],
                &mut ic1,
                &mut ic2,
                cs,
            );
            *frame = [v[0] as f32, v[1] as f32];
        }
        *state = [[ic1[0], ic2[0]], [ic1[1], ic2[1]]];
        flush(state.as_flattened_mut());
    }

    #[inline]
    fn prep_full_batch<const N: usize>(
        filters: &mut [&mut Self; N],
        io: &[&mut [[f32; 2]]; N],
        n: usize,
    ) -> [(f64, [f32; 3], f32, u32); N] {
        for (f, buf) in filters.iter_mut().zip(io.iter()) {
            if f.is_state_zero() && buf.iter().take(n).all(|s| s[0] == 0.0 && s[1] == 0.0) {
                f.snap_prev();
            }
        }
        filters.each_ref().map(|f| f.span_ramp_end(n))
    }

    #[inline]
    fn finish_full_batch<const N: usize, const L: usize>(
        filters: &mut [&mut Self; N],
        io: &mut [&mut [[f32; 2]]; N],
        ends: &[(f64, [f32; 3], f32, u32); N],
        st: &SvfFusedState<L>,
        (n, both, applied_gain): (usize, bool, bool),
    ) {
        Self::unpack_stage_lanes(filters, 0, &st.ic1, &st.ic2);
        if both {
            Self::unpack_stage_lanes(filters, 1, &st.ic1_b, &st.ic2_b);
        }
        for ((f, buf), &(end_g, end_damping, end_gain, next_ramp_left)) in
            filters.iter_mut().zip(io.iter_mut()).zip(ends.iter())
        {
            if !both
                && f.shape.stages == 2
                && let Some(slice) = buf.get_mut(..n)
            {
                Self::run_scalar_stage1(
                    f,
                    slice,
                    end_g,
                    end_damping.get(1).copied().unwrap_or(2.0),
                );
            }
            if !applied_gain {
                let s = &f.shape;
                let prev = cascade_gain(s.pass, s.stages, f.prev_damping, f.prev_gain, s.band_2v1);
                let tgt = cascade_gain(s.pass, s.stages, end_damping, end_gain, s.band_2v1);
                let ramp = f.prev_g > 0.0 && (prev - tgt).abs() > 1e-12;
                if ramp || tgt != 1.0 {
                    let dgain = if ramp { (tgt - prev) / n as f64 } else { 0.0 };
                    let mut cur = if ramp { prev } else { tgt };
                    for frame in buf.iter_mut().take(n) {
                        cur += dgain;
                        let g = cur as f32;
                        *frame = [frame[0] * g, frame[1] * g];
                    }
                }
            }
            (f.prev_g, f.prev_damping, f.prev_gain, f.ramp_left) =
                (end_g, end_damping, end_gain, next_ramp_left);
        }
    }

    impl_full_batch!(
        process_4_full_batch,
        4,
        8,
        svf_4voice_fused_block,
        [b0, b1, b2, b3]
    );
    impl_full_batch!(
        process_8_full_batch,
        8,
        16,
        svf_8voice_fused_block,
        [b0, b1, b2, b3, b4, b5, b6, b7]
    );

    #[must_use]
    #[inline]
    pub fn is_one_pole_simd_eligible(&self) -> bool {
        matches!(self.ladder, Some(Kernel::OnePole(_)))
    }

    #[inline]
    fn one_pole_params(f: &Self) -> OnePoleVoiceParams {
        let gain = f64::from(f.shape.gain);
        let (x_scale, y_scale) = if f.shape.pass == Pass::High {
            (gain, -gain)
        } else {
            (0.0, gain)
        };
        OnePoleVoiceParams {
            one_minus_a: 1.0 - f.one_pole_a,
            x_scale,
            y_scale,
        }
    }

    impl_kernel_batch!(one_pole process_4_one_pole_batch, 4, one_pole_4voice_block, [f0:s0, f1:s1, f2:s2, f3:s3]);
    impl_kernel_batch!(one_pole process_8_one_pole_batch, 8, one_pole_8voice_block, [f0:s0, f1:s1, f2:s2, f3:s3, f4:s4, f5:s5, f6:s6, f7:s7]);

    #[must_use]
    #[inline]
    pub fn is_huovilainen_simd_eligible(&self) -> bool {
        matches!(self.ladder, Some(Kernel::Explicit(_)))
    }

    #[must_use]
    #[inline]
    pub fn is_zero_delay_simd_eligible(&self) -> bool {
        matches!(self.ladder, Some(Kernel::ZeroDelay(_)))
    }

    #[inline]
    fn tune_ladder(&mut self) -> f64 {
        let last = usize::from(self.shape.stages.clamp(1, 3) - 1);
        let k = self.shape.damping.get(last).copied().unwrap_or(2.0);
        let res = 1.0 - f64::from(k) / 2.0;
        match &mut self.ladder {
            Some(Kernel::Explicit(l)) => l.tune(f64::from(self.hz), self.rate, res),
            Some(Kernel::ZeroDelay(l)) => l.tune(f64::from(self.hz), self.rate, res),
            _ => {}
        }
        f64::from(self.shape.gain)
    }

    impl_kernel_batch!(explicit process_4_huovilainen_batch, 4, process_4_batch, [f0:l0, f1:l1, f2:l2, f3:l3]);
    impl_kernel_batch!(explicit process_8_huovilainen_batch, 8, process_8_batch, [f0:l0, f1:l1, f2:l2, f3:l3, f4:l4, f5:l5, f6:l6, f7:l7]);
    impl_kernel_batch!(zero_delay process_4_zero_delay_batch, 4, ladder_4voice_block, [f0:l0:g0:p0:s0, f1:l1:g1:p1:s1, f2:l2:g2:p2:s2, f3:l3:g3:p3:s3]);
    impl_kernel_batch!(zero_delay process_8_zero_delay_batch, 8, ladder_8voice_block, [f0:l0:g0:p0:s0, f1:l1:g1:p1:s1, f2:l2:g2:p2:s2, f3:l3:g3:p3:s3, f4:l4:g4:p4:s4, f5:l5:g5:p5:s5, f6:l6:g6:p6:s6, f7:l7:g7:p7:s7]);
}
