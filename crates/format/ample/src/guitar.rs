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
    /// Legato Slide Down / Up (`SD*`, `SU*`).
    LegatoSlide,
    /// Hammer-On / Pull-Off (`HO*`, `PO*`, `HOM*`, `POM*`).
    HammerPull,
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
            Self::Sustain | Self::AttackLayer => Some(KeyswitchSlot::Sustain),
            Self::NaturalHarmonic => Some(KeyswitchSlot::NaturalHarmonic),
            Self::PalmMute => Some(KeyswitchSlot::PalmMute),
            Self::SlideIn | Self::SlideOut => Some(KeyswitchSlot::SlideInOut),
            Self::LegatoSlide => Some(KeyswitchSlot::LegatoSlide),
            Self::HammerPull => Some(KeyswitchSlot::HammerPull),
            Self::SlideGuitar => Some(KeyswitchSlot::SlideGuitar),
            Self::Tap => Some(KeyswitchSlot::Tap),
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

    /// Whether this articulation occupies its physical string's monophonic
    /// voice group.
    ///
    /// Primary pitched articulations (sustain, harmonics, palm mute, slides,
    /// legato, tapping, pop) are mutually exclusive on a single string within
    /// a mic perspective. Layered/ancillary noises (`AttackLayer`,
    /// `ReleaseNoise`, `Resonance`, `FretNoise`) must NOT join that monophonic
    /// group, otherwise they steal the sustaining note they accompany.
    #[must_use]
    pub const fn uses_string_voice_group(self) -> bool {
        matches!(
            self,
            Self::Sustain
                | Self::NaturalHarmonic
                | Self::PalmMute
                | Self::SlideIn
                | Self::SlideOut
                | Self::LegatoSlide
                | Self::HammerPull
                | Self::SlideGuitar
                | Self::Tap
                | Self::PinchHarmonic
                | Self::Pop
        )
    }
}

/// Latching articulation keyswitch slots in Ample Sound's standard order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyswitchSlot {
    Sustain,
    NaturalHarmonic,
    PalmMute,
    SlideInOut,
    LegatoSlide,
    HammerPull,
    SlideGuitar,
    Tap,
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
            Self::SlideInOut => 3,
            Self::LegatoSlide => 4,
            Self::HammerPull => 5,
            Self::SlideGuitar | Self::Tap => 6,
        }
    }

    /// Human-readable label for diagnostics and group naming.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sustain => "Sustain",
            Self::NaturalHarmonic => "Natural Harmonic",
            Self::PalmMute => "Palm Mute",
            Self::SlideInOut => "Slide In/Out",
            Self::LegatoSlide => "Legato Slide",
            Self::HammerPull => "Hammer-On/Pull-Off",
            Self::SlideGuitar => "Slide Guitar",
            Self::Tap => "Tapping",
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
        "SD" | "SU" => Articulation::LegatoSlide,
        "HO" | "PO" | "HOM" | "POM" => Articulation::HammerPull,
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

/// Infers a friendly mic/pickup perspective label from a `DBName` (e.g. `AGMCm` -> `Condenser Mic`).
#[must_use]
pub fn perspective_label(db_name: &str) -> &'static str {
    let lower = db_name.to_ascii_lowercase();
    if lower.ends_with("cm") {
        "Condenser Mic"
    } else if lower.ends_with("fg") {
        "Finger"
    } else if lower.ends_with("pk") {
        "Pick"
    } else if lower.ends_with("st") {
        "Stereo"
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
/// or `C-1 = 12` for extended-range instruments reaching below MIDI 40).
#[must_use]
pub fn keyswitch_base_note(min_pitched_note: u8) -> u8 {
    if min_pitched_note < 40 { 12 } else { 24 }
}
