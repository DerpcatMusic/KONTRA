//! A group's inserts that run on each voice alone. A group insert acts on
//! each voice; a linear one with fixed settings commutes with the sum,
//! so it stays on the shared chain (filters.rs). An insert runs here when a
//! route moves it (it differs per note), when it sits at or before the
//! group's last drive effect (a nonlinear stage sees one voice, not the
//! sum), or when it is a gain/stereo/matrix slot whose position relative to
//! a drive effect prevents commuting it into the voice's amp matrix. A
//! bypassed insert is built too and skipped while bypassed, so a script may
//! switch it on. Each group's units are built once, after the init callback;
//! a note copies them into its slot's preallocated rack, so the audio thread
//! never allocates, and their state ends with the voice.

use std::sync::Arc;

use kontra_dsp::core::eq::{
    Bell, Biquad, Side, bell, process_cascade, process_cascade_batch_4, process_cascade_batch_8,
    shelf,
};
use kontra_dsp::core::{high_pass, low_pass};
use kontra_dsp::delay::{Comb, line_frames};
use kontra_dsp::drive::{Clipper, ColorSat, Core, Crush, Outer, Overdrive};
use kontra_dsp::dynamics::{Compressor, Transient};
use kontra_dsp::filter::{
    Cascade, Clocked, ClockedShape, Formant, PassBank, PassBankSettings, SpectralMorph, Svf, Wah,
};
use kontra_effects::processors::{
    cascade, clipper, color_sat, compressor, reduction, shaper, spectral_morph, transient, voicing,
    wah,
};
use kontra_effects::summed::{shape, vowels};

fn eq_band(b: &ir::Bell, rate: u32) -> Biquad {
    match b.shape {
        ir::Shape::Peak => bell(
            Bell {
                hz: b.hz,
                q: b.q,
                gain_db: b.gain_db,
            },
            rate,
        ),
        ir::Shape::LowShelf => shelf(b.hz, b.gain_db, b.q, Side::Low, rate),
        ir::Shape::HighShelf => shelf(b.hz, b.gain_db, b.q, Side::High, rate),
        ir::Shape::HighPass => high_pass(b.hz, b.q, rate),
        ir::Shape::LowPass => low_pass(b.hz, b.q, rate),
    }
}

fn eq_pass_settings(hp_hz: Option<f32>, lp_hz: Option<f32>) -> PassBankSettings {
    PassBankSettings {
        hp_on: hp_hz.is_some(),
        hp_hz: hp_hz.unwrap_or(20.0),
        lp_on: lp_hz.is_some(),
        lp_hz: lp_hz.unwrap_or(20_000.0),
    }
}

/// Fast per-voice 4-band stereo EQ + optional console pass-filter bank.
/// Routes active bands through `kontra_dsp::core::eq::process_cascade`,
/// skipping flat 0 dB bands in O(1) and fusing multi-band cascades into one pass.
#[derive(Clone)]
pub struct FastVoiceEq {
    biquads: [Biquad; 4],
    bells: [ir::Bell; 4],
    pass: PassBank,
    pass_cfg: PassBankSettings,
    rate: u32,
}

impl FastVoiceEq {
    fn new(bells: [ir::Bell; 4], rate: u32) -> Self {
        Self::with_pass(bells, None, None, rate)
    }

    fn with_pass(bells: [ir::Bell; 4], hp_hz: Option<f32>, lp_hz: Option<f32>, rate: u32) -> Self {
        let pass_cfg = eq_pass_settings(hp_hz, lp_hz);
        Self {
            biquads: bells.map(|b| eq_band(&b, rate)),
            bells,
            pass: PassBank::new(pass_cfg, rate),
            pass_cfg,
            rate,
        }
    }

    fn retune(&mut self, bells: [ir::Bell; 4], rate: u32) {
        self.retune_pass(bells, None, None, rate);
    }

    fn retune_pass(
        &mut self,
        bells: [ir::Bell; 4],
        hp_hz: Option<f32>,
        lp_hz: Option<f32>,
        rate: u32,
    ) {
        let next_pass = eq_pass_settings(hp_hz, lp_hz);
        if self.bells == bells && self.pass_cfg == next_pass && self.rate == rate {
            return;
        }
        for ((f, prev), &next) in self.biquads.iter_mut().zip(&mut self.bells).zip(&bells) {
            if *prev != next || self.rate != rate {
                f.retune(&eq_band(&next, rate));
                *prev = next;
            }
        }
        if self.rate != rate {
            self.pass = PassBank::new(next_pass, rate);
        } else if self.pass_cfg != next_pass {
            self.pass.set(next_pass);
        }
        self.pass_cfg = next_pass;
        self.rate = rate;
    }

    #[inline]
    fn process(&mut self, io: &mut [[f32; 2]]) {
        if self.pass_cfg.hp_on || self.pass_cfg.lp_on {
            self.pass.process(io);
        }
        process_cascade(&mut self.biquads, io);
    }

    /// Processes 4 stereo voices in lockstep through their 4-band EQ cascades
    /// using AVX2/AVX-512 SoA vectorization.
    #[inline]
    pub fn process_4_batch(mut eqs: [&mut Self; 4], mut io: [&mut [[f32; 2]]; 4]) {
        for (eq, buf) in eqs.iter_mut().zip(io.iter_mut()) {
            if eq.pass_cfg.hp_on || eq.pass_cfg.lp_on {
                eq.pass.process(buf);
            }
        }
        let [e0, e1, e2, e3] = eqs;
        process_cascade_batch_4(
            [
                &mut e0.biquads,
                &mut e1.biquads,
                &mut e2.biquads,
                &mut e3.biquads,
            ],
            io,
        );
    }

