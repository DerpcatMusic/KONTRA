//! The keybed as a KSP script colours it (`set_key_color`), in the colours
//! Kontakt 8 draws: measured on its own keyboard with a probe that coloured
//! one key per `$KEY_COLOR_*` (oracle, 2026-10-29,
//! scratch/laneJ/keys/keys{,2}.png).

use kontra_engine::Key;
use kontra_ui_model::Rgba;

/// A white key's colour by `$KEY_COLOR_*` value; `None` entries are handled
/// explicitly in [`color`] (NONE 0, WHITE 1, BLACK 7, INACTIVE 20).
const WHITE_KEY: [Option<u32>; 21] = [
    None,
    None,
    Some(0xDACD81), // WARM_YELLOW
    Some(0xB6DA81), // LIME
    Some(0xDA918F), // RED
    Some(0x95B0DA), // BLUE
    Some(0x81D2D2), // CYAN
    None,           // BLACK
    Some(0xDAA491), // ORANGE
    Some(0xD9B285), // LIGHT_ORANGE
    Some(0xDADA81), // YELLOW
    Some(0x98DA98), // GREEN
    Some(0x81D2B6), // MINT
    Some(0x81C7DA), // TURQUOISE
    Some(0xAAA3DA), // PLUM
    Some(0xBEA2DA), // VIOLET
    Some(0xCD9CDA), // PURPLE
    Some(0xDA98D4), // MAGENTA
    Some(0xDA93A9), // FUCHSIA
    Some(0x81C7DA), // DEFAULT: Kontakt's mapped-key blue
    None,           // INACTIVE
];

/// `$KEY_COLOR_WHITE`.
const WHITE: i32 = 1;
/// `$KEY_COLOR_BLACK`.
const BLACK: i32 = 7;
/// `$KEY_COLOR_INACTIVE`.
const INACTIVE: i32 = 20;

/// A black key draws its colour 98 darker in every channel (measured on
/// all 15 colours, within 1).
const BLACK_KEY_DARKER: u8 = 98;

/// The keys the script coloured and the colour each draws, by note.
pub(crate) fn keybed(keys: &[Key]) -> Vec<(u8, Rgba)> {
    (0u8..)
        .zip(keys)
        .filter_map(|(note, key)| Some((note, color(note, key.color)?)))
        .collect()
}

/// Zero-allocation equality check against a previously built [`keybed`] slice.
pub(crate) fn keybed_eq(keys: &[Key], current: &[(u8, Rgba)]) -> bool {
    (0u8..)
        .zip(keys)
        .filter_map(|(note, key)| Some((note, color(note, key.color)?)))
        .eq(current.iter().copied())
}

/// With `support` on (`set_key_pressed_support`), the keys the scripts
/// press, which the keyboard shows instead of the keys played.
pub(crate) fn pressed(keys: &[Key], support: bool) -> Option<Vec<u8>> {
    support.then(|| {
        (0u8..)
            .zip(keys)
            .filter(|(_, k)| k.pressed)
            .map(|(n, _)| n)
            .collect()
    })
}

/// Zero-allocation equality check against a previously built [`pressed`] state.
pub(crate) fn pressed_eq(keys: &[Key], support: bool, current: Option<&[u8]>) -> bool {
    match (support, current) {
        (false, None) => true,
        (true, Some(cur)) => (0u8..)
            .zip(keys)
            .filter(|(_, k)| k.pressed)
            .map(|(n, _)| n)
            .eq(cur.iter().copied()),
        _ => false,
    }
}

/// The keys the script named (`set_key_name`), by note.
pub(crate) fn names(keys: &[Key]) -> Vec<(u8, String)> {
    (0u8..)
        .zip(keys)
        .filter(|(_, key)| !key.name.as_str().is_empty())
        .map(|(note, key)| (note, key.name.as_str().to_owned()))
        .collect()
}

/// Zero-allocation equality check against a previously built [`names`] slice.
pub(crate) fn names_eq(keys: &[Key], current: &[(u8, String)]) -> bool {
    (0u8..)
        .zip(keys)
        .filter(|(_, key)| !key.name.as_str().is_empty())
        .map(|(note, key)| (note, key.name.as_str()))
        .eq(current.iter().map(|(n, s)| (*n, s.as_str())))
}

fn color(note: u8, value: i32) -> Option<Rgba> {
    let black_key = matches!(note % 12, 1 | 3 | 6 | 8 | 10);
    match value {
        WHITE => {
            // Explicit neutral playable key (overrides mapped/default tint).
            return Some(Rgba::rgb(if black_key { 0x292929 } else { 0xEAEAEA }));
        }
        BLACK => {
            // Inverted: a white key draws black, a black key white.
            return Some(Rgba::rgb(if black_key { 0xC6C6C6 } else { 0x2D2D2D }));
        }
        INACTIVE => {
            // Transparent black signals an unplayable/inactive key (`declared = false`).
            return Some(Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0,
            });
        }
        _ => {}
    }
    let white = Rgba::rgb((*WHITE_KEY.get(usize::try_from(value).ok()?)?)?);
    let dark = |c: u8| c.saturating_sub(BLACK_KEY_DARKER);
    Some(if black_key {
        Rgba {
            r: dark(white.r),
            g: dark(white.g),
            b: dark(white.b),
            a: white.a,
        }
    } else {
        white
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kontakt 8's keyboard pixels for the probe's keys.
    #[test]
    fn script_key_colours_match_kontakt() {
        let rgb = |c: Rgba| (c.r, c.g, c.b);
        assert_eq!(
            color(40, 4).map(rgb),
            Some((218, 145, 143)),
            "red, white key"
        );
        assert_eq!(
            color(66, 4).map(rgb),
            Some((120, 47, 45)),
            "red, black key: 46 measured"
        );
        assert_eq!(
            color(39, 3).map(rgb),
            Some((84, 120, 31)),
            "lime, black key"
        );
        assert_eq!(
            color(55, 19).map(rgb),
            Some((129, 199, 218)),
            "default blue"
        );
        assert_eq!(
            color(43, 7).map(rgb),
            Some((45, 45, 45)),
            "black on a white key"
        );
        assert_eq!(color(38, 0), None, "none");
        assert_eq!(
            color(56, 20),
            Some(Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0
            }),
            "inactive emits transparent black (declared unplayable)"
        );
        assert_eq!(
            color(40, 1).map(rgb),
            Some((0xEA, 0xEA, 0xEA)),
            "white on a white key"
        );
        assert_eq!(
            color(41, 1).map(rgb),
            Some((0xEA, 0xEA, 0xEA)),
            "white on F (white key)"
        );
        assert_eq!(
            color(42, 1).map(rgb),
            Some((0x29, 0x29, 0x29)),
            "white on F# (black key)"
        );
        assert_eq!(color(56, 99), None, "out of range");
    }

    #[test]
    fn inactive_and_white_are_distinct_from_none_for_both_key_types() {
        for note in [60u8, 61u8] {
            assert_eq!(color(note, 0), None, "NONE");
            let inactive = color(note, 20).expect("INACTIVE must emit declared-unplayable");
            assert_eq!(
                (inactive.r, inactive.g, inactive.b, inactive.a),
                (0, 0, 0, 0)
            );
            let white = color(note, 1).expect("WHITE must emit explicit neutral key");
            assert_eq!(white.a, 255);
            assert_ne!(
                color(note, 1),
                color(note, 7),
                "WHITE must differ from BLACK"
            );
        }
    }
}
