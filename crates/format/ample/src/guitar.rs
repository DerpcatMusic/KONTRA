//! Guitar and bass fretboard classification: parsing `GroupName` into
//! physical string index, articulation role, keyswitch assignment, and
//! mic/pickup perspective labels.

/// Playing articulation or auxiliary noise category derived from `<group Name="...">`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Articulation {
    /// Sustain (`Sus*`) — default latching articulation.
    Sustain,
    /// Natural Harmonic (`NH*`).
    NaturalHarmonic,
    /// Palm Mute (`PM*`).
    PalmMute,
    /// Slide In (`SI*`).
    SlideIn,
    /// Slide Out (`SO*`).
    SlideOut,
    /// Legato Slide Down (`SD*`).
    SlideDown,
    /// Legato Slide Up (`SU*`).
    SlideUp,
    /// Hammer-On (`HO*`).
    HammerOn,
    /// Pull-Off (`PO*`).
    PullOff,
    /// Hammer-On Mute (`HOM*`).
    HammerMute,
    /// Pull-Off Mute (`POM*`).
    PullMute,
    /// Slide Guitar (`SG*`, acoustic slide).
    SlideGuitar,
    /// Fretboard Tapping (`Tap*`, metal/extended guitars).
    Tap,
    /// Pinch / Artificial Harmonic (`PH*`).
    PinchHarmonic,
    /// Pop (`Pop*`).
    Pop,
    /// Finger/Pick transient attack layer (`FA*`).
    AttackLayer,
    /// Note-off release noise (`Rel*`).
    ReleaseNoise,
    /// Sympathetic string resonance (`Res*`).
    Resonance,
    /// Fret noise (`FR`, `FR*`).
    FretNoise,
    /// Pre-pick / silent press noise (`Pre`).
    PreNoise,
    /// Strum noise (`StrD*`, `StrU*`, `StrM*`).
    StrumNoise { is_mute: bool },
    /// Pick scratch / scrape (`ScrD`, `ScrU`, `ScrP`).
    Scratch,
    /// Slap (`Sla`).
    Slap,
    /// Vibrato / body noise (`VibD`, `VibU`).
    VibratoNoise,
    /// Acoustic body percussion (`HitRimOpen`, `HitTopMute`, `HitTopOpen`).
    BodyHit { is_mute: bool },
    /// Special FX (`SFX*`).
    SpecialFx,
    /// Unrecognized group prefix preserved with default attack behavior.
    Other,
}

impl Articulation {
    /// Which keyswitch slot (if any) selects this articulation.
    #[must_use]
    pub const fn keyswitch(self) -> Option<KeyswitchSlot> {
        match self {
            Self::Sustain | Self::AttackLayer | Self::Resonance | Self::ReleaseNoise => {
                Some(KeyswitchSlot::Sustain)
            }
            Self::NaturalHarmonic => Some(KeyswitchSlot::NaturalHarmonic),
            Self::PalmMute => Some(KeyswitchSlot::PalmMute),
            Self::SlideIn => Some(KeyswitchSlot::SlideIn),
            Self::SlideOut => Some(KeyswitchSlot::SlideOut),
            Self::SlideDown => Some(KeyswitchSlot::SlideDown),
            Self::SlideUp => Some(KeyswitchSlot::SlideUp),
            Self::HammerOn => Some(KeyswitchSlot::HammerOn),
            Self::PullOff => Some(KeyswitchSlot::PullOff),
            Self::HammerMute | Self::PullMute => Some(KeyswitchSlot::LegatoMute),
            Self::SlideGuitar => Some(KeyswitchSlot::SlideGuitar),
            Self::Tap => Some(KeyswitchSlot::Tap),
            Self::PinchHarmonic => Some(KeyswitchSlot::PinchHarmonic),
            Self::Pop => Some(KeyswitchSlot::Pop),
            _ => None,
        }
    }

    /// Whether this articulation represents a release-triggered noise (`Rel*`).
    #[must_use]
    pub const fn is_release_trigger(self) -> bool {
        matches!(self, Self::ReleaseNoise)
    }