    /// Processes 8 stereo voices in lockstep through their 4-band EQ cascades
    /// using AVX-512 2×`__m512d` SoA vectorization.
    #[inline]
    pub fn process_8_batch(mut eqs: [&mut Self; 8], mut io: [&mut [[f32; 2]]; 8]) {
        for (eq, buf) in eqs.iter_mut().zip(io.iter_mut()) {
            if eq.pass_cfg.hp_on || eq.pass_cfg.lp_on {
                eq.pass.process(buf);
            }
        }
        let [e0, e1, e2, e3, e4, e5, e6, e7] = eqs;
        process_cascade_batch_8(
            [
                &mut e0.biquads,
                &mut e1.biquads,
                &mut e2.biquads,
                &mut e3.biquads,
                &mut e4.biquads,
                &mut e5.biquads,
                &mut e6.biquads,
                &mut e7.biquads,
            ],
            io,
        );
    }
}
use kontra_ir as ir;
use kontra_plan::route_depth;

/// ponytail: the lowest damping (`1/Q`) a resonance route may reach; the
/// stages go unstable below it.
pub const MIN_DAMPING: f32 = 0.01;

/// Frames between a drive unit's steps toward its next refresh: Kontakt's
/// modulated Saturation and Lo-Fi re-read their controls every 32 frames. Held for the whole 256-frame refresh, a
/// 5 Hz LFO on Saturation differs from that by −24 dB RMS (−12.6 dB at
/// 20 Hz); stepping linearly between refreshes costs no extra spans.
///
/// ponytail: Kontakt also smooths Saturation's tick values with a one-pole
/// (coefficient at +0x1d4, not read); add it if a native render shows it.
const TICK: u32 = 32;

/// One insert of a voice's rack, and the group insert slot it runs.
#[derive(Clone)]
pub struct Unit {
    pub insert: u8,
    pub kind: Kind,
    /// A shaper's base-rate filters; its oversampled core is the kind (the
    /// two together outgrow the other kinds).
    pub outer: Outer,
    /// Which of the voice's delay lines a comb runs on ([`lines`]).
    pub line: usize,
    /// A drive unit's settings now and at the next refresh, `left` frames
    /// away; it steps between them every [`TICK`] frames.
    pub ramp: Option<Ramp>,
    /// The effect settings the unit last took, when no ramp moved it since:
    /// the same again changes nothing, so a refresh skips it.
    pub tuned: Option<ir::EffectKind>,
}

#[derive(Clone)]
pub struct Ramp {
    pub from: ir::EffectKind,
    pub to: ir::EffectKind,
    pub at: u32,
    pub len: u32,
}

/// A per-voice unit's DSP state, inline so a note's `clone` of its group's
/// template never allocates on the audio thread. Every voice's rack holds
/// `size_of::<Unit>()` per unit, so a variant may not grow the enum
/// ([`KIND_BYTES`]); heavier kinds (Notches, Scanner, AmpStack) stay on the
/// group's summed rack (group_racks.rs).
#[derive(Clone)]
pub enum Kind {
    Filter(Svf),
    Cascade(Cascade),
    Clocked(Clocked),
    Eq(FastVoiceEq),
    Formant(Formant),
    Wah(Wah),
    SpectralMorph(SpectralMorph),
    Shaper(Core),
    /// A compressor into a shaper's core ([`ir::Strip`]).
    Strip(Compressor, Core),
    Crush(Crush),
    Overdrive(Overdrive),
    Clipper(Clipper),
    Compressor(Compressor),
    Transient(Transient),
    ColorSat(ColorSat),
    Comb(Comb),
    /// A stateless 2×2 gain/pan/stereo/invert slot that cannot commute past a
    /// drive effect into the voice's amp matrix; its matrix is read live from
    /// `inserts[u.insert]` on each chunk.
    Matrix,
}

/// The most bytes a [`Kind`] may take (`ColorSat`, the largest kind before
/// the per-voice expansion): a bigger variant makes every voice's rack unit
/// bigger and every note-on copy longer (perf audit P0-8).
pub const KIND_BYTES: usize = 800;
const _: () = assert!(std::mem::size_of::<Kind>() <= KIND_BYTES);

fn is_drive(kind: &ir::EffectKind) -> bool {
    matches!(
        kind,
        ir::EffectKind::Shaper(_)
            | ir::EffectKind::Strip(_)
            | ir::EffectKind::Crush(_)
            | ir::EffectKind::Overdrive(_)
            | ir::EffectKind::Clipper(_)
            | ir::EffectKind::Compressor(_)
            | ir::EffectKind::Transient(_)
            | ir::EffectKind::ColorSat(_)
            | ir::EffectKind::Comb(_)
    )
}

fn is_matrix_effect(kind: &ir::EffectKind) -> bool {
    kontra_effects::matrix::utility_matrix(kind).is_some()
}

/// Whether `kind` has an inline per-voice unit in [`unit`].
pub(crate) fn supported(kind: &ir::EffectKind) -> bool {
    matches!(
        kind,
        ir::EffectKind::Shaper(_)
            | ir::EffectKind::Strip(_)
            | ir::EffectKind::Filter(_)
            | ir::EffectKind::Cascade(_)
            | ir::EffectKind::Clocked(_)
            | ir::EffectKind::Eq(_)
            | ir::EffectKind::EqPass { .. }
            | ir::EffectKind::Formant(_)
            | ir::EffectKind::Wah(_)
            | ir::EffectKind::SpectralMorph(_)
            | ir::EffectKind::Crush(_)
            | ir::EffectKind::Overdrive(_)
            | ir::EffectKind::Clipper(_)
            | ir::EffectKind::Compressor(_)
            | ir::EffectKind::Transient(_)
            | ir::EffectKind::ColorSat(_)
            | ir::EffectKind::Comb(_)
    )
}

