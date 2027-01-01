//! The Sound bank must fit the same space whether a group has one LFO or sixteen.
use kontra_protocol::edit::{EditOp, EditScope, EditorPillar};
use kontra_ui::app::{self, Action, App, Part, PartTab};
use morf::prelude::*;
use morf_kit::testing::{Bench, centre};

use crate::snapshot::sample_snapshot;

#[test]
fn sound_bank_selects_edits_and_removes_the_last_lfo_without_scrolling() {
    for size in [(1000.0, 700.0), (1280.0, 820.0)] {
        let mut bench = Bench::new(size);
        let mut snap = sample_snapshot();
        let first = &snap.groups[0].lfos[0];
        snap.groups[0].lfos = (0..16)
            .map(|index| {
                let mut lfo = first.clone();
                lfo.index = index;
                lfo
            })
            .collect();
        let mut app = App::default();
        app.view.browser_hidden = true;
        app.view.keys_hidden = true;
        app.view.editor_selection.scope = EditScope::Group { part: 0, group: 0 };
        app.view.editor_selection.pillar = EditorPillar::SignalFlow;
        app.parts.push(Part {
            open: true,
            tab: PartTab::Editor,
            editor: Some(snap),
            ..Part::default()
        });
        let mut actions = Vec::new();
        let mut view = |ui: &mut Ui| {
            let response = app::view(ui, &mut app);
            actions.extend(response.changed);
            response.el
        };
        for _ in 0..3 {
            bench.frame(Input::default(), &mut view);
        }
        let bank = bench.rect("ed-0-sf-bank");
        assert!(
            bank.h <= 205.0 && bank.y + bank.h <= size.1,
            "{size:?}: {bank:?}"
        );
        let mut previous = Vec::<morf::Rect>::new();
        for at in 0..16 {
            let r = bench.rect(&format!("ed-0-sf-lfo-0-{at}-select"));
            assert!(
                r.w > 0.0
                    && r.h > 0.0
                    && r.x >= bank.x
                    && r.x + r.w <= bank.x + bank.w + 0.5
                    && r.y >= bank.y
                    && r.y + r.h <= bank.y + bank.h + 0.5,
                "{size:?}: LFO {at} {r:?} outside {bank:?}"
            );
            assert!(
                previous
                    .iter()
                    .all(|p| r.x >= p.x + p.w - 0.5 || r.y >= p.y + p.h - 0.5)
            );
            previous.push(r);
        }
        assert!(bench.ui.rect("ed-0-sf-mtx-0-r-0-depth").is_some());
        // Drag from the number straight onto a target in the pinned bank.
        // A pure click on that same number should only switch editors.
        let from = centre(bench.rect("ed-0-sf-lfo-0-15-select"));
        let to = centre(bench.rect("ed-0-sf-lfo-0-0-rate"));
        bench.hover(from, &mut view);
        bench.press(from, &mut view);
        for _ in 0..3 {
            bench.move_held(to, false, &mut view);
        }
        bench.release(to, &mut view);
        bench.frame(Input::default(), &mut view);
        for id in [
            "ed-0-sf-lfo-0-15-select",
            "ed-0-sf-lfo-0-15-wave-next",
            "ed-0-sf-lfo-0-15-del",
        ] {
            bench.click(centre(bench.rect(id)), &mut view);
            bench.frame(Input::default(), &mut view);
            if id.ends_with("select") {
                assert!(bench.ui.rect("ed-0-sf-lfo-0-0-curve").is_none());
                assert!(bench.ui.rect("ed-0-sf-mtx-0-r-0-depth").is_none());
                let plot = bench.rect("ed-0-sf-lfo-0-15-curve");
                assert!(plot.w > bench.rect("ed-0-sf-lfo-0-15-rate").w && plot.h > 0.0);
            }
        }
        let patches: Vec<_> = actions
            .iter()
            .filter_map(|action| match action {
                Action::Edit {
                    op: EditOp::AddModRoute { source, target, .. },
                    ..
                } => Some((source.as_str(), target.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(patches, [("LFO 16", "LFO Rate")]);
        assert!(
            actions.iter().any(|a| matches!(
                a,
                Action::Edit {
                    op: EditOp::SetGroupLfoCurve {
                        group: 0,
                        lfo: 15,
                        ..
                    },
                    ..
                }
            )),
            "{actions:?}"
        );
        assert!(
            actions.iter().any(|a| matches!(
                a,
                Action::Edit {
                    op: EditOp::RemoveLfo { group: 0, lfo: 15 },
                    ..
                }
            )),
            "{actions:?}"
        );
    }
}
