//! Master Editor Microtuning / Scala (`.scl` + `.kbm`) parser, compiler, and
//! real-time tuning table.
//!
//! Parsing happens off the audio thread; the compiled [`MicrotuningTable`] is a
//! compact `Copy` value with a flat `[f32; 128]` cent-offset table and zero
//! audio-thread heap allocations.

use std::fmt;

use crate::script_state::InlineText;

/// Standard A4 concert pitch in Hz.
pub const DEFAULT_A4_HZ: f64 = 440.0;

/// Errors produced when parsing a Scala `.scl` or `.kbm` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScalaError {
    EmptyFile,
    MissingNoteCount,
    InvalidNoteCount(String),
    TooManyNotes(usize),
    MissingPitchEntry { expected: usize, found: usize },
    InvalidPitch(String),
    NonPositiveRatio(String),
    MissingKbmHeader(usize),
    InvalidKbmValue { field: &'static str, value: String },
    InvalidKbmEntry(String),
}

impl fmt::Display for ScalaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyFile => write!(f, "Scala file contains no non-comment lines"),
            Self::MissingNoteCount => write!(f, "Scala .scl file missing note count line"),
            Self::InvalidNoteCount(s) => write!(f, "invalid Scala note count: {s}"),
            Self::TooManyNotes(n) => write!(f, "Scala scale note count {n} exceeds 128"),
            Self::MissingPitchEntry { expected, found } => {
                write!(f, "expected {expected} pitch entries, found {found}")
            }
            Self::InvalidPitch(s) => write!(f, "invalid Scala pitch entry: {s}"),
            Self::NonPositiveRatio(s) => write!(f, "Scala pitch ratio must be positive: {s}"),
            Self::MissingKbmHeader(n) => {
                write!(f, "Scala .kbm file missing required header line {n} of 7")
            }
            Self::InvalidKbmValue { field, value } => {
                write!(f, "invalid Scala .kbm {field}: {value}")
            }
            Self::InvalidKbmEntry(s) => write!(f, "invalid Scala .kbm mapping entry: {s}"),
        }
    }
}

impl std::error::Error for ScalaError {}

/// Parsed Scala `.scl` scale definition.
///
/// `cents` contains the `N` intervals above degree `0` (`0.0` cents is implicit
/// as degree `0`). The final entry (`cents.last()`) defines the formal period /
/// octave (typically `1200.0` cents = `2/1`, or non-octave such as `3/1`).
#[derive(Clone, Debug, PartialEq)]
pub struct ScalaScale {
    pub description: String,
    pub cents: Vec<f64>,
}

impl ScalaScale {
    /// Parses a standard Scala `.scl` text file.
    pub fn parse(text: &str) -> Result<Self, ScalaError> {
        let mut lines = text
            .lines()
            .filter(|line| !line.trim_start().starts_with('!'));

        let description = lines.next().ok_or(ScalaError::EmptyFile)?.trim().to_owned();

        let count_line = lines.next().ok_or(ScalaError::MissingNoteCount)?.trim();
        let count_tok = count_line.split_whitespace().next().unwrap_or("");
        let count: usize = count_tok
            .parse()
            .map_err(|_| ScalaError::InvalidNoteCount(count_line.to_owned()))?;
        if count > 128 {
            return Err(ScalaError::TooManyNotes(count));
        }
        if count == 0 {
            return Ok(Self {
                description,
                cents: Vec::new(),
            });
        }

        let mut cents = Vec::with_capacity(count);
        for line in lines {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let tok = trimmed.split_whitespace().next().unwrap_or("");
            cents.push(parse_scl_pitch(tok)?);
            if cents.len() == count {
                break;
            }
        }
        if cents.len() < count {
            return Err(ScalaError::MissingPitchEntry {
                expected: count,
                found: cents.len(),
            });
        }
        Ok(Self { description, cents })
    }

