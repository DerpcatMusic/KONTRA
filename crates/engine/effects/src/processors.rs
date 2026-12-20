//! Slot DSP processors: static-dispatch [`DspUnit`] and summed EQ/filter stages.
use kontra_dsp::delay::{
    BeatMasher, BeatMasherSettings, BeatSlicer, BeatSlicerSettings, CombBank, CombSettings,
    DUAL_MAX_MS, DualDelay, DualDelaySettings, Gater, GaterSettings, MAX_MS, ModDelay, Phaser,
    PhaserSettings, ReplikaSettings, ReverseGrain, ReverseGrainSettings, Scanner, ScannerSettings,
    Shifter, ShifterSettings, TransposeStretch, TransposeStretchSettings, Tremolo, TremoloSettings,
    TremoloShape, WowFlutter, WowFlutterSettings,
};
use kontra_dsp::drive::{
    self, AmpStack, AmpStackSettings, AmpVoicing, BigFuzz, BigFuzzSettings, Cabinet,
    CabinetSettings, Chainsaw, ChainsawSettings, Circuit, Clipper, ColorSat, ColorSatSettings,
    Converter, Crush, Drive, EpPreampModel, EpPreamps, EpPreampsSettings, Fuzz, FuzzSettings,
    Overdrive, Reduction, Shaper, Superfast100, Superfast100Settings, SuperfastChannel, Voicing,
};
use kontra_dsp::dynamics::{
    BandSettings, Compressor, CompressorSettings, Detector, Dynamics, Gate, GateSettings, Limiter,
    LimiterSettings, MultibandComp, MultibandSettings, Transient, TransientSettings,
};
use kontra_dsp::filter::{
    AutoWah, AutoWahMode, AutoWahSettings, Cascade, CascadeSettings, CascadeStage, Clocked,
    ClockedShape, NotchSettings, Notches, SpectralMorph, SpectralMorphSettings, Svf, Wah,
    WahSettings,
};
use kontra_dsp::reverb::{
    Convolver, DelightType, RaumMode, RaumSettings, ReverbDelight, ReverbDelightSettings, Settings,
    Space,
};
use kontra_dsp::spatial::{
    Ring, RingMod, RingSource, Rotary, RotarySettings, StereoDetune, StereoDetuneSettings,
    SurroundPanner, SurroundPannerSettings,
};
use kontra_ir as ir;
use kontra_voice::Gain;

use crate::ensemble::Ensemble;
use crate::{MAX_SPAN, Response, matrix as effects, summed as filters};

/// Copies matching fields from an IR settings struct into its DSP counterpart,
/// with optional computed overrides placed before `;`.
macro_rules! map_fields {
    ($src:ident => $($Dst:ident)::+ { $( $k:ident : $v:expr ),+ $(,)? ; $( $f:ident ),* $(,)? }) => {
        $($Dst)::+ { $( $k: $v, )+ $( $f: $src.$f, )* }
    };
    ($src:ident => $($Dst:ident)::+ { $( $f:ident ),* $(,)? }) => {
        $($Dst)::+ { $( $f: $src.$f, )* }
    };
}

/// Maps 1-to-1 unit/tuple/struct enum variants between `ir` and `kontra_dsp`.
macro_rules! map_enum {
    ($val:expr, $Src:path => $Dst:path {
        $($V:ident $(($($t:ident),*))? $({ $($f:ident),* })?),* $(,)?
    }) => {{
        use $Src as __Src;
        use $Dst as __Dst;
        match $val {
            $(
                __Src::$V $(($($t),*))? $({ $($f),* })? => __Dst::$V $(($($t),*))? $({ $($f),* })?,
            )*
        }
    }};
}

pub enum Dsp {
    None,
    Eq(Box<[filters::Stage]>),
    /// An EQ routes move: all its bands, retuned each span.
    Bells(Box<filters::VoiceEq>),
    /// A filter, following its slot each span (a script may move or reshape it).
    Filter(Box<Svf>),
    /// A wet path (static-dispatch [`DspUnit`]) and a span of its output.
    Wet(DspUnit, Box<[[f32; 2]]>),
}

/// Static-dispatch wet DSP processor for audio-thread slot execution.
pub enum DspUnit {
    Space(Space),
    Dynamics(Dynamics),
    Drive(Drive),
    Strip(Box<Compressor>, Box<Shaper>, u32, ir::CompLinkMode),
    Cascade(Box<Cascade>),
    Clocked(Box<Clocked>),
    Notches(Box<Notches>),
    Wah(Box<Wah>),
    SpectralMorph(Box<SpectralMorph>),
    ModDelay(Box<ModDelay>),
    WowFlutter(Box<WowFlutter>),
    DualDelay(Box<DualDelay>),
    Scanner(Box<Scanner>),
    Shifter(Box<Shifter>),
    Phaser(Box<Phaser>),
    Ensemble(Box<Ensemble>),
    CombBank(Box<CombBank>),
    Ring(Box<Ring>, u32),
    Rotary(Box<Rotary>),
    StereoDetune(Box<StereoDetune>),
    Gater(Box<Gater>),
    BeatMasher(Box<BeatMasher>),
    BeatSlicer(Box<BeatSlicer>),
    ReverseGrain(Box<ReverseGrain>),
    TransposeStretch(Box<TransposeStretch>),
    Gate(Box<Gate>, u32),
    AutoWah(Box<AutoWah>, u32),
    Tremolo(Box<Tremolo>, u32),
    MultibandComp(Box<MultibandComp>, u32),
    ReverbDelight(Box<ReverbDelight>),
    SurroundPanner(Box<SurroundPanner>, u32),
    Superfast100(Box<Superfast100>),
    Chainsaw(Box<Chainsaw>),
    EpPreamps(Box<EpPreamps>),
    Fuzz(Box<Fuzz>),
    BigFuzz(Box<BigFuzz>),
    ClipperMono(Box<Clipper>, u32, bool),
    ShaperMono(Box<Shaper>, u32, bool),
    CompressorSum(Box<Compressor>, u32, ir::CompLinkMode),
}