/// The unit for an insert, at its saved settings, and a shaper's base-rate
/// filters.
fn unit(kind: &ir::EffectKind, rate: u32) -> Option<(Kind, Outer)> {
    if let ir::EffectKind::Shaper(s) = kind {
        let s = shaper(s, rate);
        return Some((Kind::Shaper(s.core), s.outer));
    }
    if let ir::EffectKind::Strip(s) = kind {
        let c = Compressor::new(compressor(s.compressor), rate);
        let s = shaper(&s.shaper, rate);
        return Some((Kind::Strip(c, s.core), s.outer));
    }
    let kind = match kind {
        ir::EffectKind::Filter(f) => {
            let mut svf = Svf::new(shape(f));
            svf.set_cutoff(f.hz, rate);
            Kind::Filter(svf)
        }
        ir::EffectKind::Cascade(c) => Kind::Cascade(Cascade::new(cascade(*c), rate)),
        ir::EffectKind::Clocked(c) => {
            let shape = match c.shape {
                ir::ClockedShape::Allpass => ClockedShape::Allpass,
                ir::ClockedShape::VowelLow => ClockedShape::VowelLow,
                ir::ClockedShape::VowelHigh => ClockedShape::VowelHigh,
            };
            Kind::Clocked(Clocked::new(shape, [c.cutoff, c.resonance], rate))
        }
        ir::EffectKind::Eq(bells) => Kind::Eq(FastVoiceEq::new(*bells, rate)),
        ir::EffectKind::EqPass {
            bands,
            hp_hz,
            lp_hz,
        } => Kind::Eq(FastVoiceEq::with_pass(*bands, *hp_hz, *lp_hz, rate)),
        ir::EffectKind::Formant(f) => Kind::Formant(Formant::new(vowels(*f), rate)),
        ir::EffectKind::Wah(w) => Kind::Wah(Wah::new(wah(*w), rate)),
        ir::EffectKind::SpectralMorph(m) => {
            let mut sm = SpectralMorph::new(spectral_morph(m), rate);
            if let Some(fp) = &m.fingerprints {
                sm.set_shared_fingerprints(Some(fp.clone()));
            }
            Kind::SpectralMorph(sm)
        }
        ir::EffectKind::Crush(c) => Kind::Crush(Crush::new(reduction(*c, rate), 1)),
        ir::EffectKind::Overdrive(o) => Kind::Overdrive(Overdrive::new(voicing(o), rate)),
        ir::EffectKind::Clipper(c) => Kind::Clipper(Clipper::new(clipper(*c), rate)),
        ir::EffectKind::Compressor(c) => Kind::Compressor(Compressor::new(compressor(*c), rate)),
        ir::EffectKind::Transient(t) => Kind::Transient(Transient::new(transient(*t), rate)),
        ir::EffectKind::ColorSat(c) => Kind::ColorSat(ColorSat::new(color_sat(*c), rate)),
        ir::EffectKind::Comb(c) => Kind::Comb(Comb::new(c.hz, c.feedback, c.forward, rate)),
        _ => return None,
    };
    Some((kind, Outer::empty()))
}

/// Whether `source` is strictly group-invariant (CC/constant/channel-global)
/// and never varies per voice within a group.
#[inline]
fn is_group_invariant_leaf(source: ir::Source) -> bool {
    matches!(
        source,
        ir::Source::Controller(_)
            | ir::Source::ControllerFrom { .. }
            | ir::Source::Constant
            | ir::Source::ChannelPressure
    )
}

#[inline]
fn is_group_invariant_source(group: &kontra_plan::Group, source: ir::Source) -> bool {
    match source {
        ir::Source::Shaped(id) => group
            .shapers
            .get(usize::from(id))
            .is_some_and(|t| t.smooth_s == 0.0 && !t.stepped && is_group_invariant_leaf(t.source)),
        other => is_group_invariant_leaf(other),
    }
}

/// Returns `true` when insert `slot` is an `Eq`/`EqPass` whose modulation routes
/// (if any) are strictly CC/channel-global `EqBandGain` routes (never Velocity,
/// Key, Envelope, LFO, Aftertouch, or `EffectParam`), so it can run once on the
/// group's summed rack instead of per voice.
pub fn is_group_invariant_eq(
    group: &kontra_plan::Group,
    slot: usize,
    kind: &ir::EffectKind,
) -> bool {
    if !matches!(kind, ir::EffectKind::Eq(_) | ir::EffectKind::EqPass { .. }) {
        return false;
    }
    group.mods.iter().all(|m| match m.route.target {
        ir::ParamAddr::EqBandGain { insert, .. } if usize::from(insert) == slot => {
            m.route.smooth_ms == 0.0 && is_group_invariant_source(group, m.route.source)
        }
        ir::ParamAddr::EffectParam { insert, .. } if usize::from(insert) == slot => false,
        _ => true,
    })
}

