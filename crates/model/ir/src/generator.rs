//! Unified voice generator descriptor and sampler source-mode metadata (IR vNext Phase 3).
use crate::{Wave, Wavetable};

/// One sample-frame slice boundary inside a tempo-synced beat-sliced sample.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SliceMarker {
    /// Start frame offset from sample frame 0.
    pub start_frame: u64,
    /// Exclusive end frame offset (`>= start_frame`).
    pub end_frame: u64,
    /// Musical beat offset from the start of the sliced loop (`0.0` for slice 0).
    pub beat_offset: f64,
}

/// Decoded tempo-synced slice grid for beat-sliced playback.
#[allow(dead_code)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BeatSliceGrid {
    /// Total loop length in source sample frames.
    pub grid_frames: u64,
    /// Reference tempo (BPM) at which `grid_frames` equals `total_beats`.
    pub original_bpm: f64,
    /// Musical length of the full sliced grid in quarter-note beats.
    pub total_beats: f64,
    /// Slice attack ramp in milliseconds (`0.0..=250.0`).
    pub attack_ms: f32,
    /// Slice release/gate ramp in milliseconds (`0.0..=500.0`).
    pub release_ms: f32,
    /// Ordered slice segments derived from consecutive zone slice markers.
    pub slices: Vec<SliceMarker>,
}

#[allow(dead_code)]
impl BeatSliceGrid {
    /// Builds a tempo-synced [`BeatSliceGrid`] from monotonically increasing
    /// sample-frame boundary positions (`markers.len() >= 2`).
    #[must_use]
    pub fn from_boundaries(
        markers: &[u64],
        grid_frames: u64,
        sample_rate: u32,
        original_bpm: f64,
    ) -> Self {
        let sr = f64::from(sample_rate.max(1));
        let bpm = original_bpm.clamp(20.0, 300.0);
        let span_frames = grid_frames.max(markers.last().copied().unwrap_or(0)).max(1);
        let total_beats = (span_frames as f64 / sr) * (bpm / 60.0);
        let mut slices = Vec::with_capacity(markers.len().saturating_sub(1));
        for &[start, raw_end] in markers.array_windows::<2>() {
            let end = raw_end.max(start);
            let beat_offset = (start as f64 / sr) * (bpm / 60.0);
            slices.push(SliceMarker {
                start_frame: start,
                end_frame: end,
                beat_offset,
            });
        }
        Self {
            grid_frames: span_frames,
            original_bpm: bpm,
            total_beats,
            attack_ms: 0.5,
            release_ms: 12.0,
            slices,
        }
    }
}

/// Time-stretching / harmonic-voicing source-mode parameters carried in IR.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeStretchSpec {
    /// Playback speed multiplier (`0.05..=8.0`, `1.0` = unity).
    pub speed: f32,
    /// Whether `speed` locks to host tempo via `sync_beats`.
    pub tempo_sync: bool,
    /// Synced beat divisor when `tempo_sync` is active.
    pub sync_beats: f32,
    /// Grain window length in milliseconds (`4.0..=200.0`).
    pub grain_ms: f32,
    /// Grain overlap smoothing (`0.0..=1.0`).
    pub smooth: f32,
    /// Transient-copy preservation (Time Machine 2).
    pub transient_copy: bool,
    /// Formant preservation lock (Time Machine Pro).
    pub keep_formants: bool,
    /// Bipolar formant shift (`-1.0..=1.0`).
    pub formant_shift: f32,
    /// Spectral envelope cepstral order (`0.0..=1.0`).
    pub envelope_order: f32,
    /// DC-blocking high-pass filter (Tone Machine).
    pub dc_filter: bool,
}

impl Default for TimeStretchSpec {
    fn default() -> Self {
        Self {
            speed: 1.0,
            tempo_sync: false,
            sync_beats: 1.0,
            grain_ms: 32.0,
            smooth: 0.5,
            transient_copy: true,
            keep_formants: true,
            formant_shift: 0.0,
            envelope_order: 0.5,
            dc_filter: true,
        }
    }
}