    /// Whether this articulation represents unpitched noise / FX (`RootNote == 0`).
    #[must_use]
    pub const fn is_unpitched_fx(self) -> bool {
        matches!(
            self,
            Self::FretNoise
                | Self::PreNoise
                | Self::StrumNoise { .. }
                | Self::Scratch
                | Self::Slap
                | Self::VibratoNoise
                | Self::BodyHit { .. }
                | Self::SpecialFx
        )
    }

    /// Whether this group acts as a mute/choke gesture that silences ringing strings.
    #[must_use]
    pub const fn is_choke_gesture(self) -> bool {
        matches!(
            self,
            Self::StrumNoise { is_mute: true } | Self::BodyHit { is_mute: true } | Self::PreNoise
        )
    }

    /// Whether this articulation occupies its physical string's voice group.
    ///
    /// Primary pitched articulations (sustain, harmonics, palm mute, slides,
    /// legato, tapping, pop) belong to their string voice group. Layered/ancillary
    /// noises (`AttackLayer`, `ReleaseNoise`, `Resonance`, `FretNoise`) must NOT
    /// join that group, otherwise they steal the sustaining note they accompany.
    #[must_use]
    pub const fn uses_string_voice_group(self) -> bool {
        matches!(
            self,
            Self::Sustain
                | Self::NaturalHarmonic
                | Self::PalmMute
                | Self::SlideIn
                | Self::SlideOut
                | Self::SlideDown
                | Self::SlideUp
                | Self::HammerOn
                | Self::PullOff
                | Self::HammerMute
                | Self::PullMute
                | Self::SlideGuitar
                | Self::Tap
                | Self::PinchHarmonic
                | Self::Pop
        )
    }

    /// Whether this articulation is a primary pitched note whose raw `.ascf` samples
    /// carry Ample Sound's ~50 ms pre-attack preroll (`attack-*.dat` / `M-Start Time`).
    #[must_use]
    pub const fn has_pre_attack_preroll(self) -> bool {
        self.uses_string_voice_group()
    }
}

/// Latching articulation keyswitch slots in Ample Sound's non-colliding layout.
///
/// Every distinct pitched articulation family (`SI` vs `SO`, `SD` vs `SU`,
/// `HO` vs `PO` vs `HOM`/`POM`) receives its own non-stealing slot strictly
/// below the lowest playable note (`offsets 0..=12`: `C0..=C1` on 6-string
/// instruments starting at `E2=40`, `C-1..=C0` on 9-string instruments
/// starting at `C#0=25`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyswitchSlot {
    Sustain,
    NaturalHarmonic,
    PalmMute,
    SlideIn,
    SlideOut,
    SlideDown,
    SlideUp,
    HammerOn,
    PullOff,
    SlideGuitar,
    Tap,
    PinchHarmonic,
    Pop,
    LegatoMute,
}

impl KeyswitchSlot {
    /// Zero-based offset from the instrument's keyswitch base note (`C0 = 24` on
    /// 6-string instruments, `C-1 = 12` on extended-range instruments reaching below MIDI 40).
    #[must_use]
    pub const fn offset(self) -> u8 {
        match self {
            Self::Sustain => 0,
            Self::NaturalHarmonic => 1,
            Self::PalmMute => 2,
            Self::SlideIn => 3,
            Self::SlideOut => 4,
            Self::SlideDown => 5,
            Self::SlideUp => 6,
            Self::HammerOn => 7,
            Self::PullOff => 8,
            Self::SlideGuitar | Self::Tap => 9,
            Self::PinchHarmonic => 10,
            Self::Pop => 11,
            Self::LegatoMute => 12,
        }
    }

    /// Human-readable label for diagnostics and group naming.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sustain => "Sustain",
            Self::NaturalHarmonic => "Natural Harmonic",
            Self::PalmMute => "Palm Mute",
            Self::SlideIn => "Slide In",
            Self::SlideOut => "Slide Out",
            Self::SlideDown => "Slide Down",
            Self::SlideUp => "Slide Up",
            Self::HammerOn => "Hammer-On",
            Self::PullOff => "Pull-Off",
            Self::SlideGuitar => "Slide Guitar",
            Self::Tap => "Tapping",
            Self::PinchHarmonic => "Pinch Harmonic",
            Self::Pop => "Pop",
            Self::LegatoMute => "Legato Mute",
        }
    }
}

