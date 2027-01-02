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

use kontra_dsp::delay::{Comb, line_frames};
use kontra_dsp::drive::{Clipper, ColorSat, Core, Crush, Outer, Overdrive};
use kontra_dsp::dynamics::{Compressor, Transient};
use kontra_dsp::filter::{Cascade, Clocked, ClockedShape, Formant, SpectralMorph, Svf, Wah};
use kontra_effects::processors::{
    cascade, clipper, color_sat, compressor, reduction, shaper, spectral_morph, transient, voicing,
    wah,
};
use kontra_effects::summed::{VoiceEq, shape, vowels};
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
    /// The last settings the unit took when no ramp moved it since:
    /// the same again changes nothing, so a refresh skips it.
    pub tuned: Option<Tuned>,
}

/// Compact cache of the last parameters applied to a [`Unit`].
#[derive(Clone)]
pub enum Tuned {
    Filter(f32, [f32; 3]),
    Clocked([f32; 2]),
    Comb(f32, f32),
    Eq([ir::Bell; 4], Option<(Option<f32>, Option<f32>)>),
    Effect(ir::EffectKind),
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
    Eq(VoiceEq),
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
        ir::EffectKind::Eq(bells) => Kind::Eq(VoiceEq::new(*bells, rate)),
        ir::EffectKind::EqPass {
            bands,
            hp_hz,
            lp_hz,
        } => Kind::Eq(VoiceEq::with_pass(*bands, *hp_hz, *lp_hz, rate)),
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
pub(crate) fn is_group_invariant_source(group: &kontra_plan::Group, source: ir::Source) -> bool {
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
pub fn apply_matrix_buf(io: &mut [[f32; 2]], e: &ir::Effect) {
    let [[ll, lr], [rl, rr]] = kontra_effects::matrix::matrix(e);
    if lr == 0.0 && rl == 0.0 {
        if ll != 1.0 || rr != 1.0 {
            for f in io.iter_mut() {
                f[0] = f[0].algebraic_mul(ll);
                f[1] = f[1].algebraic_mul(rr);
            }
        }
    } else {
        for [l, r] in io.iter_mut() {
            let (in_l, in_r) = (*l, *r);
            *l = ll.algebraic_mul(in_l).algebraic_add(lr.algebraic_mul(in_r));
            *r = rl.algebraic_mul(in_l).algebraic_add(rr.algebraic_mul(in_r));
        }
    }
}

pub const MAX_BATCH_STAGES: usize = 4;
const MAX_BATCH_BUCKETS: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StageTag {
    Lp2,
    Lp4,
    SvfFull1,
    SvfFull2,
    OnePole,
    Huovilainen,
    ZeroDelay,
    SallenKey,
    ArLp,
    Eq,
    Overdrive(usize),
    Shaper(u8),
    Matrix,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BatchMode {
    PostOrCommuted,
    PreAmpExact,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct BatchSig {
    pub mode: BatchMode,
    pub len: u8,
    pub stages: [StageTag; MAX_BATCH_STAGES],
}

#[derive(Clone, Copy)]
pub struct VoiceBatchPlan {
    pub sig: BatchSig,
    pub unit_idx: [u8; MAX_BATCH_STAGES],
}

#[derive(Clone, Copy)]
struct BatchBucket {
    sig: BatchSig,
    voices: [usize; 8],
    unit_idx: [[u8; MAX_BATCH_STAGES]; 8],
    count: usize,
}

impl BatchBucket {
    const EMPTY: Self = Self {
        sig: BatchSig {
            mode: BatchMode::PostOrCommuted,
            len: 0,
            stages: [StageTag::Lp2; MAX_BATCH_STAGES],
        },
        voices: [0; 8],
        unit_idx: [[0; MAX_BATCH_STAGES]; 8],
        count: 0,
    };
}

pub enum PushOutcome {
    Queued,
    Overflow,
    Full([usize; 8], [[u8; MAX_BATCH_STAGES]; 8], BatchSig),
}

pub struct BatchBuckets {
    slots: [BatchBucket; MAX_BATCH_BUCKETS],
    len: usize,
}

impl Default for BatchBuckets {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl BatchBuckets {
    #[inline]
    pub const fn new() -> Self {
        Self {
            slots: [BatchBucket::EMPTY; MAX_BATCH_BUCKETS],
            len: 0,
        }
    }

    #[inline]
    pub fn reset(&mut self) {
        self.len = 0;
    }

    #[inline]
    pub fn push(&mut self, index: usize, plan: VoiceBatchPlan) -> PushOutcome {
        let bi = match self
            .slots
            .iter()
            .take(self.len)
            .position(|b| b.sig == plan.sig)
        {
            Some(bi) => bi,
            None if self.len < MAX_BATCH_BUCKETS => {
                let bi = self.len;
                let Some(b) = self.slots.get_mut(bi) else {
                    return PushOutcome::Overflow;
                };
                b.sig = plan.sig;
                b.count = 0;
                self.len += 1;
                bi
            }
            None => return PushOutcome::Overflow,
        };
        let Some(b) = self.slots.get_mut(bi) else {
            return PushOutcome::Overflow;
        };
        let c = b.count;
        if let (Some(vs), Some(us)) = (b.voices.get_mut(c), b.unit_idx.get_mut(c)) {
            *vs = index;
            *us = plan.unit_idx;
            b.count = c + 1;
        }
        if b.count == 8 {
            b.count = 0;
            PushOutcome::Full(b.voices, b.unit_idx, b.sig)
        } else {
            PushOutcome::Queued
        }
    }

    #[inline]
    pub fn flush<S>(
        &self,
        state: &mut S,
        mut emit_four: impl FnMut(&mut S, [usize; 4], [[u8; MAX_BATCH_STAGES]; 4], BatchSig),
        mut emit_scalar: impl FnMut(&mut S, usize),
    ) {
        for b in self.slots.iter().take(self.len) {
            let mut off = 0usize;
            if b.count >= 4
                && let (Some(&v), Some(&u)) =
                    (b.voices.first_chunk::<4>(), b.unit_idx.first_chunk::<4>())
            {
                emit_four(state, v, u, b.sig);
                off = 4;
            }
            for &index in b.voices.iter().take(b.count).skip(off) {
                emit_scalar(state, index);
            }
        }
    }
}

#[inline]
fn split_head_4_mut<T>(
    slice: &mut [T],
    base: usize,
    [i0, i1, i2, i3]: [usize; 4],
) -> Option<([&mut T; 4], &mut [T])> {
    let (_, r0) = slice.split_at_mut_checked(i0.checked_sub(base)?)?;
    let (v0, r1) = r0.split_first_mut()?;
    let (_, r1) = r1.split_at_mut_checked(i1.checked_sub(i0 + 1)?)?;
    let (v1, r2) = r1.split_first_mut()?;
    let (_, r2) = r2.split_at_mut_checked(i2.checked_sub(i1 + 1)?)?;
    let (v2, r3) = r2.split_first_mut()?;
    let (_, r3) = r3.split_at_mut_checked(i3.checked_sub(i2 + 1)?)?;
    let (v3, rest) = r3.split_first_mut()?;
    Some(([v0, v1, v2, v3], rest))
}

#[inline]
pub fn split_4_mut<T>(slice: &mut [T], idx: [usize; 4]) -> Option<[&mut T; 4]> {
    Some(split_head_4_mut(slice, 0, idx)?.0)
}

#[inline]
pub fn split_8_mut<T>(
    slice: &mut [T],
    [i0, i1, i2, i3, i4, i5, i6, i7]: [usize; 8],
) -> Option<[&mut T; 8]> {
    let ([v0, v1, v2, v3], rest) = split_head_4_mut(slice, 0, [i0, i1, i2, i3])?;
    let ([v4, v5, v6, v7], _) = split_head_4_mut(rest, i3 + 1, [i4, i5, i6, i7])?;
    Some([v0, v1, v2, v3, v4, v5, v6, v7])
}

#[inline]
pub fn classify_rack_units(
    rack: &[Unit],
    inserts: &[Option<ir::Effect>],
    amp_split: u8,
) -> Option<(
    bool,
    u8,
    [StageTag; MAX_BATCH_STAGES],
    [u8; MAX_BATCH_STAGES],
)> {
    let mut stages = [StageTag::Lp2; MAX_BATCH_STAGES];
    let mut unit_idx = [0u8; MAX_BATCH_STAGES];
    let (mut count, mut any_pre, mut any_post) = (0usize, false, false);
    for (idx, u) in rack.iter().enumerate() {
        let Some(e) = inserts.get(usize::from(u.insert)).and_then(Option::as_ref) else {
            continue;
        };
        if e.bypass {
            continue;
        }
        if count >= MAX_BATCH_STAGES || u.ramp.as_ref().is_some_and(|r| r.at < r.len) {
            return None;
        }
        let is_post = u.insert >= amp_split;
        any_post |= is_post;
        any_pre |= !is_post;
        if any_pre && any_post {
            return None;
        }
        let tag = match &u.kind {
            Kind::Filter(svf) => match svf.lp_simd_stages() {
                1 => StageTag::Lp2,
                2 => StageTag::Lp4,
                _ => match svf.full_simd_stages() {
                    1 => StageTag::SvfFull1,
                    2 => StageTag::SvfFull2,
                    _ if svf.is_one_pole_simd_eligible() => StageTag::OnePole,
                    _ if svf.is_huovilainen_simd_eligible() => StageTag::Huovilainen,
                    _ if svf.is_zero_delay_simd_eligible() => StageTag::ZeroDelay,
                    _ if svf.is_sallen_key_simd_eligible() => StageTag::SallenKey,
                    _ if svf.is_ar_lp_simd_eligible() => StageTag::ArLp,
                    _ => return None,
                },
            },
            Kind::Eq(_) => StageTag::Eq,
            Kind::Overdrive(od) => {
                let cid = od.curve_id();
                if !od.is_batch_ready() || cid == 0 {
                    return None;
                }
                StageTag::Overdrive(cid)
            }
            Kind::Shaper(core) => {
                let btag = core.simd_batch_tag();
                if btag == 0
                    || !u.outer.is_empty()
                    || matches!(
                        e.kind,
                        ir::EffectKind::Shaper(ir::Shaper {
                            curve: ir::DriveCurve::MonoTable { .. },
                            ..
                        })
                    )
                {
                    return None;
                }
                StageTag::Shaper(btag)
            }
            Kind::Matrix => StageTag::Matrix,
            _ => return None,
        };
        if let (Some(st), Some(ui)) = (stages.get_mut(count), unit_idx.get_mut(count)) {
            *st = tag;
            *ui = u8::try_from(idx).ok()?;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    Some((any_post, u8::try_from(count).ok()?, stages, unit_idx))
}

macro_rules! define_run_chain_eq_batch {
    ($fn_name:ident, $n:expr, $split:ident, $eq_fn:ident, [$($c:ident, $e:ident, $l:ident, $m:ident, $b:ident);+]) => {
        #[inline]
        pub fn $fn_name(chains: &mut [crate::chain::Chain], idx: [usize; $n], len: usize) -> bool {
            let Some([$($c),+]) = $split(chains, idx) else {
                return false;
            };
            let ($(Some((($e, $l, $m), $b))),+) = (
                $($c.group.as_mut().and_then(|(_, r)| r.single_bells_fast()).zip($c.mix.get_mut(..len))),+
            ) else {
                return false;
            };
            VoiceEq::$eq_fn([$($e),+], [$(&mut *$b),+]);
            $($l.matrix($b, $m);)+
            $($c.live = false;)+
            true
        }
    };
}

define_run_chain_eq_batch!(
    run_chain_eq_batch_4, 4, split_4_mut, process_4_batch,
    [c0, e0, l0, m0, b0; c1, e1, l1, m1, b1; c2, e2, l2, m2, b2; c3, e3, l3, m3, b3]
);
define_run_chain_eq_batch!(
    run_chain_eq_batch_8, 8, split_8_mut, process_8_batch,
    [c0, e0, l0, m0, b0; c1, e1, l1, m1, b1; c2, e2, l2, m2, b2; c3, e3, l3, m3, b3;
     c4, e4, l4, m4, b4; c5, e5, l5, m5, b5; c6, e6, l6, m6, b6; c7, e7, l7, m7, b7]
);

#[inline]
pub fn apply_drive_out_dry(io: &mut [[f32; 2]], e: &ir::Effect, dry: &[[f32; 2]]) {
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
    if e.dry != 0.0 && !dry.is_empty() {
        kontra_dsp::core::simd::mix_scaled_stereo(io, dry, e.dry, e.dry);
    }
}

#[inline]
pub fn resolve_filter(
    f: ir::Filter,
    offset_hz: f32,
    octaves: f32,
    q: f32,
    resonance: f32,
) -> (f32, [f32; 3]) {
    let hz = if octaves == 0.0 {
        f.hz
    } else {
        f.hz * kontra_dsp::core::math::fast_exp2_f32(f.octaves * octaves)
    };
    let hz = if offset_hz == 0.0 {
        hz
    } else {
        (hz + offset_hz).max(1.0)
    };
    let q_scale = if q == 0.0 {
        1.0
    } else {
        kontra_dsp::core::math::fast_exp2_f32(-f.q_octaves * q)
    };
    (
        hz,
        f.damping
            .map(|k| ((2.0 - (2.0 - k) * resonance) * q_scale).max(MIN_DAMPING)),
    )
}

#[inline]
pub fn resolve_comb(c: ir::Comb, octaves: f32, resonance: f32) -> (f32, f32) {
    let hz = if octaves == 0.0 {
        c.hz
    } else {
        c.hz * kontra_dsp::core::math::fast_exp2_f32(c.octaves * octaves)
    };
    (
        hz.clamp(ir::COMB_LOWEST_HZ, 20_000.0),
        (c.feedback * resonance).clamp(0.0, 0.999),
    )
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
    apply_drive_out_dry(io, e, dry.as_deref().unwrap_or(&[]));
}

#[inline]
fn opt_hz_close(a: Option<f32>, b: Option<f32>) -> bool {
    a.zip(b).map_or(a.is_none() && b.is_none(), |(x, y)| {
        (x - y).abs() <= 1e-6 * y.max(1.0)
    })
}

#[inline]
fn bells_close(a: &[ir::Bell; 4], b: &[ir::Bell; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| {
        x.shape == y.shape
            && (x.hz - y.hz).abs() <= 1e-6 * y.hz.max(1.0)
            && (x.q - y.q).abs() <= 1e-6
            && (x.gain_db - y.gain_db).abs() <= 1e-6
    })
}

pub fn tune_unit(u: &mut Unit, t: Tune<'_>, ramp: Option<Ramp>, rate: u32) {
    let unchanged = ramp.is_none()
        && u.ramp.is_none()
        && match (&u.tuned, &t) {
            (Some(Tuned::Filter(phz, pk)), Tune::Filter(hz, k)) => {
                (phz - hz).abs() <= 1e-6 * hz.max(1.0)
                    && pk.iter().zip(k).all(|(a, b)| (a - b).abs() <= 1e-6)
            }
            (Some(Tuned::Clocked([pc, pr])), Tune::Clocked([c, r])) => {
                (pc - c).abs() <= 1e-6 && (pr - r).abs() <= 1e-6
            }
            (Some(Tuned::Comb(phz, pfb)), Tune::Comb(hz, fb)) => {
                (phz - hz).abs() <= 1e-6 * hz.max(1.0) && (pfb - fb).abs() <= 1e-6
            }
            (Some(Tuned::Eq(pb, None)), Tune::Eq(b)) => bells_close(pb, b),
            (Some(Tuned::Eq(pb, Some((php, plp)))), Tune::EqPass(b, hp, lp)) => {
                bells_close(pb, b) && opt_hz_close(*php, *hp) && opt_hz_close(*plp, *lp)
            }
            (Some(Tuned::Effect(prev)), Tune::Effect(e)) => prev == *e,
            _ => false,
        };
    u.ramp = ramp;
    if unchanged {
        return;
    }
    u.tuned = if u.ramp.is_none() {
        Some(match &t {
            Tune::Filter(hz, k) => Tuned::Filter(*hz, *k),
            Tune::Clocked(knobs) => Tuned::Clocked(*knobs),
            Tune::Comb(hz, fb) => Tuned::Comb(*hz, *fb),
            Tune::Eq(bells) => Tuned::Eq(*bells, None),
            Tune::EqPass(bells, hp, lp) => Tuned::Eq(*bells, Some((*hp, *lp))),
            Tune::Effect(e) => Tuned::Effect((*e).clone()),
        })
    } else {
        None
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