impl DspUnit {
    pub fn process(&mut self, io: &mut [[f32; 2]]) {
        macro_rules! run {
            ($($V:ident),* $(,)?) => {
                match self {
                    Self::Strip(c, s, _, mode) => {
                        if matches!(mode, ir::CompLinkMode::StereoSum) { compress_stereo_sum(c, io, None); } else { c.process(io); }
                        s.process(io);
                    }
                    Self::Ring(u, _) => u.process(io),
                    Self::Gate(u, _) => u.process(io),
                    Self::AutoWah(u, _) => u.process(io),
                    Self::Tremolo(u, _) => u.process(io),
                    Self::MultibandComp(u, _) => u.process(io),
                    Self::SurroundPanner(u, _) => u.process(io),
                    Self::ClipperMono(u, _, mono) => {
                        if *mono {
                            collapse_mono(io);
                        }
                        u.process(io);
                    }
                    Self::ShaperMono(u, _, mono) => {
                        if *mono { collapse_mono(io); }
                        u.process(io);
                    }
                    Self::CompressorSum(c, _, mode) => match mode {
                        ir::CompLinkMode::StereoSum => compress_stereo_sum(c, io, None),
                        _ => c.process(io),
                    },
                    $(Self::$V(u) => u.process(io),)*
                }
            };
        }
        run! {
            Space, Dynamics, Drive, Cascade, Clocked, Notches, Wah, SpectralMorph, ModDelay,
            WowFlutter, DualDelay, Scanner, Shifter, Phaser, Ensemble, CombBank, Rotary,
            StereoDetune, Gater, BeatMasher, BeatSlicer, ReverseGrain, TransposeStretch,
            ReverbDelight, Superfast100, Chainsaw, EpPreamps, Fuzz, BigFuzz
        };
    }

    pub fn process_sidechain(&mut self, io: &mut [[f32; 2]], key: &[[f32; 2]]) {
        match self {
            Self::Dynamics(u) => u.process_sidechain(io, key),
            Self::CompressorSum(c, _, mode) => match mode {
                ir::CompLinkMode::StereoSum => compress_stereo_sum(c, io, Some(key)),
                _ => c.process_sidechain(io, key),
            },
            Self::Gate(u, _) => u.process_sidechain(io, key),
            Self::Strip(c, s, _, mode) => {
                if matches!(mode, ir::CompLinkMode::StereoSum) {
                    compress_stereo_sum(c, io, Some(key));
                } else {
                    c.process_sidechain(io, key);
                }
                s.process(io);
            }
            _ => self.process(io),
        }
    }

    /// Updates parameters from `kind` at `tempo` before a block. Never allocates.
    pub fn set(&mut self, kind: &ir::EffectKind, tempo: f32) {
        use ir::EffectKind as K;
        macro_rules! set_direct {
            (
                plain: [ $($Vp:ident / $Kp:ident => $fp:ident),* $(,)? ]
                tempo: [ $($Vt:ident / $Kt:ident => $ft:ident),* $(,)? ]
            ) => {
                match (self, kind) {
                    (Self::Space(u), K::Reverb(r)) => match &r.network {
                        Some(ir::Network::Raum(rc)) => {
                            let (s, cfg) = raum_settings(r, *rc, tempo);
                            u.set_raum(s, cfg);
                        }
                        _ => u.set(settings(r)),
                    },
                    (Self::Dynamics(Dynamics::Compressor(c, rate)), K::Compressor(k)) => c.set(compressor(*k), *rate),
                    (Self::CompressorSum(c, rate, mode), K::Compressor(k)) => {
                        *mode = k.link_mode;
                        c.set(compressor(*k), *rate);
                    }
                    (Self::Dynamics(Dynamics::Limiter(l, rate)), K::Limiter(k)) => l.set(limiter(*k), *rate),
                    (Self::Dynamics(Dynamics::Transient(t)), K::Transient(k)) => t.set(transient(*k)),
                    (Self::Drive(Drive::Clipper(c, rate)), K::Clipper(k)) => c.set(clipper(*k), *rate),
                    (Self::ClipperMono(c, rate, mono), K::Clipper(k)) => {
                        *mono = k.mono;
                        c.set(clipper(*k), *rate);
                    }
                    (Self::ShaperMono(s, rate, mono), K::Shaper(k)) => {
                        *mono = matches!(k.curve, ir::DriveCurve::MonoTable { .. });
                        s.retune(curve(&k.curve), tone(k), *rate);
                    }
                    (Self::Drive(Drive::Shaper(s, rate)), K::Shaper(k) | K::Strip(ir::Strip { shaper: k, .. })) => {
                        s.retune(curve(&k.curve), tone(k), *rate);
                    }
                    (Self::Drive(Drive::Overdrive(o, rate)), K::Overdrive(k)) => o.set(voicing(k), *rate),
                    (Self::Drive(Drive::Crush(c, rate)), K::Crush(k)) => c.set(reduction(*k, *rate)),
                    (Self::Drive(Drive::AmpStack(a)), K::AmpStack(k)) => a.set(amp_stack(*k)),
                    (Self::Drive(Drive::ColorSat(c)), K::ColorSat(k)) => c.set(color_sat(*k)),
                    (Self::Drive(Drive::Cabinet(c)), K::Cabinet(k)) => c.set(cabinet(*k)),
                    (Self::Gate(u, rate), K::Gate(k)) => u.set(gate(*k), *rate),
                    (Self::AutoWah(u, rate), K::AutoWah(k)) => u.set(auto_wah(*k, tempo), *rate),
                    (Self::Tremolo(u, rate), K::Tremolo(k)) => u.set(tremolo(*k, tempo), *rate),
                    (Self::MultibandComp(u, rate), K::MultibandComp(k)) => u.set(multiband_comp(*k), *rate),
                    (Self::SurroundPanner(u, rate), K::SurroundPanner(k)) => u.set(surround_panner(*k), *rate),
                    (Self::ReverbDelight(u), K::ReverbDelight(k)) => u.set(reverb_delight(*k, tempo)),
                    (Self::Superfast100(u), K::Superfast100(k)) => u.set(superfast100(*k)),
                    (Self::Chainsaw(u), K::Chainsaw(k)) => u.set(chainsaw(*k)),
                    (Self::EpPreamps(u), K::EpPreamps(k)) => u.set(ep_preamps(*k, tempo)),
                    (Self::Fuzz(u), K::Fuzz(k)) => u.set(fuzz(*k)),
                    (Self::BigFuzz(u), K::BigFuzz(k)) => u.set(big_fuzz(*k)),
                    (Self::Strip(c, s, rate, mode), K::Strip(ir::Strip { compressor: ck, shaper: sk })) => {
                        *mode = ck.link_mode;
                        c.set(compressor(*ck), *rate);
                        s.retune(curve(&sk.curve), tone(sk), *rate);
                    }
                    (Self::Strip(c, s, rate, mode), K::Shaper(sk)) => {
                        *mode = ir::CompLinkMode::StereoMax;
                        c.set(compressor(PASS), *rate);
                        s.retune(curve(&sk.curve), tone(sk), *rate);
                    }
                    (Self::Clocked(u), K::Clocked(k)) => u.set([k.cutoff, k.resonance]),
                    (Self::ModDelay(u), K::Delay(k)) => match k.replika_ext() {
                        Some(ext) => u.set_replika(delay(k, tempo), replika_settings(ext)),
                        None => u.set(delay(k, tempo)),
                    },
                    (Self::WowFlutter(u), K::Delay(k)) => {
                        if let Some(ext) = k.wow_flutter_ext() {
                            u.set(wow_flutter_settings(ext));
                        }
                    }
                    (Self::SpectralMorph(u), K::SpectralMorph(k)) => {
                        u.set(spectral_morph(k));
                        u.set_shared_fingerprints(k.fingerprints.clone());
                    }
                    (Self::Ensemble(u), kind @ K::Ensemble(_)) => u.set(kind, tempo),
                    (Self::Ring(u, rate), K::RingMod(k)) => u.set(ring(*k, tempo), *rate),
                    $( (Self::$Vp(u), K::$Kp(k)) => u.set($fp(*k)), )*
                    $( (Self::$Vt(u), K::$Kt(k)) => u.set($ft(*k, tempo)), )*
                    _ => {}
                }
            };
        }
        set_direct! {
            plain: [
                Cascade / Cascade => cascade,
                Wah / Wah => wah,
                Scanner / Scanner => scanner,
                Rotary / Rotary => rotary,
                StereoDetune / StereoDetune => stereo_detune,
                ReverseGrain / ReverseGrain => reverse_grain,
            ]
            tempo: [
                Notches / Notches => notches,
                DualDelay / DualDelay => dual_delay,
                Shifter / Shifter => shifter,
                Phaser / Phaser => phaser,
                CombBank / CombBank => comb_bank,
                Gater / Gater => gater,
                BeatMasher / BeatMasher => beat_masher,
                BeatSlicer / BeatSlicer => beat_slicer,
                TransposeStretch / TransposeStretch => transpose_stretch,
            ]
        }
    }

