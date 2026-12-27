//! Output buses and the sends between them.

#[derive(Clone, Debug, PartialEq)]
pub struct Bus {
    pub name: String,
    pub volume_db: f32,
    /// -1..=1 balance.
    pub pan: f32,
    /// Effects on what the bus carries, by slot.
    pub inserts: Vec<Option<crate::Effect>>,
    /// Later buses it feeds, after its effects and before its pan.
    pub sends: Vec<BusSend>,
    /// Plays on the main output; otherwise it only feeds its sends.
    pub to_main: bool,
    /// The instrument's stereo output it plays on: 0 its main (after the
    /// instrument's racks), `n` stem `n` beside it, which skips those racks.
    pub output: u8,
    /// The mixer's mute as the patch was saved: it silences the bus, and
    /// the player can lift it.
    pub muted: bool,
    /// The mixer's solo as the patch was saved: while any bus is soloed,
    /// every bus that is not is silenced (the host resolves it).
    pub solo: bool,
    /// Solo-safe flag: stays unmuted when unrelated buses are soloed.
    pub solo_safe: bool,
    /// Routes moving its inserts ([`ParamAddr::EffectParam`], `insert` a
    /// slot of [`Self::inserts`]) and its sends' levels
    /// ([`ParamAddr::BusSend`]), from sources no note owns (a controller,
    /// pitch bend, a script's value for every note, or [`Source::Blend`] of
    /// [`Self::blends`]).
    ///
    /// [`ParamAddr::EffectParam`]: crate::ParamAddr::EffectParam
    /// [`ParamAddr::BusSend`]: crate::ParamAddr::BusSend
    /// [`Source::Blend`]: crate::Source::Blend
    pub mods: Vec<crate::ModRoute>,
    pub blends: Vec<crate::Blend>,
    /// Free-running oscillators [`Source::Lfo`] reads in this bus's routes
    /// and blends, from the engine's start.
    ///
    /// [`Source::Lfo`]: crate::Source::Lfo
    pub lfos: Vec<crate::Lfo>,
}

impl Bus {
    /// Output stem sentinel routing directly to host main stem `0`, bypassing
    /// the instrument insert, send, main, and output fader stages.
    pub const DIRECT_MAIN: u8 = 0xFD;

    /// Output stem sentinel routing directly past the instrument insert rack
    /// into the main mix (before main effects and instrument output fader).
    pub const BYPASS_INSERTS: u8 = 0xFE;

    /// A bus at unity on the main output, with no effects or sends.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            volume_db: 0.0,
            pan: 0.0,
            inserts: Vec::new(),
            sends: Vec::new(),
            to_main: true,
            output: 0,
            muted: false,
            solo: false,
            solo_safe: false,
            mods: Vec::new(),
            blends: Vec::new(),
            lfos: Vec::new(),
        }
    }
}

/// A bus's feed into a later bus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BusSend {
    /// Index into [`crate::Instrument::buses`], above the sender's.
    pub bus: usize,
    /// Linear.
    pub level: f32,
    /// Scaled by the sender's volume as it changes.
    pub post_fader: bool,
    /// Taps the sender prior to its insert effects (`pre_fx`) instead of post-FX.
    pub pre_fx: bool,
    /// Stereo send balance (`-1.0` = hard left, `0.0` = center, `+1.0` = hard right).
    pub pan: f32,
}

impl BusSend {
    /// A centered post-FX, pre-fader unity send to bus `0`.
    pub const DEFAULT: Self = Self {
        bus: 0,
        level: 1.0,
        post_fader: false,
        pre_fx: false,
        pan: 0.0,
    };
}