    /// Number of scale degrees per period.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cents.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cents.is_empty()
    }

    /// Period (formal octave) in cents. Falls back to `1200.0` for empty scales.
    #[must_use]
    pub fn period_cents(&self) -> f64 {
        self.cents.last().copied().unwrap_or(1200.0)
    }

    /// Pitch of scale degree `degree` in cents (`degree == 0` -> `0.0`).
    #[must_use]
    pub fn degree_cents(&self, degree: usize) -> f64 {
        if degree == 0 {
            return 0.0;
        }
        let n = self.cents.len();
        if n == 0 {
            return 0.0;
        }
        let octaves = (degree - 1) / n;
        let rem = (degree - 1) % n;
        let base = self.cents.get(rem).copied().unwrap_or(0.0);
        (octaves as f64) * self.period_cents() + base
    }

    /// Standard 12-TET chromatic scale.
    #[must_use]
    pub fn equal_temperament(divisions: usize) -> Self {
        let divisions = divisions.clamp(1, 128);
        let step = 1200.0 / divisions as f64;
        let cents = (1..=divisions).map(|i| step * i as f64).collect();
        Self {
            description: format!("{divisions}-TET"),
            cents,
        }
    }
}

fn parse_scl_pitch(tok: &str) -> Result<f64, ScalaError> {
    if tok.is_empty() {
        return Err(ScalaError::InvalidPitch(tok.to_owned()));
    }
    if tok.contains('.') {
        let val: f64 = tok
            .parse()
            .map_err(|_| ScalaError::InvalidPitch(tok.to_owned()))?;
        if !val.is_finite() {
            return Err(ScalaError::InvalidPitch(tok.to_owned()));
        }
        Ok(val)
    } else if let Some((num_s, den_s)) = tok.split_once('/') {
        let num: i64 = num_s
            .parse()
            .map_err(|_| ScalaError::InvalidPitch(tok.to_owned()))?;
        let den: i64 = den_s
            .parse()
            .map_err(|_| ScalaError::InvalidPitch(tok.to_owned()))?;
        if num <= 0 || den <= 0 {
            return Err(ScalaError::NonPositiveRatio(tok.to_owned()));
        }
        Ok(1200.0 * (num as f64 / den as f64).log2())
    } else {
        let num: i64 = tok
            .parse()
            .map_err(|_| ScalaError::InvalidPitch(tok.to_owned()))?;
        if num <= 0 {
            return Err(ScalaError::NonPositiveRatio(tok.to_owned()));
        }
        Ok(1200.0 * (num as f64).log2())
    }
}

/// Parsed Scala `.kbm` keyboard mapping definition.
#[derive(Clone, Debug, PartialEq)]
pub struct ScalaMapping {
    /// Size of repeating key map (`0` = linear 1:1 mapping of scale length).
    pub map_size: usize,
    /// Lowest MIDI note to retune (`0..=127`).
    pub first_note: u8,
    /// Highest MIDI note to retune (`0..=127`).
    pub last_note: u8,
    /// MIDI note where scale degree `0` maps (`0..=127`, typically `60` = C4).
    pub middle_note: u8,
    /// MIDI note whose exact frequency is anchored to [`Self::reference_freq_hz`].
    pub reference_note: u8,
    /// Exact frequency in Hz for [`Self::reference_note`] (typically `440.0`).
    pub reference_freq_hz: f64,
    /// Scale degree treated as the formal octave (`0` -> `scale.len()`).
    pub formal_octave_degree: usize,
    /// Per-key-offset degree assignments (`None` = unmapped `x` key).
    pub entries: Vec<Option<usize>>,
}

impl Default for ScalaMapping {
    fn default() -> Self {
        Self {
            map_size: 0,
            first_note: 0,
            last_note: 127,
            middle_note: 60,
            reference_note: 69,
            reference_freq_hz: DEFAULT_A4_HZ,
            formal_octave_degree: 0,
            entries: Vec::new(),
        }
    }
}

impl ScalaMapping {
    /// Parses a standard Scala `.kbm` text file.
    pub fn parse(text: &str) -> Result<Self, ScalaError> {
        let mut lines = text
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('!'));

        let next_token =
            |lines: &mut dyn Iterator<Item = &str>, idx: usize| -> Result<String, ScalaError> {
                let line = lines.next().ok_or(ScalaError::MissingKbmHeader(idx))?;
                Ok(line.split_whitespace().next().unwrap_or("").to_owned())
            };