    #[must_use]
    pub fn memory(&self) -> Option<usize> {
        macro_rules! mem { ($($V:ident),* $(,)?) => { match self {
            Self::Space(u) => u.memory(),
            Self::Ensemble(u) => u.memory(),
            Self::Drive(Drive::Shaper(_, rate)) => Some(*rate as usize / 3),
            $(Self::$V(u) => Some(u.memory()),)*
            _ => None,
        } }; }
        mem! {
            Notches, ModDelay, WowFlutter, DualDelay, Shifter, CombBank, Rotary, BeatMasher,
            BeatSlicer, ReverseGrain, TransposeStretch
        }
    }

    #[must_use]
    pub fn written(&self) -> f32 {
        macro_rules! wr { ($($V:ident),* $(,)?) => { match self {
            $(Self::$V(u) => u.written(),)*
            _ => 0.0,
        } }; }
        wr!(
            Space,
            Notches,
            ModDelay,
            WowFlutter,
            DualDelay,
            Shifter,
            Ensemble,
            CombBank,
            Rotary,
            Gater,
            BeatMasher,
            BeatSlicer,
            ReverseGrain,
            TransposeStretch
        )
    }

    pub fn idle(&mut self, silence: &mut [[f32; 2]]) {
        let len = silence.len();
        macro_rules! idl { ($($V:ident),* $(,)?) => { match self {
            Self::Space(u) => u.idle(silence),
            Self::Shifter(u) => u.idle(silence),
            Self::Ensemble(u) => u.idle(silence),
            $(Self::$V(u) => u.idle(len),)*
            _ => {}
        } }; }
        idl!(
            Notches,
            ModDelay,
            WowFlutter,
            DualDelay,
            CombBank,
            Rotary,
            Gater,
            BeatMasher,
            BeatSlicer,
            ReverseGrain,
            TransposeStretch
        );
    }

    #[must_use]
    pub fn deaf(&self) -> bool {
        matches!(self, Self::ModDelay(u) if u.deaf())
    }
}

const PASS: ir::Compressor = ir::Compressor {
    threshold_db: 0.0,
    ratio: 1.0,
    knee_db: 0.0,
    attack_ms: 1.0,
    release_ms: 1.0,
    makeup_db: 0.0,
    makeup_slope: 0.0,
    link: true,
    link_mode: ir::CompLinkMode::StereoMax,
    mix: 0.0,
    detector: ir::Detector::Input,
    sidechain_hz: None,
    sidechain_bus: None,
};

fn scanner(s: ir::Scanner) -> ScannerSettings {
    map_fields!(s => ScannerSettings {
        sections: usize::from(s.sections);
        henry, farad, last_farad, load_ohm, shunt_ohm, taps, hz, lead, split_hz, high, blend, mix
    })
}

fn rotary(r: ir::Rotary) -> RotarySettings {
    map_fields!(r => RotarySettings {
        fast, horn_slow_hz, horn_fast_hz, drum_slow_hz, drum_fast_hz, accel_hi, accel_lo,
        crossover_hz, balance, distance, mix
    })
}

/// Gater settings for `g` at `tempo`.
#[must_use]
pub fn gater(g: ir::Gater, tempo: f32) -> GaterSettings {
    map_fields!(g => GaterSettings { rate_hz: hz(g.rate, tempo); shape, noise, mix, stutter, mute_input, active })
}

fn beat_masher(m: ir::BeatMasher, tempo: f32) -> BeatMasherSettings {
    map_fields!(m => BeatMasherSettings { tempo_bpm: tempo; length_beats, rotate, gate, mix, reverse, wrap, mash })
}

fn beat_slicer(s: ir::BeatSlicer, tempo: f32) -> BeatSlicerSettings {
    map_fields!(s => BeatSlicerSettings { tempo_bpm: tempo; bars, pattern, style, buzz, gate, slice, mix })
}