/// A group's per-voice units in slot order; empty when all of it is shared.
pub fn template(group: &kontra_plan::Group, rate: u32) -> Arc<[Unit]> {
    // Any wet slot no voice unit can run (a reverb, a delay, a limiter) ends
    // the voice's rack — even if initially bypassed — because a script can
    // un-bypass it at runtime and group slots must run strictly in order.
    let cut = group
        .inserts
        .iter()
        .position(|e| {
            e.as_ref().is_some_and(|e| {
                crate::group_racks::wet(&e.kind)
                    && !is_matrix_effect(&e.kind)
                    && !supported(&e.kind)
            })
        })
        .unwrap_or(group.inserts.len());
    let pre_cut = group.inserts.get(..cut).unwrap_or(&group.inserts);
    let split = group.amp_split_index().min(pre_cut.len());
    let last_drive = pre_cut
        .iter()
        .rposition(|e| e.as_ref().is_some_and(|e| is_drive(&e.kind)));
    let last_pre_drive = pre_cut
        .get(..split)
        .unwrap_or_default()
        .iter()
        .rposition(|e| e.as_ref().is_some_and(|e| is_drive(&e.kind)));
    let last_post_drive = pre_cut
        .get(split..)
        .unwrap_or_default()
        .iter()
        .rposition(|e| e.as_ref().is_some_and(|e| is_drive(&e.kind)))
        .map(|rel| split + rel);
    let mut combs = 0;
    pre_cut
        .iter()
        .enumerate()
        .filter_map(|(n, e)| {
            let e = e.as_ref()?;
            if is_matrix_effect(&e.kind) {
                let keep_in_rack = (n < split && last_pre_drive.is_some_and(|d| n < d))
                    || (n >= split && last_post_drive.is_some());
                if !keep_in_rack {
                    return None;
                }
                return Some(Unit {
                    insert: u8::try_from(n).ok()?,
                    kind: Kind::Matrix,
                    outer: Outer::empty(),
                    line: combs,
                    ramp: None,
                    tuned: None,
                });
            }
            let needs_voice = last_drive.is_some_and(|l| n <= l)
                || (route_depth::moved(&group.mods, n)
                    && !is_group_invariant_eq(group, n, &e.kind));
            if !needs_voice {
                return None;
            }
            let (kind, outer) = unit(&e.kind, rate)?;
            let line = combs;
            combs += usize::from(matches!(kind, Kind::Comb(_)));
            Some(Unit {
                insert: u8::try_from(n).ok()?,
                kind,
                outer,
                line,
                ramp: None,
                tuned: None,
            })
        })
        .collect()
}

/// Frames of delay line each comb of a voice needs.
#[must_use]
pub fn comb_line(rate: u32) -> usize {
    line_frames(rate, ir::COMB_LOWEST_HZ)
}

/// How many combs a template has.
#[must_use]
pub fn combs(units: &[Unit]) -> usize {
    units
        .iter()
        .filter(|u| matches!(u.kind, Kind::Comb(_)))
        .count()
}

/// Starts a voice's combs: their positions and delay lines cleared.
pub fn start(rack: &mut [Unit], lines: &mut [[f32; 2]]) {
    lines.fill([0.0; 2]);
    for u in rack {
        if let Kind::Comb(c) = &mut u.kind {
            c.reset();
        }
    }
}

/// Returns the SIMD-eligible LP stage count (`1` for LP2, `2` for LP4, or `0`
/// if ineligible) when `rack` is a single pre-amp, non-bypassed, non-ramping
/// `Kind::Filter`.
#[must_use]
#[inline]
pub fn single_lp_simd_stages(rack: &[Unit], inserts: &[Option<ir::Effect>], amp_split: u8) -> u8 {
    let [u] = rack else { return 0 };
    if u.insert >= amp_split || u.ramp.is_some() {
        return 0;
    }
    let Some(e) = inserts.get(usize::from(u.insert)).and_then(Option::as_ref) else {
        return 0;
    };
    if e.bypass {
        return 0;
    }
    match &u.kind {
        Kind::Filter(svf) => svf.lp_simd_stages(),
        _ => 0,
    }
}

/// Returns `true` when `rack` is a single pre-amp, non-bypassed, non-ramping
/// `Kind::Filter` eligible for 4-wide SIMD LP2/LP4 batching.
#[must_use]
#[inline]
pub fn is_single_lp2_simd_filter(
    rack: &[Unit],
    inserts: &[Option<ir::Effect>],
    amp_split: u8,
) -> bool {
    single_lp_simd_stages(rack, inserts, amp_split) != 0
}

/// Returns `Some(&mut Svf)` when `rack` satisfies [`is_single_lp2_simd_filter`].
#[inline]
pub fn single_lp2_simd_filter<'a>(
    rack: &'a mut [Unit],
    inserts: &[Option<ir::Effect>],
    amp_split: u8,
) -> Option<&'a mut Svf> {
    let [u] = rack else { return None };
    if u.insert >= amp_split || u.ramp.is_some() {
        return None;
    }
    let e = inserts
        .get(usize::from(u.insert))
        .and_then(Option::as_ref)?;
    if e.bypass {
        return None;
    }
    match &mut u.kind {
        Kind::Filter(svf) if svf.is_lp2_simd_eligible() => Some(svf),
        _ => None,
    }
}

