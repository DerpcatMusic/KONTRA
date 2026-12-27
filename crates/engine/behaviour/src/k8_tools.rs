//! MIDI Tools chain (Chords, Phrases/Arp, Transpose/Quantize) and
//! Leap (`.nkl`) loop-kit + performance FX runtime.
//!
//! 100% real-time safe on the audio thread: all buffers, active-chord maps,
//! arpeggiator held-key pools, and Leap loop/FX slots are fixed-size inline
//! arrays with zero heap allocations during MIDI processing or audio rendering.

use crate::script_state::InlineText;

/// Maximum simultaneous MIDI tool slots in a Tools chain.
pub const MAX_TOOL_SLOTS: usize = 4;
/// Maximum generated chord notes per incoming key.
pub const MAX_CHORD_NOTES: usize = 6;
/// Maximum emitted MIDI events per single event/block step.
pub const MAX_EMIT_EVENTS: usize = 64;
/// Maximum arpeggiator/phrase steps.
pub const MAX_ARP_STEPS: usize = 16;
/// Maximum held notes tracked by the arpeggiator.
pub const MAX_HELD_NOTES: usize = 16;
/// Standard Leap loop slots mapped to white keys (`C3..D5`).
pub const LEAP_LOOP_SLOTS: usize = 16;
/// Standard Leap performance FX slots mapped to black keys (`C#3..A#4`).
pub const LEAP_FX_SLOTS: usize = 10;

/// Default white-key trigger notes for the 16 Leap loop slots (`C3..D5`).
pub const LEAP_WHITE_KEYS: [u8; LEAP_LOOP_SLOTS] = [
    48, 50, 52, 53, 55, 57, 59, 60, 62, 64, 65, 67, 69, 71, 72, 74,
];

/// Default black-key trigger notes for Leap performance FX (`C#3..A#4`).
pub const LEAP_BLACK_KEYS: [u8; LEAP_FX_SLOTS] = [49, 51, 54, 56, 58, 61, 63, 66, 68, 70];

/// Lightweight RT-safe MIDI event emitted by [`ToolsChain`] or [`LeapRuntime`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToolMidiEvent {
    NoteOn {
        port: u8,
        channel: u8,
        key: u8,
        velocity: f64,
        tune: f64,
    },
    NoteOff {
        port: u8,
        channel: u8,
        key: u8,
    },
}

/// Fixed-capacity stack buffer of timed MIDI events emitted during a single
/// tool/Leap step (zero heap allocation).
#[derive(Clone, Debug)]
pub struct ToolEmitBuf {
    entries: [(u32, ToolMidiEvent); MAX_EMIT_EVENTS],
    len: usize,
}

impl Default for ToolEmitBuf {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolEmitBuf {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: [(
                0,
                ToolMidiEvent::NoteOff {
                    port: 0,
                    channel: 0,
                    key: 0,
                },
            ); MAX_EMIT_EVENTS],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    pub fn push(&mut self, offset_frames: u32, event: ToolMidiEvent) {
        if let Some(slot) = self.entries.get_mut(self.len) {
            *slot = (offset_frames, event);
            self.len += 1;
        }
    }

