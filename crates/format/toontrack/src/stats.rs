//! `Sounds/soundstats` (F5): the library's list of playable takes.
//!
//! - Line 1: quoted column names: the mic channels (22 in SL-Avatar, a
//!   stereo pair as `Oh`, `OhR`), then names starting `_` (`_intensity`,
//!   `_pack0`, `_loop`) that describe the row's extra columns.
//! - Then per hit layer a quoted name with its layer letter
//!   (`"KD01_01_FK_FH_R_A"`), followed by one row per round robin:
//!   `rr intensity`, then per mic its length in frames (0: the take is not
//!   on that channel, or is the right half of a stereo take), its peak, and
//!   two more per-mic figures we do not read; some rows end with two more
//!   numbers (`_pack0`, `_loop`).
//! - A line starting `#` is commented out: SL-Avatar comments out one layer
//!   whose takes are still in the banks, so this file, not the banks,
//!   decides which takes play.

use std::fmt;

/// One round robin of a hit layer.
#[derive(Clone, Debug, PartialEq)]
pub struct StatTake {
    /// From 1.
    pub rr: u8,
    /// The take's loudness, 0..=1: what velocity layers are ordered and
    /// spaced by.
    pub intensity: f32,
    /// Frames per mic column; 0 where the take is absent.
    pub lengths: Vec<u32>,
}

/// One layer of a hit.
#[derive(Clone, Debug, PartialEq)]
pub struct StatLayer {
    /// The hit, as banks name it (`KD01_01_FK_FH_R`).
    pub hit: String,
    pub layer: u8,
    pub takes: Vec<StatTake>,
}

/// The parsed file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    /// The mic columns.
    pub mics: Vec<String>,
    pub layers: Vec<StatLayer>,
}

impl Stats {
    /// The layers of `hit`, in file order.
    pub fn layers_of<'a>(&'a self, hit: &'a str) -> impl Iterator<Item = &'a StatLayer> + 'a {
        self.layers.iter().filter(move |l| l.hit == hit)
    }
}

/// A row or name the grammar does not allow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsError {
    pub line: usize,
    pub what: &'static str,
}

impl fmt::Display for StatsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "soundstats line {}: {}", self.line, self.what)
    }
}

impl std::error::Error for StatsError {}

/// Parses a `soundstats` file.
///
/// # Errors
/// A [`StatsError`] for a row before any name, a short row, a name without
/// a layer letter, or a bad number.
pub fn parse(text: &str) -> Result<Stats, StatsError> {
    let mut lines = (1..).zip(text.lines());
    let mics = lines
        .next()
        .map(|(_, l)| {
            l.split('"')
                .skip(1)
                .step_by(2)
                .filter(|n| !n.starts_with('_'))
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let mut stats = Stats {
        mics,
        layers: Vec::new(),
    };
    let mut skipping = false;
    for (no, line) in lines {
        let line = line.trim();
        let err = |what| StatsError { line: no, what };
        if line.is_empty() {
            continue;
        }
        if let Some(commented) = line.strip_prefix('#') {
            // A commented name drops its rows too, commented or not.
            skipping |= commented.starts_with('"');
            continue;
        }
        if let Some(name) = line.strip_prefix('"') {
            let name = name.trim_end_matches('"');
            let (hit, letter) = name.rsplit_once('_').ok_or(err("hit name without layer"))?;
            let &[layer] = letter.as_bytes() else {
                return Err(err("layer is not one letter"));
            };
            stats.layers.push(StatLayer {
                hit: hit.to_owned(),
                layer,
                takes: Vec::new(),
            });
            skipping = false;
            continue;
        }
        if skipping {
            continue;
        }
        let n = stats.mics.len();
        // Only the first mic columns carry lengths. Avoid tokenising and
        // allocating the remaining peak and analysis columns for each take.
        let mut values = line.split_ascii_whitespace();
        let mut num = || {
            values
                .next()
                .ok_or(err("row shorter than its mic columns"))
                .map(|v| v.parse::<f64>().ok())
        };
        let rr = num()?
            .and_then(|v| u8::try_from(v as i64).ok())
            .ok_or(err("bad round robin"))?;
        let intensity = num()?.ok_or(err("bad intensity"))? as f32;
        let mut lengths = Vec::with_capacity(n);
        for _ in 0..n {
            lengths.push(num()?.ok_or(err("bad length"))?.max(0.0) as u32);
        }
        stats
            .layers
            .last_mut()
            .ok_or(err("row before any hit name"))?
            .takes
            .push(StatTake {
                rr,
                intensity,
                lengths,
            });
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_rows_and_comments() {
        let text = "\"Kick\" \"Oh\" \"OhR\" \"_intensity\" \"_pack0\" \"_loop\"\n\
            \"KD01_01_FK_FH_R_A\"\n1 0.05 100 300 0 1 2 3 4 5 6 7 8 9\n2 0.06 110 310 0 1 2 3 4 5 6 7 8 9 0 -1\n\
            #\"KD01_01_FK_FH_R_B\"\n#1 0.1 1 1 0\n1 0.1 1 1 0 0 0 0 0 0 0 0 0 0\n\
            \"KD01_01_FK_FH_R_C\"\n1 0.2 120 320 0 0 0 0 0 0 0 0 0 0\n";
        let s = parse(text).unwrap();
        assert_eq!(s.mics, ["Kick", "Oh", "OhR"]);
        let got: Vec<_> = s
            .layers_of("KD01_01_FK_FH_R")
            .map(|l| {
                (
                    l.layer,
                    l.takes
                        .iter()
                        .map(|t| (t.rr, t.lengths[1]))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [(b'A', vec![(1, 300), (2, 310)]), (b'C', vec![(1, 320)])]
        );
    }

    #[test]
    fn a_short_row_names_its_line() {
        let e = parse("\"Kick\" \"Oh\"\n\"X_A\"\n1 0.1 5\n").unwrap_err();
        assert_eq!(e.line, 3);
    }
}
