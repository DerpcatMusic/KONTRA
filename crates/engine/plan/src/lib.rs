//! The immutable instrument the engine plays, built off the audio thread by a
//! format translator (02-ENGINE.md §6). Sampler behaviour is data here
//! (13-FRESH-CORE.md §2.1): scripts are optional, not where round robin lives.

pub mod edit;
mod engine_pars;
pub mod files;
pub mod midi_file;
pub mod modulation;
pub mod par_laws;
pub mod par_values;
mod route;
pub mod route_depth;
mod script;
mod slots;
pub mod soa;
pub mod zone_index;
mod zones;

pub use engine_pars::{EnginePar, EnginePars};
pub use route::held_time;
pub use script::{
    Callbacks, CcLink, Controls, Executable, Holder, KnobModPlan, LookPars, ParLaw, ParRead,
    ParWrite, Recall, Saved, ScriptPlan,
};
pub use soa::{SavedZoneDesc, ZoneMatch, ZonePlay, ZoneTable};
pub use zone_index::ZoneIndex;
pub use zones::{LoopPar, UserZone, ZoneRules, user_loops, zone_name};

use std::ops::RangeInclusive;

use kontra_ir as ir;
use kontra_voice::{Ahdsr, Region};

/// When a zone sounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trigger {
    /// On note-on.
    #[default]
    Attack,
    /// On note release (key up, or the pedal lifting), from the original velocity.
    Release,
    /// On note-on with no other key down.
    First,
    /// On note-on while another key is down.
    Legato,
}

/// Who starts [`Trigger::Release`] zones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReleaseZones {
    /// The engine, when a note is released.
    #[default]
    AtRelease,
    /// A script, by playing a note into their groups: they start and end
    /// with that note, as other zones do.
    WithNote,
}

/// What the sustain pedal (CC 64) does besides reaching the scripts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum SustainPedal {
    /// Down, it holds released notes until it lifts.
    #[default]
    Holds,
    /// Nothing: the scripts hold notes themselves.
    ToScripts,
    /// Holds released notes and suppresses retriggering keys already held by the pedal.
    SustainNoRetrigger,
    /// Toggle/latch mode: each rising edge of CC #64 toggles hold state on or off.
    Hold,
    /// Controller only: CC #64 drives modulation without holding notes.
    CcOnly,
}

/// Who evaluates group start options (round robin, cycle random, key/CC gates).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum GroupStart {
    /// Kontakt's built-in group start criteria run on every note.
    #[default]
    System,
    /// `SET_CONDITION(NO_SYS_SCRIPT_GROUP_START)`: scripts govern groups via
    /// `allow_group`/`disallow_group`, bypassing group start criteria.
    Scripted,
}

/// Which counter a round robin steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RrCounter {
    /// One counter for the instrument.
    Global,
    /// One counter per key.
    Key,
    /// One counter per voice group ([`Zone::group`]).
    Group,
}

/// The zone plays on step `position` (0-based) of a cycle of `length`.
/// Every zone of one note reads the same step, so mic layers always agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoundRobin {
    pub counter: RrCounter,
    pub position: u8,
    pub length: u8,
    /// Random step; else sequential.
    pub random: bool,
    /// When `random`, exclude the previous winner so consecutive notes do not repeat.
    pub no_repeat: bool,
    /// When `random`, redraw on release triggers instead of reusing the attack's draw.
    pub release_redraws: bool,
}

/// One start condition of a zone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Atom {
    /// The latch of [`Plan::switches`] at this index is set.
    Switch(u16),
    /// The controller's value is in range.
    Cc(u8, RangeInclusive<u8>),
    RoundRobin(RoundRobin),
    /// Random probability window on `[0, 10_000)` (`lorand`/`hirand`).
    Random {
        lo: u16,
        hi: u16,
    },
    /// Group `group` started a voice less than `ms` milliseconds before
    /// this note ([`ir::StartRule::Recent`]).
    Recent {
        group: u32,
        ms: u32,
    },
    /// Only triggers while the host transport is playing.
    SequencerOnly,
}

/// What a crossfade or a range reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Velocity,
    Key,
    /// A MIDI CC, live: moving it changes sounding voices.
    Cc(u8),
}

/// A crossfade over 0..=127 values of `control`: linear amplitude ramp
/// (Kontakt's measured zone fade: `(v − L + 1)/(F + 1)` with `fade_in` =
/// (L − 1, L + F), KONTAKT_REFERENCE.md §11 and §15) or equal-power sine/cosine
/// (SFZ default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crossfade {
    pub control: Control,
    /// Silent at or below `.0`, full at or above `.1`.
    pub fade_in: Option<(i16, i16)>,
    /// Full at or below `.0`, silent at or above `.1`.
    pub fade_out: Option<(i16, i16)>,
    pub law: ir::CrossfadeLaw,
}

impl Crossfade {
    #[must_use]
    pub fn gain(&self, value: u8) -> f32 {
        let value = i16::from(value);
        let ramp = |(lo, hi): (i16, i16)| -> f32 {
            if value <= lo {
                0.0
            } else if value >= hi {
                1.0
            } else {
                f32::from(value - lo) / f32::from(hi - lo)
            }
        };
        let shape_in = |t: f32| match self.law {
            ir::CrossfadeLaw::Linear => t,
            ir::CrossfadeLaw::EqualPower => modulation::sin_turns_f32(t * 0.25),
        };
        let shape_out = |t: f32| match self.law {
            ir::CrossfadeLaw::Linear => 1.0 - t,
            ir::CrossfadeLaw::EqualPower => modulation::sin_turns_f32(0.25 - t * 0.25),
        };
        let fade_in = self.fade_in.map_or(1.0, |r| shape_in(ramp(r)));
        let fade_out = self.fade_out.map_or(1.0, |r| shape_out(ramp(r)));
        fade_in * fade_out
    }
}

/// Level, pan and pitch a group or the instrument adds to its voices; a
/// script may change them while they play.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// Linear.
    pub gain: f32,
    /// -1..=1, added to the zone's pan.
    pub pan: f32,
    /// Semitones.
    pub tune: f64,
}

impl Level {
    pub const UNITY: Self = Self {
        gain: 1.0,
        pan: 0.0,
        tune: 0.0,
    };

    /// `gain` and `pan`, untuned.
    #[must_use]
    pub const fn panned(gain: f32, pan: f32) -> Self {
        Self {
            gain,
            pan,
            tune: 0.0,
        }
    }
}

/// Bitflags summarizing which modulation target families exist in [`Group::mods`],
/// enabling O(1) skips of hot-loop `group.mods` scans.
pub mod mod_bits {
    pub const VOLUME: u32 = 1 << 0;
    pub const PITCH: u32 = 1 << 1;
    pub const PAN: u32 = 1 << 2;
    pub const SAMPLE_START: u32 = 1 << 3;
    pub const LOOP_SHIFT: u32 = 1 << 4;
    pub const ENV_STAGE: u32 = 1 << 5;
    pub const VOICE_RACK: u32 = 1 << 6;
    pub const WAVETABLE: u32 = 1 << 7;
    pub const AMP_ENV: u32 = 1 << 8;
    pub const ZONE_MIX: u32 = 1 << 9;
    pub const LFO_PARAM: u32 = 1 << 10;
    pub const ROUTE_INTENSITY: u32 = 1 << 11;
    pub const SOURCE_PARAM: u32 = 1 << 12;
    pub const STEP_MOD: u32 = 1 << 13;
    pub const SIDECHAIN: u32 = 1 << 14;
}

