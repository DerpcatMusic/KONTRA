//! Shared color parsing helpers for all KONTRA instrument face builders.
//!
//! Consolidates CSS/JUCE named colors, `#`/`0x`/bare `RRGGBB` and `AARRGGBB`
//! hex strings, Lua decimal ARGB integers, and KSP packed `i32` colors.

use kontra_ui_model as ui;

fn argb_to_rgba(argb: u32) -> ui::Rgba {
    ui::Rgba {
        a: (argb >> 24) as u8,
        ..ui::Rgba::rgb(argb & 0xFF_FFFF)
    }
}

const NAMED_COLORS: &[(&str, u32)] = &[
    ("black", 0xFF00_0000),
    ("white", 0xFFFF_FFFF),
    ("red", 0xFFFF_0000),
    ("darkred", 0xFF8B_0000),
    ("green", 0xFF00_FF00),
    ("darkgreen", 0xFF00_6400),
    ("blue", 0xFF00_00FF),
    ("darkblue", 0xFF00_008B),
    ("yellow", 0xFFFF_FF00),
    ("orange", 0xFFFF_A500),
    ("cyan", 0xFF00_FFFF),
    ("magenta", 0xFFFF_00FF),
    ("purple", 0xFF80_0080),
    ("grey", 0xFF80_8080),
    ("gray", 0xFF80_8080),
    ("darkgrey", 0xFF40_4040),
    ("darkgray", 0xFF40_4040),
    ("lightgrey", 0xFFD3_D3D3),
    ("lightgray", 0xFFD3_D3D3),
    ("transparent", 0x0000_0000),
    ("none", 0x0000_0000),
];

fn named_argb(s: &str) -> Option<u32> {
    if !(3..=11).contains(&s.len()) || !s.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    NAMED_COLORS
        .iter()
        .find(|&&(name, _)| s.eq_ignore_ascii_case(name))
        .map(|&(_, argb)| argb)
}

fn strip_hex_prefix(s: &str) -> Option<&str> {
    s.strip_prefix('#')
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))
}

fn parse_hex_digits(hex: &str) -> Option<ui::Rgba> {
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok().map(ui::Rgba::rgb),
        8 => u32::from_str_radix(hex, 16).ok().map(argb_to_rgba),
        _ => None,
    }
}

/// Parses a named color or `RRGGBB`/`AARRGGBB` hex color (with optional `#` or `0x` prefix).
#[must_use]
pub fn parse_color(raw: &str) -> Option<ui::Rgba> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(argb) = named_argb(s) {
        return Some(argb_to_rgba(argb));
    }
    let hex = strip_hex_prefix(s).unwrap_or(s);
    parse_hex_digits(hex)
}

/// Parses a prefixed hex color (`#RRGGBB`, `#AARRGGBB`, `0xRRGGBB`, `0xAARRGGBB`)
/// or a named CSS color. Rejects unprefixed bare strings unless named.
#[must_use]
pub fn parse_color_prefixed(raw: &str) -> Option<ui::Rgba> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(argb) = named_argb(s) {
        return Some(argb_to_rgba(argb));
    }
    let hex = strip_hex_prefix(s)?;
    let v = u32::from_str_radix(hex, 16).ok()?;
    if hex.len() == 8 {
        Some(argb_to_rgba(v))
    } else {
        Some(ui::Rgba::rgb(v & 0xFF_FFFF))
    }
}

/// Parses a named color, hex (`RRGGBB`/`AARRGGBB` with optional `#`/`0x`),
/// or a 32-bit decimal ARGB integer stringified from Lua (e.g. `"4279901988"`).
#[must_use]
pub fn parse_color_with_decimal(raw: &str) -> Option<ui::Rgba> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(c) = parse_color(s) {
        return Some(c);
    }
    if strip_hex_prefix(s).is_none()
        && let Ok(n) = s.parse::<u32>()
    {
        return if n <= 0xFF_FFFF {
            Some(ui::Rgba::rgb(n))
        } else {
            Some(argb_to_rgba(n))
        };
    }
    None
}

/// Decodes a KSP packed color (`0xRRGGBB`, or `0xAARRGGBB` when the top byte is non-zero).
#[must_use]
pub const fn from_ksp_argb(v: i32) -> ui::Rgba {
    let v = v as u32;
    let a = (v >> 24) as u8;
    ui::Rgba {
        a: if a == 0 { 255 } else { a },
        ..ui::Rgba::rgb(v & 0xFF_FFFF)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_named_hex_prefixed_decimal_and_ksp() {
        assert_eq!(parse_color("white"), Some(ui::Rgba::rgb(0xFF_FFFF)));
        assert_eq!(
            parse_color("transparent"),
            Some(ui::Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 0
            })
        );
        assert_eq!(parse_color("#112233"), Some(ui::Rgba::rgb(0x11_2233)));
        assert_eq!(parse_color("0x445566"), Some(ui::Rgba::rgb(0x44_5566)));
        assert_eq!(
            parse_color("80112233"),
            Some(ui::Rgba {
                r: 0x11,
                g: 0x22,
                b: 0x33,
                a: 0x80
            })
        );
        assert_eq!(parse_color_prefixed("112233"), None);
        assert_eq!(
            parse_color_prefixed("#112233"),
            Some(ui::Rgba::rgb(0x11_2233))
        );
        assert_eq!(
            parse_color_with_decimal("4279901988"),
            Some(ui::Rgba::rgb(0x1a_1f24))
        );
        assert_eq!(from_ksp_argb(0x0012_3456), ui::Rgba::rgb(0x12_3456));
        assert_eq!(
            from_ksp_argb(0x8012_3456_u32 as i32),
            ui::Rgba {
                r: 0x12,
                g: 0x34,
                b: 0x56,
                a: 0x80
            }
        );
    }
}
