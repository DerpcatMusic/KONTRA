//! The chrome spaces, sizes and sets type from the theme's tokens
//! (`kontra_ui::theme`: HAIR, NOTCH, MARK, TIGHT, SPACE, INSET, TEXT, SMALL,
//! CONTROL…), never a bare pixel count at a call site. `TIGHT * 0.5` scales a
//! token and passes; `.gap(4)` or `.pad((2., 5.))` fails. `0` (no space) and
//! anything naming a value (`Len::Pct(100.)`) pass. Code after `#[cfg(test)]`
//! in a file is not checked.

use std::path::Path;

use kontra_design::ui::{Plane, dialog, menu, region};
use kontra_design::{Look, LookSet};
use morf::prelude::{Color, El, Input, row};
use morf::theme::contrast::{AA_TEXT, contrast_ratio};
use morf_kit::testing::{Bench, pixel};
use morf_kit::{Role, Skin, Tone};

/// Calls whose arguments are spacing, sizes, corners or type.
const CALLS: [&str; 16] = [
    ".gap(",
    ".line_gap(",
    ".pad(",
    ".radius(",
    ".text_size(",
    ".w(",
    ".h(",
    ".square(",
    ".min_w(",
    ".min_h(",
    ".max_size(",
    ".min_size(",
    ".value_reserve(",
    ".stroke_width(",
    "block(",
    "edges(",
];

/// The text between `open`'s parenthesis and its match.
fn argument(s: &str) -> &str {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' if depth == 0 => return &s[..i],
            ')' => depth -= 1,
            _ => {}
        }
    }
    s
}

/// The argument split at its top-level commas, tuple parentheses unwrapped.
fn parts(arg: &str) -> Vec<String> {
    let arg = arg.trim();
    let arg = arg
        .strip_prefix('(')
        .and_then(|a| a.strip_suffix(')'))
        .unwrap_or(arg);
    let (mut out, mut depth, mut start) = (Vec::new(), 0, 0);
    for (i, c) in arg.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(arg[start..i].trim().to_owned());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(arg[start..].trim().to_owned());
    out
}

/// A pixel count: digits alone, not zero.
fn literal(part: &str) -> bool {
    let bare = part.trim_end_matches(['.', '0']).trim_end_matches('.');
    !part.is_empty()
        && part
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '_')
        && part.chars().any(|c| c.is_ascii_digit() && c != '0')
        && !bare.is_empty()
}

fn scan(dir: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan(&path, found);
            continue;
        }
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        for (n, line) in code.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for call in CALLS {
                for (at, _) in line.match_indices(call) {
                    // `block(` as a whole word, not `unblock(`.
                    let before = line[..at].chars().next_back();
                    if !call.starts_with('.')
                        && before.is_some_and(|c| c.is_alphanumeric() || c == '_')
                    {
                        continue;
                    }
                    let arg = argument(&line[at + call.len()..]);
                    if parts(arg).iter().any(|p| literal(p)) {
                        found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                    }
                }
            }
        }
    }
}

#[test]
fn the_chrome_takes_its_spacing_from_tokens() {
    let mut found = Vec::new();
    scan(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(
        found.is_empty(),
        "pixel literals at call sites; use a theme token (HAIR, NOTCH, MARK, TIGHT, SPACE, INSET, TEXT…):\n{}",
        found.join("\n")
    );
}

const FORBIDDEN_RAW_DRAW: [&str; 9] = [
    "canvas(",
    "Draw::",
    "Path::",
    "Paint::",
    "Color::oklch(",
    "Color::from_rgb",
    "Color::srgb",
    "srgb(",
    "srgba(",
];

fn scan_raw(dir: &Path, found: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_raw(&path, found);
            continue;
        }
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        for (n, line) in code.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            // Google Sans Flex has no arrow glyph: outside Geist Mono it draws as a gap.
            if line.contains('→') && !line.contains("mono(") {
                found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
            }
            for pat in FORBIDDEN_RAW_DRAW {
                for (at, _) in line.match_indices(pat) {
                    let before = line[..at].chars().next_back();
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':') {
                        continue;
                    }
                    found.push(format!("{}:{}: {}", path.display(), n + 1, line.trim()));
                }
            }
        }
    }
}