/// Computes the [`mod_bits`] summary mask for a slice of group modulation routes.
///
/// Includes bypassed routes so runtime `bypass` toggles never require a mask rebuild.
#[must_use]
pub fn compute_mod_mask(mods: &[ir::Mod]) -> u32 {
    mods.iter().fold(0u32, |mask, m| {
        mask | match m.route.target {
            ir::ParamAddr::Volume => mod_bits::VOLUME,
            ir::ParamAddr::Pitch => mod_bits::PITCH,
            ir::ParamAddr::Pan => mod_bits::PAN,
            ir::ParamAddr::SampleStart => mod_bits::SAMPLE_START,
            ir::ParamAddr::LoopShift { .. } => mod_bits::LOOP_SHIFT,
            ir::ParamAddr::EnvelopeStage { .. }
            | ir::ParamAddr::FlexStageLevel { .. }
            | ir::ParamAddr::FlexStageTime { .. }
            | ir::ParamAddr::FlexStageSlope { .. } => mod_bits::ENV_STAGE,
            ir::ParamAddr::FilterCutoff { .. }
            | ir::ParamAddr::FilterResonance { .. }
            | ir::ParamAddr::EqBandGain { .. }
            | ir::ParamAddr::EffectParam { .. } => mod_bits::VOICE_RACK,
            ir::ParamAddr::Wavetable(_) => mod_bits::WAVETABLE,
            ir::ParamAddr::AmpEnvelope => mod_bits::AMP_ENV,
            ir::ParamAddr::ZoneMix { .. } => mod_bits::ZONE_MIX,
            ir::ParamAddr::LfoParam { .. } => mod_bits::LFO_PARAM,
            ir::ParamAddr::RouteIntensity { .. } | ir::ParamAddr::LegacyAddIntensity { .. } => {
                mod_bits::ROUTE_INTENSITY
            }
            ir::ParamAddr::SourceParam(_) => mod_bits::SOURCE_PARAM,
            ir::ParamAddr::StepModStepAmp { .. } => mod_bits::STEP_MOD,
            ir::ParamAddr::SidechainLevel { .. } => mod_bits::SIDECHAIN,
            ir::ParamAddr::BusSend { .. } => 0,
        }
    })
}

/// What a group's voices share and a script may change while they play.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    /// What scripts find it by (`find_group`, `group_name`).
    pub name: String,
    pub level: Level,
    /// Its samples are unloaded (KSP `purge_group`): its zones do not play.
    pub purged: bool,
    /// Muted (or silenced by another group's solo): zones stay loaded, start no voices.
    pub muted: bool,
    /// Effects on its voices, by slot.
    pub inserts: Vec<Option<ir::Effect>>,
    /// First insert slot that runs after the voice's amplitude envelope,
    /// volume and pan (`0..amp_split` are pre-amp; `amp_split..` are
    /// post-amp). Values `>= inserts.len()` place every insert pre-amp.
    pub amp_split: u8,
    pub mods: Vec<ir::Mod>,
    /// Precomputed [`mod_bits`] summary of [`Self::mods`].
    pub mod_mask: u32,
    pub envelope: Ahdsr,
    /// Read by `Source::Envelope(n)` and `Source::Lfo(n)`.
    pub envelopes: Vec<ir::Breakpoints>,
    pub lfos: Vec<ir::Lfo>,
    /// Read by `Source::Shaped(n)`.
    pub shapers: Vec<ir::Transfer>,
    /// Read by `Source::Blend(n)`.
    pub blends: Vec<ir::Blend>,
    /// Audio-rate envelope followers on this group, by index.
    pub followers: Vec<ir::EnvelopeFollower>,
    pub routes: Vec<ir::Routes>,
    /// It plays on release (scripts read this).
    pub release_trigger: bool,
    /// Its held controls ([`kontra_ir::Group::held`]).
    pub held: Vec<(i8, u32, i32)>,
    /// A round robin a script may switch ([`kontra_ir::Group::cycling`]).
    pub cycling: Option<bool>,
    /// The bus its voices play into, an index into [`Plan::buses`]; a
    /// script may move it while they play.
    pub bus: usize,
    /// Its zones play as wavetables, read so. A zone `set_zone_par` moves
    /// in gets its table built off the audio thread.
    pub wavetable: Option<kontra_voice::Read>,
    /// Its zones synthesize audio via a real-time polyBLEP oscillator
    /// ([`kontra_ir::Generator::Oscillator`]).
    pub oscillator: Option<kontra_voice::Oscillator>,
    /// Its zones synthesize audio via a real-time granular cloud engine
    /// ([`kontra_ir::Generator::Granular`]).
    pub granular: Option<kontra_voice::GranularSpec>,
    /// The speed its voices start at when its source stretches time
    /// ([`kontra_ir::Group::speed`]).
    pub speed: Option<f32>,
    /// Its notes' portamento ([`kontra_ir::Group::glide`]).
    pub glide: Option<ir::Glide>,
    /// Inline zero-allocation live script state for modulator sync units,
    /// DBD easy/saved shape, flex loop bounds, and step-modulator one-shot.
    pub mod_sync: ModSync,
    /// Pitch key tracking (`1` follows the key, `0` none); a script's
    /// tracking set moves it live.
    pub keytrack: f64,
    /// Optional 0-based MIDI channel filter (`None` = omni).
    pub midi_channel: Option<u8>,
    /// Group amplifier polarity inversion (`-1.0`).
    pub phase_invert: bool,
    /// Group amplifier stereo L/R channel swap.
    pub swap_lr: bool,
    /// Optional direct output stem override (`Some(0)` = main bypassing insert rack,
    /// `Some(n)` = direct stem `n`, `None` = normal bus routing).
    pub direct_out: Option<u8>,
    /// Bitmask of tempo-synced breakpoint envelopes (`bit i` = `envelopes[i]`).
    pub env_tempo_sync_mask: u32,
    /// Bitmask of one-shot LFOs (`bit i` = `lfos[i]`).
    pub lfo_oneshot_mask: u32,
    /// What it gives each of its zones.
    pub zones: ZoneRules,
}

/// Inline live script state for one internal modulator slot (`0..16`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotSync {
    /// `[attack/decay1, hold, decay/decay2, release]` sync-unit codes (`0` = ABS ms).
    pub env_units: [u8; 4],
    /// LFO fade-in/delay sync-unit code (`0` = ABS ms).
    pub lfo_delay_unit: u8,
    /// Whether this slot's DBD envelope is in Easy mode.
    pub dbd_easy: bool,
    /// Saved `[decay1_ms, break_level, decay2_ms]` while DBD Easy is on.
    pub dbd_saved: [f32; 3],
    /// Saved 0-based sustain index for a flex envelope (preserved across oneshot toggles).
    pub flex_sustain: u8,
    /// Saved 0-based loop-start index for a flex envelope (preserved across loop toggles).
    pub flex_loop_start: u8,
    /// Whether this slot's flex envelope has loop enabled (preserved across oneshot toggles).
    pub flex_loop: bool,
    /// Whether this slot's step modulator is in one-shot mode.
    pub step_oneshot: bool,
}

impl Default for SlotSync {
    fn default() -> Self {
        Self {
            env_units: [0; 4],
            lfo_delay_unit: 0,
            dbd_easy: false,
            dbd_saved: [0.0; 3],
            flex_sustain: 1,
            flex_loop_start: 0,
            flex_loop: false,
            step_oneshot: false,
        }
    }
}

/// Fixed-capacity inline script state for a group's 16 internal modulator
/// slots, kept out of per-zone tables so script writes never allocate on the
/// audio thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModSync {
    pub slots: [SlotSync; 16],
    /// Glide portamento sync-unit code (`0` = ABS ms, `5..=21` = synced).
    pub glide_unit: u8,
}

impl ModSync {
    #[must_use]
    pub fn slot(&self, slot: i32) -> Option<&SlotSync> {
        self.slots.get(usize::try_from(slot).ok()?)
    }

    pub fn slot_mut(&mut self, slot: i32) -> Option<&mut SlotSync> {
        self.slots.get_mut(usize::try_from(slot).ok()?)
    }
}

/// The bus `zone`'s group plays into now.
pub fn bus(groups: &[Group], zone: &Zone) -> usize {
    groups.get(zone.group as usize).map_or(0, |g| g.bus)
}

impl Group {
    /// Reference `(root_key, sample_rate)` for oscillator zones so `step / OSC_PERIOD == freq_hz / host_rate`.
    pub const OSC_PITCH: (u8, u32) = (69, (440.0 * kontra_voice::OSC_PERIOD) as u32);

