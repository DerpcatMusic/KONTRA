//! SoundFont generators (§8.1): their numbers, defaults, and how a zone's
//! list folds into values (§9.4).

use kontra_format::Notes;
use kontra_ir as ir;

use crate::parser::Generator;

/// Generators 0..=60 (60 is `endOper`, never stored).
pub(crate) const COUNT: usize = 61;

macro_rules! define_gens {
    (
        $( $id:literal => $ident:ident : $name:literal $(, default = $def:expr)? $(, inst_only = $io:literal)? ; )*
        reserved: [ $( $rid:literal => $rname:literal ),* $(,)? ]
    ) => {
        $( pub(crate) const $ident: u16 = $id; )*

        /// The generator's spec name.
        pub(crate) fn name(g: u16) -> &'static str {
            match g {
                $( $id => $name, )*
                $( $rid => $rname, )*
                _ => "unknown",
            }
        }

        /// Unused and reserved numbers, and `endOper`: never meaningful in a file.
        fn reserved(g: u16) -> bool {
            matches!(g, $( $rid )|*)
        }

        /// The value a generator has when no zone sets it (§8.1.3).
        pub(crate) fn default(g: u16) -> i32 {
            match g {
                $( $( $id => $def, )? )*
                _ => 0,
            }
        }

        /// Generators a preset zone may not set (§8.1.2): ignored there.
        pub(crate) fn instrument_only(g: u16) -> bool {
            match g {
                $( $( $id => $io, )? )*
                _ => false,
            }
        }
    };
}

define_gens! {
    0  => START_OFFSET             : "startAddrsOffset",           inst_only = true;
    1  => END_OFFSET               : "endAddrsOffset",             inst_only = true;
    2  => START_LOOP_OFFSET        : "startloopAddrsOffset",       inst_only = true;
    3  => END_LOOP_OFFSET          : "endloopAddrsOffset",         inst_only = true;
    4  => START_COARSE_OFFSET      : "startAddrsCoarseOffset",     inst_only = true;
    5  => MOD_LFO_TO_PITCH         : "modLfoToPitch";
    6  => VIB_LFO_TO_PITCH         : "vibLfoToPitch";
    7  => MOD_ENV_TO_PITCH         : "modEnvToPitch";
    8  => INITIAL_FILTER_FC        : "initialFilterFc",            default = 13_500;
    9  => INITIAL_FILTER_Q         : "initialFilterQ";
    10 => MOD_LFO_TO_FILTER_FC     : "modLfoToFilterFc";
    11 => MOD_ENV_TO_FILTER_FC     : "modEnvToFilterFc";
    12 => END_COARSE_OFFSET        : "endAddrsCoarseOffset",       inst_only = true;
    13 => MOD_LFO_TO_VOLUME        : "modLfoToVolume";
    15 => CHORUS_SEND              : "chorusEffectsSend";
    16 => REVERB_SEND              : "reverbEffectsSend";
    17 => PAN                      : "pan";
    21 => DELAY_MOD_LFO            : "delayModLFO",                default = -12_000;
    22 => FREQ_MOD_LFO             : "freqModLFO";
    23 => DELAY_VIB_LFO            : "delayVibLFO",                default = -12_000;
    24 => FREQ_VIB_LFO             : "freqVibLFO";
    25 => DELAY_MOD_ENV            : "delayModEnv",                default = -12_000;
    26 => ATTACK_MOD_ENV           : "attackModEnv",               default = -12_000;
    27 => HOLD_MOD_ENV             : "holdModEnv",                 default = -12_000;
    28 => DECAY_MOD_ENV            : "decayModEnv",                default = -12_000;
    29 => SUSTAIN_MOD_ENV          : "sustainModEnv";
    30 => RELEASE_MOD_ENV          : "releaseModEnv",              default = -12_000;
    31 => KEY_TO_MOD_ENV_HOLD      : "keynumToModEnvHold";
    32 => KEY_TO_MOD_ENV_DECAY     : "keynumToModEnvDecay";
    33 => DELAY_VOL_ENV            : "delayVolEnv",                default = -12_000;
    34 => ATTACK_VOL_ENV           : "attackVolEnv",               default = -12_000;
    35 => HOLD_VOL_ENV             : "holdVolEnv",                 default = -12_000;
    36 => DECAY_VOL_ENV            : "decayVolEnv",                default = -12_000;
    37 => SUSTAIN_VOL_ENV          : "sustainVolEnv";
    38 => RELEASE_VOL_ENV          : "releaseVolEnv",              default = -12_000;
    39 => KEY_TO_VOL_ENV_HOLD      : "keynumToVolEnvHold";
    40 => KEY_TO_VOL_ENV_DECAY     : "keynumToVolEnvDecay";
    41 => INSTRUMENT               : "instrument";
    43 => KEY_RANGE                : "keyRange";
    44 => VEL_RANGE                : "velRange";
    45 => START_LOOP_COARSE_OFFSET : "startloopAddrsCoarseOffset", inst_only = true;
    46 => KEYNUM                   : "keynum",                     default = -1, inst_only = true;
    47 => VELOCITY                 : "velocity",                   default = -1, inst_only = true;
    48 => INITIAL_ATTENUATION      : "initialAttenuation";
    50 => END_LOOP_COARSE_OFFSET   : "endloopAddrsCoarseOffset",   inst_only = true;
    51 => COARSE_TUNE              : "coarseTune";
    52 => FINE_TUNE                : "fineTune";
    53 => SAMPLE_ID                : "sampleID";
    54 => SAMPLE_MODES             : "sampleModes",                inst_only = true;
    56 => SCALE_TUNING             : "scaleTuning",                default = 100;
    57 => EXCLUSIVE_CLASS          : "exclusiveClass",             inst_only = true;
    58 => OVERRIDING_ROOT_KEY      : "overridingRootKey",          default = -1, inst_only = true;
    reserved: [
        14 => "unused1",   18 => "unused2",   19 => "unused3",
        20 => "unused4",   42 => "reserved1", 49 => "reserved2",
        55 => "reserved3", 59 => "unused5",   60 => "endOper",
    ]
}