/// Parsed classification of a `<group Name="...">`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupClass {
    pub articulation: Articulation,
    /// 1-based string index (`1` = highest-pitched string `E4`) when pitched per string.
    pub string: Option<u8>,
}

/// Classifies an Ample `GroupName` (e.g. `Sus1`, `PM6`, `HOM8`, `HitTopMute`, `StrM1`).
#[must_use]
pub fn classify_group(name: &str) -> GroupClass {
    let trimmed = name.trim();
    match trimmed {
        "HitRimOpen" | "HitTopOpen" => {
            return GroupClass {
                articulation: Articulation::BodyHit { is_mute: false },
                string: None,
            };
        }
        "HitTopMute" => {
            return GroupClass {
                articulation: Articulation::BodyHit { is_mute: true },
                string: None,
            };
        }
        "Pre" => {
            return GroupClass {
                articulation: Articulation::PreNoise,
                string: None,
            };
        }
        "ScrD" | "ScrU" | "ScrP" => {
            return GroupClass {
                articulation: Articulation::Scratch,
                string: None,
            };
        }
        "Sla" => {
            return GroupClass {
                articulation: Articulation::Slap,
                string: None,
            };
        }
        "VibD" | "VibU" => {
            return GroupClass {
                articulation: Articulation::VibratoNoise,
                string: None,
            };
        }
        "FR" => {
            return GroupClass {
                articulation: Articulation::FretNoise,
                string: None,
            };
        }
        _ => {}
    }

    let (prefix, trailing_num) = split_trailing_digits(trimmed);
    let articulation = match prefix {
        "Sus" => Articulation::Sustain,
        "NH" => Articulation::NaturalHarmonic,
        "PM" => Articulation::PalmMute,
        "SI" => Articulation::SlideIn,
        "SO" => Articulation::SlideOut,
        "SD" => Articulation::SlideDown,
        "SU" => Articulation::SlideUp,
        "HO" => Articulation::HammerOn,
        "PO" => Articulation::PullOff,
        "HOM" => Articulation::HammerMute,
        "POM" => Articulation::PullMute,
        "SG" => Articulation::SlideGuitar,
        "Tap" => Articulation::Tap,
        "PH" => Articulation::PinchHarmonic,
        "Pop" => Articulation::Pop,
        "FA" => Articulation::AttackLayer,
        "Rel" => Articulation::ReleaseNoise,
        "Res" => Articulation::Resonance,
        "FR" => Articulation::FretNoise,
        "StrD" | "StrU" => Articulation::StrumNoise { is_mute: false },
        "StrM" => Articulation::StrumNoise { is_mute: true },
        "SFX" => Articulation::SpecialFx,
        _ => Articulation::Other,
    };

    let string = if matches!(
        articulation,
        Articulation::StrumNoise { .. } | Articulation::SpecialFx | Articulation::Other
    ) {
        None
    } else {
        trailing_num.filter(|&s| (1..=12).contains(&s))
    };

    GroupClass {
        articulation,
        string,
    }
}

fn split_trailing_digits(s: &str) -> (&str, Option<u8>) {
    let digit_start = s
        .bytes()
        .rposition(|b| !b.is_ascii_digit())
        .map_or(0, |idx| idx + 1);
    let (prefix, digits) = s.split_at(digit_start);
    let num = if digits.is_empty() {
        None
    } else {
        digits.parse::<u8>().ok()
    };
    (prefix, num)
}

/// Returns the articulation family prefix of a `GroupName` with trailing string
/// digits stripped (e.g. `"Sus1"` -> `"Sus"`, `"HOM8"` -> `"HOM"`).
#[must_use]
pub fn group_family(name: &str) -> &str {
    split_trailing_digits(name.trim()).0
}