/// Runs a voice's rack on `io` (before its envelope and gain), skipping
/// inserts a script has bypassed; a drive effect's output and dry levels
/// follow it, `spare` holding the dry (filters' fold into the matrix).
#[inline(always)]
fn run_unit_chunk(
    u: &mut Unit,
    e: &ir::Effect,
    chunk: &mut [[f32; 2]],
    spare: &mut [[f32; 2]],
    lines: &mut [[f32; 2]],
    rate: u32,
) {
    match &mut u.kind {
        Kind::Filter(f) => f.process(chunk),
        Kind::Cascade(c) => drive(chunk, spare, e, |io| c.process(io)),
        Kind::Clocked(c) => c.process(chunk),
        Kind::Eq(q) => q.process(chunk),
        Kind::Formant(f) => f.process(chunk),
        Kind::Wah(w) => drive(chunk, spare, e, |io| w.process(io)),
        Kind::SpectralMorph(m) => drive(chunk, spare, e, |io| m.process(io)),
        Kind::Shaper(s) => drive(chunk, spare, e, |io| {
            if matches!(
                e.kind,
                ir::EffectKind::Shaper(ir::Shaper {
                    curve: ir::DriveCurve::MonoTable { .. },
                    ..
                })
            ) {
                for f in io.iter_mut() {
                    let m = 0.5 * (f[0] + f[1]);
                    *f = [m, m];
                }
            }
            u.outer.before(io);
            s.process(io);
            u.outer.after(io);
        }),
        Kind::Strip(c, s) => drive(chunk, spare, e, |io| {
            c.process(io);
            u.outer.before(io);
            s.process(io);
            u.outer.after(io);
        }),
        Kind::Crush(c) => drive(chunk, spare, e, |io| c.process(io)),
        Kind::Overdrive(o) => drive(chunk, spare, e, |io| o.process(io)),
        Kind::Clipper(c) => drive(chunk, spare, e, |io| c.process(io)),
        Kind::Compressor(c) => drive(chunk, spare, e, |io| c.process(io)),
        Kind::Transient(t) => drive(chunk, spare, e, |io| t.process(io)),
        Kind::ColorSat(c) => drive(chunk, spare, e, |io| c.process(io)),
        Kind::Comb(c) => {
            let each = comb_line(rate);
            let line = lines.get_mut(u.line * each..(u.line + 1) * each);
            drive(chunk, spare, e, |io| {
                if let Some(line) = line {
                    c.process(io, line);
                }
            });
        }
        Kind::Matrix => {
            let [[ll, lr], [rl, rr]] = kontra_effects::matrix::matrix(e);
            if lr == 0.0 && rl == 0.0 {
                if ll == 1.0 && rr == 1.0 {
                    return;
                }
                let (chunks, rem) = chunk.as_chunks_mut::<4>();
                for blk in chunks {
                    for f in blk {
                        f[0] = f[0].algebraic_mul(ll);
                        f[1] = f[1].algebraic_mul(rr);
                    }
                }
                for f in rem {
                    f[0] = f[0].algebraic_mul(ll);
                    f[1] = f[1].algebraic_mul(rr);
                }
            } else {
                for [l, r] in chunk.iter_mut() {
                    let (in_l, in_r) = (*l, *r);
                    *l = ll.algebraic_mul(in_l).algebraic_add(lr.algebraic_mul(in_r));
                    *r = rl.algebraic_mul(in_l).algebraic_add(rr.algebraic_mul(in_r));
                }
            }
        }
    }
}

pub fn process(
    rack: &mut [Unit],
    inserts: &[Option<ir::Effect>],
    io: &mut [[f32; 2]],
    spare: &mut [[f32; 2]],
    lines: &mut [[f32; 2]],
    rate: u32,
) {
    if rack.is_empty() || io.is_empty() {
        return;
    }
    for u in rack {
        let Some(e) = inserts.get(usize::from(u.insert)).and_then(Option::as_ref) else {
            continue;
        };
        if e.bypass {
            continue;
        }
        if u.ramp.as_ref().is_none_or(|r| r.at >= r.len) {
            run_unit_chunk(u, e, io, spare, lines, rate);
            continue;
        }
        let mut rest = &mut io[..];
        while !rest.is_empty() {
            let n = match &u.ramp {
                Some(r) if r.at < r.len => rest.len().min((TICK - r.at % TICK) as usize),
                _ => rest.len(),
            };
            let (chunk, tail) = rest.split_at_mut(n);
            run_unit_chunk(u, e, chunk, spare, lines, rate);
            if let Some(r) = &mut u.ramp
                && r.at < r.len
            {
                r.at += n as u32;
                if r.at.is_multiple_of(TICK) || r.at >= r.len {
                    let k =
                        route_depth::lerp(&r.from, &r.to, (r.at as f32 / r.len as f32).min(1.0));
                    tune(&mut u.kind, &mut u.outer, Tune::Effect(&k), rate);
                }
            }
            rest = tail;
        }
    }
}

#[inline]
fn drive(
    io: &mut [[f32; 2]],
    spare: &mut [[f32; 2]],
    e: &ir::Effect,
    f: impl FnOnce(&mut [[f32; 2]]),
) {
    let mut dry = spare.get_mut(..io.len()).filter(|_| e.dry != 0.0);
    if let Some(dry) = &mut dry {
        dry.copy_from_slice(io);
    }
    f(io);
    if e.output != 1.0 {
        let out_g = e.output;
        let (chunks, rem) = io.as_flattened_mut().as_chunks_mut::<8>();
        for c in chunks {
            for x in c {
                *x = x.algebraic_mul(out_g);
            }
        }
        for x in rem {
            *x = x.algebraic_mul(out_g);
        }
    }
    if let Some(dry) = dry {
        kontra_dsp::core::simd::mix_scaled_stereo(io, dry, e.dry, e.dry);
    }
}

pub fn tune_unit(u: &mut Unit, t: Tune<'_>, ramp: Option<Ramp>, rate: u32) {
    let unchanged = match (&u.tuned, &t) {
        (Some(prev), Tune::Effect(e)) => ramp.is_none() && u.ramp.is_none() && prev == *e,
        _ => false,
    };
    u.ramp = ramp;
    if unchanged {
        return;
    }
    u.tuned = match &t {
        Tune::Effect(e) if u.ramp.is_none() => Some((*e).clone()),
        _ => None,
    };
    tune(&mut u.kind, &mut u.outer, t, rate);
}