/// Stored but not carried: each is reported with the first value that
/// differs from its default.
pub(crate) const UNSUPPORTED: [u16; 8] = [
    CHORUS_SEND,
    REVERB_SEND,
    KEY_TO_MOD_ENV_HOLD,
    KEY_TO_MOD_ENV_DECAY,
    KEY_TO_VOL_ENV_HOLD,
    KEY_TO_VOL_ENV_DECAY,
    KEYNUM,
    VELOCITY,
];

/// The generators one zone sets, as stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Gens([Option<u16>; COUNT]);

impl Default for Gens {
    fn default() -> Self {
        Self([None; COUNT])
    }
}

impl Gens {
    /// A zone's list up to its `terminal` generator (`instrument` or
    /// `sampleID`, which must come last, §9.4), and that generator's value.
    /// Records after it and misplaced ranges are ignored; reserved and unknown numbers are reported.
    pub(crate) fn read(
        list: &[Generator],
        terminal: u16,
        notes: &mut Notes,
    ) -> (Self, Option<u16>) {
        let mut gens = Self::default();
        for (i, g) in list.iter().enumerate() {
            if g.oper == terminal {
                if i + 1 < list.len() {
                    notes.add(
                        ir::Impact::Cosmetic,
                        "generators after the terminal one",
                        name(terminal),
                    );
                }
                return (gens, Some(g.amount));
            }
            if (g.oper == KEY_RANGE && i != 0)
                || (g.oper == VEL_RANGE && i != 0 && (i != 1 || gens.raw(KEY_RANGE).is_none()))
            {
                continue;
            }
            if reserved(g.oper) || usize::from(g.oper) >= COUNT {
                notes.add(ir::Impact::Cosmetic, "reserved generator", g.oper);
            } else if let Some(slot) = gens.0.get_mut(usize::from(g.oper)) {
                *slot = Some(g.amount);
            }
        }
        (gens, None)
    }

    /// These values with `local`'s on top: a local zone replaces its global
    /// zone's values (§9.4).
    pub(crate) fn over(&self, local: &Self) -> Self {
        let mut out = *self;
        for (o, l) in out.0.iter_mut().zip(local.0) {
            if l.is_some() {
                *o = l;
            }
        }
        out
    }

    pub(crate) fn raw(&self, g: u16) -> Option<u16> {
        self.0.get(usize::from(g)).copied().flatten()
    }

    /// A signed word.
    pub(crate) fn int(&self, g: u16) -> Option<i32> {
        self.raw(g)
            .map(|a| i32::from(i16::from_le_bytes(a.to_le_bytes())))
    }

    /// A low/high byte range.
    pub(crate) fn range(&self, g: u16) -> Option<(u8, u8)> {
        self.raw(g).map(|a| {
            let [lo, hi] = a.to_le_bytes();
            (lo, hi)
        })
    }

    /// The generators set here, in number order.
    pub(crate) fn set(&self) -> impl Iterator<Item = u16> + '_ {
        (0u16..).zip(self.0).filter_map(|(g, v)| v.map(|_| g))
    }
}

/// A generator's value for one voice: the instrument zone's (or the
/// default) plus the preset zone's offset (§9.4); a preset never moves an
/// instrument-only generator.
pub(crate) fn value(inst: &Gens, preset: &Gens, g: u16) -> i32 {
    let base = inst.int(g).unwrap_or_else(|| default(g));
    if instrument_only(g) {
        base
    } else {
        base + preset.int(g).unwrap_or(0)
    }
}