/// Vintage variable-clock DAC & resonant reconstruction filter specification.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VintageDacSpec {
    /// Nominal DAC sample rate in Hz (`26_040.0` for 12-bit drum sampler, `40_000.0` for 40 kHz sampler).
    pub clock_hz: f32,
    /// Quantizer bit depth (`12`).
    pub bits: u8,
    /// Filter mode selector (`1..=5`, where `1` = bypass).
    pub filter_mode: u8,
    /// Analog input stage soft saturation (`0.0..=1.0`).
    pub input_drive: f32,
}

/// Unified voice sound generator: PCM samples, wavetables, real-time synth
/// oscillators, physical models, granular clouds, and spectral/texture engines.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum Generator {
    /// Sample playback from [`crate::Instrument::samples`].
    Pcm {
        sample: usize,
        start: u64,
        end: u64,
        reverse: bool,
    },
    /// Band-limited wavetable playback.
    Wavetable(Wavetable),
    /// Real-time oscillator (e.g. SFZ `*sine`/`*saw`/`*square`/`*tri` or native synths).
    Oscillator {
        wave: Wave,
        tune_semitones: f32,
        phase: f32,
    },
    /// Granular cloud generator reading from [`crate::Instrument::samples`].
    Granular {
        sample: usize,
        grain_ms: f32,
        density: f32,
        position: f32,
        pitch_semitones: f32,
        spread: f32,
    },
    /// Harmonic additive synthesis bank with spectral shaping, comb, and filter.
    Additive {
        max_harmonics: u16,
        even_odd: f32,
        slope: f32,
        dissonance: f32,
        beating: f32,
        comb_freq: f32,
        comb_depth: f32,
        cutoff_hz: f32,
        filter_q: f32,
        filter_type: u8,
        filter_order: u8,
        harm_shift: f32,
        freq_shift: f32,
        stretch: f32,
        phase_spread: f32,
        start_phase: f32,
        detune: f32,
        voices: u8,
        safe_bass: bool,
        tune_semitones: f32,
    },
    /// Multi-voice detuned PolyBLEP unison oscillator with stereo spread and LFO modulation.
    UnisonSaw {
        num_oscs: u8,
        detune: f32,
        detune_curve: f32,
        detune_keytrack: f32,
        blend: f32,
        pan_spread: f32,
        phase_spread: f32,
        mod_depth: f32,
        mod_speed: f32,
        osc_mode: u8,
        stack_mode: u8,
        tune_semitones: f32,
    },
    /// West-Coast complex oscillator with multi-stage wavefolder and lowpass gate.
    Wavefolder {
        harmonic: f32,
        timbre: f32,
        symmetry: f32,
        rounding: f32,
        order: u8,
        freq_mod: f32,
        depth_mod: f32,
        phase_mod: f32,
        wav_mod: u8,
        type_mod: u8,
        ratio: f32,
        sine_type: u8,
        filter_mode: u8,
        gate: f32,
        auto_gate: bool,
        resonance: f32,
        tune_semitones: f32,
    },
    /// Phase-distortion synthesis core with warped phase transfer and soft fuzz.
    PhaseDistortion {
        depth: f32,
        inflexion: f32,
        shape: u8,
        symmetry: f32,
        swing: f32,
        scale: f32,
        fuzz: f32,
        random: f32,
        oversampling: u8,
        tune_semitones: f32,
    },
    /// 3-operator FM synthesis core with topology morphing and dual feedback paths.
    Fm3Op {
        morph: f32,
        depth: f32,
        balance: f32,
        feedback_b: f32,
        feedback_c: f32,
        shift_b: f32,
        shift_c: f32,
        warp_b: f32,
        warp_c: f32,
        ring_mod: f32,
        transient: f32,
        shape: u8,
        oversampling: u8,
        tune_semitones: f32,
    },
    /// VOSIM squared-sine formant burst synthesis core.
    FormantPulse {
        formant: f32,
        formant_shift: f32,
        num_formants: u8,
        pulse_width: f32,
        resonance: f32,
        mode: u8,
        phoneme: f32,
        mod_type: u8,
        mod_depth: f32,
        mod_rate: f32,
        morph_time: f32,
        tune_semitones: f32,
    },
    /// Karplus-Strong waveguide plucked string physical model.
    PluckedString {
        decay: f32,
        brightness: f32,
        excitation_brightness: f32,
        excitation_cutoff: f32,
        noise_volume: f32,
        pick_position: f32,
        pick_depth: f32,
        coupling: f32,
        detune: f32,
        num_strings: u8,
        inharmonicity: f32,
        harmonic_damp: f32,
        hf_bridge_loss: f32,
        stereo: f32,
        sustained: bool,
        tune_semitones: f32,
    },
    /// Modal bowed string physical model with nonlinear stick-slip bow exciter.
    BowedModal {
        bow_force: f32,
        bow_velocity: f32,
        bow_position: f32,
        bow_volume: f32,
        bridge_volume: f32,
        absorption: f32,
        air_absorption: f32,
        decay: f32,
        dynamic_friction: f32,
        hysteresis: f32,
        inharmonicity: f32,
        tension_mult: f32,
        instrument: u8,
        stroke_freq: f32,
        tune_semitones: f32,
    },
    /// 6-band harmonic resonator bank driven by transient/noise/texture exciters.
    HarmonicResonator {
        band_coarse: [f32; 6],
        band_fine: [f32; 6],
        band_gain: [f32; 6],
        band_coupling: [f32; 6],
        band_enable: [bool; 6],
        attack_time: f32,
        decay_time: f32,
        decay_scaling: f32,
        gain_noise: f32,
        gain_transient: f32,
        gain_texture: f32,
        noise_cutoff: f32,
        noise_on: bool,
        tone: f32,
        tilt: f32,
        mix: f32,
        width: f32,
        tune_semitones: f32,
    },
    /// Adaptive-window OLA time-stretch and pitch-shift sample oscillator.
    AdaptiveStretch {
        sample: Option<usize>,
        sample_start: f32,
        sample_start_ms: f32,
        window_ms: f32,
        tempo_mult: f32,
        pitch_semitones: f32,
        transient_sens: f32,
        legato: bool,
    },
    /// Spectral/OLA scrub sample oscillator with sinusoidal/noise/transient balance.
    SpectralScrub {
        sample: Option<usize>,
        position: f32,
        direction: f32,
        speed: f32,
        pitch_semitones: f32,
        noise_mix: f32,
        sin_mix: f32,
        transient_mix: f32,
        envelope_preserve: f32,
        preserve_stereo: bool,
        window_ms: f32,
        window_overlap: f32,
    },
    /// Dual-layer band-filtered texture cloud oscillator.
    DualTexture {
        sample: Option<usize>,
        gain1: f32,
        gain2: f32,
        pan1: f32,
        pan2: f32,
        pitch1: f32,
        pitch2: f32,
        highpass_hz: f32,
        lowpass_hz: f32,
        bandpass_hz: f32,
        bandwidth: f32,
        bp_on: bool,
        peak_on: bool,
        peak_freq_hz: f32,
        peak_gain_db: f32,
        peak_q: f32,
        mix: f32,
        width: f32,
        sample_start: f32,
        random_start: f32,
        legato: bool,
        tune_semitones: f32,
    },
}