    #[must_use]
    pub fn as_slice(&self) -> &[(u32, ToolMidiEvent)] {
        self.entries.get(..self.len).unwrap_or(&[])
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Chord voicing preset for [`ChordsTool`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChordMode {
    #[default]
    Triad,
    Seventh,
    Ninth,
    Power,
    Sus2,
    Sus4,
    Custom {
        intervals: [i8; MAX_CHORD_NOTES],
        count: u8,
    },
}

/// Scale-aware chord generator tool.
#[derive(Clone, Copy, Debug)]
pub struct ChordsTool {
    pub mode: ChordMode,
    /// Number of inversions (`0..=3`, raises bottom notes by an octave).
    pub inversion: u8,
    /// Extra octave spread applied to upper chord tones.
    pub spread_octaves: u8,
    /// Velocity scaling for generated harmony notes (`0.0..=2.0`).
    pub velocity_scale: f32,
    /// Scale root (`0..12`, C=0) used when `follow_global_scale` is false.
    pub key: u8,
    /// 12-bit scale bitmask used when `follow_global_scale` is false (default Major `0xAB5`).
    pub scale_bits: u16,
    /// When true, uses the engine's live `global_key` / `global_scale`.
    pub follow_global_scale: bool,
    /// Per input MIDI key (`0..128`), the exact notes currently sounding from this tool.
    active_notes: [[u8; MAX_CHORD_NOTES]; 128],
    active_counts: [u8; 128],
    /// Reference count per emitted MIDI note so overlapping chords do not cut off shared tones.
    output_refcounts: [u8; 128],
}

impl Default for ChordsTool {
    fn default() -> Self {
        Self::new(ChordMode::Triad)
    }
}

impl ChordsTool {
    #[must_use]
    pub const fn new(mode: ChordMode) -> Self {
        Self {
            mode,
            inversion: 0,
            spread_octaves: 0,
            velocity_scale: 0.9,
            key: 0,
            scale_bits: 0xAB5, // Major scale (0, 2, 4, 5, 7, 9, 11)
            follow_global_scale: true,
            active_notes: [[0; MAX_CHORD_NOTES]; 128],
            active_counts: [0; 128],
            output_refcounts: [0; 128],
        }
    }

    fn build_chord(
        &self,
        root_key: u8,
        global_key: u8,
        global_scale_bits: u16,
    ) -> ([u8; MAX_CHORD_NOTES], usize) {
        let mut out = [0u8; MAX_CHORD_NOTES];
        let scale_mask = if self.follow_global_scale {
            if global_scale_bits == 0 {
                0xFFF
            } else {
                global_scale_bits
            }
        } else {
            rotate_scale(self.scale_bits, self.key)
        };
        let _root_pc = if self.follow_global_scale {
            global_key % 12
        } else {
            self.key % 12
        };

        let mut count = 0usize;
        let mut push_note = |note: u8| {
            if let Some(slot) = out.get_mut(count) {
                *slot = note;
                count += 1;
            }
        };
        match self.mode {
            ChordMode::Custom {
                intervals,
                count: n,
            } => {
                for &iv in intervals.iter().take(usize::from(n).min(MAX_CHORD_NOTES)) {
                    push_note((i16::from(root_key) + i16::from(iv)).clamp(0, 127) as u8);
                }
            }
            ChordMode::Power => {
                for iv in [0i16, 7, 12] {
                    push_note((i16::from(root_key) + iv).clamp(0, 127) as u8);
                }
            }
            ChordMode::Sus2 => {
                for iv in [0i16, 2, 7] {
                    push_note((i16::from(root_key) + iv).clamp(0, 127) as u8);
                }
            }
            ChordMode::Sus4 => {
                for iv in [0i16, 5, 7] {
                    push_note((i16::from(root_key) + iv).clamp(0, 127) as u8);
                }
            }
            ChordMode::Triad | ChordMode::Seventh | ChordMode::Ninth => {
                let degrees: &[usize] = match self.mode {
                    ChordMode::Triad => &[0, 2, 4],
                    ChordMode::Seventh => &[0, 2, 4, 6],
                    ChordMode::Ninth => &[0, 2, 4, 6, 8],
                    _ => &[0, 2, 4],
                };
                if (scale_mask & 0xFFF) == 0xFFF {
                    let semitones: &[i16] = match self.mode {
                        ChordMode::Triad => &[0, 4, 7],
                        ChordMode::Seventh => &[0, 4, 7, 11],
                        ChordMode::Ninth => &[0, 4, 7, 11, 14],
                        _ => &[0, 4, 7],
                    };
                    for &st in semitones {
                        push_note((i16::from(root_key) + st).clamp(0, 127) as u8);
                    }
                } else {
                    let snapped = snap_to_scale(root_key, scale_mask);
                    for &deg in degrees {
                        push_note(step_diatonic(snapped, deg, scale_mask));
                    }
                }
            }
        }

        // Apply inversions (raise lowest notes by an octave).
        let inv = usize::from(self.inversion).min(count);
        for note in out.iter_mut().take(inv) {
            *note = note.saturating_add(12).min(127);
        }
        // Apply upper spread octave if requested.
        if self.spread_octaves > 0
            && count >= 3
            && let Some(second) = out.get_mut(1)
        {
            let spread = self.spread_octaves.min(2) * 12;
            *second = second.saturating_add(spread).min(127);
        }
        (out, count)
    }

    fn process_note_on(
        &mut self,
        offset: u32,
        ev: NoteOnArgs,
        global_key: u8,
        global_scale_bits: u16,
        out: &mut ToolEmitBuf,
    ) {
        if ev.velocity <= 0.0 {
            self.process_note_off(offset, ev.port, ev.channel, ev.key, out);
            return;
        }
        let idx = usize::from(ev.key.min(127));
        if self.active_counts.get(idx).copied().unwrap_or(0) > 0 {
            self.process_note_off(offset, ev.port, ev.channel, ev.key, out);
        }
        let (notes, count) = self.build_chord(ev.key, global_key, global_scale_bits);
        if let Some(slot) = self.active_notes.get_mut(idx) {
            *slot = notes;
        }
        if let Some(cnt) = self.active_counts.get_mut(idx) {
            *cnt = count as u8;
        }
        for (i, &n) in notes.iter().take(count).enumerate() {
            if let Some(rc) = self.output_refcounts.get_mut(usize::from(n.min(127))) {
                *rc = rc.saturating_add(1);
            }
            let vel = if i == 0 {
                ev.velocity
            } else {
                (ev.velocity * f64::from(self.velocity_scale)).clamp(0.01, 1.0)
            };
            out.push(
                offset,
                ToolMidiEvent::NoteOn {
                    port: ev.port,
                    channel: ev.channel,
                    key: n,
                    velocity: vel,
                    tune: ev.tune,
                },
            );
        }
    }

    fn process_note_off(
        &mut self,
        offset: u32,
        port: u8,
        channel: u8,
        key: u8,
        out: &mut ToolEmitBuf,
    ) {
        let idx = usize::from(key.min(127));
        let count = self
            .active_counts
            .get(idx)
            .map_or(0, |&c| usize::from(c).min(MAX_CHORD_NOTES));
        if count == 0 {
            out.push(offset, ToolMidiEvent::NoteOff { port, channel, key });
            return;
        }
        if let Some(notes) = self.active_notes.get(idx).copied() {
            for &n in notes.iter().take(count) {
                let emit = if let Some(rc) = self.output_refcounts.get_mut(usize::from(n.min(127)))
                {
                    *rc = rc.saturating_sub(1);
                    *rc == 0
                } else {
                    true
                };
                if emit {
                    out.push(
                        offset,
                        ToolMidiEvent::NoteOff {
                            port,
                            channel,
                            key: n,
                        },
                    );
                }
            }
        }
        if let Some(cnt) = self.active_counts.get_mut(idx) {
            *cnt = 0;
        }
    }

    fn all_notes_off(&mut self, offset: u32, port: u8, channel: u8, out: &mut ToolEmitBuf) {
        for k in 0u8..128 {
            let idx = usize::from(k);
            if self.active_counts.get(idx).copied().unwrap_or(0) > 0 {
                self.process_note_off(offset, port, channel, k, out);
            }
        }
        self.output_refcounts = [0; 128];
    }
}

#[derive(Clone, Copy)]
struct NoteOnArgs {
    port: u8,
    channel: u8,
    key: u8,
    velocity: f64,
    tune: f64,
}

/// Arpeggiator / phrase pattern direction.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArpDirection {
    #[default]
    Up,
    Down,
    UpDown,
    Pattern,
}

/// One step in an arpeggiator / rhythmic phrase pattern.
#[derive(Clone, Copy, Debug)]
pub struct ArpStep {
    pub semitone_offset: i8,
    pub velocity_scale: f32,
    pub active: bool,
}

impl Default for ArpStep {
    fn default() -> Self {
        Self {
            semitone_offset: 0,
            velocity_scale: 1.0,
            active: true,
        }
    }
}

/// Real-time step-pattern arpeggiator & phrase generator tool.
#[derive(Clone, Copy, Debug)]
pub struct ArpTool {
    pub direction: ArpDirection,
    /// Step duration in quarter-note beats (e.g. `0.25` = 16th, `0.5` = 8th).
    pub rate_beats: f32,
    /// Gate length as a fraction of the step duration (`0.1..=0.98`).
    pub gate: f32,
    /// Octave span (`1..=4`).
    pub octaves: u8,
    /// Phrase pattern steps (used in [`ArpDirection::Pattern`] or as velocity accents).
    pub steps: [ArpStep; MAX_ARP_STEPS],
    pub step_len: u8,
    // Live RT state (zero-alloc)
    held: [(u8, f64, u8, u8); MAX_HELD_NOTES], // (key, vel, port, channel)
    held_len: u8,
    step_index: u32,
    samples_until_step: f64,
    sounding_note: Option<(u8, u8, u8)>, // (port, channel, key)
    samples_until_gate_off: f64,
}

impl Default for ArpTool {
    fn default() -> Self {
        Self::new(ArpDirection::Up, 0.25)
    }
}

impl ArpTool {
    #[must_use]
    pub const fn new(direction: ArpDirection, rate_beats: f32) -> Self {
        let default_step = ArpStep {
            semitone_offset: 0,
            velocity_scale: 1.0,
            active: true,
        };
        Self {
            direction,
            rate_beats,
            gate: 0.75,
            octaves: 1,
            steps: [default_step; MAX_ARP_STEPS],
            step_len: 8,
            held: [(0, 0.0, 0, 0); MAX_HELD_NOTES],
            held_len: 0,
            step_index: 0,
            samples_until_step: 0.0,
            sounding_note: None,
            samples_until_gate_off: 0.0,
        }
    }

    /// Configures a melodic phrase pattern (semitone offsets per step).
    pub fn set_phrase_pattern(&mut self, offsets: &[i8]) {
        self.direction = ArpDirection::Pattern;
        let len = offsets.len().clamp(1, MAX_ARP_STEPS);
        self.step_len = len as u8;
        for (slot, &off) in self.steps.iter_mut().zip(offsets.iter().take(len)) {
            *slot = ArpStep {
                semitone_offset: off,
                velocity_scale: 1.0,
                active: true,
            };
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_note_on(
        &mut self,
        offset: u32,
        port: u8,
        channel: u8,
        key: u8,
        velocity: f64,
        sample_rate: f64,
        bpm: f64,
        out: &mut ToolEmitBuf,
    ) {
        if velocity <= 0.0 {
            self.on_note_off(offset, port, channel, key, out);
            return;
        }
        let was_empty = self.held_len == 0;
        let len = usize::from(self.held_len).min(MAX_HELD_NOTES);
        let already = self
            .held
            .get(..len)
            .is_some_and(|s| s.iter().any(|h| h.0 == key));
        if !already && let Some(slot) = self.held.get_mut(len) {
            *slot = (key, velocity, port, channel);
            self.held_len = (len + 1) as u8;
            if let Some(active) = self.held.get_mut(..(len + 1)) {
                active.sort_unstable_by_key(|h| h.0);
            }
        }
        if was_empty {
            self.step_index = 0;
            self.samples_until_step = 0.0;
            self.trigger_step(offset, sample_rate, bpm, out);
        }
    }

    fn all_notes_off(&mut self, offset: u32, out: &mut ToolEmitBuf) {
        self.held_len = 0;
        if let Some((sp, sc, sk)) = self.sounding_note.take() {
            out.push(
                offset,
                ToolMidiEvent::NoteOff {
                    port: sp,
                    channel: sc,
                    key: sk,
                },
            );
        }
    }

    fn on_note_off(&mut self, offset: u32, port: u8, channel: u8, key: u8, out: &mut ToolEmitBuf) {
        let len = usize::from(self.held_len).min(MAX_HELD_NOTES);
        if let Some(pos) = self
            .held
            .get(..len)
            .and_then(|s| s.iter().position(|h| h.0 == key))
        {
            if let Some(slice) = self.held.get_mut(pos..len) {
                slice.rotate_left(1);
            }
            self.held_len = self.held_len.saturating_sub(1);
        }
        if self.held_len == 0
            && let Some((sp, sc, sk)) = self.sounding_note.take()
        {
            let _ = (port, channel);
            out.push(
                offset,
                ToolMidiEvent::NoteOff {
                    port: sp,
                    channel: sc,
                    key: sk,
                },
            );
            self.samples_until_gate_off = 0.0;
        }
    }

    fn trigger_step(&mut self, offset: u32, sample_rate: f64, bpm: f64, out: &mut ToolEmitBuf) {
        let held_len = usize::from(self.held_len).min(MAX_HELD_NOTES);
        if held_len == 0 {
            return;
        }
        if let Some((sp, sc, sk)) = self.sounding_note.take() {
            out.push(
                offset,
                ToolMidiEvent::NoteOff {
                    port: sp,
                    channel: sc,
                    key: sk,
                },
            );
        }
        let step_len = usize::from(self.step_len.max(1)).min(MAX_ARP_STEPS);
        let step_slot = (self.step_index as usize) % step_len;
        let step = self.steps.get(step_slot).copied().unwrap_or_default();

        let octaves = usize::from(self.octaves.clamp(1, 4));
        let total = (held_len * octaves).max(1);
        let (base_key, base_vel, port, channel, oct_shift) = match self.direction {
            ArpDirection::Up => {
                let idx = (self.step_index as usize) % total;
                let note_i = idx % held_len;
                let oct = (idx / held_len) as i16;
                let (k, v, p, c) = self.held.get(note_i).copied().unwrap_or((60, 0.8, 0, 0));
                (k, v, p, c, oct * 12)
            }
            ArpDirection::Down => {
                let idx = (self.step_index as usize) % total;
                let rev = total - 1 - idx;
                let note_i = rev % held_len;
                let oct = (rev / held_len) as i16;
                let (k, v, p, c) = self.held.get(note_i).copied().unwrap_or((60, 0.8, 0, 0));
                (k, v, p, c, oct * 12)
            }
            ArpDirection::UpDown => {
                let span = if total <= 1 { 1 } else { total * 2 - 2 };
                let pos = (self.step_index as usize) % span;
                let idx = if pos < total { pos } else { span - pos };
                let note_i = idx % held_len;
                let oct = (idx / held_len) as i16;
                let (k, v, p, c) = self.held.get(note_i).copied().unwrap_or((60, 0.8, 0, 0));
                (k, v, p, c, oct * 12)
            }
            ArpDirection::Pattern => {
                let (k, v, p, c) = self.held.first().copied().unwrap_or((60, 0.8, 0, 0));
                (k, v, p, c, i16::from(step.semitone_offset))
            }
        };

        let safe_bpm = if bpm.is_finite() {
            bpm.clamp(20.0, 999.0)
        } else {
            120.0
        };
        let safe_sr = if sample_rate.is_finite() {
            sample_rate.max(1.0)
        } else {
            48_000.0
        };
        let step_samples =
            ((60.0 / safe_bpm) * f64::from(self.rate_beats.max(0.03125)) * safe_sr).max(1.0);
        self.samples_until_step = step_samples;
        self.step_index = self.step_index.wrapping_add(1);

        if step.active {
            let emit_key = (i16::from(base_key) + oct_shift).clamp(0, 127) as u8;
            let vel = (base_vel * f64::from(step.velocity_scale)).clamp(0.01, 1.0);
            out.push(
                offset,
                ToolMidiEvent::NoteOn {
                    port,
                    channel,
                    key: emit_key,
                    velocity: vel,
                    tune: 0.0,
                },
            );
            self.sounding_note = Some((port, channel, emit_key));
            self.samples_until_gate_off = step_samples * f64::from(self.gate.clamp(0.1, 0.98));
        }
    }

    fn advance_block(&mut self, frames: usize, sample_rate: f64, bpm: f64, out: &mut ToolEmitBuf) {
        if self.held_len == 0 && self.sounding_note.is_none() {
            return;
        }
        let mut cursor = 0.0f64;
        let total = frames as f64;
        while cursor < total {
            let next_gate = if self.sounding_note.is_some() {
                self.samples_until_gate_off.max(0.0)
            } else {
                f64::INFINITY
            };
            let next_step = if self.held_len > 0 {
                self.samples_until_step.max(0.0)
            } else {
                f64::INFINITY
            };
            let dt = next_gate.min(next_step);
            if !dt.is_finite() || cursor + dt >= total {
                let rem = total - cursor;
                if self.sounding_note.is_some() {
                    self.samples_until_gate_off = (self.samples_until_gate_off - rem).max(0.0);
                }
                if self.held_len > 0 {
                    self.samples_until_step = (self.samples_until_step - rem).max(0.0);
                }
                break;
            }
            cursor += dt;
            if self.sounding_note.is_some() {
                self.samples_until_gate_off = (self.samples_until_gate_off - dt).max(0.0);
            }
            if self.held_len > 0 {
                self.samples_until_step = (self.samples_until_step - dt).max(0.0);
            }
            let offset = (cursor as u32).min(frames.saturating_sub(1) as u32);
            if self.samples_until_gate_off <= 0.5
                && let Some((sp, sc, sk)) = self.sounding_note.take()
            {
                out.push(
                    offset,
                    ToolMidiEvent::NoteOff {
                        port: sp,
                        channel: sc,
                        key: sk,
                    },
                );
            }
            if self.held_len > 0 && self.samples_until_step <= 0.5 {
                self.trigger_step(offset, sample_rate, bpm, out);
            }
        }
    }
}

/// Transpose, scale-quantize, and velocity-shaping MIDI tool.
#[derive(Clone, Copy, Debug)]
pub struct TransposeQuantizeTool {
    pub transpose_semitones: i8,
    pub quantize_to_scale: bool,
    pub min_velocity: f32,
    pub max_velocity: f32,
    /// Per input key, stores the exact transposed/quantized note emitted so NoteOff matches.
    mapped_notes: [u8; 128],
    mapped_active: [bool; 128],
}

impl Default for TransposeQuantizeTool {
    fn default() -> Self {
        Self {
            transpose_semitones: 0,
            quantize_to_scale: false,
            min_velocity: 0.01,
            max_velocity: 1.0,
            mapped_notes: [0; 128],
            mapped_active: [false; 128],
        }
    }
}

impl TransposeQuantizeTool {
    fn process_note_on(
        &mut self,
        offset: u32,
        ev: NoteOnArgs,
        global_scale_bits: u16,
        out: &mut ToolEmitBuf,
    ) {
        if ev.velocity <= 0.0 {
            self.process_note_off(offset, ev.port, ev.channel, ev.key, out);
            return;
        }
        let idx = usize::from(ev.key.min(127));
        if self.mapped_active.get(idx).copied().unwrap_or(false) {
            self.process_note_off(offset, ev.port, ev.channel, ev.key, out);
        }
        let mut shifted =
            (i16::from(ev.key) + i16::from(self.transpose_semitones)).clamp(0, 127) as u8;
        if self.quantize_to_scale && (global_scale_bits & 0xFFF) != 0 {
            shifted = snap_to_scale(shifted, global_scale_bits);
        }
        let vel = ev.velocity.clamp(
            f64::from(self.min_velocity.clamp(0.01, 1.0)),
            f64::from(self.max_velocity.clamp(0.01, 1.0)),
        );
        if let Some(slot) = self.mapped_notes.get_mut(idx) {
            *slot = shifted;
        }
        if let Some(act) = self.mapped_active.get_mut(idx) {
            *act = true;
        }
        out.push(
            offset,
            ToolMidiEvent::NoteOn {
                port: ev.port,
                channel: ev.channel,
                key: shifted,
                velocity: vel,
                tune: ev.tune,
            },
        );
    }

    fn all_notes_off(&mut self, offset: u32, port: u8, channel: u8, out: &mut ToolEmitBuf) {
        for k in 0u8..128 {
            let idx = usize::from(k);
            if self.mapped_active.get(idx).copied().unwrap_or(false) {
                self.process_note_off(offset, port, channel, k, out);
            }
        }
    }

    fn process_note_off(
        &mut self,
        offset: u32,
        port: u8,
        channel: u8,
        key: u8,
        out: &mut ToolEmitBuf,
    ) {
        let idx = usize::from(key.min(127));
        let target = if self.mapped_active.get(idx).copied().unwrap_or(false) {
            if let Some(act) = self.mapped_active.get_mut(idx) {
                *act = false;
            }
            self.mapped_notes.get(idx).copied().unwrap_or(key)
        } else {
            key
        };
        out.push(
            offset,
            ToolMidiEvent::NoteOff {
                port,
                channel,
                key: target,
            },
        );
    }
}

/// Active processor kind in a MIDI Tools slot.
/// Kept inline (`Copy`, no `Box`) to guarantee zero heap allocations on the audio thread.
#[derive(Clone, Copy, Debug)]
#[allow(clippy::large_enum_variant)]
pub enum MidiToolKind {
    Chords(ChordsTool),
    PhrasesArp(ArpTool),
    TransposeQuantize(TransposeQuantizeTool),
}

/// One slot in a [`ToolsChain`].
#[derive(Clone, Copy, Debug)]
pub struct ToolSlot {
    pub bypassed: bool,
    pub kind: MidiToolKind,
}

/// Pre-allocated, RT-safe MIDI Tools chain (up to [`MAX_TOOL_SLOTS`] serial processors).
#[derive(Clone, Debug)]
pub struct ToolsChain {
    slots: [Option<ToolSlot>; MAX_TOOL_SLOTS],
    pub enabled: bool,
}

impl Default for ToolsChain {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolsChain {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [None; MAX_TOOL_SLOTS],
            enabled: false,
        }
    }

    /// Sets tool slot `idx` (`0..MAX_TOOL_SLOTS`) and enables the chain.
    pub fn set_slot(&mut self, idx: usize, kind: MidiToolKind) {
        if let Some(slot) = self.slots.get_mut(idx) {
            *slot = Some(ToolSlot {
                bypassed: false,
                kind,
            });
            self.enabled = true;
        }
    }

    /// Removes tool slot `idx`.
    pub fn clear_slot(&mut self, idx: usize) {
        if let Some(slot) = self.slots.get_mut(idx) {
            *slot = None;
        }
        self.enabled = self.slots.iter().any(|s| s.is_some_and(|t| !t.bypassed));
    }

    /// Clears all tools and disables the chain.
    pub fn clear(&mut self) {
        self.slots = [None; MAX_TOOL_SLOTS];
        self.enabled = false;
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.enabled && self.slots.iter().any(|s| s.is_some_and(|t| !t.bypassed))
    }

    #[must_use]
    pub fn slots(&self) -> &[Option<ToolSlot>; MAX_TOOL_SLOTS] {
        &self.slots
    }

    /// Runs a single incoming MIDI event serially through all active tool slots (48 kHz / 120 BPM default).
    pub fn process_event(
        &mut self,
        offset: u32,
        event: ToolMidiEvent,
        global_key: u8,
        global_scale_bits: u16,
        out: &mut ToolEmitBuf,
    ) {
        self.process_event_at(
            offset,
            event,
            48_000.0,
            120.0,
            global_key,
            global_scale_bits,
            out,
        );
    }

    /// Runs a single incoming MIDI event serially through all active tool slots using live `sample_rate` and `bpm`.
    #[allow(clippy::too_many_arguments)]
    pub fn process_event_at(
        &mut self,
        offset: u32,
        event: ToolMidiEvent,
        sample_rate: f64,
        bpm: f64,
        global_key: u8,
        global_scale_bits: u16,
        out: &mut ToolEmitBuf,
    ) {
        let mut stage_in = ToolEmitBuf::new();
        stage_in.push(offset, event);
        let mut stage_out = ToolEmitBuf::new();

        for slot in self.slots.iter_mut().flatten() {
            if slot.bypassed {
                continue;
            }
            stage_out.clear();
            for &(ev_off, ev) in stage_in.as_slice() {
                match (&mut slot.kind, ev) {
                    (
                        MidiToolKind::Chords(tool),
                        ToolMidiEvent::NoteOn {
                            port,
                            channel,
                            key,
                            velocity,
                            tune,
                        },
                    ) => tool.process_note_on(
                        ev_off,
                        NoteOnArgs {
                            port,
                            channel,
                            key,
                            velocity,
                            tune,
                        },
                        global_key,
                        global_scale_bits,
                        &mut stage_out,
                    ),
                    (MidiToolKind::Chords(tool), ToolMidiEvent::NoteOff { port, channel, key }) => {
                        tool.process_note_off(ev_off, port, channel, key, &mut stage_out)
                    }
                    (
                        MidiToolKind::PhrasesArp(tool),
                        ToolMidiEvent::NoteOn {
                            port,
                            channel,
                            key,
                            velocity,
                            ..
                        },
                    ) => tool.on_note_on(
                        ev_off,
                        port,
                        channel,
                        key,
                        velocity,
                        sample_rate,
                        bpm,
                        &mut stage_out,
                    ),
                    (
                        MidiToolKind::PhrasesArp(tool),
                        ToolMidiEvent::NoteOff { port, channel, key },
                    ) => tool.on_note_off(ev_off, port, channel, key, &mut stage_out),
                    (
                        MidiToolKind::TransposeQuantize(tool),
                        ToolMidiEvent::NoteOn {
                            port,
                            channel,
                            key,
                            velocity,
                            tune,
                        },
                    ) => tool.process_note_on(
                        ev_off,
                        NoteOnArgs {
                            port,
                            channel,
                            key,
                            velocity,
                            tune,
                        },
                        global_scale_bits,
                        &mut stage_out,
                    ),
                    (
                        MidiToolKind::TransposeQuantize(tool),
                        ToolMidiEvent::NoteOff { port, channel, key },
                    ) => tool.process_note_off(ev_off, port, channel, key, &mut stage_out),
                }
            }
            std::mem::swap(&mut stage_in, &mut stage_out);
        }
        for &(ev_off, ev) in stage_in.as_slice() {
            out.push(ev_off, ev);
        }
    }

    /// Releases all held notes across every slot (e.g. on wildcard All-Notes-Off).
    pub fn all_notes_off(&mut self, offset: u32, port: u8, channel: u8, out: &mut ToolEmitBuf) {
        for slot in self.slots.iter_mut().flatten() {
            match &mut slot.kind {
                MidiToolKind::Chords(tool) => tool.all_notes_off(offset, port, channel, out),
                MidiToolKind::PhrasesArp(tool) => tool.all_notes_off(offset, out),
                MidiToolKind::TransposeQuantize(tool) => {
                    tool.all_notes_off(offset, port, channel, out)
                }
            }
        }
    }

    /// Advances time-based tools (Arpeggiator / Phrases) across a block of `frames`.
    pub fn advance_block(
        &mut self,
        frames: usize,
        sample_rate: f64,
        bpm: f64,
        global_key: u8,
        global_scale_bits: u16,
        out: &mut ToolEmitBuf,
    ) {
        let mut pending = ToolEmitBuf::new();
        for idx in 0..MAX_TOOL_SLOTS {
            pending.clear();
            if let Some(Some(slot)) = self.slots.get_mut(idx)
                && !slot.bypassed
                && let MidiToolKind::PhrasesArp(arp) = &mut slot.kind
            {
                arp.advance_block(frames, sample_rate, bpm, &mut pending);
            }
            if pending.is_empty() {
                continue;
            }
            let mut stage = pending.clone();
            let mut next = ToolEmitBuf::new();
            for down in self.slots.get_mut((idx + 1)..).into_iter().flatten() {
                let Some(slot) = down else { continue };
                if slot.bypassed {
                    continue;
                }
                next.clear();
                for &(ev_off, ev) in stage.as_slice() {
                    match (&mut slot.kind, ev) {
                        (
                            MidiToolKind::Chords(tool),
                            ToolMidiEvent::NoteOn {
                                port,
                                channel,
                                key,
                                velocity,
                                tune,
                            },
                        ) => tool.process_note_on(
                            ev_off,
                            NoteOnArgs {
                                port,
                                channel,
                                key,
                                velocity,
                                tune,
                            },
                            global_key,
                            global_scale_bits,
                            &mut next,
                        ),
                        (
                            MidiToolKind::Chords(tool),
                            ToolMidiEvent::NoteOff { port, channel, key },
                        ) => tool.process_note_off(ev_off, port, channel, key, &mut next),
                        (
                            MidiToolKind::TransposeQuantize(tool),
                            ToolMidiEvent::NoteOn {
                                port,
                                channel,
                                key,
                                velocity,
                                tune,
                            },
                        ) => tool.process_note_on(
                            ev_off,
                            NoteOnArgs {
                                port,
                                channel,
                                key,
                                velocity,
                                tune,
                            },
                            global_scale_bits,
                            &mut next,
                        ),
                        (
                            MidiToolKind::TransposeQuantize(tool),
                            ToolMidiEvent::NoteOff { port, channel, key },
                        ) => tool.process_note_off(ev_off, port, channel, key, &mut next),
                        _ => next.push(ev_off, ev),
                    }
                }
                std::mem::swap(&mut stage, &mut next);
            }
            for &(ev_off, ev) in stage.as_slice() {
                out.push(ev_off, ev);
            }
        }
    }
}

/// Real-time performance FX triggered by black keys in a Leap (`.nkl`) kit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LeapPerfFx {
    None,
    Reverse,
    HalfSpeed,
    DoubleSpeed,
    PitchShift { semitones: i8 },
    FilterSweep { cutoff_hz: f32 },
    Stutter { division_beats: f32 },
    Gate { duty: f32, rate_hz: f32 },
}

/// One loop slot in a Leap (`.nkl`) kit (mapped to a white key).
#[derive(Clone, Copy, Debug)]
pub struct LeapLoopSlot {
    pub name: InlineText<48>,
    pub trigger_key: u8,
    pub target_note: u8,
    pub root_bpm: f32,
    pub transpose_semitones: i8,
    pub gain: f32,
    pub reverse: bool,
    pub loop_enabled: bool,
    pub assigned: bool,
}

impl Default for LeapLoopSlot {
    fn default() -> Self {
        Self {
            name: InlineText::empty(),
            trigger_key: 48,
            target_note: 60,
            root_bpm: 120.0,
            transpose_semitones: 0,
            gain: 1.0,
            reverse: false,
            loop_enabled: true,
            assigned: false,
        }
    }
}

/// One performance FX key slot in a Leap kit (mapped to a black key).
#[derive(Clone, Copy, Debug)]
pub struct LeapFxKey {
    pub trigger_key: u8,
    pub fx: LeapPerfFx,
    pub held: bool,
}

impl Default for LeapFxKey {
    fn default() -> Self {
        Self {
            trigger_key: 49,
            fx: LeapPerfFx::None,
            held: false,
        }
    }
}

/// Pre-allocated, RT-safe Leap (`.nkl`) loop-kit & performance FX runtime.
#[derive(Clone, Debug)]
pub struct LeapRuntime {
    pub active: bool,
    pub kit_name: InlineText<64>,
    pub root_bpm: f32,
    pub slots: [LeapLoopSlot; LEAP_LOOP_SLOTS],
    pub fx_keys: [LeapFxKey; LEAP_FX_SLOTS],
    // Live DSP state for held performance FX (zero alloc)
    lp_state: [f32; 2],
    fx_phase: f64,
    active_slot_notes: [Option<u8>; LEAP_LOOP_SLOTS],
}

impl Default for LeapRuntime {
    fn default() -> Self {
        Self::new()
    }
}

impl LeapRuntime {
    #[must_use]
    pub fn new() -> Self {
        let mut slots = [LeapLoopSlot::default(); LEAP_LOOP_SLOTS];
        for (slot, &key) in slots.iter_mut().zip(LEAP_WHITE_KEYS.iter()) {
            slot.trigger_key = key;
            slot.target_note = key;
        }
        let default_fx = [
            LeapPerfFx::Reverse,
            LeapPerfFx::HalfSpeed,
            LeapPerfFx::DoubleSpeed,
            LeapPerfFx::PitchShift { semitones: 7 },
            LeapPerfFx::PitchShift { semitones: -5 },
            LeapPerfFx::FilterSweep { cutoff_hz: 650.0 },
            LeapPerfFx::Stutter {
                division_beats: 0.25,
            },
            LeapPerfFx::Gate {
                duty: 0.35,
                rate_hz: 8.0,
            },
            LeapPerfFx::FilterSweep { cutoff_hz: 320.0 },
            LeapPerfFx::Stutter {
                division_beats: 0.125,
            },
        ];
        let mut fx_keys = [LeapFxKey::default(); LEAP_FX_SLOTS];
        for ((fxk, &key), &fx) in fx_keys
            .iter_mut()
            .zip(LEAP_BLACK_KEYS.iter())
            .zip(default_fx.iter())
        {
            fxk.trigger_key = key;
            fxk.fx = fx;
        }
        Self {
            active: false,
            kit_name: InlineText::empty(),
            root_bpm: 120.0,
            slots,
            fx_keys,
            lp_state: [0.0; 2],
            fx_phase: 0.0,
            active_slot_notes: [None; LEAP_LOOP_SLOTS],
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }

    #[must_use]
    pub fn kit_name_str(&self) -> &str {
        self.kit_name.as_str()
    }

    /// Pitch offset in semitones contributed by currently held Leap performance FX keys.
    #[must_use]
    pub fn active_pitch_semitones(&self) -> f64 {
        if !self.active {
            return 0.0;
        }
        let mut semi = 0.0;
        for fxk in &self.fx_keys {
            if !fxk.held {
                continue;
            }
            match fxk.fx {
                LeapPerfFx::HalfSpeed => semi -= 12.0,
                LeapPerfFx::DoubleSpeed => semi += 12.0,
                LeapPerfFx::PitchShift { semitones } => semi += f64::from(semitones),
                _ => {}
            }
        }
        semi
    }

    /// True when any held Leap performance FX key requires reverse playback.
    #[must_use]
    pub fn is_reverse_held(&self) -> bool {
        self.active
            && self
                .fx_keys
                .iter()
                .any(|f| f.held && matches!(f.fx, LeapPerfFx::Reverse))
    }

    /// True when any held Leap performance FX modifies the rendered audio block.
    #[must_use]
    pub fn has_active_audio_fx(&self) -> bool {
        self.active
            && self.fx_keys.iter().any(|f| {
                f.held
                    && matches!(
                        f.fx,
                        LeapPerfFx::FilterSweep { .. }
                            | LeapPerfFx::Stutter { .. }
                            | LeapPerfFx::Gate { .. }
                            | LeapPerfFx::Reverse
                    )
            })
    }

    /// Intercepts MIDI events when a Leap kit is active:
    /// - Black FX keys latch/unlatch performance FX (not passed through as notes).
    /// - Assigned white loop keys map to the slot's `target_note`, `transpose_semitones`,
    ///   and `gain` scale.
    /// - Unmapped keys pass through untouched.
    pub fn process_event(&mut self, offset: u32, event: ToolMidiEvent, out: &mut ToolEmitBuf) {
        if !self.active {
            out.push(offset, event);
            return;
        }
        match event {
            ToolMidiEvent::NoteOn {
                port,
                channel,
                key,
                velocity,
                tune,
            } => {
                if velocity <= 0.0 {
                    self.process_event(offset, ToolMidiEvent::NoteOff { port, channel, key }, out);
                    return;
                }
                if let Some(fxk) = self.fx_keys.iter_mut().find(|f| f.trigger_key == key) {
                    fxk.held = true;
                    return;
                }
                if let Some((i, slot)) = self
                    .slots
                    .iter()
                    .enumerate()
                    .find(|(_, s)| s.assigned && s.trigger_key == key)
                {
                    let mapped_key = (i16::from(slot.target_note)
                        + i16::from(slot.transpose_semitones))
                    .clamp(0, 127) as u8;
                    let mapped_vel = (velocity * f64::from(slot.gain)).clamp(0.01, 1.0);
                    if let Some(prev_key) = self.active_slot_notes.get_mut(i).and_then(Option::take)
                    {
                        out.push(
                            offset,
                            ToolMidiEvent::NoteOff {
                                port,
                                channel,
                                key: prev_key,
                            },
                        );
                    }
                    if let Some(active) = self.active_slot_notes.get_mut(i) {
                        *active = Some(mapped_key);
                    }
                    out.push(
                        offset,
                        ToolMidiEvent::NoteOn {
                            port,
                            channel,
                            key: mapped_key,
                            velocity: mapped_vel,
                            tune,
                        },
                    );
                    return;
                }
                out.push(offset, event);
            }
            ToolMidiEvent::NoteOff { port, channel, key } => {
                if let Some(fxk) = self.fx_keys.iter_mut().find(|f| f.trigger_key == key) {
                    fxk.held = false;
                    return;
                }
                if let Some((i, _)) = self
                    .slots
                    .iter()
                    .enumerate()
                    .find(|(_, s)| s.assigned && s.trigger_key == key)
                    && let Some(mapped_key) =
                        self.active_slot_notes.get_mut(i).and_then(Option::take)
                {
                    out.push(
                        offset,
                        ToolMidiEvent::NoteOff {
                            port,
                            channel,
                            key: mapped_key,
                        },
                    );
                    return;
                }
                out.push(offset, event);
            }
        }
    }

    /// Unlatches all Leap performance FX keys and releases any active mapped loop slot notes.
    pub fn all_notes_off(&mut self, offset: u32, port: u8, channel: u8, out: &mut ToolEmitBuf) {
        for fxk in &mut self.fx_keys {
            fxk.held = false;
        }
        for active in &mut self.active_slot_notes {
            if let Some(mapped_key) = active.take() {
                out.push(
                    offset,
                    ToolMidiEvent::NoteOff {
                        port,
                        channel,
                        key: mapped_key,
                    },
                );
            }
        }
    }

    /// Applies currently held Leap real-time performance FX (lowpass filter sweep,
    /// stutter, trance gate, reverse ring-invert) in-place on `out` with zero allocations.
    pub fn process_fx_block(&mut self, out: &mut [[f32; 2]], sample_rate: f32, bpm: f32) {
        if !self.has_active_audio_fx() || out.is_empty() {
            return;
        }
        let sr = f64::from(sample_rate.max(1.0));
        let mut cutoff_hz: Option<f32> = None;
        let mut stutter_div: Option<f32> = None;
        let mut gate_cfg: Option<(f32, f32)> = None;
        let mut reverse_fx = false;

        for fxk in &self.fx_keys {
            if !fxk.held {
                continue;
            }
            match fxk.fx {
                LeapPerfFx::FilterSweep { cutoff_hz: c } => {
                    cutoff_hz = Some(cutoff_hz.map_or(c, |prev| prev.min(c)));
                }
                LeapPerfFx::Stutter { division_beats } => {
                    stutter_div = Some(division_beats.max(0.0625));
                }
                LeapPerfFx::Gate { duty, rate_hz } => {
                    gate_cfg = Some((duty.clamp(0.05, 0.95), rate_hz.max(0.5)));
                }
                LeapPerfFx::Reverse => reverse_fx = true,
                _ => {}
            }
        }

        // One-pole lowpass filter coefficient if FilterSweep is active.
        let lp_alpha = cutoff_hz.map(|fc| {
            let hi = (sample_rate * 0.45).max(40.0);
            let w = 2.0 * std::f64::consts::PI * f64::from(fc.clamp(40.0, hi)) / sr;
            (w / (w + 1.0)) as f32
        });

        let dt = 1.0 / sr;
        let beats_per_sec = f64::from(bpm.max(20.0)) / 60.0;

        if reverse_fx && out.len() > 1 {
            // Reverse block-level grain window for unmistakable audibly reversed playback FX.
            out.reverse();
        }

        for frame in out.iter_mut() {
            let mut l = frame[0];
            let mut r = frame[1];

            if let Some(a) = lp_alpha {
                self.lp_state[0] += a * (l - self.lp_state[0]);
                self.lp_state[1] += a * (r - self.lp_state[1]);
                l = self.lp_state[0];
                r = self.lp_state[1];
            }

            let mut env = 1.0f32;
            if let Some(div) = stutter_div {
                let cyc = (self.fx_phase * beats_per_sec / f64::from(div)).fract();
                if cyc >= 0.5 {
                    env *= 0.1;
                }
            }
            if let Some((duty, rate_hz)) = gate_cfg {
                let cyc = (self.fx_phase * f64::from(rate_hz)).fract();
                if cyc >= f64::from(duty) {
                    env = 0.0;
                }
            }

            frame[0] = l * env;
            frame[1] = r * env;
            self.fx_phase += dt;
        }
    }
}

fn rotate_scale(bits: u16, key: u8) -> u16 {
    let shift = u32::from(key % 12);
    if shift == 0 {
        bits & 0xFFF
    } else {
        (((u32::from(bits) << shift) | (u32::from(bits) >> (12 - shift))) & 0xFFF) as u16
    }
}

fn snap_to_scale(key: u8, mask: u16) -> u8 {
    let pc = key % 12;
    if (mask & (1u16 << pc)) != 0 {
        return key;
    }
    for d in 1u8..=6 {
        let up = (pc + d) % 12;
        if (mask & (1u16 << up)) != 0 {
            return key.saturating_add(d).min(127);
        }
        let down = (pc + 12 - d) % 12;
        if (mask & (1u16 << down)) != 0 {
            return key.saturating_sub(d);
        }
    }
    key
}

fn step_diatonic(start_key: u8, degrees: usize, mask: u16) -> u8 {
    let mut cur = i16::from(start_key);
    let mut rem = degrees;
    while rem > 0 && cur < 127 {
        cur += 1;
        let pc = cur.rem_euclid(12) as u16;
        if (mask & (1u16 << pc)) != 0 {
            rem -= 1;
        }
    }
    cur.clamp(0, 127) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_tool_generates_c_major_triad_and_releases_cleanly() {
        let mut chain = ToolsChain::new();
        chain.set_slot(0, MidiToolKind::Chords(ChordsTool::new(ChordMode::Triad)));
        let mut out = ToolEmitBuf::new();
        // C Major mask = 0xAB5, root = 0 (C)
        chain.process_event(
            0,
            ToolMidiEvent::NoteOn {
                port: 0,
                channel: 0,
                key: 60,
                velocity: 0.8,
                tune: 0.0,
            },
            0,
            0xAB5,
            &mut out,
        );
        let keys: Vec<u8> = out
            .as_slice()
            .iter()
            .filter_map(|&(_, e)| match e {
                ToolMidiEvent::NoteOn { key, .. } => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(keys, vec![60, 64, 67]);

        out.clear();
        chain.process_event(
            0,
            ToolMidiEvent::NoteOff {
                port: 0,
                channel: 0,
                key: 60,
            },
            0,
            0xAB5,
            &mut out,
        );
        let off_keys: Vec<u8> = out
            .as_slice()
            .iter()
            .filter_map(|&(_, e)| match e {
                ToolMidiEvent::NoteOff { key, .. } => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(off_keys, vec![60, 64, 67]);
    }

    #[test]
    fn leap_fx_keys_transform_audio() {
        let mut leap = LeapRuntime::new();
        leap.active = true;
        leap.fx_keys[5].held = true; // FilterSweep 650 Hz
        let mut buf = [[0.0f32; 2]; 256];
        for (i, f) in buf.iter_mut().enumerate() {
            // High-frequency alternating Nyquist tone (+1 / -1)
            let v = if i % 2 == 0 { 0.8 } else { -0.8 };
            *f = [v, v];
        }
        let before_rms: f32 =
            (buf.iter().map(|f| f[0] * f[0]).sum::<f32>() / buf.len() as f32).sqrt();
        leap.process_fx_block(&mut buf, 48_000.0, 120.0);
        let after_rms: f32 =
            (buf.iter().map(|f| f[0] * f[0]).sum::<f32>() / buf.len() as f32).sqrt();
        assert!(
            after_rms < before_rms * 0.2,
            "650 Hz LP filter sweep must strongly attenuate Nyquist energy: {before_rms} -> {after_rms}"
        );
    }
}