fn reverse_grain(r: ir::ReverseGrain) -> ReverseGrainSettings {
    map_fields!(r => ReverseGrainSettings { speed, grain_ms, pitch_ratio, mix, forward, invert_grains, reverse })
}

fn transpose_stretch(t: ir::TransposeStretch, tempo: f32) -> TransposeStretchSettings {
    map_fields!(t => TransposeStretchSettings { tempo_bpm: tempo; semitones, amount, grain_ms, mix, stretch, grain_mode, bars })
}

fn ring(r: ir::RingMod, tempo: f32) -> RingMod {
    let source = match r.source {
        ir::RingSource::Oscillator => RingSource::Oscillator,
        ir::RingSource::Sidechain {
            contour,
            attack,
            release,
            bandpass_hz,
        } => RingSource::Sidechain {
            contour,
            attack,
            release,
            bandpass_hz,
        },
        ir::RingSource::Radio {
            gain,
            tuned_hz,
            damping,
            makeup,
            product,
            noise,
        } => RingSource::Radio {
            gain,
            tuned_hz,
            damping,
            makeup,
            product,
            noise,
        },
        ir::RingSource::Modulated {
            edge,
            fm_ms,
            lfo_rate,
            lfo_depth,
            lfo_square,
        } => RingSource::Modulated {
            edge,
            fm_ms,
            lfo_hz: hz(lfo_rate, tempo),
            lfo_depth,
            lfo_square,
        },
    };
    map_fields!(r => RingMod {
        source: source;
        hz, spread, bias, quadrature, drive, highpass_hz, gate, feedback, wet, dry
    })
}

fn delay_ms(t: ir::DelayTime, tempo: f32) -> f32 {
    match t {
        ir::DelayTime::Ms(ms) => ms,
        ir::DelayTime::Beats(beats) => beats * 60_000.0 / tempo.max(1.0),
    }
}

fn dual_delay(d: ir::DualDelay, tempo: f32) -> DualDelaySettings {
    DualDelaySettings {
        predelay_ms: [d.predelay_l, d.predelay_r]
            .map(|t| delay_ms(t, tempo).clamp(0.0, DUAL_MAX_MS)),
        time_ms: [d.time_l, d.time_r].map(|t| delay_ms(t, tempo).clamp(0.0, DUAL_MAX_MS)),
        feedback: [d.feedback_l, d.feedback_r],
        cross_feedback: d.cross_feedback,
        level: [d.level_l, d.level_r],
        width: d.width,
    }
}

fn stereo_detune(s: ir::StereoDetune) -> StereoDetuneSettings {
    map_fields!(s => StereoDetuneSettings { split_hz, ratio, spread, mix })
}

pub fn wah(w: ir::Wah) -> WahSettings {
    map_fields!(w => WahSettings {
        peak_hz, peak_q, peak_gain, low_hz, low_gain, mid_hz, mid_gain, high_hz, high_gain, mono
    })
}

pub fn amp_stack(a: ir::AmpStack) -> AmpStackSettings {
    let voicing = map_enum!(a.voicing, ir::AmpVoicing => AmpVoicing {
        CleanCombo, BritishHighGain, ModernHighGain, ClassACombo,
        LeadHighGain, HardClipPedal, BassTube, BassInvader, MidOverdrive(mode),
    });
    map_fields!(a => AmpStackSettings {
        voicing: voicing;
        preamp_gain, drive, master, high_gain, bright, low_boost, high_boost,
        bass_db, mid_db, mid_hz, treble_db, presence_db, resonance_db, tone_cut_hz,
        tremolo_hz, tremolo_depth, geq_enabled, geq_db, geq_gain_db, mono
    })
}

pub fn cabinet(c: ir::Cabinet) -> CabinetSettings {
    map_fields!(c => CabinetSettings { model, size, air, bass_db, treble_db })
}

pub fn color_sat(c: ir::ColorSat) -> ColorSatSettings {
    map_fields!(c => ColorSatSettings {
        character, drive, boost, boost_db, bass_saver, lpf_hz, hpf_hz,
        bass_db, mid_db, mid_hz, mid_q, treble_db, mix
    })
}

pub fn spectral_morph(m: &ir::SpectralMorph) -> SpectralMorphSettings {
    SpectralMorphSettings {
        morph: m.morph,
        amount: m.amount,
        bank: m.bank,
        tracking: m.tracking,
    }
}

/// The clipper circuit for `c`.
#[must_use]
pub fn clipper(c: ir::Clipper) -> Circuit {
    map_fields!(c => Circuit { drive, limit, tone_hz, coupling_hz, saturation, slope, asymmetry, dc_hz })
}

/// Transient-designer settings for `t`.
#[must_use]
pub fn transient(t: ir::Transient) -> TransientSettings {
    map_fields!(t => TransientSettings { attack, sustain, gain_db, clip })
}

pub fn convolver(r: &Response) -> Dsp {
    wet(DspUnit::Space(Space::convolver(Convolver::new(
        &r.left, &r.right,
    ))))
}

fn wet(unit: DspUnit) -> Dsp {
    Dsp::Wet(unit, vec![[0.0; 2]; MAX_SPAN as usize].into())
}

#[derive(Clone, Copy)]
pub struct Responses<'a>(
    pub &'a [Option<Response>],
    pub &'a [(String, ir::Impulse, Response)],
);

impl Responses<'_> {
    fn get(&self, i: usize) -> Option<&Response> {
        match i.checked_sub(self.0.len()) {
            None => self.0.get(i)?.as_ref(),
            Some(j) => self.1.get(j).map(|(_, _, r)| r),
        }
    }
}