    /// Maps an [`ir::Generator`] into its prepared voice oscillator or granular
    /// specification (single source of truth for prepare and engine tests).
    #[allow(clippy::type_complexity)]
    #[must_use]
    pub fn voice_from_ir(
        g_spec: &ir::Generator,
    ) -> (
        Option<(kontra_voice::Oscillator, f64)>,
        Option<(Option<usize>, kontra_voice::GranularSpec)>,
    ) {
        use kontra_voice::{GranularMode, GranularSpec, OscWave, Oscillator, SynthCore, SynthKind};
        let finite = |x: f32| if x.is_finite() { f64::from(x) } else { 0.0 };
        let synth = |kind: SynthKind, p: [f32; 36], u: [u8; 8], tune: f32, phase: f32| {
            (
                Some((
                    Oscillator::new(OscWave::Synth(SynthCore { kind, p, u }), phase),
                    finite(tune),
                )),
                None,
            )
        };
        let mut p = [0.0f32; 36];
        let mut u = [0u8; 8];
        match *g_spec {
            ir::Generator::Oscillator {
                wave,
                tune_semitones,
                phase,
            } => {
                let ow = match wave {
                    ir::Wave::Sine => OscWave::Sine,
                    ir::Wave::Saw => OscWave::Saw,
                    ir::Wave::Ramp => OscWave::Ramp,
                    ir::Wave::Square { width } => OscWave::Square { width },
                    ir::Wave::Triangle => OscWave::Triangle,
                    ir::Wave::Random => OscWave::Noise,
                    ir::Wave::SmoothRandom
                    | ir::Wave::Multi { .. }
                    | ir::Wave::Chaos { .. }
                    | ir::Wave::Curve(_) => OscWave::Sine,
                };
                (
                    Some((Oscillator::new(ow, phase), finite(tune_semitones))),
                    None,
                )
            }
            ir::Generator::Granular {
                sample,
                grain_ms,
                density,
                position,
                pitch_semitones,
                spread,
            } => (
                None,
                Some((
                    Some(sample),
                    GranularSpec {
                        grain_ms,
                        density,
                        position,
                        pitch_semitones,
                        spread,
                        ..GranularSpec::default()
                    },
                )),
            ),
            ir::Generator::Additive {
                max_harmonics,
                even_odd,
                slope,
                dissonance,
                beating,
                comb_freq,
                comb_depth,
                cutoff_hz,
                filter_q,
                filter_type,
                filter_order,
                harm_shift,
                freq_shift,
                stretch,
                phase_spread,
                start_phase,
                detune,
                voices,
                safe_bass,
                tune_semitones,
            } => {
                p[..14].copy_from_slice(&[
                    even_odd,
                    slope,
                    dissonance,
                    beating,
                    comb_freq,
                    comb_depth,
                    cutoff_hz,
                    filter_q,
                    harm_shift,
                    freq_shift,
                    stretch,
                    phase_spread,
                    start_phase,
                    detune,
                ]);
                u[..5].copy_from_slice(&[
                    max_harmonics.clamp(1, 64) as u8,
                    filter_type,
                    filter_order,
                    voices,
                    u8::from(safe_bass),
                ]);
                synth(SynthKind::Additive, p, u, tune_semitones, start_phase)
            }
            ir::Generator::UnisonSaw {
                num_oscs,
                detune,
                detune_curve,
                detune_keytrack,
                blend,
                pan_spread,
                phase_spread,
                mod_depth,
                mod_speed,
                osc_mode,
                stack_mode,
                tune_semitones,
            } => {
                p[..8].copy_from_slice(&[
                    detune,
                    detune_curve,
                    detune_keytrack,
                    blend,
                    pan_spread,
                    phase_spread,
                    mod_depth,
                    mod_speed,
                ]);
                u[..3].copy_from_slice(&[num_oscs, osc_mode, stack_mode]);
                synth(SynthKind::UnisonSaw, p, u, tune_semitones, 0.0)
            }
            ir::Generator::Wavefolder {
                harmonic,
                timbre,
                symmetry,
                rounding,
                order,
                freq_mod,
                depth_mod,
                phase_mod,
                wav_mod,
                type_mod,
                ratio,
                sine_type,
                filter_mode,
                gate,
                auto_gate,
                resonance,
                tune_semitones,
            } => {
                p[..10].copy_from_slice(&[
                    harmonic, timbre, symmetry, rounding, freq_mod, depth_mod, phase_mod, ratio,
                    gate, resonance,
                ]);
                u[..6].copy_from_slice(&[
                    order,
                    wav_mod,
                    type_mod,
                    sine_type,
                    filter_mode,
                    u8::from(auto_gate),
                ]);
                synth(SynthKind::Wavefolder, p, u, tune_semitones, 0.0)
            }
            ir::Generator::PhaseDistortion {
                depth,
                inflexion,
                shape,
                symmetry,
                swing,
                scale,
                fuzz,
                random,
                oversampling,
                tune_semitones,
            } => {
                p[..7].copy_from_slice(&[depth, inflexion, symmetry, swing, scale, fuzz, random]);
                u[..2].copy_from_slice(&[shape, oversampling]);
                synth(SynthKind::PhaseDistortion, p, u, tune_semitones, 0.0)
            }
            ir::Generator::Fm3Op {
                morph,
                depth,
                balance,
                feedback_b,
                feedback_c,
                shift_b,
                shift_c,
                warp_b,
                warp_c,
                ring_mod,
                transient,
                shape,
                oversampling,
                tune_semitones,
            } => {
                p[..11].copy_from_slice(&[
                    morph, depth, balance, feedback_b, feedback_c, shift_b, shift_c, warp_b,
                    warp_c, ring_mod, transient,
                ]);
                u[..2].copy_from_slice(&[shape, oversampling]);
                synth(SynthKind::Fm3Op, p, u, tune_semitones, 0.0)
            }
            ir::Generator::FormantPulse {
                formant,
                formant_shift,
                num_formants,
                pulse_width,
                resonance,
                mode,
                phoneme,
                mod_type,
                mod_depth,
                mod_rate,
                morph_time,
                tune_semitones,
            } => {
                p[..8].copy_from_slice(&[
                    formant,
                    formant_shift,
                    pulse_width,
                    resonance,
                    phoneme,
                    mod_depth,
                    mod_rate,
                    morph_time,
                ]);
                u[..3].copy_from_slice(&[num_formants, mode, mod_type]);
                synth(SynthKind::FormantPulse, p, u, tune_semitones, 0.0)
            }
            ir::Generator::PluckedString {
                decay,
                brightness,
                excitation_brightness,
                excitation_cutoff,
                noise_volume,
                pick_position,
                pick_depth,
                coupling,
                detune,
                num_strings,
                inharmonicity,
                harmonic_damp,
                hf_bridge_loss,
                stereo,
                sustained,
                tune_semitones,
            } => {
                p[..13].copy_from_slice(&[
                    decay,
                    brightness,
                    excitation_brightness,
                    excitation_cutoff,
                    noise_volume,
                    pick_position,
                    pick_depth,
                    coupling,
                    detune,
                    inharmonicity,
                    harmonic_damp,
                    hf_bridge_loss,
                    stereo,
                ]);
                u[..2].copy_from_slice(&[num_strings, u8::from(sustained)]);
                synth(SynthKind::PluckedString, p, u, tune_semitones, 0.0)
            }
            ir::Generator::BowedModal {
                bow_force,
                bow_velocity,
                bow_position,
                bow_volume,
                bridge_volume,
                absorption,
                air_absorption,
                decay,
                dynamic_friction,
                hysteresis,
                inharmonicity,
                tension_mult,
                instrument,
                stroke_freq,
                tune_semitones,
            } => {
                p[..13].copy_from_slice(&[
                    bow_force,
                    bow_velocity,
                    bow_position,
                    bow_volume,
                    bridge_volume,
                    absorption,
                    air_absorption,
                    decay,
                    dynamic_friction,
                    hysteresis,
                    inharmonicity,
                    tension_mult,
                    stroke_freq,
                ]);
                u[0] = instrument;
                synth(SynthKind::BowedModal, p, u, tune_semitones, 0.0)
            }
            ir::Generator::HarmonicResonator {
                band_coarse,
                band_fine,
                band_gain,
                band_coupling,
                band_enable,
                attack_time,
                decay_time,
                decay_scaling,
                gain_noise,
                gain_transient,
                gain_texture,
                noise_cutoff,
                noise_on,
                tone,
                tilt,
                mix,
                width,
                tune_semitones,
            } => {
                p[0..6].copy_from_slice(&band_coarse);
                p[6..12].copy_from_slice(&band_fine);
                p[12..18].copy_from_slice(&band_gain);
                p[18..24].copy_from_slice(&band_coupling);
                p[24..35].copy_from_slice(&[
                    attack_time,
                    decay_time,
                    decay_scaling,
                    gain_noise,
                    gain_transient,
                    gain_texture,
                    noise_cutoff,
                    tone,
                    tilt,
                    mix,
                    width,
                ]);
                for (dst, &en) in u[..6].iter_mut().zip(&band_enable) {
                    *dst = u8::from(en);
                }
                u[6] = u8::from(noise_on);
                synth(SynthKind::HarmonicResonator, p, u, tune_semitones, 0.0)
            }
            ir::Generator::AdaptiveStretch {
                sample,
                sample_start,
                sample_start_ms,
                window_ms,
                tempo_mult,
                pitch_semitones,
                transient_sens,
                legato,
            } => (
                None,
                Some((
                    sample,
                    GranularSpec {
                        pitch_semitones,
                        mode: GranularMode::AdaptiveStretch([
                            sample_start,
                            sample_start_ms,
                            window_ms,
                            tempo_mult,
                            transient_sens,
                            f32::from(u8::from(legato)),
                        ]),
                        ..GranularSpec::default()
                    },
                )),
            ),
            ir::Generator::SpectralScrub {
                sample,
                position,
                direction,
                speed,
                pitch_semitones,
                noise_mix,
                sin_mix,
                transient_mix,
                envelope_preserve,
                preserve_stereo,
                window_ms,
                window_overlap,
            } => (
                None,
                Some((
                    sample,
                    GranularSpec {
                        position,
                        pitch_semitones,
                        mode: GranularMode::SpectralScrub([
                            direction,
                            speed,
                            noise_mix,
                            sin_mix,
                            transient_mix,
                            envelope_preserve,
                            f32::from(u8::from(preserve_stereo)),
                            window_ms,
                            window_overlap,
                        ]),
                        ..GranularSpec::default()
                    },
                )),
            ),
            ir::Generator::DualTexture {
                sample,
                gain1,
                gain2,
                pan1,
                pan2,
                pitch1,
                pitch2,
                highpass_hz,
                lowpass_hz,
                bandpass_hz,
                bandwidth,
                bp_on,
                peak_on,
                peak_freq_hz,
                peak_gain_db,
                peak_q,
                mix,
                width,
                sample_start,
                random_start,
                legato,
                tune_semitones,
            } => (
                None,
                Some((
                    sample,
                    GranularSpec {
                        pitch_semitones: tune_semitones,
                        mode: GranularMode::DualTexture([
                            gain1,
                            gain2,
                            pan1,
                            pan2,
                            pitch1,
                            pitch2,
                            highpass_hz,
                            lowpass_hz,
                            bandpass_hz,
                            bandwidth,
                            f32::from(u8::from(bp_on)),
                            f32::from(u8::from(peak_on)),
                            peak_freq_hz,
                            peak_gain_db,
                            peak_q,
                            mix,
                            width,
                            sample_start,
                            random_start,
                            f32::from(u8::from(legato)),
                        ]),
                        ..GranularSpec::default()
                    },
                )),
            ),
            ir::Generator::Pcm { .. } | ir::Generator::Wavetable(_) => (None, None),
        }
    }