impl Generator {
    /// Returns `true` when this generator synthesizes audio directly without
    /// requiring a PCM sample index on each zone.
    #[must_use]
    pub fn is_synth_without_sample(&self) -> bool {
        match self {
            Self::Oscillator { .. }
            | Self::Additive { .. }
            | Self::UnisonSaw { .. }
            | Self::Wavefolder { .. }
            | Self::PhaseDistortion { .. }
            | Self::Fm3Op { .. }
            | Self::FormantPulse { .. }
            | Self::PluckedString { .. }
            | Self::BowedModal { .. }
            | Self::HarmonicResonator { .. } => true,
            Self::AdaptiveStretch { sample, .. }
            | Self::SpectralScrub { sample, .. }
            | Self::DualTexture { sample, .. } => sample.is_none(),
            Self::Pcm { .. } | Self::Wavetable(_) | Self::Granular { .. } => false,
        }
    }

    /// Returns the referenced sample index when backed by [`crate::Instrument::samples`].
    #[must_use]
    pub fn sample_index(&self) -> Option<usize> {
        match *self {
            Self::Pcm { sample, .. } | Self::Granular { sample, .. } => Some(sample),
            Self::AdaptiveStretch { sample, .. }
            | Self::SpectralScrub { sample, .. }
            | Self::DualTexture { sample, .. } => sample,
            _ => None,
        }
    }