pub fn stem(name: &str) -> &str {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

pub fn compressor(c: ir::Compressor) -> CompressorSettings {
    let detector = map_enum!(c.detector, ir::Detector => Detector {
        Input, Output, Trigger, Enhanced, Bus { auto_release },
    });
    map_fields!(c => CompressorSettings {
        makeup_db: c.makeup(),
        link: c.link && c.link_mode != ir::CompLinkMode::Unlinked,
        detector: detector;
        threshold_db, ratio, knee_db, attack_ms, release_ms, mix, sidechain_hz
    })
}

fn collapse_mono(io: &mut [[f32; 2]]) {
    for f in io {
        let m = 0.5 * (f[0] + f[1]);
        *f = [m, m];
    }
}

fn compress_stereo_sum(c: &mut Compressor, io: &mut [[f32; 2]], key: Option<&[[f32; 2]]>) {
    const CHUNK: usize = 64;
    let mut key_buf = [[0.0f32; 2]; CHUNK];
    for (blk, chunk) in io.chunks_mut(CHUNK).enumerate() {
        let n = chunk.len();
        let Some(ks) = key_buf.get_mut(..n) else {
            continue;
        };
        let base = blk * CHUNK;
        for (i, (k, &aud)) in ks.iter_mut().zip(chunk.iter()).enumerate() {
            let src = key.and_then(|sc| sc.get(base + i).copied()).unwrap_or(aud);
            let s = 0.5 * (src[0] + src[1]);
            *k = [s, s];
        }
        c.process_sidechain(chunk, ks);
    }
}

fn gate(g: ir::Gate) -> GateSettings {
    map_fields!(g => GateSettings {
        threshold_db, exp_threshold_db, ratio, range_db, hysteresis_db,
        attack_ms, hold_ms, release_ms, sc_hpf_hz, sc_lpf_hz, link, mix
    })
}

fn auto_wah(w: ir::AutoWah, tempo: f32) -> AutoWahSettings {
    let mode =
        map_enum!(w.mode, ir::AutoWahMode => AutoWahMode { LowPass, BandPass, HighPass, Peak });
    map_fields!(w => AutoWahSettings {
        lfo_hz: hz(w.rate, tempo),
        mode: mode;
        base_hz, depth, sensitivity, attack_ms, release_ms, resonance, invert, level_db, mix
    })
}

fn tremolo(t: ir::Tremolo, tempo: f32) -> TremoloSettings {
    let shape =
        map_enum!(t.shape, ir::TremoloShape => TremoloShape { Sine, Triangle, Saw, Square });
    map_fields!(t => TremoloSettings {
        shape: shape,
        rate_hz: hz(t.rate, tempo);
        depth, stereo_phase_deg, smooth, gain
    })
}

fn multiband_comp(m: ir::MultibandComp) -> MultibandSettings {
    let bands = m.bands.map(|b| BandSettings {
        comp: CompressorSettings {
            threshold_db: b.threshold_db,
            ratio: b.ratio,
            knee_db: b.knee_db,
            attack_ms: b.attack_ms,
            release_ms: b.release_ms,
            makeup_db: b.makeup_db,
            link: true,
            mix: 1.0,
            detector: Detector::Input,
            sidechain_hz: m.sidechain_hz,
        },
        gain_db: b.gain_db,
        bypass: b.bypass,
        solo: b.solo,
    });
    map_fields!(m => MultibandSettings {
        bands: bands;
        low_hz, high_hz, output_db, mix
    })
}

fn reverb_delight(r: ir::ReverbDelight, tempo: f32) -> ReverbDelightSettings {
    let verb_type = map_enum!(r.verb_type, ir::DelightType => DelightType { SpringA, SpringB });
    map_fields!(r => ReverbDelightSettings {
        verb_type: verb_type,
        trem_speed_hz: hz(r.trem_rate, tempo);
        verb_on, verb_volume, volume, bass_db, treble_db, bright, trem_on, trem_depth, trem_sag, mono
    })
}

fn surround_panner(s: ir::SurroundPanner) -> SurroundPannerSettings {
    map_fields!(s => SurroundPannerSettings {
        offset_x, offset_y, distance, azimuth, polar, size, divergence, lfe_db, gain
    })
}

fn superfast100(s: ir::Superfast100) -> Superfast100Settings {
    let channel = map_enum!(s.channel, ir::SuperfastChannel => SuperfastChannel { Normal, Crunch, Overdrive });
    map_fields!(s => Superfast100Settings {
        channel: channel;
        gain, master, bright, bass_db, mid_db, treble_db, presence_db, depth_db, output_db, mono
    })
}

fn chainsaw(c: ir::Chainsaw) -> ChainsawSettings {
    map_fields!(c => ChainsawSettings { drive, low, high, level, mix, mono })
}

fn ep_preamps(e: ir::EpPreamps, tempo: f32) -> EpPreampsSettings {
    let model =
        map_enum!(e.model, ir::EpPreampModel => EpPreampModel { Suitcase, Mk1, Wurli, Tube });
    map_fields!(e => EpPreampsSettings {
        model: model,
        trem_rate_hz: hz(e.trem_rate, tempo);
        eq_mode, trem_mode, trem_wave, drive, bass_db, mid_db, treble_db,
        passive_bass_db, brilliant_db, trem_depth, trem_width, stereo_pan, output_db, mono
    })
}

fn fuzz(f: ir::Fuzz) -> FuzzSettings {
    map_fields!(f => FuzzSettings { gain, tone, bass_db, treble_db, bias, level, mix, mono })
}

fn big_fuzz(f: ir::BigFuzz) -> BigFuzzSettings {
    map_fields!(f => BigFuzzSettings { sustain, tone, bass_db, treble_db, bass_boost, level, mix, mono })
}

fn limiter(l: ir::Limiter) -> LimiterSettings {
    map_fields!(l => LimiterSettings {
        input_db, ceiling_db, release_ms, knee_db, attack_ms, smooth_ms, slow, lookahead_ms, clip
    })
}

fn hz(rate: ir::Rate, tempo: f32) -> f32 {
    match rate {
        ir::Rate::Hz(hz) => hz,
        ir::Rate::Beats(beats) => tempo / 60.0 / beats.max(1e-3),
        ir::Rate::Steps { beats, count } => tempo / 60.0 / (beats * count).max(1e-3),
    }
}

fn shifter(s: ir::Shifter, tempo: f32) -> ShifterSettings {
    let ms = delay_ms(s.time, tempo);
    map_fields!(s => ShifterSettings { ms: [ms, ms * s.right]; speed, feedback, cross })
}

fn replika_settings(e: ir::ReplikaExt) -> ReplikaSettings {
    map_fields!(e => ReplikaSettings {
        duck_amount, duck_sense, duck_release, shuffle, feel, accent,
        diffuse, diffuse_size, diffuse_amount, diffuse_dense
    })
}

fn wow_flutter_settings(e: ir::WowFlutterExt) -> WowFlutterSettings {
    map_fields!(e => WowFlutterSettings {
        wow, flutter, scrape, speed, stereo, age, saturation, gate
    })
}

fn delay(d: &ir::Delay, tempo: f32) -> kontra_dsp::delay::Settings {
    let is_rep = d.replika_ext().is_some();
    map_fields!(d => kontra_dsp::delay::Settings {
        ms: delay_ms(d.time, tempo).clamp(0.0, MAX_MS),
        body: d.body.clone(),
        shape: d.shape.clone(),
        high_shelf: d.high_shelf.filter(|b| b.gain_db != 0.0).map(|b| kontra_dsp::delay::Shelf {
            hz: b.hz,
            gain_db: b.gain_db,
            slope: b.q,
        }),
        lfo_hz: hz(d.rate, tempo),
        damping_hz: if is_rep { f32::INFINITY } else { d.damping_hz },
        phase: if is_rep { 0.0 } else { d.phase },
        direct: if is_rep { 0.0 } else { d.direct };
        depth_ms, second_head, input, feedback, output, low_cut_hz, steep_low_cut,
        triangle_s, noise, spread_ms
    })
}

fn notches(n: ir::Notches, tempo: f32) -> NotchSettings {
    map_fields!(n => NotchSettings {
        lfo_hz: hz(n.rate, tempo),
        sign: if n.polarity == ir::Polarity::Normal { 1.0 } else { -1.0 };
        stages, hz, octaves, spread, spread_swing, spread_limit, feedback, loop_width, loop_top,
        rounding, depth, warp, phase, mix, low_cut_hz, internal_hz
    })
}

fn comb_bank(c: ir::CombBank, tempo: f32) -> CombSettings {
    use kontra_dsp::delay::ScanShape;
    let blend = |on: bool| if on { 1.0 } else { 0.0 };
    map_fields!(c => CombSettings {
        lfo_hz: hz(c.rate, tempo),
        polarity: if c.polarity == ir::Polarity::Normal { 1.0 } else { -1.0 },
        thru_zero: blend(c.mode == ir::CombMode::ThruZero),
        scan: blend(c.mode == ir::CombMode::Scan),
        scan_shape: map_enum!(c.scan_shape, ir::ScanShape => ScanShape { Triangle, SawUp, SawDown });
        root_hz, ratio, detune, feedback, voices, damping, depth, offset, scan_depth, width, mix
    })
}

/// Phaser settings for `p` at `tempo`.
#[must_use]
pub fn phaser(p: ir::Phaser, tempo: f32) -> PhaserSettings {
    map_fields!(p => PhaserSettings {
        lfo_hz: hz(p.rate, tempo);
        stages, triangle, hz, spread_hz, exponent, feedback, phase
    })
}

/// Cascade-filter settings for `c`.
#[must_use]
pub fn cascade(c: ir::Cascade) -> CascadeSettings {
    let stage = |s: ir::CascadeStage| map_fields!(s => CascadeStage { q, limit, peak, morph, wet });
    map_fields!(c => CascadeSettings { stages: c.stages.map(stage); hz, shifts, gain })
}

fn settings(r: &ir::Reverb) -> Settings {
    map_fields!(r => Settings {
        seconds, size, damping, diffusion, predelay_ms, high_cut_hz, low_shelf_db, stereo,
        modulation_ms, modulation_hz
    })
}

fn raum_settings(r: &ir::Reverb, rc: ir::Raum, tempo: f32) -> (Settings, RaumSettings) {
    let mut s = settings(r);
    s.predelay_ms = kontra_dsp::core::finite_clamp(delay_ms(rc.predelay, tempo), 0.0, 2000.0, 0.0);
    let mode = map_enum!(rc.mode, ir::RaumMode => RaumMode { Grounded, Airy, Cosmic });
    (
        s,
        RaumSettings {
            mode,
            predelay_feedback: kontra_dsp::core::finite_clamp(rc.predelay_feedback, 0.0, 0.99, 0.0),
            low_shelf_hz: kontra_dsp::core::finite_clamp(rc.low_shelf_hz, 20.0, 4_000.0, 250.0),
            freeze: rc.freeze,
            sparse: rc.sparse,
        },
    )
}

/// The processor slot `slot` runs. Not real-time.
pub fn processor(slot: Option<&ir::Effect>, rate: u32, impulses: &Responses<'_>) -> Dsp {
    use ir::EffectKind as K;
    macro_rules! make_wet {
        (
            plain: [ $($Vp:ident => $fp:ident),* $(,)? ]
            tempo: [ $($Vt:ident => $ft:ident),* $(,)? ]
            drive: [ $($Vd:ident => $fd:ident),* $(,)? ]
        ) => {
            match slot.map(|e| &e.kind) {
                Some(K::Eq(bells)) => Dsp::Bells(Box::new(filters::VoiceEq::new(*bells, rate))),
                Some(K::EqPass { bands, hp_hz, lp_hz }) => {
                    Dsp::Bells(Box::new(filters::VoiceEq::with_pass(*bands, *hp_hz, *lp_hz, rate)))
                }
                Some(K::Filter(f)) => {
                    let mut svf = Svf::new(filters::shape(f));
                    svf.set_cutoff(f.hz, rate);
                    svf.keep_spare();
                    Dsp::Filter(Box::new(svf))
                }
                Some(K::Formant(_)) => {
                    let live = slot.map(|e| ir::Effect { bypass: false, ..e.clone() });
                    Dsp::Eq(filters::stages(&filters::sections(&[live]), rate))
                }
                Some(K::Convolution { impulse }) => impulses.get(usize::from(*impulse)).map_or(Dsp::None, convolver),
                Some(K::Reverb(r)) => wet(DspUnit::Space(match &r.network {
                    Some(ir::Network::Lines(law)) => Space::network(law, settings(r), rate),
                    Some(ir::Network::Combs(law)) => Space::combs(law, settings(r), rate),
                    Some(ir::Network::Hadamard(law)) => Space::hadamard(*law, settings(r), rate),
                    Some(ir::Network::Plate) => Space::plate(settings(r), rate),
                    Some(ir::Network::Raum(rc)) => {
                        let (s, cfg) = raum_settings(r, *rc, 120.0);
                        Space::raum(s, cfg, rate)
                    }
                    None => Space::fdn(settings(r), rate),
                })),
                Some(K::Compressor(c)) => wet(DspUnit::CompressorSum(
                    Box::new(Compressor::new(compressor(*c), rate)),
                    rate,
                    c.link_mode,
                )),
                Some(K::Limiter(l)) => wet(DspUnit::Dynamics(Dynamics::Limiter(Box::new(Limiter::new(limiter(*l), rate)), rate))),
                Some(K::Transient(t)) => wet(DspUnit::Dynamics(Dynamics::Transient(Box::new(Transient::new(transient(*t), rate))))),
                Some(K::Delay(d)) => {
                    if let Some(wf) = d.wow_flutter_ext() {
                        wet(DspUnit::WowFlutter(Box::new(WowFlutter::new(wow_flutter_settings(wf), rate))))
                    } else if let Some(rep) = d.replika_ext() {
                        wet(DspUnit::ModDelay(Box::new(ModDelay::new_replika(delay(d, 120.0), replika_settings(rep), rate, MAX_MS))))
                    } else {
                        // A fixed millisecond time needs only its own delay plus
                        // depth/spread history; reserve MAX_MS only when a tempo
                        // conversion can change the actual milliseconds live.
                        let max_ms = match d.time {
                            ir::DelayTime::Ms(ms) => ms,
                            ir::DelayTime::Beats(_) => MAX_MS,
                        };
                        wet(DspUnit::ModDelay(Box::new(ModDelay::new(delay(d, 120.0), rate, max_ms))))
                    }
                }
                Some(K::Ensemble(e)) => wet(DspUnit::Ensemble(Box::new(Ensemble::new(e, rate)))),
                Some(K::CombBank(c)) => wet(DspUnit::CombBank(Box::new(CombBank::new(comb_bank(*c, 120.0), rate, c.lowest_hz)))),
                Some(K::DualDelay(d)) => wet(DspUnit::DualDelay(Box::new(DualDelay::new(dual_delay(*d, 120.0), rate, DUAL_MAX_MS)))),
                Some(K::Clocked(c)) => {
                    let shape = map_enum!(c.shape, ir::ClockedShape => ClockedShape { Allpass, VowelLow, VowelHigh });
                    wet(DspUnit::Clocked(Box::new(Clocked::new(shape, [c.cutoff, c.resonance], rate))))
                }
                Some(K::Shaper(s)) => wet(DspUnit::ShaperMono(Box::new(shaper(s, rate)), rate, matches!(s.curve, ir::DriveCurve::MonoTable { .. }))),
                Some(K::Strip(s)) => wet(DspUnit::Strip(Box::new(Compressor::new(compressor(s.compressor), rate)), Box::new(shaper(&s.shaper, rate)), rate, s.compressor.link_mode)),
                Some(K::Overdrive(o)) => wet(DspUnit::Drive(Drive::Overdrive(Box::new(Overdrive::new(voicing(o), rate)), rate))),
                Some(K::Crush(c)) => wet(DspUnit::Drive(Drive::Crush(Box::new(Crush::new(reduction(*c, rate), 1)), rate))),
                Some(K::Clipper(c)) => wet(DspUnit::ClipperMono(
                    Box::new(Clipper::new(clipper(*c), rate)),
                    rate,
                    c.mono,
                )),
                Some(K::RingMod(r)) => wet(DspUnit::Ring(Box::new(Ring::new(ring(*r, 120.0), rate)), rate)),
                Some(K::Gate(g)) => wet(DspUnit::Gate(Box::new(Gate::new(gate(*g), rate)), rate)),
                Some(K::AutoWah(w)) => wet(DspUnit::AutoWah(Box::new(AutoWah::new(auto_wah(*w, 120.0), rate)), rate)),
                Some(K::Tremolo(t)) => wet(DspUnit::Tremolo(Box::new(Tremolo::new(tremolo(*t, 120.0), rate)), rate)),
                Some(K::MultibandComp(m)) => wet(DspUnit::MultibandComp(Box::new(MultibandComp::new(multiband_comp(*m), rate)), rate)),
                Some(K::SurroundPanner(s)) => wet(DspUnit::SurroundPanner(Box::new(SurroundPanner::new(surround_panner(*s), rate)), rate)),
                Some(K::ReverbDelight(r)) => wet(DspUnit::ReverbDelight(Box::new(ReverbDelight::new(reverb_delight(*r, 120.0), rate)))),
                Some(K::Superfast100(s)) => wet(DspUnit::Superfast100(Box::new(Superfast100::new(superfast100(*s), rate)))),
                Some(K::Chainsaw(c)) => wet(DspUnit::Chainsaw(Box::new(Chainsaw::new(chainsaw(*c), rate)))),
                Some(K::EpPreamps(e)) => wet(DspUnit::EpPreamps(Box::new(EpPreamps::new(ep_preamps(*e, 120.0), rate)))),
                Some(K::Fuzz(f)) => wet(DspUnit::Fuzz(Box::new(Fuzz::new(fuzz(*f), rate)))),
                Some(K::BigFuzz(f)) => wet(DspUnit::BigFuzz(Box::new(BigFuzz::new(big_fuzz(*f), rate)))),
                Some(K::SpectralMorph(m)) => {
                    let mut u = SpectralMorph::new(spectral_morph(m), rate);
                    if let Some(fp) = &m.fingerprints {
                        u.set_shared_fingerprints(Some(fp.clone()));
                    }
                    wet(DspUnit::SpectralMorph(Box::new(u)))
                }
                $( Some(K::$Vp(x)) => wet(DspUnit::$Vp(Box::new($Vp::new($fp(*x), rate)))), )*
                $( Some(K::$Vt(x)) => wet(DspUnit::$Vt(Box::new($Vt::new($ft(*x, 120.0), rate)))), )*
                $( Some(K::$Vd(x)) => wet(DspUnit::Drive(Drive::$Vd(Box::new($Vd::new($fd(*x), rate))))), )*
                _ => Dsp::None,
            }
        };
    }
    make_wet! {
        plain: [
            Scanner => scanner, Cascade => cascade, Rotary => rotary, ReverseGrain => reverse_grain,
            StereoDetune => stereo_detune, Wah => wah,
        ]
        tempo: [
            Shifter => shifter, Phaser => phaser, Notches => notches, Gater => gater,
            BeatMasher => beat_masher, BeatSlicer => beat_slicer, TransposeStretch => transpose_stretch,
        ]
        drive: [ AmpStack => amp_stack, Cabinet => cabinet, ColorSat => color_sat ]
    }
}

pub fn apply(m: Gain, io: &mut [[f32; 2]]) {
    if m == effects::IDENTITY {
        return;
    }
    let [[ll, lr], [rl, rr]] = m;
    for f in io {
        let [l, r] = *f;
        *f = [ll * l + lr * r, rl * l + rr * r];
    }
}

pub fn shaper(s: &ir::Shaper, rate: u32) -> Shaper {
    Shaper::new(curve(&s.curve), tone(s), rate)
}

/// A shaper zeroed at its output stage (a Supercharger GT at MIX 0) is silent: no delay.
fn shaper_silent(s: &ir::Shaper) -> bool {
    s.sections
        .iter()
        .any(|(stage, section)| stage == ir::Stage::Out && section.num == [0.0; 3])
}

/// Frames of delay a slot's oversampled stages add; aligns parallel buses so a
/// saturated one (Pop Punk's Supercharger GT) does not comb-filter the dry ones.
#[must_use]
pub fn latency(kind: &ir::EffectKind, rate: u32) -> u32 {
    use ir::EffectKind as K;
    match kind {
        K::Shaper(s) if shaper_silent(s) => 0,
        K::Strip(s) if shaper_silent(&s.shaper) => 0,
        K::ColorSat(c) if c.mix <= 0.0 => 0,
        K::Shaper(_) | K::Strip(_) | K::ColorSat(_) => halfband2_latency(rate),
        K::AmpStack(_) | K::Superfast100(_) | K::Chainsaw(_) => halfband_latency(rate),
        K::EpPreamps(_) | K::Fuzz(_) | K::BigFuzz(_) => halfband_latency(rate),
        // The converter's 8-frame dry ring: 4 host frames inside the 2x halfband up to 48 kHz.
        K::Crush(c) if c.converter.is_some() && rate <= 48_000 => halfband_latency(rate) + 4,
        K::Crush(c) if c.converter.is_some() => 8,
        _ => 0,
    }
}

/// Oversampler impulse delay is expensive to measure and constant per
/// (rate, SIMD tier); cache the last measured value lock-free.
fn halfband2_latency(rate: u32) -> u32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CACHE: AtomicU64 = AtomicU64::new(u64::MAX);
    let raw = CACHE.load(Ordering::Relaxed);
    if raw >> 32 == u64::from(rate) {
        return raw as u32;
    }
    let v = kontra_dsp::core::simd::drive::Halfband2x::latency(rate);
    CACHE.store((u64::from(rate) << 32) | u64::from(v), Ordering::Relaxed);
    v
}

