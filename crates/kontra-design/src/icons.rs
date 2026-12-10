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
        let line = |pts: &[(f32, f32)], closed: bool| Shape::Line {
            pts: pts.to_vec(),
            width,
            closed,
            ink,
            alpha: 1.0,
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
        let round = |cx: f32, cy: f32, r: f32| -> Vec<(f32, f32)> {
            (0..24)
                .map(|n| (n as f32) * PI / 12.0)
                .map(|a| (cx + r * a.cos(), cy + r * a.sin()))
                .collect()
        };
        match self {
            Self::Left => vec![line(&[(10.0, 4.0), (6.0, 8.0), (10.0, 12.0)], false)],
            Self::Right => vec![line(&[(6.0, 4.0), (10.0, 8.0), (6.0, 12.0)], false)],
            Self::Up => vec![line(&[(4.0, 10.0), (8.0, 6.0), (12.0, 10.0)], false)],
            Self::Down => vec![line(&[(4.0, 6.0), (8.0, 10.0), (12.0, 6.0)], false)],
            Self::More => vec![dot(3.5, 8.0), dot(8.0, 8.0), dot(12.5, 8.0)],
            Self::Close => vec![
                line(&[(4.5, 4.5), (11.5, 11.5)], false),
                line(&[(11.5, 4.5), (4.5, 11.5)], false),
            ],
            Self::Sidebar => vec![
                line(&[(2.5, 3.5), (13.5, 3.5), (13.5, 12.5), (2.5, 12.5)], true),
                line(&[(6.5, 3.5), (6.5, 12.5)], false),
            ],
            Self::Search => vec![
                line(&round(7.0, 7.0, 4.0), true),
                line(&[(10.0, 10.0), (13.5, 13.5)], false),
            ],
            Self::Star => {
                let points: Vec<_> = (0..10)
                    .map(|n| {
                        let (r, a) = (
                            if n % 2 == 0 { 6.0 } else { 2.6 },
                            -PI / 2.0 + (n as f32) * PI / 5.0,
                        );
                        (8.0 + r * a.cos(), 8.6 + r * a.sin())
                    })
                    .collect();
                vec![line(&points, true)]
            }
            Self::Grid => [(3.0, 3.0), (9.0, 3.0), (3.0, 9.0), (9.0, 9.0)]
                .map(|(x, y)| {
                    line(
                        &[(x, y), (x + 4.0, y), (x + 4.0, y + 4.0), (x, y + 4.0)],
                        true,
                    )
                })
                .into(),
            Self::Cards => [3.0, 9.0]
                .map(|y| {
                    line(
                        &[(2.5, y), (13.5, y), (13.5, y + 4.0), (2.5, y + 4.0)],
                        true,
                    )
                })
                .into(),
            Self::Unified => vec![
                line(&[(8.0, 2.5), (13.5, 5.5), (8.0, 8.5), (2.5, 5.5)], true),
                line(&[(2.5, 8.5), (8.0, 11.5), (13.5, 8.5)], false),
                line(&[(2.5, 11.0), (8.0, 14.0), (13.5, 11.0)], false),
            ],
            Self::Separated => vec![
                line(&[(2.5, 6.0), (2.5, 3.0), (7.5, 3.0), (7.5, 6.0)], false),
                line(&[(8.5, 6.0), (8.5, 3.0), (13.5, 3.0), (13.5, 6.0)], false),
                line(&[(2.5, 6.0), (13.5, 6.0), (13.5, 13.0), (2.5, 13.0)], true),
            ],
            Self::Folder => vec![line(
                &[
                    (2.5, 4.0),
                    (6.5, 4.0),
                    (8.0, 5.5),
                    (13.5, 5.5),
                    (13.5, 12.5),
                    (2.5, 12.5),
                ],
                true,
            )],
            Self::Menu => [4.5, 8.0, 11.5]
                .map(|y| line(&[(3.0, y), (13.0, y)], false))
                .into(),
            Self::Warning => vec![
                line(&[(8.0, 2.5), (14.0, 13.0), (2.0, 13.0)], true),
                line(&[(8.0, 6.5), (8.0, 9.5)], false),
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
                line(&[(2.5, 3.5), (13.5, 3.5), (13.5, 12.5), (2.5, 12.5)], true),
                line(&[(6.2, 3.5), (6.2, 12.5)], false),
                line(&[(9.8, 3.5), (9.8, 12.5)], false),
            ],
            Self::Clock => vec![
                line(&round(8.0, 8.0, 5.5), true),
                line(&[(8.0, 5.0), (8.0, 8.0), (10.5, 9.5)], false),
            ],
            Self::Filter => vec![line(
                &[
                    (2.5, 3.5),
                    (13.5, 3.5),
                    (9.0, 8.5),
                    (9.0, 13.0),
                    (7.0, 12.0),
                    (7.0, 8.5),
                ],
                true,
            )],
            Self::Plus => vec![
                line(&[(8.0, 3.0), (8.0, 13.0)], false),
                line(&[(3.0, 8.0), (13.0, 8.0)], false),
            ],
            Self::Midi => vec![
                line(&round(6.5, 8.0, 4.5), true),
                dot(4.8, 8.0),
                dot(8.2, 8.0),
                dot(6.5, 6.0),
                line(&[(11.0, 8.0), (14.5, 8.0)], false),
            ],
            Self::Output => vec![
                line(
                    &[
                        (1.5, 8.0),
                        (3.0, 5.0),
                        (4.5, 11.0),
                        (6.0, 4.0),
                        (7.5, 12.0),
                        (9.0, 8.0),
                    ],
                    false,
                ),
                line(&[(10.0, 8.0), (14.5, 8.0)], false),
                line(&[(12.5, 6.0), (14.5, 8.0), (12.5, 10.0)], false),
            ],
            Self::Tune => vec![
                line(&[(6.0, 2.5), (6.0, 8.5), (10.0, 8.5), (10.0, 2.5)], false),
                line(&[(8.0, 8.5), (8.0, 13.5)], false),
            ],
            Self::Mixer => vec![
                line(&[(4.0, 2.5), (4.0, 13.5)], false),
                line(&[(2.5, 6.0), (5.5, 6.0)], false),
                line(&[(8.0, 2.5), (8.0, 13.5)], false),
                line(&[(6.5, 10.0), (9.5, 10.0)], false),
                line(&[(12.0, 2.5), (12.0, 13.5)], false),
                line(&[(10.5, 5.0), (13.5, 5.0)], false),
            ],
            Self::Lock => {
                let mut shackle: Vec<(f32, f32)> = vec![(5.2, 7.5)];
                shackle.extend((0..=12).map(|n| {
                    let a = PI + (n as f32) * PI / 12.0;
                    (8.0 + 2.8 * a.cos(), 6.0 + 2.8 * a.sin())
                }));
                shackle.push((10.8, 7.5));
                vec![
                    line(&shackle, false),
                    line(&[(3.8, 7.5), (12.2, 7.5), (12.2, 13.5), (3.8, 13.5)], true),
                    dot(8.0, 10.5),
                ]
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
