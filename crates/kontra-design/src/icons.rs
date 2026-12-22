//! Line icons on a 16-unit square: crisp vector art via `morf_kit::art`
//! in token inks, matching pre-MORF-2 KONTRA geometry.

use std::f32::consts::PI;

use morf::prelude::*;
use morf_kit::{Ink, Shape, Tone, art};

use crate::tokens::{kit_with_ink, resolve_fill};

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
    pub const ALL: [Self; 26] = [
        Self::Left,
        Self::Right,
        Self::Up,
        Self::Down,
        Self::More,
        Self::Close,
        Self::Sidebar,
        Self::Search,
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

    /// Vector shapes on a 16×16 viewBox for `self`.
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
            Self::Left => vec![open(&[(10.0, 4.0), (6.0, 8.0), (10.0, 12.0)])],
            Self::Right => vec![open(&[(6.0, 4.0), (10.0, 8.0), (6.0, 12.0)])],
            Self::Up => vec![open(&[(4.0, 10.0), (8.0, 6.0), (12.0, 10.0)])],
            Self::Down => vec![open(&[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)])],
            Self::More => [3.5, 8.0, 12.5].map(|x| dot(x, 8.0)).into(),
            Self::Close => vec![
                open(&[(4.5, 4.5), (11.5, 11.5)]),
                open(&[(11.5, 4.5), (4.5, 11.5)]),
            ],
            Self::Sidebar => vec![rect(2.5, 3.5, 11.0, 9.0), open(&[(6.5, 3.5), (6.5, 12.5)])],
            Self::Search => vec![circle(7.0, 7.0, 4.0), open(&[(10.0, 10.0), (13.5, 13.5)])],
            Self::Star => {
                let pts: Vec<_> = (0..10)
                    .map(|n| {
                        let (r, a) = (
                            if n % 2 == 0 { 6.0 } else { 2.6 },
                            -PI / 2.0 + (n as f32) * PI / 5.0,
                        );
                        (8.0 + r * a.cos(), 8.6 + r * a.sin())
                    })
                    .collect();
                vec![shut(&pts)]
            }
            Self::Grid => [(3.0, 3.0), (9.0, 3.0), (3.0, 9.0), (9.0, 9.0)]
                .map(|(x, y)| rect(x, y, 4.0, 4.0))
                .into(),
            Self::Cards => [3.0, 9.0].map(|y| rect(2.5, y, 11.0, 4.0)).into(),
            Self::Unified => vec![
                shut(&[(8.0, 2.5), (13.5, 5.5), (8.0, 8.5), (2.5, 5.5)]),
                open(&[(2.5, 8.5), (8.0, 11.5), (13.5, 8.5)]),
                open(&[(2.5, 11.0), (8.0, 14.0), (13.5, 11.0)]),
            ],
            Self::Separated => vec![
                open(&[(2.5, 6.0), (2.5, 3.0), (7.5, 3.0), (7.5, 6.0)]),
                open(&[(8.5, 6.0), (8.5, 3.0), (13.5, 3.0), (13.5, 6.0)]),
                rect(2.5, 6.0, 11.0, 7.0),
            ],
            Self::Folder => vec![shut(&[
                (2.5, 4.0),
                (6.5, 4.0),
                (8.0, 5.5),
                (13.5, 5.5),
                (13.5, 12.5),
                (2.5, 12.5),
            ])],
            Self::Menu => [4.5, 8.0, 11.5]
                .map(|y| open(&[(3.0, y), (13.0, y)]))
                .into(),
            Self::Warning => vec![
                shut(&[(8.0, 2.5), (14.0, 13.0), (2.0, 13.0)]),
                open(&[(8.0, 6.5), (8.0, 9.5)]),
                dot(8.0, 11.3),
            ],
            Self::Grip => [
                (6.0, 4.0),
                (10.0, 4.0),
                (6.0, 8.0),
                (10.0, 8.0),
                (6.0, 12.0),
                (10.0, 12.0),
            ]
            .map(|(x, y)| dot(x, y))
            .into(),
            Self::Piano => vec![
                rect(2.5, 3.5, 11.0, 9.0),
                open(&[(6.2, 3.5), (6.2, 12.5)]),
                open(&[(9.8, 3.5), (9.8, 12.5)]),
            ],
            Self::Clock => vec![
                circle(8.0, 8.0, 5.5),
                open(&[(8.0, 5.0), (8.0, 8.0), (10.5, 9.5)]),
            ],
            Self::Filter => vec![shut(&[
                (2.5, 3.5),
                (13.5, 3.5),
                (9.0, 8.5),
                (9.0, 13.0),
                (7.0, 12.0),
                (7.0, 8.5),
            ])],
            Self::Plus => vec![
                open(&[(8.0, 3.0), (8.0, 13.0)]),
                open(&[(3.0, 8.0), (13.0, 8.0)]),
            ],
            Self::Midi => vec![
                circle(6.5, 8.0, 4.5),
                dot(4.8, 8.0),
                dot(8.2, 8.0),
                dot(6.5, 6.0),
                open(&[(11.0, 8.0), (14.5, 8.0)]),
            ],
            Self::Output => vec![
                open(&[
                    (1.5, 8.0),
                    (3.0, 5.0),
                    (4.5, 11.0),
                    (6.0, 4.0),
                    (7.5, 12.0),
                    (9.0, 8.0),
                ]),
                open(&[(10.0, 8.0), (14.5, 8.0)]),
                open(&[(12.5, 6.0), (14.5, 8.0), (12.5, 10.0)]),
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
            Self::Lock => {
                let shackle: Vec<_> = std::iter::once((5.2, 7.5))
                    .chain((0..=12).map(|n| {
                        let a = PI + (n as f32) * PI / 12.0;
                        (8.0 + 2.8 * a.cos(), 6.0 + 2.8 * a.sin())
                    }))
                    .chain(std::iter::once((10.8, 7.5)))
                    .collect();
                vec![open(&shackle), rect(3.8, 7.5, 8.4, 6.0), dot(8.0, 10.5)]
            }
        }
    }
}

/// Renders `icon` at `size` logical pixels in `ink` using `morf_kit::art`.
#[must_use]
pub fn glyph(ic: Icon, size: f32, ink: Fill) -> El {
    let t = kit_with_ink(resolve_fill(&ink));
    art(&t, ic.shapes(size), (16.0, 16.0), (size, size), false).shrink(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_vector_shapes() {
        for ic in Icon::ALL {
            assert!(!ic.shapes(12.0).is_empty(), "{ic:?} has vector shapes");
        }
    }
}