fn halfband_latency(rate: u32) -> u32 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CACHE: AtomicU64 = AtomicU64::new(u64::MAX);
    let raw = CACHE.load(Ordering::Relaxed);
    if raw >> 32 == u64::from(rate) {
        return raw as u32;
    }
    let v = kontra_dsp::core::Halfband::latency(rate);
    CACHE.store((u64::from(rate) << 32) | u64::from(v), Ordering::Relaxed);
    v
}

pub fn tone(s: &ir::Shaper) -> drive::Tone {
    map_fields!(s => drive::Tone { pre_lowpass_hz, lowpass_hz, highpass_hz, sections })
}

pub fn curve(c: &ir::DriveCurve) -> drive::Curve {
    match c {
        ir::DriveCurve::Soft(x) => drive::Curve::Soft(*x),
        ir::DriveCurve::Power(x) => drive::Curve::Power(*x),
        ir::DriveCurve::Sine(x) => drive::Curve::Sine(*x),
        ir::DriveCurve::Fold(x) => drive::Curve::Fold(*x),
        ir::DriveCurve::Tanh(x) => drive::Curve::Tanh(*x),
        ir::DriveCurve::Atan(x) => drive::Curve::Atan(*x),
        ir::DriveCurve::Saturate(x) => drive::Curve::Saturate(*x),
        ir::DriveCurve::Table { drive, points } | ir::DriveCurve::MonoTable { drive, points } => {
            drive::Curve::Table {
                drive: *drive,
                points: points.clone(),
            }
        }
        ir::DriveCurve::Blend { drive, rows, t } => drive::Curve::Blend {
            drive: *drive,
            rows: rows.clone(),
            t: *t,
        },
        ir::DriveCurve::AsymBlend { rows, t } => drive::Curve::AsymBlend {
            rows: rows.clone(),
            t: *t,
        },
    }
}