        let parse_u8_note = |tok: &str, field: &'static str| -> Result<u8, ScalaError> {
            let n: u8 = tok.parse().map_err(|_| ScalaError::InvalidKbmValue {
                field,
                value: tok.to_owned(),
            })?;
            if n > 127 {
                return Err(ScalaError::InvalidKbmValue {
                    field,
                    value: tok.to_owned(),
                });
            }
            Ok(n)
        };

        let map_size_s = next_token(&mut lines, 1)?;
        let map_size: usize = map_size_s
            .parse()
            .map_err(|_| ScalaError::InvalidKbmValue {
                field: "map_size",
                value: map_size_s,
            })?;
        if map_size > 128 {
            return Err(ScalaError::InvalidKbmValue {
                field: "map_size",
                value: map_size.to_string(),
            });
        }

        let first_note = parse_u8_note(&next_token(&mut lines, 2)?, "first_note")?;
        let last_note = parse_u8_note(&next_token(&mut lines, 3)?, "last_note")?;
        let middle_note = parse_u8_note(&next_token(&mut lines, 4)?, "middle_note")?;
        let reference_note = parse_u8_note(&next_token(&mut lines, 5)?, "reference_note")?;

        let ref_freq_s = next_token(&mut lines, 6)?;
        let reference_freq_hz: f64 =
            ref_freq_s
                .parse()
                .map_err(|_| ScalaError::InvalidKbmValue {
                    field: "reference_freq_hz",
                    value: ref_freq_s.clone(),
                })?;
        if !reference_freq_hz.is_finite() || reference_freq_hz <= 0.0 {
            return Err(ScalaError::InvalidKbmValue {
                field: "reference_freq_hz",
                value: ref_freq_s,
            });
        }

        let formal_s = next_token(&mut lines, 7)?;
        let formal_octave_degree: usize =
            formal_s.parse().map_err(|_| ScalaError::InvalidKbmValue {
                field: "formal_octave_degree",
                value: formal_s,
            })?;

        let mut entries = Vec::with_capacity(map_size);
        for line in lines {
            if entries.len() >= map_size {
                break;
            }
            let tok = line.split_whitespace().next().unwrap_or("");
            if tok.eq_ignore_ascii_case("x") {
                entries.push(None);
            } else {
                let deg: usize = tok
                    .parse()
                    .map_err(|_| ScalaError::InvalidKbmEntry(tok.to_owned()))?;
                entries.push(Some(deg));
            }
        }
        while entries.len() < map_size {
            entries.push(None);
        }

        Ok(Self {
            map_size,
            first_note,
            last_note,
            middle_note,
            reference_note,
            reference_freq_hz,
            formal_octave_degree,
            entries,
        })
    }
}

/// Real-time safe, zero-allocation compiled 128-key microtuning table.
///
/// Stored directly on the engine (`ScriptExtras`) and queried on every note
/// start to offset pitch in cents relative to standard 12-TET (A4 = 440 Hz).
#[derive(Clone, Copy, Debug)]
pub struct MicrotuningTable {
    pub active: bool,
    /// Cent offset relative to 12-TET A4=440 Hz for each MIDI key `0..=127`.
    pub cent_offsets: [f32; 128],
    /// Whether each MIDI key is mapped (`false` for `.kbm` `x` unmapped keys).
    pub mapped: [bool; 128],
    /// Reference A4 frequency in Hz (default `440.0`).
    pub reference_a4_hz: f32,
    /// Human-readable scale name / description.
    pub name: InlineText<64>,
}

impl Default for MicrotuningTable {
    fn default() -> Self {
        Self::standard_12tet()
    }
}

impl MicrotuningTable {
    /// Inactive standard 12-TET (A4 = 440 Hz) table.
    #[must_use]
    pub const fn standard_12tet() -> Self {
        Self {
            active: false,
            cent_offsets: [0.0; 128],
            mapped: [true; 128],
            reference_a4_hz: DEFAULT_A4_HZ as f32,
            name: InlineText::empty(),
        }
    }

