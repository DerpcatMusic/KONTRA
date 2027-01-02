//! MIDI controllers the instrument file ties to script controls.

/// A MIDI controller that moves one of a script's controls, as a user's
/// edit would: the control's value is stored and its callbacks run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CcLink {
    pub cc: u8,
    pub control: Linked,
    /// The part of the control's range the controller sweeps (0..1 each):
    /// controller 0 sets `from`, 127 sets `to`.
    pub from: f32,
    pub to: f32,
}

/// A MIDI controller that moves one knob of its group, as a hand on the
/// knob would: what it sets stays until something sets the knob again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KnobLink {
    pub cc: u8,
    pub knob: GroupKnob,
    /// The modulator or insert slot the knob is on.
    pub slot: u8,
    /// The part of the knob's travel the controller sweeps (0..1 each):
    /// controller 0 sets `from`, 127 sets `to`.
    pub from: f32,
    pub to: f32,
}

impl KnobLink {
    /// The knob's place (0..1) at controller value `v`.
    #[must_use]
    pub fn place(&self, v: u8) -> f64 {
        let (from, to) = (f64::from(self.from), f64::from(self.to));
        (from + (to - from) * f64::from(v) / 127.0).clamp(0.0, 1.0)
    }
}

/// A group's knob a [`KnobLink`] moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKnob {
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    /// The output gain of an insert effect.
    InsertOutput,
}

/// A route a format makes to a script knob by name: the knob (range
/// `lo..hi`) moves from its own value's place by `m` of its range, held
/// within it, where `m`
/// is `source` (a [`crate::Source::Blend`] of [`crate::Instrument::knob_blends`]
/// read at control rate, its oscillators [`crate::Instrument::knob_lfos`]),
/// and its callbacks run when it changes.
#[derive(Clone, Debug, PartialEq)]
pub struct KnobMod {
    /// The script, by its place in [`crate::Instrument::scripts`].
    pub script: usize,
    pub name: String,
    pub source: crate::Source,
    /// The route scales the knob's place in its range by `1 + m` instead
    /// of adding `m` to it (a multiplicative connection).
    pub scale: bool,
}

/// The `n`th control of one kind its script declares (from 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linked {
    Knob(u16),
    Slider(u16),
    Switch(u16),
}