pub fn voicing(o: &ir::Overdrive) -> Voicing {
    map_fields!(o => Voicing { curve: o.curve.clone(); split_hz, smooth_hz, drive, mix, level })
}

pub fn reduction(c: ir::Crush, rate: u32) -> Reduction {
    let hold = if c.rate < 1.0 {
        (1.0 / c.rate.max(1e-6)).min(rate as f32 / 50.0) + 1.0
    } else {
        1.0
    };
    Reduction {
        hold,
        bits: (c.bits < 16.0).then_some(c.bits.max(1.0)),
        noise: c.noise,
        noise_tone: c.noise_tone,
        converter: c.converter.map(|v| {
            map_fields!(v => Converter {
                clock_hz, jitter, pre_hz, post_hz, highpass_hz, step, mu, midrise,
                dither, drive_in, drive_out, soft, trim, wet, dry
            })
        }),
        rate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_effects_run_on_summed_audio() {
        let o = ir::Overdrive {
            split_hz: [700.0, 2000.0, 4000.0],
            smooth_hz: [8000.0, 6000.0, 3000.0],
            drive: 4.0,
            mix: 1.0,
            level: 1.0,
            curve: std::borrow::Cow::Owned((0..256).map(|i| (i as f32 - 128.0) / 64.0).collect()),
        };
        let c = ir::Crush {
            rate: 0.25,
            bits: 8.0,
            noise: 0.0,
            noise_tone: 0.0,
            converter: None,
        };
        for kind in [ir::EffectKind::Overdrive(o), ir::EffectKind::Crush(c)] {
            let slot = ir::Effect {
                kind: kind.clone(),
                bypass: false,
                output: 1.0,
                dry: 0.0,
            };
            let Dsp::Wet(mut unit, _) = processor(Some(&slot), 48_000, &Responses(&[], &[])) else {
                panic!("{:?} has no bus processor", slot.kind);
            };
            let mut io: Vec<[f32; 2]> = (0..256)
                .map(|n| [(n as f32 * 0.05).sin() * 0.8; 2])
                .collect();
            let dry = io.clone();
            unit.process(&mut io);
            assert_ne!(io, dry, "{kind:?}");
        }
    }
}