    /// Compiles a [`ScalaScale`] with an optional [`ScalaMapping`] into an
    /// RT-safe [`MicrotuningTable`].
    #[must_use]
    pub fn compile(scale: &ScalaScale, mapping: Option<&ScalaMapping>) -> Self {
        let default_map = ScalaMapping::default();
        let map = mapping.unwrap_or(&default_map);
        let mut table = Self::standard_12tet();
        table.active = true;
        table.name.set(&scale.description);

        let scale_len = scale.len();
        if scale_len == 0 {
            table.mapped = [false; 128];
            return table;
        }

        let period_keys = if map.map_size == 0 {
            scale_len
        } else {
            map.map_size
        };
        let formal_degree = if map.formal_octave_degree == 0 {
            scale_len
        } else {
            map.formal_octave_degree
        };
        let formal_octave_cents = scale.degree_cents(formal_degree);

        let cents_from_middle = |midi_key: u8| -> Option<f64> {
            let rel = i32::from(midi_key) - i32::from(map.middle_note);
            let period_i32 = i32::try_from(period_keys).ok()?;
            let oct = rel.div_euclid(period_i32);
            let slot = rel.rem_euclid(period_i32) as usize;
            let degree = if map.map_size == 0 {
                slot
            } else {
                (*map.entries.get(slot)?)?
            };
            Some(f64::from(oct) * formal_octave_cents + scale.degree_cents(degree))
        };

        // Determine reference pitch offset relative to `middle_note`.
        let ref_cents_from_middle = cents_from_middle(map.reference_note).unwrap_or_else(|| {
            // If reference note itself is unmapped, fall back to linear degree offset.
            let rel = i32::from(map.reference_note) - i32::from(map.middle_note);
            let n = scale_len as i32;
            let oct = rel.div_euclid(n);
            let deg = rel.rem_euclid(n) as usize;
            f64::from(oct) * formal_octave_cents + scale.degree_cents(deg)
        });

        let first = map.first_note.min(map.last_note);
        let last = map.first_note.max(map.last_note);

        for (idx, (mapped_slot, offset_slot)) in table
            .mapped
            .iter_mut()
            .zip(table.cent_offsets.iter_mut())
            .enumerate()
        {
            let midi = idx as u8;
            if midi < first || midi > last {
                *mapped_slot = false;
                *offset_slot = 0.0;
                continue;
            }
            let Some(c_rel) = cents_from_middle(midi) else {
                *mapped_slot = false;
                *offset_slot = 0.0;
                continue;
            };
            let freq_hz =
                map.reference_freq_hz * 2.0_f64.powf((c_rel - ref_cents_from_middle) / 1200.0);
            let freq_12tet = DEFAULT_A4_HZ * 2.0_f64.powf((f64::from(midi) - 69.0) / 12.0);
            let cent_diff = 1200.0 * (freq_hz / freq_12tet).log2();
            *mapped_slot = true;
            *offset_slot = cent_diff as f32;
        }

        // Compute effective A4 Hz from the compiled table.
        table.reference_a4_hz =
            (DEFAULT_A4_HZ * 2.0_f64.powf(f64::from(table.cent_offsets[69]) / 1200.0)) as f32;
        table
    }

    /// Parses `.scl` and optional `.kbm` text and compiles them directly.
    pub fn from_scala(scl_text: &str, kbm_text: Option<&str>) -> Result<Self, ScalaError> {
        let scale = ScalaScale::parse(scl_text)?;
        let mapping = match kbm_text {
            Some(k) if !k.trim().is_empty() => Some(ScalaMapping::parse(k)?),
            _ => None,
        };
        Ok(Self::compile(&scale, mapping.as_ref()))
    }

    /// Builds a 5-limit Just Intonation table anchored to the global musical
    /// key (`set_global_key`, `0..12` where `0 = C`, `9 = A`) and concert A4 reference.
    #[must_use]
    pub fn just_intonation_for_key(global_key: u8, a4_hz: f64) -> Self {
        // Classic 12-tone 5-limit Just Intonation ratios relative to tonic.
        const JI_RATIOS: [(u64, u64); 12] = [
            (16, 15), // m2
            (9, 8),   // M2
            (6, 5),   // m3
            (5, 4),   // M3
            (4, 3),   // P4
            (45, 32), // A4
            (3, 2),   // P5
            (8, 5),   // m6
            (5, 3),   // M6
            (9, 5),   // m7
            (15, 8),  // M7
            (2, 1),   // P8
        ];
        let cents = JI_RATIOS
            .iter()
            .map(|&(n, d)| 1200.0 * (n as f64 / d as f64).log2())
            .collect();
        let key = global_key % 12;
        let middle_note = 60 + key;
        let tonic_freq = a4_hz * 2.0_f64.powf((f64::from(middle_note) - 69.0) / 12.0);
        let scale = ScalaScale {
            description: format!("5-Limit Just Intonation (key {key})"),
            cents,
        };
        let mapping = ScalaMapping {
            middle_note,
            reference_note: middle_note,
            reference_freq_hz: tonic_freq,
            ..ScalaMapping::default()
        };
        Self::compile(&scale, Some(&mapping))
    }