    /// Returns a mutable reference to the referenced sample index when backed by
    /// [`crate::Instrument::samples`].
    pub fn sample_index_mut(&mut self) -> Option<&mut usize> {
        match self {
            Self::Pcm { sample, .. } | Self::Granular { sample, .. } => Some(sample),
            Self::AdaptiveStretch { sample, .. }
            | Self::SpectralScrub { sample, .. }
            | Self::DualTexture { sample, .. } => sample.as_mut(),
            _ => None,
        }
    }

    /// Returns `true` when every floating-point parameter on this generator is finite.
    #[must_use]
    pub fn all_params_finite(&self) -> bool {
        let all = |xs: &[f32]| xs.iter().all(|v| v.is_finite());
        match self {
            Self::Pcm { .. } | Self::Wavetable(_) => true,
            Self::Oscillator {
                tune_semitones,
                phase,
                ..
            } => all(&[*tune_semitones, *phase]),
            Self::Granular {
                grain_ms,
                density,
                position,
                pitch_semitones,
                spread,
                ..
            } => all(&[*grain_ms, *density, *position, *pitch_semitones, *spread]),
            Self::Additive {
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
                tune_semitones,
                ..
            } => all(&[
                *even_odd,
                *slope,
                *dissonance,
                *beating,
                *comb_freq,
                *comb_depth,
                *cutoff_hz,
                *filter_q,
                *harm_shift,
                *freq_shift,
                *stretch,
                *phase_spread,
                *start_phase,
                *detune,
                *tune_semitones,
            ]),
            Self::UnisonSaw {
                detune,
                detune_curve,
                detune_keytrack,
                blend,
                pan_spread,
                phase_spread,
                mod_depth,
                mod_speed,
                tune_semitones,
                ..
            } => all(&[
                *detune,
                *detune_curve,
                *detune_keytrack,
                *blend,
                *pan_spread,
                *phase_spread,
                *mod_depth,
                *mod_speed,
                *tune_semitones,
            ]),
            Self::Wavefolder {
                harmonic,
                timbre,
                symmetry,
                rounding,
                freq_mod,
                depth_mod,
                phase_mod,
                ratio,
                gate,
                resonance,
                tune_semitones,
                ..
            } => all(&[
                *harmonic,
                *timbre,
                *symmetry,
                *rounding,
                *freq_mod,
                *depth_mod,
                *phase_mod,
                *ratio,
                *gate,
                *resonance,
                *tune_semitones,
            ]),
            Self::PhaseDistortion {
                depth,
                inflexion,
                symmetry,
                swing,
                scale,
                fuzz,
                random,
                tune_semitones,
                ..
            } => all(&[
                *depth,
                *inflexion,
                *symmetry,
                *swing,
                *scale,
                *fuzz,
                *random,
                *tune_semitones,
            ]),
            Self::Fm3Op {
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
                tune_semitones,
                ..
            } => all(&[
                *morph,
                *depth,
                *balance,
                *feedback_b,
                *feedback_c,
                *shift_b,
                *shift_c,
                *warp_b,
                *warp_c,
                *ring_mod,
                *transient,
                *tune_semitones,
            ]),
            Self::FormantPulse {
                formant,
                formant_shift,
                pulse_width,
                resonance,
                phoneme,
                mod_depth,
                mod_rate,
                morph_time,
                tune_semitones,
                ..
            } => all(&[
                *formant,
                *formant_shift,
                *pulse_width,
                *resonance,
                *phoneme,
                *mod_depth,
                *mod_rate,
                *morph_time,
                *tune_semitones,
            ]),
            Self::PluckedString {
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
                tune_semitones,
                ..
            } => all(&[
                *decay,
                *brightness,
                *excitation_brightness,
                *excitation_cutoff,
                *noise_volume,
                *pick_position,
                *pick_depth,
                *coupling,
                *detune,
                *inharmonicity,
                *harmonic_damp,
                *hf_bridge_loss,
                *stereo,
                *tune_semitones,
            ]),
            Self::BowedModal {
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
                tune_semitones,
                ..
            } => all(&[
                *bow_force,
                *bow_velocity,
                *bow_position,
                *bow_volume,
                *bridge_volume,
                *absorption,
                *air_absorption,
                *decay,
                *dynamic_friction,
                *hysteresis,
                *inharmonicity,
                *tension_mult,
                *stroke_freq,
                *tune_semitones,
            ]),
            Self::HarmonicResonator {
                band_coarse,
                band_fine,
                band_gain,
                band_coupling,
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
                tune_semitones,
                ..
            } => {
                all(band_coarse)
                    && all(band_fine)
                    && all(band_gain)
                    && all(band_coupling)
                    && all(&[
                        *attack_time,
                        *decay_time,
                        *decay_scaling,
                        *gain_noise,
                        *gain_transient,
                        *gain_texture,
                        *noise_cutoff,
                        *tone,
                        *tilt,
                        *mix,
                        *width,
                        *tune_semitones,
                    ])
            }
            Self::AdaptiveStretch {
                sample_start,
                sample_start_ms,
                window_ms,
                tempo_mult,
                pitch_semitones,
                transient_sens,
                ..
            } => all(&[
                *sample_start,
                *sample_start_ms,
                *window_ms,
                *tempo_mult,
                *pitch_semitones,
                *transient_sens,
            ]),
            Self::SpectralScrub {
                position,
                direction,
                speed,
                pitch_semitones,
                noise_mix,
                sin_mix,
                transient_mix,
                envelope_preserve,
                window_ms,
                window_overlap,
                ..
            } => all(&[
                *position,
                *direction,
                *speed,
                *pitch_semitones,
                *noise_mix,
                *sin_mix,
                *transient_mix,
                *envelope_preserve,
                *window_ms,
                *window_overlap,
            ]),
            Self::DualTexture {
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
                peak_freq_hz,
                peak_gain_db,
                peak_q,
                mix,
                width,
                sample_start,
                random_start,
                tune_semitones,
                ..
            } => all(&[
                *gain1,
                *gain2,
                *pan1,
                *pan2,
                *pitch1,
                *pitch2,
                *highpass_hz,
                *lowpass_hz,
                *bandpass_hz,
                *bandwidth,
                *peak_freq_hz,
                *peak_gain_db,
                *peak_q,
                *mix,
                *width,
                *sample_start,
                *random_start,
                *tune_semitones,
            ]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beat_slice_grid_maps_frame_boundaries_to_musical_beat_offsets() {
        let grid = BeatSliceGrid::from_boundaries(
            &[0, 6_000, 12_000, 18_000, 24_000],
            24_000,
            48_000,
            120.0,
        );
        assert_eq!(grid.slices.len(), 4);
        assert!((grid.total_beats - 1.0).abs() < 1e-6);
        assert!((grid.slices[0].beat_offset - 0.0).abs() < 1e-6);
        assert!((grid.slices[1].beat_offset - 0.25).abs() < 1e-6);
        assert!((grid.slices[3].beat_offset - 0.75).abs() < 1e-6);
        assert_eq!(grid.slices[2].start_frame, 12_000);
        assert_eq!(grid.slices[2].end_frame, 18_000);
    }
}
