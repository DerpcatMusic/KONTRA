//! Kontakt's predefined names: constants with a value, and catalog names
//! scripts use only by identity (symbols, numbered per script from [`SYMBOL_BASE`]).

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// First symbol value. Symbols are opaque: the host maps them back by name.
pub const SYMBOL_BASE: i32 = 0x0100_0000;
/// The first UI control's id; controls are numbered in declaration order.
pub const FIRST_UI_ID: i32 = 32768;

/// The value of a predefined integer constant.
pub fn int(name: &str) -> Option<i32> {
    match name {
        "$EVENT_PAR_MPE_PITCH" => return Some(kontra_vm::event::MPE_PITCH),
        "$EVENT_PAR_MPE_PRESSURE" => return Some(kontra_vm::event::MPE_PRESSURE),
        "$EVENT_PAR_MPE_SLIDE" => return Some(kontra_vm::event::MPE_SLIDE),
        "$EVENT_PAR_VOL" => return Some(kontra_vm::event::VOLUME),
        "$EVENT_PAR_MIDI_CHANNNEL" => return Some(kontra_vm::event::MIDI_CHANNEL),
        "$CONTROL_PAR_KEY" => return Some(kontra_vm::control::KEY),
        "$CONTROL_PAR_WAVETABLE" => return Some(kontra_vm::control::WAVETABLE),
        _ => {}
    }
    static TABLE: OnceLock<HashMap<&'static str, i32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        include_str!("../data/constants.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let (name, value) = l.split_once('\t')?;
                Some((name, value.parse().ok()?))
            })
            .collect()
    });
    table.get(name).copied()
}

pub fn real(name: &str) -> Option<f64> {
    match name {
        "~NI_MATH_PI" => Some(std::f64::consts::PI),
        "~NI_MATH_E" => Some(std::f64::consts::E),
        // What a failed detection reads (Kontakt 8.13, conformance units real_const_detect_*).
        "~NI_DETECT_TEMPO_INVALID" => Some(-1.0),
        "~NI_DETECT_PITCH_INVALID"
        | "~NI_DETECT_LOUDNESS_INVALID"
        | "~NI_DETECT_PEAK_INVALID"
        | "~NI_DETECT_RMS_INVALID" => Some(1_000_000.0),
        _ => None,
    }
}

/// Whether `name` is in Kontakt's catalog of predefined names. Digit runs
/// match `#`, so numbered families (`$ENGINE_PAR_SENDLEVEL_3`) match one entry.
pub fn is_catalog(name: &str) -> bool {
    if matches!(name, "$CONTROL_PAR_KEY" | "$CONTROL_PAR_WAVETABLE") {
        return true;
    }
    static CATALOG: OnceLock<HashSet<&'static str>> = OnceLock::new();
    let catalog = CATALOG.get_or_init(|| {
        include_str!("../data/vendor_constants.txt")
            .lines()
            .collect()
    });
    let mut stack_buf = [0u8; 128];
    if name.is_ascii() && name.len() <= stack_buf.len() {
        let mut len = 0usize;
        let mut digits = false;
        for &b in name.as_bytes() {
            if !b.is_ascii_digit() {
                if let Some(slot) = stack_buf.get_mut(len) {
                    *slot = b;
                    len += 1;
                }
            } else if !digits && let Some(slot) = stack_buf.get_mut(len) {
                *slot = b'#';
                len += 1;
            }
            digits = b.is_ascii_digit();
        }
        if let Some(key) = stack_buf
            .get(..len)
            .and_then(|s| std::str::from_utf8(s).ok())
        {
            return catalog.contains(key);
        }
    }
    let mut key = String::with_capacity(name.len());
    let mut digits = false;
    for c in name.chars() {
        if !c.is_ascii_digit() {
            key.push(c);
        } else if !digits {
            key.push('#');
        }
        digits = c.is_ascii_digit();
    }
    catalog.contains(key.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_catalog() {
        assert_eq!(int("$EVENT_PAR_TUNE"), Some(6));
        assert_eq!(int("$MARK_3"), Some(8));
        assert_eq!(int("$EFFECT_TYPE_NONE"), Some(0));
        assert_eq!(int("$ENGINE_PAR_VOLUME"), None);
        assert!(is_catalog("$ENGINE_PAR_VOLUME"));
        assert!(is_catalog("$CONTROL_PAR_VALUE"));
        assert!(!is_catalog("$MY_OWN_THING"));
    }

    /// KONTRA knows only names Kontakt 8.13.1 knows: every catalog and
    /// constants.tsv name is in the binary's own name list (`#` any digits).
    #[test]
    fn every_known_name_is_kontakts() {
        let names: HashSet<&str> = include_str!("../data/kontakt-8.13.1-names.txt")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect();
        let tsv = include_str!("../data/constants.tsv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .filter_map(|l| l.split('\t').next());
        let catalog = include_str!("../data/vendor_constants.txt").lines();
        let unknown: Vec<&str> = tsv
            .chain(catalog)
            .filter(|n| !n.is_empty() && !n.starts_with('#'))
            .filter(|n| {
                let bare = n.trim_start_matches(['$', '%', '~', '@', '!']);
                let (head, tail) = bare.split_once('#').unwrap_or((bare, ""));
                !names.iter().any(|k| {
                    k.strip_prefix(head)
                        .is_some_and(|rest| match bare.contains('#') {
                            false => rest.is_empty(),
                            true => {
                                let digits = rest.trim_start_matches(|c: char| c.is_ascii_digit());
                                digits.len() < rest.len() && digits == tail
                            }
                        })
                })
            })
            .collect();
        assert!(unknown.is_empty(), "not in Kontakt 8.13.1: {unknown:?}");
    }
}