    /// Resets the table back to inactive standard 12-TET.
    pub fn clear(&mut self) {
        *self = Self::standard_12tet();
    }

    /// Cent offset relative to 12-TET for MIDI `key`. Returns `0.0` when inactive.
    #[must_use]
    pub fn cent_offset(&self, key: u8) -> f32 {
        if !self.active {
            return 0.0;
        }
        self.cent_offsets
            .get(usize::from(key))
            .copied()
            .unwrap_or(0.0)
    }

    /// Semitone offset relative to 12-TET for MIDI `key`. Returns `0.0` when inactive.
    #[must_use]
    pub fn semitone_offset(&self, key: u8) -> f64 {
        f64::from(self.cent_offset(key)) / 100.0
    }

    /// Whether MIDI `key` should sound (`true` when inactive or mapped).
    #[must_use]
    pub fn is_key_mapped(&self, key: u8) -> bool {
        if !self.active {
            return true;
        }
        self.mapped.get(usize::from(key)).copied().unwrap_or(false)
    }

    /// Resulting frequency in Hz for MIDI `key`.
    #[must_use]
    pub fn frequency_hz(&self, key: u8) -> f64 {
        let cents = f64::from(self.cent_offset(key));
        DEFAULT_A4_HZ * 2.0_f64.powf((f64::from(key) - 69.0) / 12.0 + cents / 1200.0)
    }

    #[must_use]
    pub fn name_str(&self) -> &str {
        self.name.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCL_19TET: &str = "\
! 19tet.scl
19-tone equal temperament
 19
!
 63.15789
 126.31579
 189.47368
 252.63158
 315.78947
 378.94737
 442.10526
 505.26316
 568.42105
 631.57895
 694.73684
 757.89474
 821.05263
 884.21053
 947.36842
 1010.52632
 1073.68421
 1136.84211
 2/1
";

    const SCL_JI5: &str = "\
! ji5.scl
5-limit Just Intonation
 12
!
 16/15
 9/8
 6/5
 5/4
 4/3
 45/32
 3/2
 8/5
 5/3
 9/5
 15/8
 2/1
";

    #[test]
    fn parse_19tet_and_verify_step_cents() {
        let table = MicrotuningTable::from_scala(SCL_19TET, None).unwrap();
        assert!(table.active);
        assert_eq!(table.name_str(), "19-tone equal temperament");
        // A4 (69) is reference -> 440.0 Hz (0 cent offset).
        assert!((table.frequency_hz(69) - 440.0).abs() < 0.01);
        // 19 MIDI keys above A4 (key 88) must be exactly one octave up (880 Hz).
        assert!((table.frequency_hz(88) - 880.0).abs() < 0.05);
        // 1 MIDI key above A4 is 63.158 cents (not 100 cents), so -36.84 cents vs 12-TET.
        assert!((table.cent_offset(70) - (-36.842)).abs() < 0.05);
    }

    #[test]
    fn parse_ji_with_kbm_and_unmapped_key() {
        let kbm = "\
! C4 = 261.6256 Hz with C# unmapped
12
0
127
60
60
261.625565
12
0
x
2
3
4
5
6
7
8
9
10
11
";
        let table = MicrotuningTable::from_scala(SCL_JI5, Some(kbm)).unwrap();
        assert!(table.is_key_mapped(60));
        assert!(!table.is_key_mapped(61), "C#4 is explicitly unmapped (x)");
        // E4 (key 64) is pure 5/4 = 386.314 cents -> -13.686 cents vs 12-TET.
        assert!((table.cent_offset(64) - (-13.686)).abs() < 0.05);
        // G4 (key 67) is pure 3/2 = 701.955 cents -> +1.955 cents vs 12-TET.
        assert!((table.cent_offset(67) - 1.955).abs() < 0.05);
    }
}