fn tune(kind: &mut Kind, outer: &mut Outer, t: Tune<'_>, rate: u32) {
    match (kind, t) {
        (Kind::Filter(f), Tune::Filter(hz, k)) => {
            f.set_cutoff(hz, rate);
            f.set_damping(k);
        }
        (Kind::Filter(f), Tune::Effect(ir::EffectKind::Filter(v))) => {
            f.retune(shape(v), rate);
        }
        (Kind::Clocked(c), Tune::Clocked(knobs)) => c.set(knobs),
        (Kind::Eq(q), Tune::Eq(bells)) => q.retune(bells, rate),
        (Kind::Eq(q), Tune::EqPass(bells, hp_hz, lp_hz)) => {
            q.retune_pass(bells, hp_hz, lp_hz, rate)
        }
        (
            Kind::Eq(q),
            Tune::Effect(ir::EffectKind::EqPass {
                bands,
                hp_hz,
                lp_hz,
            }),
        ) => q.retune_pass(*bands, *hp_hz, *lp_hz, rate),
        (Kind::Comb(c), Tune::Comb(hz, feedback)) => c.set(hz, feedback, rate),
        (Kind::Formant(f), Tune::Effect(ir::EffectKind::Formant(v))) => f.set(vowels(*v), rate),
        (Kind::Wah(w), Tune::Effect(ir::EffectKind::Wah(v))) => w.set(wah(*v)),
        (Kind::SpectralMorph(m), Tune::Effect(ir::EffectKind::SpectralMorph(v))) => {
            m.set(spectral_morph(v));
            m.set_shared_fingerprints(v.fingerprints.clone());
        }
        (Kind::Shaper(s), Tune::Effect(ir::EffectKind::Shaper(v))) => {
            let new = shaper(v, rate);
            s.retune(&new.core);
            outer.retune(&new.outer);
        }
        // Coefficients only: a script moving COMPRESS allocates nothing.
        (Kind::Strip(c, s), Tune::Effect(ir::EffectKind::Strip(v))) => {
            c.set(compressor(v.compressor), rate);
            let new = shaper(&v.shaper, rate);
            s.retune(&new.core);
            outer.retune(&new.outer);
        }
        (Kind::Crush(c), Tune::Effect(ir::EffectKind::Crush(v))) => c.set(reduction(*v, rate)),
        (Kind::Overdrive(o), Tune::Effect(ir::EffectKind::Overdrive(v))) => o.set(voicing(v), rate),
        (Kind::Cascade(c), Tune::Effect(ir::EffectKind::Cascade(v))) => c.set(cascade(*v)),
        (Kind::Clipper(c), Tune::Effect(ir::EffectKind::Clipper(v))) => c.set(clipper(*v), rate),
        (Kind::Compressor(c), Tune::Effect(ir::EffectKind::Compressor(v))) => {
            c.set(compressor(*v), rate);
        }
        (Kind::Transient(t), Tune::Effect(ir::EffectKind::Transient(v))) => t.set(transient(*v)),
        (Kind::ColorSat(c), Tune::Effect(ir::EffectKind::ColorSat(v))) => c.set(color_sat(*v)),
        _ => {}
    }
}

