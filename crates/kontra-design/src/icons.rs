//! Studio UI icons: 21 standard chrome glyphs backed by the bundled
//! Apache-2.0 Adobe Spectrum 2 icon font (`morf_kit_data::S2Icon`), plus 6
//! audio/library-specific vector symbols via `morf_kit::art`.

use std::f32::consts::PI;

use morf::prelude::*;
use morf_kit::{Ink, Shape, Tone, art};
use morf_kit_controls::s2_glyph;
use morf_kit_data::S2Icon;

use crate::tokens::{resolve_fill, with_kit};

/// The icons KONTRA's chrome displays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Icon {
    Left,
    Right,
    Up,
    Down,
    More,
    Close,
    Sidebar,
    Search,
    Scan,
    Star,
    Grid,
    Cards,
    Unified,
    Separated,
    Folder,
    Menu,
    Warning,
    Grip,
    Piano,
    Clock,
    Filter,
    Plus,
    Midi,
    Output,
    Tune,
    Mixer,
    Lock,
}

impl Icon {
    /// Every icon, for tests and pickers.
    pub const ALL: [Self; 27] = [
        Self::Left,
        Self::Right,
        Self::Up,
        Self::Down,
        Self::More,
        Self::Close,
        Self::Sidebar,
        Self::Search,
        Self::Scan,
        Self::Star,
        Self::Grid,
        Self::Cards,
        Self::Unified,
        Self::Separated,
        Self::Folder,
        Self::Menu,
        Self::Warning,
        Self::Grip,
        Self::Piano,
        Self::Clock,
        Self::Filter,
        Self::Plus,
        Self::Midi,
        Self::Output,
        Self::Tune,
        Self::Mixer,
        Self::Lock,
    ];

    /// Official Apache-2.0 Adobe Spectrum 2 icon equivalent, when one exists.
    /// When `active` is true, stateful glyphs (like `Star`) swap to their filled pair.
    #[must_use]
    pub const fn to_s2(self, active: bool) -> Option<S2Icon> {
        Some(match self {
            Self::Left => S2Icon::ChevronLeft,
            Self::Right => S2Icon::ChevronRight,
            Self::Up => S2Icon::ChevronUp,
            Self::Down => S2Icon::ChevronDown,
            Self::More => S2Icon::More,
            Self::Close => S2Icon::Close,
            Self::Search => S2Icon::Search,
            Self::Scan => S2Icon::Refresh,
            Self::Star if active => S2Icon::StarFilled,
            Self::Star => S2Icon::Star,
            Self::Grid => S2Icon::Grid,
            Self::Unified => S2Icon::Layers,
            Self::Folder => S2Icon::Folder,
            Self::Menu => S2Icon::Menu,
            Self::Warning => S2Icon::Warning,
            Self::Grip => S2Icon::DragHandle,
            Self::Piano => S2Icon::Keyboard,
            Self::Clock => S2Icon::Clock,
            Self::Filter => S2Icon::Filter,
            Self::Plus => S2Icon::Add,
            Self::Output => S2Icon::AudioWave,
            Self::Lock => S2Icon::Lock,
            Self::Sidebar
            | Self::Cards
            | Self::Separated
            | Self::Midi
            | Self::Tune
            | Self::Mixer => return None,
        })
    }