    /// Configures `self.oscillator` and `self.granular` from an [`ir::Generator`],
    /// returning the oscillator semitone offset when an oscillator core is active.
    pub fn apply_ir_generator(&mut self, g_spec: &ir::Generator) -> Option<f64> {
        let (osc, gran) = Self::voice_from_ir(g_spec);
        self.oscillator = osc.map(|(o, _)| o);
        self.granular = gran.map(|(_, s)| s);
        osc.map(|(_, t)| t)
    }

    /// Recomputes [`Self::mod_mask`] from [`Self::mods`].
    pub fn refresh_mod_mask(&mut self) {
        self.mod_mask = compute_mod_mask(&self.mods);
    }

    /// Whether [`Self::mod_mask`] has any bit in `bits` set.
    #[inline]
    #[must_use]
    pub const fn has_mod(&self, bits: u32) -> bool {
        self.mod_mask & bits != 0
    }

    /// Slot index where the amplitude stage sits, clamped to `self.inserts.len()`.
    #[must_use]
    pub fn amp_split_index(&self) -> usize {
        usize::from(self.amp_split).min(self.inserts.len())
    }

    /// Bitmask of MIDI controllers `0..128` that `source` reads directly,
    /// through its shaper or any input of its blend.
    #[must_use]
    pub fn reads_cc_mask(&self, source: ir::Source) -> u128 {
        let cc_bit = |s: ir::Source| match s.controller() {
            Some(cc) if cc < 128 => 1u128 << cc,
            _ => 0,
        };
        let blend = |s: ir::Source| match s {
            ir::Source::Blend(n) => self.blends.get(usize::from(n)).map_or(0, |b| {
                let mut mask = 0u128;
                for t in &b.terms {
                    mask |= cc_bit(t.input.source);
                    for f in &t.factors {
                        mask |= cc_bit(f.input.source);
                    }
                }
                mask
            }),
            s => cc_bit(s),
        };
        match source {
            ir::Source::Shaped(n) => self
                .shapers
                .get(usize::from(n))
                .map_or(0, |s| blend(s.source)),
            s => blend(s),
        }
    }

    /// Whether `source` moves with controller `cc`, through its shaper or
    /// any input of its blend.
    pub fn reads(&self, source: ir::Source, cc: u8) -> bool {
        cc < 128 && (self.reads_cc_mask(source) & (1u128 << cc)) != 0
    }

    /// Bitmask of MIDI controllers `0..128` that can move `source` directly or
    /// through a controller-driven intensity, phase or rate route.
    #[must_use]
    pub fn reads_modulated_cc_mask(&self, source: ir::Source) -> u128 {
        let mut mask = self.reads_cc_mask(source);
        let target_source = match source {
            ir::Source::Shaped(n) => self
                .shapers
                .get(usize::from(n))
                .map_or(source, |s| s.source),
            other => other,
        };
        for m in self.mods.iter().filter(|m| !m.bypass) {
            let affects = match m.route.target {
                ir::ParamAddr::RouteIntensity { of }
                    if of == target_source
                        && matches!(
                            target_source,
                            ir::Source::Lfo(_) | ir::Source::Envelope(_)
                        ) =>
                {
                    true
                }
                ir::ParamAddr::LfoParam { lfo, .. } if target_source == ir::Source::Lfo(lfo) => {
                    true
                }
                ir::ParamAddr::LegacyAddIntensity { of } if of == target_source => true,
                ir::ParamAddr::FlexStageLevel { envelope, .. }
                | ir::ParamAddr::FlexStageTime { envelope, .. }
                | ir::ParamAddr::FlexStageSlope { envelope, .. }
                    if target_source == ir::Source::Envelope(envelope) =>
                {
                    true
                }
                ir::ParamAddr::StepModStepAmp { shaper, .. } if matches!(source, ir::Source::Shaped(n) if shaper.is_none_or(|s| s == n)) => {
                    true
                }
                _ => false,
            };
            if affects {
                mask |= self.reads_cc_mask(m.route.source);
            }
        }
        mask
    }

    /// Whether a timed source can also move through a controller-driven
    /// intensity, phase or rate route. The direct source uses [`Self::reads`].
    #[must_use]
    pub fn reads_modulated(&self, source: ir::Source, cc: u8) -> bool {
        cc < 128 && (self.reads_modulated_cc_mask(source) & (1u128 << cc)) != 0
    }

    /// Velocity 24 dB down at zero, a gate envelope.
    #[must_use]
    pub fn standard() -> Self {
        Self {
            name: String::new(),
            level: Level::UNITY,
            purged: false,
            muted: false,
            inserts: Vec::new(),
            amp_split: u8::MAX,
            mods: vec![ir::Mod {
                name: String::new(),
                slot: 0,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(ir::Source::Velocity, ir::ParamAddr::Volume, 1.0)
                    .law(ir::RouteLaw::Gain(ir::Curve::Decibels(24.0))),
            }],
            mod_mask: mod_bits::VOLUME,
            envelope: Ahdsr::GATE,
            envelopes: Vec::new(),
            lfos: Vec::new(),
            shapers: Vec::new(),
            blends: Vec::new(),
            followers: Vec::new(),
            routes: Vec::new(),
            release_trigger: false,
            held: Vec::new(),
            cycling: None,
            bus: 0,
            wavetable: None,
            oscillator: None,
            granular: None,
            speed: None,
            glide: None,
            mod_sync: ModSync::default(),
            keytrack: 1.0,
            midi_channel: None,
            phase_invert: false,
            swap_lr: false,
            direct_out: None,
            env_tempo_sync_mask: 0,
            lfo_oneshot_mask: 0,
            zones: ZoneRules::PLAIN,
        }
    }