/// A moved unit's new settings.
pub enum Tune<'a> {
    Filter(f32, [f32; 3]),
    Clocked([f32; 2]),
    Eq([ir::Bell; 4]),
    EqPass([ir::Bell; 4], Option<f32>, Option<f32>),
    /// A comb's pitch in Hz and feedback.
    Comb(f32, f32),
    /// Borrowed: an effect's settings outweigh the other moves.
    Effect(&'a ir::EffectKind),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(threshold_db: f32) -> ir::EffectKind {
        ir::EffectKind::Strip(ir::Strip {
            compressor: ir::Compressor {
                threshold_db,
                ratio: 8.0,
                knee_db: 0.0,
                attack_ms: 1.0,
                release_ms: 50.0,
                makeup_db: 0.0,
                makeup_slope: 0.0,
                link: true,
                link_mode: ir::CompLinkMode::StereoMax,
                mix: 1.0,
                detector: ir::Detector::Input,
                sidechain_hz: None,
                sidechain_bus: None,
            },
            shaper: ir::Shaper {
                pre_lowpass_hz: None,
                curve: ir::DriveCurve::Soft(0.0),
                lowpass_hz: None,
                highpass_hz: None,
                sections: ir::Sections::NONE,
            },
        })
    }

    /// A script moving a group rack's strip on a sounding voice (COMPRESS
    /// up: the threshold down) retunes the voice's own unit.
    #[test]
    fn a_sounding_voice_takes_its_strips_new_settings() {
        let rate = 48_000;
        let open = strip(0.0);
        let Some((kind, outer)) = unit(&open, rate) else {
            panic!("no strip unit");
        };
        let mut rack = [Unit {
            insert: 0,
            kind,
            outer,
            line: 0,
            ramp: None,
            tuned: None,
        }];
        let mut inserts = [Some(ir::Effect {
            kind: open,
            bypass: false,
            output: 1.0,
            dry: 0.0,
        })];
        let mut spare = vec![[0.0; 2]; 256];
        let mut peak = |rack: &mut [Unit], inserts: &[Option<ir::Effect>]| {
            let mut top = 0.0f32;
            for block in 0..100 {
                let mut io: Vec<[f32; 2]> = (0..256)
                    .map(|i| {
                        let t = (block * 256 + i) as f32 / rate as f32;
                        [0.5 * (std::f32::consts::TAU * 1000.0 * t).sin(); 2]
                    })
                    .collect();
                process(rack, inserts, &mut io, &mut spare, &mut [], rate);
                if block > 80 {
                    top = io.iter().fold(top, |p, f| p.max(f[0].abs()));
                }
            }
            top
        };
        let before = peak(&mut rack, &inserts);
        let squeezed = strip(-30.0);
        inserts[0] = Some(ir::Effect {
            kind: squeezed.clone(),
            bypass: false,
            output: 1.0,
            dry: 0.0,
        });
        tune_unit(&mut rack[0], Tune::Effect(&squeezed), None, rate);
        let after = peak(&mut rack, &inserts);
        assert!(after < 0.5 * before, "not retuned: {before} then {after}");
    }

    /// KT-21: a group clocked phaser or vowel filter placed before a drive
    /// runs per-voice in true signal order inside the voice rack and retunes
    /// live without allocation.
    #[test]
    fn kt21_clocked_filter_before_drive_runs_per_voice_in_signal_order() {
        let rate = 48_000;
        let mut g = kontra_plan::Group::standard();
        g.inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::Clocked(ir::Clocked {
                    shape: ir::ClockedShape::Allpass,
                    cutoff: 0.2,
                    resonance: 0.8,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::Shaper(ir::Shaper {
                    pre_lowpass_hz: None,
                    curve: ir::DriveCurve::Soft(0.75),
                    lowpass_hz: None,
                    highpass_hz: None,
                    sections: ir::Sections::NONE,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
        ];
        let tmpl = template(&g, rate);
        assert_eq!(tmpl.len(), 2, "clocked + shaper must both run per-voice");
        assert!(matches!(tmpl[0].kind, Kind::Clocked(_)) && tmpl[0].insert == 0);
        assert!(matches!(tmpl[1].kind, Kind::Shaper(_)) && tmpl[1].insert == 1);
        assert_eq!(crate::group_racks::split(&g, &tmpl), None);

        let mut rack: Vec<Unit> = tmpl.iter().cloned().collect();
        let mut spare = vec![[0.0; 2]; 256];
        let mut run = |rack: &mut [Unit]| -> f32 {
            let mut io: Vec<[f32; 2]> = (0..256)
                .map(|i| {
                    let t = i as f32 / rate as f32;
                    [0.6 * (std::f32::consts::TAU * 600.0 * t).sin(); 2]
                })
                .collect();
            process(rack, &g.inserts, &mut io, &mut spare, &mut [], rate);
            io.iter().map(|f| f[0] * f[0]).sum::<f32>().sqrt()
        };
        let r0 = run(&mut rack);
        tune_unit(&mut rack[0], Tune::Clocked([0.9, 0.8]), None, rate);
        let r1 = run(&mut rack);
        assert!(
            r0 > 0.1 && r1 > 0.1 && (r0 - r1).abs() > 1e-3,
            "{r0} vs {r1}"
        );
    }

    #[test]
    fn voice_rack_runs_eq_pass_wah_spectral_morph_and_color_sat_per_voice() {
        let rate = 48_000;
        let mut g = kontra_plan::Group::standard();
        g.inserts = vec![
            Some(ir::Effect {
                kind: ir::EffectKind::EqPass {
                    bands: [ir::Bell::FLAT; 4],
                    hp_hz: Some(250.0),
                    lp_hz: Some(6_000.0),
                },
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::Wah(ir::Wah {
                    peak_hz: 1200.0,
                    peak_q: 4.0,
                    peak_gain: 2.0,
                    low_hz: 200.0,
                    low_gain: 0.5,
                    mid_hz: 1500.0,
                    mid_gain: 0.2,
                    high_hz: 3200.0,
                    high_gain: 4.0,
                    mono: false,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::SpectralMorph(ir::SpectralMorph {
                    morph: 0.5,
                    amount: 0.8,
                    bank: 0,
                    tracking: false,
                    fingerprints: None,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
            Some(ir::Effect {
                kind: ir::EffectKind::ColorSat(ir::ColorSat {
                    character: 2,
                    drive: 0.7,
                    boost: false,
                    boost_db: 0.0,
                    bass_saver: 0.2,
                    lpf_hz: 16_000.0,
                    hpf_hz: 40.0,
                    bass_db: 0.0,
                    mid_db: 0.0,
                    mid_hz: 1000.0,
                    mid_q: 1.0,
                    treble_db: 0.0,
                    mix: 1.0,
                }),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            }),
        ];
        let tmpl = template(&g, rate);
        assert_eq!(
            tmpl.len(),
            4,
            "all 4 slots up to ColorSat must run per-voice"
        );
        assert!(matches!(tmpl.first().map(|u| &u.kind), Some(Kind::Eq(_))));
        assert!(matches!(tmpl.get(1).map(|u| &u.kind), Some(Kind::Wah(_))));
        assert!(matches!(
            tmpl.get(2).map(|u| &u.kind),
            Some(Kind::SpectralMorph(_))
        ));
        assert!(matches!(
            tmpl.get(3).map(|u| &u.kind),
            Some(Kind::ColorSat(_))
        ));
        assert_eq!(crate::group_racks::split(&g, &tmpl), None);

        let mut rack: Vec<Unit> = tmpl.iter().cloned().collect();
        let mut spare = vec![[0.0; 2]; 256];
        let mut io: Vec<[f32; 2]> = (0..256)
            .map(|i| [(std::f32::consts::TAU * 440.0 * i as f32 / rate as f32).sin() * 0.4; 2])
            .collect();
        let dry = io.clone();
        process(&mut rack, &g.inserts, &mut io, &mut spare, &mut [], rate);
        assert!(io.iter().flatten().all(|v| v.is_finite()));
        assert_ne!(io, dry);
    }

    #[test]
    fn voice_rack_runs_expanded_inline_kinds_without_growing_unit() {
        assert!(
            std::mem::size_of::<Kind>() <= KIND_BYTES,
            "Kind grew to {} > {KIND_BYTES}",
            std::mem::size_of::<Kind>()
        );
        assert!(
            std::mem::size_of::<Unit>() <= 1840,
            "Unit grew to {} > 1840",
            std::mem::size_of::<Unit>()
        );
        let rate = 48_000;
        let cases: &[(&str, ir::EffectKind, ir::EffectKind)] = &[
            (
                "Cascade",
                ir::EffectKind::Cascade(ir::Cascade {
                    hz: 600.0,
                    shifts: [0.0; 2],
                    stages: [ir::CascadeStage {
                        q: 0.7,
                        limit: 1.0,
                        peak: 0.0,
                        morph: 0.0,
                        wet: 1.0,
                    }; 3],
                    gain: 1.0,
                }),
                ir::EffectKind::Cascade(ir::Cascade {
                    hz: 6_000.0,
                    shifts: [0.0; 2],
                    stages: [ir::CascadeStage {
                        q: 0.7,
                        limit: 1.0,
                        peak: 0.0,
                        morph: 0.0,
                        wet: 1.0,
                    }; 3],
                    gain: 1.0,
                }),
            ),
            (
                "Compressor",
                ir::EffectKind::Compressor(ir::Compressor {
                    threshold_db: 0.0,
                    ratio: 8.0,
                    knee_db: 0.0,
                    attack_ms: 1.0,
                    release_ms: 40.0,
                    makeup_db: 0.0,
                    makeup_slope: 0.0,
                    link: true,
                    link_mode: ir::CompLinkMode::StereoMax,
                    mix: 1.0,
                    detector: ir::Detector::Input,
                    sidechain_hz: None,
                    sidechain_bus: None,
                }),
                ir::EffectKind::Compressor(ir::Compressor {
                    threshold_db: -30.0,
                    ratio: 8.0,
                    knee_db: 0.0,
                    attack_ms: 1.0,
                    release_ms: 40.0,
                    makeup_db: 0.0,
                    makeup_slope: 0.0,
                    link: true,
                    link_mode: ir::CompLinkMode::StereoMax,
                    mix: 1.0,
                    detector: ir::Detector::Input,
                    sidechain_hz: None,
                    sidechain_bus: None,
                }),
            ),
            (
                "Transient",
                ir::EffectKind::Transient(ir::Transient {
                    attack: -0.5,
                    sustain: 0.0,
                    gain_db: 0.0,
                    clip: false,
                    sidechain_bus: None,
                }),
                ir::EffectKind::Transient(ir::Transient {
                    attack: 0.9,
                    sustain: 0.5,
                    gain_db: 6.0,
                    clip: false,
                    sidechain_bus: None,
                }),
            ),
            (
                "Clipper",
                ir::EffectKind::Clipper(ir::Clipper {
                    drive: 1.0,
                    limit: 1.0,
                    tone_hz: 8000.0,
                    coupling_hz: 60.0,
                    saturation: 0.2,
                    slope: 1.0,
                    asymmetry: 0.0,
                    dc_hz: 15.0,
                    mono: false,
                }),
                ir::EffectKind::Clipper(ir::Clipper {
                    drive: 16.0,
                    limit: 0.3,
                    tone_hz: 1200.0,
                    coupling_hz: 60.0,
                    saturation: 1.0,
                    slope: 2.0,
                    asymmetry: 0.4,
                    dc_hz: 15.0,
                    mono: false,
                }),
            ),
        ];

        for (name, a, b) in cases {
            let mut g = kontra_plan::Group::standard();
            g.inserts = vec![Some(ir::Effect {
                kind: a.clone(),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            })];
            let mut rack: Vec<Unit> = if is_drive(a) {
                let tmpl = template(&g, rate);
                assert_eq!(tmpl.len(), 1, "{name}: expected per-voice drive unit");
                tmpl.iter().cloned().collect()
            } else {
                let (kind, outer) = unit(a, rate).unwrap_or_else(|| panic!("{name}: no unit"));
                vec![Unit {
                    insert: 0,
                    kind,
                    outer,
                    line: 0,
                    ramp: None,
                    tuned: None,
                }]
            };
            let mut spare = vec![[0.0; 2]; 256];
            let signal = || -> Vec<[f32; 2]> {
                (0..256)
                    .map(|i| {
                        let t = i as f32 / rate as f32;
                        let s = ((std::f32::consts::TAU * 220.0 * t).sin()
                            + 0.5 * (std::f32::consts::TAU * 1320.0 * t).sin())
                            * 0.5;
                        [s, s]
                    })
                    .collect()
            };
            let mut io_a = signal();
            process(&mut rack, &g.inserts, &mut io_a, &mut spare, &mut [], rate);
            assert!(io_a.iter().flatten().all(|v| v.is_finite()), "{name}: NaN");

            tune_unit(&mut rack[0], Tune::Effect(b), None, rate);
            g.inserts[0].as_mut().unwrap().kind = b.clone();
            let mut io_b = signal();
            process(&mut rack, &g.inserts, &mut io_b, &mut spare, &mut [], rate);
            assert!(io_b.iter().flatten().all(|v| v.is_finite()), "{name}: NaN");
            assert_ne!(io_a, io_b, "{name}: live retune did not change audio");
        }
    }
}