#[test]
fn the_editor_uses_kit_and_design_tokens_not_raw_draw_or_colour_literals() {
    let mut found = Vec::new();
    scan_raw(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(
        found.is_empty(),
        "raw drawing or colour literals found in kontra-ui/src (move to kontra-design or kit):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_guard_tells_literals_from_tokens() {
    let hits = |line: &str| {
        CALLS.iter().any(|call| {
            line.match_indices(call).any(|(at, _)| {
                parts(argument(&line[at + call.len()..]))
                    .iter()
                    .any(|p| literal(p))
            })
        })
    };
    assert!(hits("row.gap(4)"));
    assert!(hits("x.pad((2., 5.))"));
    assert!(hits("block(3, Len::Pct(100.))"));
    assert!(!hits("row.gap(TIGHT * 0.5)"));
    assert!(!hits("x.min_w(0)"));
    assert!(!hits("block(Len::Pct(100.), HAIR)"));
}

/// Lightness and hex of every plane in the default look.
const LADDER: [(Plane, f32, u8); 8] = [
    (Plane::Stage, 0.178, 0x11),
    (Plane::Well, 0.201, 0x16),
    (Plane::Sidebar, 0.226, 0x1c),
    (Plane::Panel, 0.269, 0x26),
    (Plane::Modal, 0.269, 0x26),
    (Plane::Shell, 0.293, 0x2c),
    (Plane::Popup, 0.305, 0x2f),
    (Plane::Control, 0.329, 0x35),
];

#[test]
fn graphite_has_eight_neutral_planes_a_steel_accent_and_an_opaque_seam() {
    let t = Look::GRAPHITE.kit();
    let grey = |c: Color, l: f32| (c.0.l - l).abs() < 0.0005 && c.0.c < 0.001 && c.0.a == 1.0;
    for (plane, l, hex) in LADDER {
        let c = plane.color(&t);
        assert!(grey(c, l), "{plane:?} is {c:?}, not {l}");
        assert!(close(c.to_srgb_rgba8(), [hex, hex, hex, 255]), "{plane:?}");
    }
    let c = &t.color;
    assert!(
        c.audit_wcag().is_ok(),
        "final emitted Palette must pass WCAG audit: {:?}",
        c.audit_wcag()
    );
    assert!(grey(c.accent, 0.74) && grey(c.ink, 0.92) && grey(c.dim, 0.72));
    assert!(
        (c.hairline.0.l - 0.34).abs() < 0.005 && c.hairline.0.c < 0.001,
        "a seam stays neutral at 0.34 lightness: {:?}",
        c.hairline
    );
    // The kit's own tones follow the strictly monotonic MORF 5-plane ladder over KONTRA's planes.
    for (tone, plane) in [
        (Tone::Well, Plane::Well),
        (Tone::Surface, Plane::Panel),
        (Tone::Raised, Plane::Popup),
    ] {
        assert_eq!(t.tone(tone), plane.color(&t), "{tone:?}");
    }
    assert!(menu(&t).color.audit_wcag().is_ok());
    assert!(dialog(&t).color.audit_wcag().is_ok());
    assert_eq!(menu(&t).tone(Tone::Overlay), t.tone(Tone::Overlay));
    assert_eq!(dialog(&t).tone(Tone::Overlay), t.tone(Tone::Overlay));
}

/// Every look on offer, and grounds a user may pick: black, middle grey, light and white.
fn looks() -> impl Iterator<Item = Look> {
    let grounds = [0.0, 0.5, 0.7, 0.92, 1.0].map(|l| Look {
        ground: Color::oklch(l, 0.01, 240.0),
        ..Look::GRAPHITE
    });
    let presets = Look::PRESETS.map(|(_, look)| look);
    presets.into_iter().chain([Look::ORIGINAL]).chain(grounds)
}

#[test]
fn text_reads_on_every_plane_and_the_planes_keep_their_order_on_any_ground() {
    for look in looks() {
        let t = look.kit();
        assert_eq!(t.color.dim, look.palette_for(LookSet::Kontra).secondary);
        let stage = Plane::Stage.color(&t);
        let light = stage.0.l > t.color.ink.0.l;
        assert!(
            t.color.audit_wcag().is_ok(),
            "{look:?}: final emitted Palette failed WCAG audit: {:?}",
            t.color.audit_wcag()
        );
        for plane in Plane::ALL {
            let c = plane.color(&t);
            for tone in [Tone::Ink, Tone::Dim, Tone::Danger] {
                let ratio = contrast_ratio(t.tone(tone), c);
                assert!(ratio >= AA_TEXT, "{look:?}: {tone:?} {ratio} on {plane:?}");
            }
            let climbed = (c.0.l - stage.0.l) * if light { -1.0 } else { 1.0 };
            assert!((climbed - plane.lift()).abs() < 0.001, "{look:?} {plane:?}");
        }
    }
}

/// The renderer and `Color` both round to 8 bits, so they may differ by one level.
fn close(a: [u8; 4], b: [u8; 4]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 1)
}

/// What `el` shows at its middle.
fn painted(el: El) -> [u8; 4] {
    let mut bench = Bench::new((40.0, 40.0));
    Look::GRAPHITE.sync(&mut bench.ui);
    let mut el = Some(el);
    bench.frame(Input::default(), &mut |_| {
        el.take().unwrap_or_else(|| row([])).w(40.0).h(40.0)
    });
    pixel(&bench.render(1.0), 20.0, 20.0)
}

#[test]
fn a_region_has_its_own_plane_at_any_depth() {
    let t = Look::GRAPHITE.kit();
    let fill = || row([]).grow(1.0);
    for plane in Plane::ALL {
        let want = plane.color(&t).to_srgb_rgba8();
        for outer in Plane::ALL {
            let nested = region(&t, outer, region(&t, plane, fill()).grow(1.0));
            assert!(close(painted(nested), want), "{plane:?} in {outer:?}");
        }
        let same = region(&t, plane, region(&t, plane, fill()).grow(1.0));
        assert!(close(painted(same), want), "{plane:?} in itself");
        // A relative kit surface inside cannot climb with depth either.
        let group = || Skin::new(Role::Group).apply(&t, fill()).grow(1.0);
        let one = painted(region(&t, plane, group()));
        let two = painted(region(&t, plane, region(&t, plane, group()).grow(1.0)));
        assert_eq!(one, two, "a kit group drifts in {plane:?}");
    }
}