    /// The route a script addresses by modulator `slot` and `target`; a
    /// negative target is the modulator's first route.
    pub fn mod_mut(&mut self, slot: i32, target: i32) -> Option<&mut ir::Mod> {
        self.mods.iter_mut().find(|m| addressed(m, slot, target))
    }

    /// Whether it lacks the LFO, route or modulator `holder` names at
    /// `slot` (and, for a route, `target`). A modulator the engine does
    /// not carry still exists: its [`ir::Routes`] keep it.
    #[must_use]
    pub fn lacks(&self, holder: Holder, slot: i32, target: i32) -> bool {
        let kept = |r: &&ir::Routes| i32::from(r.slot) == slot;
        let routed = || self.routes.iter().find(kept);
        match holder {
            Holder::Lfo => self.lfo(slot).is_none() && routed().is_none(),
            Holder::Route => {
                !self.mods.iter().any(|m| addressed(m, slot, target))
                    && routed().is_none_or(|r| {
                        usize::try_from(target.max(0)).is_ok_and(|t| t >= r.names.len())
                    })
            }
            Holder::Mod => {
                !self.mods.iter().any(|m| i32::from(m.slot) == slot)
                    && routed().is_none()
                    && self.glide.is_none()
                    && self.follower_index(slot).is_none()
            }
            _ => false,
        }
    }

    /// The LFO of modulator `slot`.
    pub fn lfo(&self, slot: i32) -> Option<&ir::Lfo> {
        self.lfos.get(self.lfo_index(slot)?)
    }

    pub fn lfo_mut(&mut self, slot: i32) -> Option<&mut ir::Lfo> {
        let n = self.lfo_index(slot)?;
        self.lfos.get_mut(n)
    }