/// Maps an unpitched Ample FX / percussion / strum / fret-noise group name
/// (`RootNote == 0`, wildcard `0..=127` in `DBConfig.cf`) to a dedicated
/// high-octave MIDI key starting at `fx_base` (`>= 89`, strictly above the
/// highest playable guitar fret).
///
/// Each FX group receives a non-overlapping key so none fire during normal
/// melodic/chord playing (`25..=88`) and per-string fret noises (`FR1..FR6`)
/// never stack onto a single key.
#[must_use]
pub fn fx_key(group_name: &str, fx_base: u8) -> u8 {
    let trimmed = group_name.trim();
    let offset: u8 = match trimmed {
        "FR" | "FR1" => 0,
        "Sla" => 1,
        "Pre" => 2,
        "ScrD" => 3,
        "StrD1" => 4,
        "StrU1" => 5,
        "StrD2" => 6,
        "StrU2" => 7,
        "StrM1" => 8,
        "ScrU" => 9,
        "ScrP" => 10,
        "VibD" => 11,
        "HitTopOpen" | "SFX1" => 12,
        "HitTopMute" | "SFX2" => 13,
        "HitRimOpen" => 14,
        "VibU" => 15,
        _ => {
            let (prefix, num) = split_trailing_digits(trimmed);
            match (prefix, num) {
                ("FR", Some(s)) if s >= 2 => 15u8.saturating_add(s - 1),
                ("StrD", Some(n)) => 27u8.saturating_add(n.saturating_sub(1)),
                ("StrU", Some(n)) => 30u8.saturating_add(n.saturating_sub(1)),
                ("StrM", Some(n)) => 33u8.saturating_add(n.saturating_sub(1)),
                ("SFX", Some(n)) => 35u8.saturating_add(n.saturating_sub(1)),
                _ => 38,
            }
        }
    };
    fx_base.saturating_add(offset).min(127)
}

/// Returns `true` when `db_name` identifies a shared common/noise companion
/// layer (`*Cm` — e.g. `AGMCm` holding `FA`, `Rel`, `Res`, `FR`, body hits,
/// slides, hammer/pull) rather than a primary microphone or pickup perspective.
#[must_use]
pub fn is_common_layer(db_name: &str) -> bool {
    db_name.to_ascii_lowercase().ends_with("cm")
}

/// Returns `true` when `db_name` identifies an acoustic playing-mode library
/// (`Finger`, `Pick`, `Strum` — e.g. `AGMFg`, `AGMPk`, `AGMSt`), which are
/// mutually exclusive in Ample Sound rather than simultaneous microphones.
#[must_use]
pub fn is_playing_mode_layer(db_name: &str) -> bool {
    let lower = db_name.to_ascii_lowercase();
    lower.ends_with("fg") || lower.ends_with("pk") || lower.ends_with("st")
}

pub(crate) fn pickup(db_name: &str) -> Option<&'static str> {
    match perspective_label(db_name) {
        "Bridge" => Some("bridge"),
        "Neck" => Some("neck"),
        _ => None,
    }
}

/// Infers a friendly mic/pickup perspective label from a `DBName` (e.g. `AGMCm` -> `Common`).
#[must_use]
pub fn perspective_label(db_name: &str) -> &'static str {
    let lower = db_name.to_ascii_lowercase();
    if lower.ends_with("cm") {
        "Common"
    } else if lower.ends_with("fg") {
        "Finger"
    } else if lower.ends_with("pk") {
        "Pick"
    } else if lower.ends_with("st") {
        "Strum"
    } else if lower.ends_with("bg") {
        "Bridge"
    } else if lower.ends_with("nk") {
        "Neck"
    } else if lower.ends_with("md") {
        "Middle"
    } else {
        "Main"
    }
}

/// Computes the base MIDI keyswitch note (`C0 = 24` when playable notes stay >= 40,
/// `C-1 = 12` for extended-range instruments, or MIDI 0 when a dropped
/// string would overlap the final articulation switch at MIDI 24).
#[must_use]
pub fn keyswitch_base_note(min_pitched_note: u8) -> u8 {
    match min_pitched_note {
        0..=24 => 0,
        25..=39 => 12,
        _ => 24,
    }
}