    /// Vector shapes on a 16×16 viewBox for KONTRA-specific symbols that have
    /// no 1:1 Spectrum 2 icon (returns an empty vec for icons backed by [`Self::to_s2`]).
    #[must_use]
    pub fn shapes(self, size: f32) -> Vec<Shape> {
        let u = (size / 16.0).max(1e-3);
        let width = 1.5 * (0.75_f32.max(u) / u);
        let ink = Ink::Tone(Tone::Ink);
        let open = |pts: &[(f32, f32)]| Shape::Line {
            pts: pts.to_vec(),
            width,
            closed: false,
            ink,
            alpha: 1.0,
        };
        let shut = |pts: &[(f32, f32)]| Shape::Line {
            pts: pts.to_vec(),
            width,
            closed: true,
            ink,
            alpha: 1.0,
        };
        let rect = |x: f32, y: f32, w: f32, h: f32| {
            shut(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)])
        };
        let dot = |x: f32, y: f32| Shape::Fill {
            contours: vec![vec![
                (x - 1.0, y - 1.0),
                (x + 1.0, y - 1.0),
                (x + 1.0, y + 1.0),
                (x - 1.0, y + 1.0),
            ]],
            ink,
            alpha: 1.0,
        };
        let circle = |cx: f32, cy: f32, r: f32| {
            let pts: Vec<_> = (0..24)
                .map(|n| {
                    let a = (n as f32) * PI / 12.0;
                    (cx + r * a.cos(), cy + r * a.sin())
                })
                .collect();
            shut(&pts)
        };
        match self {
            Self::Sidebar => vec![rect(2.5, 3.5, 11.0, 9.0), open(&[(6.5, 3.5), (6.5, 12.5)])],
            Self::Cards => [3.0, 9.0].map(|y| rect(2.5, y, 11.0, 4.0)).into(),
            Self::Separated => vec![
                open(&[(2.5, 6.0), (2.5, 3.0), (7.5, 3.0), (7.5, 6.0)]),
                open(&[(8.5, 6.0), (8.5, 3.0), (13.5, 3.0), (13.5, 6.0)]),
                rect(2.5, 6.0, 11.0, 7.0),
            ],
            Self::Midi => vec![
                circle(6.5, 8.0, 4.5),
                dot(4.8, 8.0),
                dot(8.2, 8.0),
                dot(6.5, 6.0),
                open(&[(11.0, 8.0), (14.5, 8.0)]),
            ],
            Self::Tune => vec![
                open(&[(6.0, 2.5), (6.0, 8.5), (10.0, 8.5), (10.0, 2.5)]),
                open(&[(8.0, 8.5), (8.0, 13.5)]),
            ],
            Self::Mixer => [(4.0, 6.0), (8.0, 10.0), (12.0, 5.0)]
                .into_iter()
                .flat_map(|(x, y)| {
                    [
                        open(&[(x, 2.5), (x, 13.5)]),
                        open(&[(x - 1.5, y), (x + 1.5, y)]),
                    ]
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// Renders `icon` at `size` logical pixels in `ink` (Spectrum 2 font glyph when
/// available, otherwise KONTRA vector `art`). When `active` is true, stateful
/// Spectrum 2 glyphs (such as [`Icon::Star`]) switch to their filled pair.
#[must_use]
pub fn glyph(ic: Icon, size: f32, ink: Fill, active: bool) -> El {
    let color = resolve_fill(&ink);
    with_kit(|t| glyph_in(t, ic, size, color, active))
}

/// [`glyph`] in explicit tokens and an exact colour.
pub(crate) fn glyph_in(
    t: &morf_kit::Tokens,
    ic: Icon,
    size: f32,
    color: Color,
    active: bool,
) -> El {
    if let Some(s2) = ic.to_s2(active) {
        return s2_glyph(t, s2, color, size).shrink(0);
    }
    let shapes = ic.shapes(size);
    if t.color.ink == color {
        return art(t, shapes, (16.0, 16.0), (size, size), false).shrink(0);
    }
    let mut owned = t.clone();
    owned.color.ink = color;
    art(&owned, shapes, (16.0, 16.0), (size, size), false).shrink(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_maps_to_spectrum2_or_has_vector_shapes() {
        for ic in Icon::ALL {
            assert!(
                ic.to_s2(false).is_some() || !ic.shapes(12.0).is_empty(),
                "{ic:?} must have either a Spectrum 2 icon or vector shapes"
            );
        }
        assert_eq!(Icon::Star.to_s2(false), Some(S2Icon::Star));
        assert_eq!(Icon::Star.to_s2(true), Some(S2Icon::StarFilled));
    }
}