    fn lfo_index(&self, slot: i32) -> Option<usize> {
        self.mods
            .iter()
            .filter(|m| i32::from(m.slot) == slot)
            .find_map(|m| match m.route.driver() {
                Some(ir::Source::Lfo(n)) => Some(usize::from(n)),
                // Curved LFOs route through a non-stepped transfer shaper (e.g. Shreddage vibrato).
                Some(ir::Source::Shaped(s)) => match self.shapers.get(usize::from(s)) {
                    Some(t) if !t.stepped => match t.source {
                        ir::Source::Lfo(n) => Some(usize::from(n)),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            })
    }

    /// The stepped transfer table + ramp LFO index of a looping StepMod at `slot`.
    #[must_use]
    pub fn step_mod_indices(&self, slot: i32) -> Option<(usize, usize)> {
        self.mods
            .iter()
            .filter(|m| i32::from(m.slot) == slot)
            .find_map(|m| match m.route.driver() {
                Some(ir::Source::Shaped(s)) => {
                    let t = self.shapers.get(usize::from(s))?;
                    if !t.stepped {
                        return None;
                    }
                    match t.source {
                        ir::Source::Lfo(l) => Some((usize::from(l), usize::from(s))),
                        _ => None,
                    }
                }
                _ => None,
            })
    }

    /// Index into [`Self::followers`] of an envelope follower modulator at `slot`.
    #[must_use]
    pub fn follower_index(&self, slot: i32) -> Option<usize> {
        self.mods
            .iter()
            .filter(|m| i32::from(m.slot) == slot)
            .find_map(|m| match m.route.driver() {
                Some(ir::Source::EnvelopeFollower(n)) => Some(usize::from(n)),
                Some(ir::Source::Shaped(s)) => match self.shapers.get(usize::from(s)) {
                    Some(t) if !t.stepped => match t.source {
                        ir::Source::EnvelopeFollower(n) => Some(usize::from(n)),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            })
    }

    /// Internal modulator `(type, subtype)` at `slot`.
    #[must_use]
    pub fn mod_type_and_subtype(&self, slot: i32) -> (i32, i32) {
        let Ok(s) = usize::try_from(slot) else {
            return (0, 0);
        };
        if s >= 16 {
            return (0, 0);
        }
        if self
            .mods
            .iter()
            .any(|m| i32::from(m.slot) == slot && m.route.target == ir::ParamAddr::AmpEnvelope)
        {
            return (2, 0);
        }
        if self.step_mod_indices(slot).is_some() {
            return (3, -1);
        }
        if self.follower_index(slot).is_some() {
            return (4, -1);
        }
        if let Some(l) = self.lfo(slot) {
            let sub = match l.wave {
                ir::Wave::Sine => 0,
                ir::Wave::Square { .. } => 1,
                ir::Wave::Triangle => 2,
                ir::Wave::Saw | ir::Wave::Ramp => 3,
                ir::Wave::Random | ir::Wave::SmoothRandom => 4,
                ir::Wave::Multi { .. } => 5,
                ir::Wave::Chaos { .. } | ir::Wave::Curve(_) => 0,
            };
            return (1, sub);
        }
        if let Some(e) = crate::par_laws::routed_envelope(self, slot) {
            let Some(sync) = self.mod_sync.slot(slot) else {
                return (0, 0);
            };
            if sync.step_oneshot {
                return (3, -1);
            }
            let sub = if e.stages {
                0
            } else if is_dbd(e, sync.dbd_easy) {
                2
            } else {
                1
            };
            return (2, sub);
        }
        if self.glide.is_some() && self.routes.iter().any(|r| i32::from(r.slot) == slot) {
            return (5, -1);
        }
        (0, 0)
    }
}

/// Whether breakpoint envelope `e` is a DBD (Decay-Break-Decay) envelope.
#[must_use]
pub fn is_dbd(e: &ir::Breakpoints, easy: bool) -> bool {
    !e.stages
        && e.sustain.is_none()
        && e.loop_from.is_none()
        && ((e.points.len() == 2 && (e.start - 1.0).abs() < 1e-4) || (easy && e.points.is_empty()))
}

/// One playable zone, resolved: no format knowledge is left here.
#[derive(Clone)]
pub struct Zone {
    // Selection.
    pub keys: RangeInclusive<u8>,
    /// MIDI velocities 1..=127 the zone answers.
    pub velocities: RangeInclusive<u8>,
    /// See [`ir::Zone::slot`].
    pub slot: u16,
    /// See [`ir::Zone::id`].
    pub id: u32,
    /// Start conditions: `and`/`and not` bind tighter than `or`, as in
    /// one unparenthesized condition; empty always starts.
    pub start: Vec<(ir::Join, Atom)>,
    pub trigger: Trigger,
    /// Velocity and key crossfades, then any on controllers. Those on
    /// velocity and key follow [`Self::fades`] and the current ranges
    /// ([`Self::range_crossfades`]).
    pub crossfades: Vec<Crossfade>,
    /// Velocity and key fade lengths, each (in, out), as the zone saves them.
    pub fades: [(u8, u8); 2],
    // Voice group.
    /// Voice group, for polyphony limits, choke and group round robins.
    pub group: u32,
    /// Its index among its group's zones ([`ir::ParamAddr::ZoneMix`] names it).
    pub member: u16,
    /// Its voices of a key stop when that key is played again.
    pub repeat_cuts: bool,
    /// A script offset past [`Self::start_mod`] plays from the start.
    pub offset_limited: bool,
    /// Index into [`Plan::voice_groups`].
    pub voice_group: Option<u32>,
    // Playback.
    /// The key at which the sample plays at its recorded pitch.
    pub root: u8,
    /// Semitones of pitch per key away from `root`: 1 tracks the keyboard, 0 is fixed.
    pub keytrack: f64,
    /// Fine tune in semitones.
    pub tune: f64,
    /// The sample's own rate, for the step against the engine rate.
    pub sample_rate: u32,
    pub region: Region,
    /// Frames a [`ir::ParamAddr::SampleStart`] route may move the start either way.
    pub start_mod: u64,
    /// Linear gain at full velocity.
    pub gain: f32,
    /// −1 (left) ..= 1 (right).
    pub pan: f32,
    /// Release triggers: dB lost per second the key was held.
    pub release_decay_db: f32,
    /// Ignores note-off and plays to the end (drums, one-shots).
    pub one_shot: bool,
    /// Its voices end through their release when their key's polyphonic
    /// aftertouch rises above this ([`ir::Group::pressure_stop`]).
    pub pressure_stop: Option<u8>,
    /// Shared release group ([`ir::Group::release_group`]) plus one, so the
    /// niche keeps [`Zone`] inside its footprint budget; read it with
    /// [`Zone::release_group`].
    pub release_group_plus_one: Option<std::num::NonZeroU16>,
    /// Per-zone sample-position envelopes read by [`ir::Source::ZoneEnvelope`].
    pub envelopes: Vec<ir::ZoneEnvelope>,
}

impl Zone {
    /// The zone's shared release group ([`ir::Group::release_group`]).
    #[must_use]
    pub fn release_group(&self) -> Option<u32> {
        self.release_group_plus_one.map(|g| u32::from(g.get()) - 1)
    }

    /// Sets the shared release group; one past `u16::MAX - 1` is dropped.
    pub fn set_release_group(&mut self, g: Option<u32>) {
        self.release_group_plus_one = g
            .and_then(|g| u16::try_from(g).ok()?.checked_add(1))
            .and_then(std::num::NonZeroU16::new);
    }
}

impl Zone {
    /// Sets the velocity and key crossfades from [`Self::fades`] at the
    /// current ranges, as Kontakt measures them: from `low` a fade `F`
    /// rises over (low − 1, low + F), to `high` it falls over
    /// (high − F, high + 1). The loader and a range edit both call it.
    pub fn range_crossfades(&mut self) {
        let ranged = [
            (Control::Velocity, &self.velocities, self.fades[0]),
            (Control::Key, &self.keys, self.fades[1]),
        ];
        let ranged: Vec<_> = (ranged.into_iter())
            .filter(|&(_, _, (fade_in, fade_out))| fade_in > 0 || fade_out > 0)
            .map(|(control, range, (fade_in, fade_out))| {
                let (low, high) = (i16::from(*range.start()), i16::from(*range.end()));
                Crossfade {
                    control,
                    fade_in: (fade_in > 0).then(|| (low - 1, low + i16::from(fade_in))),
                    fade_out: (fade_out > 0).then(|| (high - i16::from(fade_out), high + 1)),
                    law: ir::CrossfadeLaw::Linear,
                }
            })
            .collect();
        self.crossfades
            .retain(|x| matches!(x.control, Control::Cc(_)));
        self.crossfades.splice(0..0, ranged);
    }

    /// A plain attack zone over the full key and velocity range on bus 0.
    #[must_use]
    pub fn new(region: Region, root: u8, sample_rate: u32) -> Self {
        Self {
            keys: 0..=127,
            velocities: 1..=127,
            slot: 0,
            id: 0,
            start: Vec::new(),
            trigger: Trigger::Attack,
            crossfades: Vec::new(),
            fades: [(0, 0); 2],
            group: 0,
            member: 0,
            repeat_cuts: false,
            offset_limited: false,
            voice_group: None,
            root,
            keytrack: 1.0,
            tune: 0.0,
            sample_rate,
            region,
            start_mod: 0,
            gain: 1.0,
            pan: 0.0,
            release_decay_db: 0.0,
            one_shot: false,
            pressure_stop: None,
            release_group_plus_one: None,
            envelopes: Vec::new(),
        }
    }
}

/// A mixer channel: one mic position, or one output of the instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Bus {
    pub name: String,
    pub gain: f32,
    /// -1..=1 balance.
    pub pan: f32,
    /// Effects on what it carries, by slot.
    pub inserts: Vec<Option<ir::Effect>>,
    /// Later buses it feeds ([`ir::Bus::sends`]).
    pub sends: Vec<ir::BusSend>,
    /// Plays on the main output ([`ir::Bus::to_main`]).
    pub to_main: bool,
    /// The stem it plays on ([`ir::Bus::output`]).
    pub output: u8,
    /// Mute and solo as the patch starts ([`ir::Bus::muted`], [`ir::Bus::solo`]).
    pub muted: bool,
    pub solo: bool,
    pub solo_safe: bool,
    /// A disabled bus starts no voices (purged mic): it costs no CPU.
    pub enabled: bool,
    /// Collapse `0.5 * (L + R)` to mono before rack/fader/balance processing.
    pub mono: bool,
    /// Routes moving its inserts ([`ir::Bus::mods`]) and the blends they read.
    pub mods: Vec<ir::ModRoute>,
    pub blends: Vec<ir::Blend>,
    /// Read by `Source::Lfo(n)` in those routes ([`ir::Bus::lfos`]).
    pub lfos: Vec<ir::Lfo>,
}

pub use kontra_effects::Response;

/// Pool sizes, zones, groups and buses. Growing a pool is a new plan, not a resize.
#[derive(Clone)]
pub struct Plan {
    pub zones: Vec<Zone>,
    /// Indexed by [`Zone::group`].
    pub groups: Vec<Group>,
    pub buses: Vec<Bus>,
    /// Voice limits per group: (group, polyphony). The oldest voice in the group fades.
    pub polyphony: Vec<(u32, u16)>,
    /// Voice limits shared across groups.
    pub voice_groups: Vec<ir::VoiceGroup>,
    /// Key ranges [`Atom::Switch`] latches; distinct.
    pub switches: Vec<RangeInclusive<u8>>,
    /// The key the latch starts as if pressed.
    pub default_keyswitch: Option<u8>,
    pub voices: usize,
    /// How a voice makes room at [`Self::voices`] (its steal, released
    /// first and fade; the instrument's).
    pub steal: ir::VoiceGroup,
    pub notes: usize,
    /// Pending timed work; also bounds one block's input.
    pub queue: usize,
    /// The instrument's scripts in slot order: an event passes through each
    /// in turn, and a note one plays only through those after it.
    pub scripts: Vec<ScriptPlan>,
    /// By script: (which instrument of the chain it belongs to, its slot
    /// there), as scripts count them. One without an entry is the first's,
    /// at its place in [`Self::scripts`].
    pub script_places: Vec<(u8, u8)>,
    /// Effects on everything, by slot.
    pub inserts: Vec<Option<ir::Effect>>,
    /// Send effects, by send slot, and the main rack after them.
    pub sends: Vec<Option<ir::Effect>>,
    pub main: Vec<Option<ir::Effect>>,
    /// The fader and pan after every effect.
    pub output: ir::Output,
    pub route_pitch: ir::Exp2,
    /// [`ir::Instrument::steal_whole_groups`].
    pub steal_whole_groups: bool,
    /// [`ir::Instrument::recalled`].
    pub recalled: bool,
    /// Who starts the release-trigger zones; [`ReleaseZones::AtRelease`]
    /// (the engine, at a note's release) unless a script takes them over.
    pub release_zones: ReleaseZones,
    /// What the sustain pedal does; [`SustainPedal::Holds`] unless a script takes it over.
    pub sustain_pedal: SustainPedal,
    /// Whether CC #120 (All Sounds Off) and CC #123 (All Notes Off) are honored.
    pub accept_all_notes_off: bool,
    /// Who evaluates group start options; [`GroupStart::System`] unless `NO_SYS_SCRIPT_GROUP_START`.
    pub group_start: GroupStart,
    /// Convolution responses at the engine's rate, by [`ir::Instrument::impulses`]
    /// index; `None` when unreadable.
    pub impulses: Vec<Option<Response>>,
    /// Each of [`Self::impulses`]' file (as [`Self::responses`] names it)
    /// and how it was prepared: a script loading another file into its
    /// slot keeps that.
    pub impulse_laws: Vec<(String, ir::Impulse)>,
    /// Response files a script may load by name ([`ir::Instrument::responses`]).
    pub responses: Vec<(String, ir::Sample)>,
    /// How [`ir::KnobTarget::Slot`] knobs move the effects they address.
    pub slot_laws: Vec<ir::SlotLaw>,
    /// Slots whose knobs [`ir::KnobModel`]s rebuild together.
    pub slot_models: Vec<(ir::RackAt, u8, ir::KnobModel)>,
    /// The filter shapes [`EnginePar::EffectSubtype`] switches slots to.
    pub slot_shapes: ir::SlotShapes,
    /// Controllers that move foreign scripts' controls.
    pub knob_mods: Vec<KnobModPlan>,
    /// What [`KnobModPlan::source`] reads ([`ir::Instrument::knob_blends`]).
    pub knob_blends: Vec<ir::Blend>,
    pub knob_lfos: Vec<ir::Lfo>,
    /// Slots loaded with a [`ir::SlotShapes::types`] entry ([`Plan::load_type`]).
    pub loaded: Vec<(ir::RackAt, u8, u16)>,
    /// Compact SoA table of every saved zone (active, purged, or oscillator)
    /// read by scripts (`find_zone`, `get_zone_par`, `get_loop_par`) with zero
    /// per-zone heap allocations and O(1) clone via `Arc`.
    pub zone_table: std::sync::Arc<soa::ZoneTable>,
    /// Sparse script-created user zones (`set_num_user_zones` / `set_sample` /
    /// `set_loop_par`); empty (0 bytes) for instruments without user zones.
    pub user_zones: Vec<UserZone>,
    /// Saved-purged groups, nothing of them loaded: what a script's
    /// `purge_group(g, 1)` builds ([`Dormant`]).
    pub dormant: std::sync::Arc<Vec<Dormant>>,
    /// The sample each user zone's playing [`Zone`] was built from; a
    /// zone whose [`UserZone::source`] differs is built again
    /// (`kontra_prepare::user_zones`).
    pub user_loaded: Vec<(u32, std::sync::Arc<ir::Sample>)>,
    /// Optional dynamic multi-channel audio routing DAG ([`ir::Instrument::graph`]).
    pub graph: Option<ir::AudioGraph>,
    /// Continuous hi-hat pedal curve, transmute, and chick/splash parameters.
    pub hat_control: Option<ir::HatControl>,
    /// Initial MIDI CC `(controller, value)` pairs applied on every channel at
    /// engine startup ([`ir::Instrument::initial_ccs`]).
    pub initial_ccs: Vec<(u8, u8)>,
    /// Deduplicated key-to-key event relays compiled from [`ir::Group::relays`].
    pub relays: Vec<NoteRelay>,
}

/// A compiled key-to-key event relay ([`ir::Group::relays`]).
#[derive(Clone, Copy, Debug)]
pub struct NoteRelay {
    pub source_key: u8,
    pub on: ir::RelayOn,
    pub target_key: u8,
    pub velocity: Option<u8>,
    pub velocity_scale: Option<f32>,
}

impl NoteRelay {
    fn ord_key(&self) -> (u8, ir::RelayOn, u8, Option<u8>, Option<u32>) {
        let scale = self
            .velocity_scale
            .map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        (
            self.source_key,
            self.on,
            self.target_key,
            self.velocity,
            scale,
        )
    }
}

impl PartialEq for NoteRelay {
    fn eq(&self, other: &Self) -> bool {
        self.ord_key() == other.ord_key()
    }
}

impl Eq for NoteRelay {}

impl PartialOrd for NoteRelay {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for NoteRelay {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.ord_key().cmp(&other.ord_key())
    }
}

/// A purged group as saved: its zones and the samples they play, kept as the
/// instrument described them (sample indices local to `samples`) until the
/// host loads them, off the audio thread, and appends the zones to the plan.
#[derive(Clone, Debug)]
pub struct Dormant {
    /// Its index in [`Plan::groups`].
    pub group: u32,
    pub source: ir::Group,
    pub samples: Vec<ir::Sample>,
}

impl Plan {
    /// Which buses start silent: a bus's own mute, or another bus's solo
    /// when no soloed bus reaches it. A soloed bus's send returns stay
    /// heard (sends only reach later buses, so one pass carries it down
    /// every chain), as the mixer resolves solo live.
    #[must_use]
    pub fn silenced_buses(&self) -> Vec<bool> {
        let any_solo = self.buses.iter().any(|b| b.solo);
        let mut heard = vec![false; self.buses.len()];
        for (i, b) in self.buses.iter().enumerate() {
            let Some(here) = heard.get_mut(i) else {
                continue;
            };
            *here |= b.solo;
            if *here {
                for send in &b.sends {
                    if let Some(h) = heard.get_mut(send.bus) {
                        *h = true;
                    }
                }
            }
        }
        self.buses
            .iter()
            .zip(heard)
            .map(|(b, heard)| b.muted || (any_solo && !heard && !b.solo_safe))
            .collect()
    }

    /// Stems a bus can play on: the main (0) and 15 more.
    pub const STEMS: u8 = 16;

    /// The plan bus `generic` addresses (`BUS_OFFSET + n` is bus `n + 1`).
    fn bus_at(generic: i32) -> Option<usize> {
        generic
            .checked_sub(par_values::BUS_OFFSET - 1)
            .filter(|&b| b > 0)
            .and_then(|b| usize::try_from(b).ok())
    }

    /// Routes the bus `generic` addresses to stem `value` (-1 the main), as
    /// `$ENGINE_PAR_OUTPUT_CHANNEL` does. False for no such bus or stem.
    /// The engine takes it only while it builds: a stem is graph shape.
    pub fn route_bus(&mut self, value: i32, generic: i32) -> bool {
        let stem = match value {
            -2 => Some(ir::Bus::BYPASS_INSERTS),
            -1 => Some(0),
            0 => Some(ir::Bus::DIRECT_MAIN),
            v => u8::try_from(v).ok().filter(|&s| s < Self::STEMS),
        };
        match (
            stem,
            Self::bus_at(generic).and_then(|b| self.buses.get_mut(b)),
        ) {
            (Some(stem), Some(bus)) => {
                bus.output = stem;
                bus.to_main = !matches!(stem, ir::Bus::BYPASS_INSERTS | ir::Bus::DIRECT_MAIN);
                true
            }
            _ => false,
        }
    }

    /// The stem the bus `generic` addresses plays on (-1 main, -2 bypass inserts, 0 direct stem 0).
    #[must_use]
    pub fn bus_output_par(&self, generic: i32) -> Option<i32> {
        let bus = self.buses.get(Self::bus_at(generic)?)?;
        Some(match bus.output {
            0 => -1,
            ir::Bus::BYPASS_INSERTS => -2,
            ir::Bus::DIRECT_MAIN => 0,
            n => i32::from(n),
        })
    }

    /// The slot script `index` counts as its own.
    #[must_use]
    pub fn script_slot(&self, index: u8) -> u8 {
        self.script_place(index).1
    }

    /// The slot of the script that played a note, as script `reader` counts
    /// it; -1 from another instrument of the chain. `first` is the first
    /// script that note passes, so the one after its player.
    #[must_use]
    pub fn note_source(&self, first: u8, reader: u8) -> i32 {
        first.checked_sub(1).map_or(-1, |player| {
            let (of, slot) = self.script_place(player);
            let same = of == self.script_place(reader).0;
            if same { i32::from(slot) } else { -1 }
        })
    }

    /// The index in [`Self::scripts`] of what script `reader` calls `slot`;
    /// its own for a negative one.
    #[must_use]
    pub fn script_index(&self, slot: i32, reader: u8) -> u8 {
        let Ok(slot) = u8::try_from(slot) else {
            return reader;
        };
        let place = (self.script_place(reader).0, slot);
        let count = u8::try_from(self.scripts.len()).unwrap_or(u8::MAX);
        (0..count)
            .find(|&i| self.script_place(i) == place)
            .unwrap_or(u8::MAX)
    }

    /// Adds a script after the last one, at `place` (the instrument of the
    /// chain and the slot there), or else in the last one's instrument, in
    /// its next free slot.
    pub fn push_script(&mut self, script: ScriptPlan, place: Option<(u8, u8)>) {
        let count = u8::try_from(self.scripts.len()).unwrap_or(u8::MAX);
        let next = count.checked_sub(1).map_or((0, 0), |last| {
            let of = self.script_place(last).0;
            let used = |slot| (0..count).any(|i| self.script_place(i) == (of, slot));
            let top = (0..=u8::MAX).rev().find(|&slot| used(slot)).unwrap_or(0);
            let free = (top..=u8::MAX).chain(0..top).find(|&slot| !used(slot));
            (of, free.unwrap_or(u8::MAX))
        });
        self.script_places = (0..count)
            .map(|i| self.script_place(i))
            .chain([place.unwrap_or(next)])
            .collect();
        self.scripts.push(script);
    }

    /// The script `slot` means to a caller (its script, whether a callback
    /// runs): a callback counts its instrument's slots, the rack counts
    /// places in [`Self::scripts`]. The caller's own for a negative one.
    #[must_use]
    pub fn script_at(&self, slot: i32, (own, in_callback): (u8, bool)) -> u8 {
        if in_callback {
            return self.script_index(slot, own);
        }
        u8::try_from(slot).unwrap_or(own)
    }

    fn script_place(&self, index: u8) -> (u8, u8) {
        (self.script_places.get(usize::from(index)).copied()).unwrap_or((0, index))
    }

    /// Note-table entries for a voice limit: a held or stolen note keeps its
    /// entry, so at least one per voice, 128 at least. The queue holds four per note.
    // ponytail: capped at 4096 (per-note group masks); raise if a library plays more.
    fn notes_for(voices: usize) -> usize {
        voices.clamp(128, 4096)
    }

    /// One bus, no behaviour beyond the zones.
    #[must_use]
    pub fn new(zones: Vec<Zone>, voices: usize) -> Self {
        let groups = zones
            .iter()
            .map(|z| z.group as usize + 1)
            .max()
            .unwrap_or(0);
        Self {
            groups: vec![Group::standard(); groups],
            zones,
            buses: vec![Bus {
                name: "Main".into(),
                gain: 1.0,
                pan: 0.0,
                inserts: Vec::new(),
                sends: Vec::new(),
                to_main: true,
                output: 0,
                muted: false,
                solo: false,
                solo_safe: false,
                enabled: true,
                mono: false,
                mods: Vec::new(),
                blends: Vec::new(),
                lfos: Vec::new(),
            }],
            polyphony: Vec::new(),
            voice_groups: Vec::new(),
            steal: ir::VoiceGroup::DEFAULT,
            switches: Vec::new(),
            default_keyswitch: None,
            voices,
            notes: Self::notes_for(voices),
            // Room for every task a script may park ([`kontra_vm::TASKS`]).
            queue: (4 * Self::notes_for(voices)).max(1024) + kontra_vm::TASKS,
            scripts: Vec::new(),
            script_places: Vec::new(),
            inserts: Vec::new(),
            sends: Vec::new(),
            main: Vec::new(),
            output: ir::Output::UNITY,
            route_pitch: ir::Exp2::Exact,
            steal_whole_groups: false,
            recalled: false,
            release_zones: ReleaseZones::AtRelease,
            sustain_pedal: SustainPedal::Holds,
            accept_all_notes_off: true,
            group_start: GroupStart::System,
            impulses: Vec::new(),
            impulse_laws: Vec::new(),
            responses: Vec::new(),
            slot_laws: Vec::new(),
            slot_models: Vec::new(),
            slot_shapes: ir::SlotShapes::NONE,
            knob_mods: Vec::new(),
            knob_blends: Vec::new(),
            knob_lfos: Vec::new(),
            loaded: Vec::new(),
            zone_table: std::sync::Arc::default(),
            user_zones: Vec::new(),
            dormant: std::sync::Arc::default(),
            user_loaded: Vec::new(),
            graph: None,
            hat_control: None,
            initial_ccs: Vec::new(),
            relays: Vec::new(),
        }
    }
}

/// Whether scripts address `m` by modulator `slot` and `target`. A negative
/// target is the first route (measured, probes/mod_par_laws.lua: generic
/// -1 moves route 0 alone).
pub fn addressed(m: &ir::Mod, slot: i32, target: i32) -> bool {
    i32::from(m.slot) == slot && i32::from(m.target) == target.max(0)
}

#[cfg(test)]
mod route_dependency_tests {
    use super::*;
    #[test]
    fn timed_source_dependencies_include_intensity_and_lfo_rate() {
        let mut group = Group::standard();
        group.mods = vec![
            ir::Mod {
                name: "intensity".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::RouteIntensity {
                        of: ir::Source::Lfo(0),
                    },
                    1.0,
                ),
            },
            ir::Mod {
                name: "rate".into(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(11),
                    ir::ParamAddr::LfoParam {
                        lfo: 0,
                        param: ir::LfoParam::Hz,
                    },
                    1.0,
                )
                .law(ir::RouteLaw::Range([0.0, 4.0])),
            },
        ];
        assert!(group.reads_modulated(ir::Source::Lfo(0), 1));
        assert!(group.reads_modulated(ir::Source::Lfo(0), 11));
        assert!(!group.reads_modulated(ir::Source::Lfo(1), 1));
        assert!(!group.reads_modulated(ir::Source::Controller(2), 1));
        group.mods[0].bypass = true;
        assert!(!group.reads_modulated(ir::Source::Lfo(0), 1));
    }

    #[test]
    fn crossfade_at_key_zero_uses_low_minus_one_bound() {
        let xf = Crossfade {
            control: Control::Key,
            fade_in: Some((-1, 3)),
            fade_out: None,
            law: ir::CrossfadeLaw::Linear,
        };
        assert!(
            (xf.gain(0) - 0.25).abs() < 1e-6,
            "key 0 gain should be 1/(F+1)=0.25, got {}",
            xf.gain(0)
        );
        assert!((xf.gain(3) - 1.0).abs() < 1e-6);
        let xf_hi = Crossfade {
            control: Control::Key,
            fade_in: None,
            fade_out: Some((124, 128)),
            law: ir::CrossfadeLaw::Linear,
        };
        assert!(
            (xf_hi.gain(127) - 0.25).abs() < 1e-6,
            "key 127 fade-out gain should be 1/(F+1)=0.25, got {}",
            xf_hi.gain(127)
        );
    }

    #[test]
    fn equal_power_crossfade_preserves_unity_power_at_midpoint() {
        let fade_in = Crossfade {
            control: Control::Cc(1),
            fade_in: Some((40, 80)),
            fade_out: None,
            law: ir::CrossfadeLaw::EqualPower,
        };
        let fade_out = Crossfade {
            control: Control::Cc(1),
            fade_in: None,
            fade_out: Some((40, 80)),
            law: ir::CrossfadeLaw::EqualPower,
        };
        let g_in = fade_in.gain(60);
        let g_out = fade_out.gain(60);
        assert!((g_in * g_in + g_out * g_out - 1.0).abs() < 1e-6);
        assert!((g_in - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert_eq!(fade_in.gain(40), 0.0);
        assert!((fade_in.gain(80) - 1.0).abs() < 1e-6);
        assert!((fade_out.gain(40) - 1.0).abs() < 1e-6);
        assert!(fade_out.gain(80).abs() < 1e-6);
    }

    #[test]
    fn reads_modulated_cc_mask_matches_direct_and_lfo_modulated_routes() {
        let mut group = Group::standard();
        group.mods = vec![
            ir::Mod {
                name: "rate".into(),
                slot: 1,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(1),
                    ir::ParamAddr::LfoParam {
                        lfo: 0,
                        param: ir::LfoParam::Hz,
                    },
                    1.0,
                ),
            },
            ir::Mod {
                name: "intensity".into(),
                slot: 2,
                target: 0,
                bypass: false,
                route: ir::ModRoute::new(
                    ir::Source::Controller(11),
                    ir::ParamAddr::RouteIntensity {
                        of: ir::Source::Lfo(0),
                    },
                    1.0,
                ),
            },
        ];
        assert_eq!(group.reads_cc_mask(ir::Source::Controller(7)), 1u128 << 7);
        assert_eq!(
            group.reads_modulated_cc_mask(ir::Source::Lfo(0)),
            (1u128 << 1) | (1u128 << 11)
        );
        for cc in 0..128u8 {
            assert_eq!(group.reads(ir::Source::Controller(7), cc), cc == 7);
            assert_eq!(
                group.reads_modulated(ir::Source::Lfo(0), cc),
                cc == 1 || cc == 11
            );
        }
    }
}
