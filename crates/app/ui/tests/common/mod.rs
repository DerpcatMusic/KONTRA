#![allow(dead_code, reason = "each test binary uses only some of these")]
//! Headless editor drivers shared by the test binaries.

use kontra_ui::app::{self, Action, App};
use morf::prelude::{Button, Buttons, Input, PointerInput, Size, Ui, Vec2};

pub fn frame_at(
    ui: &mut Ui,
    app: &mut App,
    size: Size,
    mut input: Input,
    dt: f64,
) -> (Vec<Action>, bool, Option<String>) {
    let was_down = ui.last_buttons().primary;
    if input.pointer.pressed.is_none() && !was_down && input.pointer.down.primary {
        input.pointer.pressed = Some(Button::Primary);
    }
    if input.pointer.released.is_none() && was_down && !input.pointer.down.primary {
        input.pointer.released = Some(Button::Primary);
    }
    ui.begin_frame(input, size, dt);
    let r = app::view(ui, app);
    let f = ui.end_frame(r.el);
    (r.changed, f.animating, f.tip.map(|(t, _)| t))
}

pub fn frame(ui: &mut Ui, app: &mut App, input: Input) -> (Vec<Action>, bool) {
    let (changed, animating, _) = frame_at(ui, app, Size::new(900., 600.), input, 1. / 60.);
    (changed, animating)
}

/// Frames until nothing moves; the actions they carried.
pub fn settle(ui: &mut Ui, app: &mut App) -> Vec<Action> {
    let mut out = Vec::new();
    for _ in 0..240 {
        let (actions, moving) = frame(ui, app, Input::default());
        out.extend(actions);
        if !moving {
            break;
        }
    }
    out
}

pub fn click(ui: &mut Ui, app: &mut App, id: &str) -> Vec<Action> {
    clicks(ui, app, id, 1)
}

/// Right-clicks the center of `id` (`Button::Secondary`) and settles.
pub fn right_click(ui: &mut Ui, app: &mut App, id: &str) -> Vec<Action> {
    let Some(r) = ui.rect(id) else {
        return Vec::new();
    };
    let at = Vec2::new(r.x + r.w / 2., r.y + r.h / 2.);
    let mut out = Vec::new();
    for (down, pressed, released) in [
        (Buttons::SECONDARY, Some(Button::Secondary), None),
        (Buttons::default(), None, Some(Button::Secondary)),
    ] {
        let pointer = PointerInput {
            pos: Some(at),
            down,
            pressed,
            released,
            ..Default::default()
        };
        out.extend(
            frame(
                ui,
                app,
                Input {
                    pointer,
                    ..Default::default()
                },
            )
            .0,
        );
    }
    out.extend(settle(ui, app));
    out
}

/// `n` clicks on `id` in quick succession (2: a double-click).
pub fn clicks(ui: &mut Ui, app: &mut App, id: &str, n: usize) -> Vec<Action> {
    // A missing target clicks nothing, and the asserts after it say so.
    let Some(r) = ui.rect(id) else {
        return Vec::new();
    };
    let at = Vec2::new(r.x + r.w / 2., r.y + r.h / 2.);
    let mut out = Vec::new();
    for _ in 0..n {
        for (down, pressed, released) in [
            (Buttons::PRIMARY, Some(Button::Primary), None),
            (Buttons::default(), None, Some(Button::Primary)),
        ] {
            let pointer = PointerInput {
                pos: Some(at),
                down,
                pressed,
                released,
                ..Default::default()
            };
            out.extend(
                frame(
                    ui,
                    app,
                    Input {
                        pointer,
                        ..Default::default()
                    },
                )
                .0,
            );
        }
    }
    out.extend(settle(ui, app));
    out
}

pub fn about_app() -> App {
    App {
        folders: vec!["/music/libraries".into()],
        build: app::Build {
            version: "0.6.24",
            revision: "abc123def",
            built: "2026-11-24 12:00 UTC",
            target: "x86_64-unknown-linux-gnu",
            formats: "CLAP · VST3",
            changelog: include_str!("../../../../../CHANGELOG.md"),
        },
        ..App::default()
    }
}
