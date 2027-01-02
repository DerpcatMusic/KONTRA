//! What the source left to the renderer, turned into pixels: grid
//! placement, grid page heights and stock control sizes, and a picture's
//! own size on the axes it does not stretch (ported from v2's `ir_view`).

use kontra_ui_model::{Interface, Kind, Orientation, PictureSizing, Placement};

/// Kontakt's layout grid (`move_control`): column and row pitch, and the
/// first cell's corner; `set_ui_height` rows are [`GRID_ROW_HEIGHT`] tall.
const GRID: (i32, i32, i32, i32) = (92, 21, 66, 2);
const GRID_ROW_HEIGHT: u32 = 68;

/// A widget's size where its source left it to the host: Kontakt's stock sizes.
// ponytail: KSP stock sizes for every source; per-source tables once Falcon UIs arrive.
fn default_size(kind: &Kind) -> (u32, u32) {
    match kind {
        Kind::Knob { .. } => (85, 52),
        // An unsized table draws 87 by 18 (Kontakt 8 oracle, tools/ksp-ui data page).
        Kind::Table { .. } => (87, 18),
        Kind::MouseArea { .. } => (92, 92),
        // Drawn 87 by 30 (it reports 87 by 18; Kontakt 8 oracle, probe/xy.ksp).
        Kind::Xy { .. } => (87, 30),
        Kind::Waveform | Kind::Wavetable { .. } => (184, 92),
        Kind::FileSelector { .. } => (184, 184),
        Kind::LevelMeter {
            orientation: Orientation::Vertical,
            ..
        } => (8, 92),
        Kind::Panel => (0, 0),
        _ => (85, 18),
    }
}

/// Resolves the pages and the widgets `changed` of `tree` in place: after a
/// build, every widget; after a refresh, the ones it rebuilt.
pub fn resolve(tree: &mut Interface, changed: impl IntoIterator<Item = usize>) {
    for p in &mut tree.pages {
        if let Some(rows) = p.height_rows.take() {
            p.size.height = f64::from(rows * GRID_ROW_HEIGHT);
        }
    }
    for n in changed {
        let Some(w) = tree.widgets.get_mut(n) else {
            continue;
        };
        // A label's text keeps its authored bounds even when its picture is smaller;
        // an empty picture-holder label without explicit pixel bounds sizes to its picture.
        let has_visible_label_text =
            !w.hide.title && !w.label_in_image() && !w.text.trim().is_empty();
        let explicit_axes = if matches!(w.kind, Kind::Label) {
            [
                !w.default_axes[0] && w.rect.width > 0.,
                !w.default_axes[1] && w.rect.height > 0.,
            ]
        } else {
            [false; 2]
        };
        if let Placement::Grid { column, row } = w.placement {
            let (ox, oy) = if w.parent.is_none() {
                (GRID.2, GRID.3)
            } else {
                (0, 0)
            };
            w.rect.x = f64::from((column as i32 - 1) * GRID.0 + ox);
            w.rect.y = f64::from((row as i32 - 1) * GRID.1 + oy);
            w.placement = Placement::Pixels;
        }
        let meta = match tree.picture_sizing {
            PictureSizing::PreserveAuthoredRect => None,
            PictureSizing::IntrinsicWhenUnstretched => w.layout_picture(&tree.assets),
        };
        // The axes that took a stock size because the source never set one.
        let mut stock = [false; 2];
        if w.auto_size {
            let (width, height) = default_size(&w.kind);
            let axes = if w.default_axes == [false; 2] {
                [true; 2]
            } else {
                w.default_axes
            };
            if axes[0] && w.rect.width == 0. {
                w.rect.width = f64::from(width);
                stock[0] = true;
            }
            if axes[1] && w.rect.height == 0. {
                w.rect.height = f64::from(height);
                stock[1] = true;
            }
            w.auto_size = false;
            w.default_axes = [false; 2];
        }
        // An XY pad keeps its own size over a smaller picture: its cursors
        // travel the whole pad (Kontakt 8 oracle, probe/xy2.ksp).
        if let Some((size, stretch)) = meta.filter(|_| !matches!(w.kind, Kind::Xy { .. })) {
            // A resizable picture stretches only over a size the script set;
            // on a stock-sized axis the control takes the picture's frame, as
            // Kontakt sizes a pictured slider it never sized (Piano in Blue's
            // dials and faders are resizable 127-frame strips, drawn whole).
            if (!stretch[0] || stock[0]) && !explicit_axes[0] {
                w.rect.width = if matches!(w.kind, Kind::Label) && has_visible_label_text {
                    w.rect.width.max(size.width)
                } else {
                    size.width
                };
            }
            if (!stretch[1] || stock[1]) && !explicit_axes[1] {
                w.rect.height = if matches!(w.kind, Kind::Label) && has_visible_label_text {
                    w.rect.height.max(size.height)
                } else {
                    size.height
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use kontra_ui_model::{AssetKind, Page, PageRef, Rect, Role, Widget};

    use super::*;

    #[test]
    fn grid_rows_stock_sizes_and_grid_places_become_pixels() {
        let mut tree = Interface {
            pages: vec![Page {
                height_rows: Some(3),
                ..Page::default()
            }],
            ..Interface::default()
        };
        let mut knob = Widget::new(
            "$knob",
            PageRef(0),
            Rect::default(),
            Kind::Knob {
                range: kontra_ui_model::Range::default(),
                display: kontra_ui_model::Display::default(),
            },
        );
        knob.auto_size = true;
        knob.placement = Placement::Grid { column: 2, row: 3 };
        tree.widgets.push(knob);
        resolve(&mut tree, 0..1);
        assert_eq!(tree.pages.first().map(|p| p.size.height), Some(204.));
        assert_eq!(
            tree.widgets.first().map(|w| w.rect),
            Some(Rect::new(158, 44, 85, 52))
        );
    }

    #[test]
    fn grid_child_inside_panel_does_not_double_apply_grid_origin_margin() {
        let mut tree = Interface {
            pages: vec![Page::default()],
            ..Interface::default()
        };
        let mut panel = Widget::new("$panel", PageRef(0), Rect::default(), Kind::Panel);
        panel.placement = Placement::Grid { column: 1, row: 1 };
        let mut child1 = Widget::new("$c1", PageRef(0), Rect::default(), Kind::Label);
        child1.parent = Some(kontra_ui_model::WidgetRef(0));
        child1.placement = Placement::Grid { column: 1, row: 1 };
        let mut child2 = Widget::new("$c2", PageRef(0), Rect::default(), Kind::Label);
        child2.parent = Some(kontra_ui_model::WidgetRef(0));
        child2.placement = Placement::Grid { column: 2, row: 3 };
        tree.widgets.extend([panel, child1, child2]);
        resolve(&mut tree, 0..3);
        assert_eq!(tree.widgets[0].rect, Rect::new(66, 2, 0, 0));
        assert_eq!(tree.widgets[1].rect, Rect::new(0, 0, 0, 0));
        assert_eq!(tree.page_rect(kontra_ui_model::WidgetRef(1)).x, 66.);
        assert_eq!(tree.page_rect(kontra_ui_model::WidgetRef(1)).y, 2.);
        assert_eq!(tree.page_rect(kontra_ui_model::WidgetRef(2)).x, 158.);
        assert_eq!(tree.page_rect(kontra_ui_model::WidgetRef(2)).y, 44.);
    }

    #[test]
    fn declared_grid_bounds_kept_when_unpictured_and_picture_sizes_non_explicit_label() {
        let mut tree = Interface {
            pages: vec![Page::default()],
            assets: vec![kontra_ui_model::Asset {
                path: "Resources/pictures/logo.png".into(),
                kind: AssetKind::Image(kontra_ui_model::ImageMeta {
                    size: Some(kontra_ui_model::Size {
                        width: 300.,
                        height: 200.,
                    }),
                    ..Default::default()
                }),
            }],
            ..Interface::default()
        };
        let mut plain = Widget::new("$plain", PageRef(0), Rect::new(0, 0, 552, 42), Kind::Label);
        plain.auto_size = true;
        plain.default_axes = [true, true];
        let mut pictured = Widget::new("$pic", PageRef(0), Rect::new(0, 0, 552, 42), Kind::Label);
        pictured.auto_size = true;
        pictured.default_axes = [true, true];
        pictured.images.push(kontra_ui_model::ImageUse::new(
            kontra_ui_model::AssetRef(0),
            Role::Background,
        ));
        tree.widgets.extend([plain, pictured]);
        resolve(&mut tree, 0..2);
        assert_eq!(tree.widgets[0].rect, Rect::new(0, 0, 552, 42));
        assert_eq!(tree.widgets[1].rect, Rect::new(0, 0, 300, 200));
    }

    #[test]
    fn text_bearing_label_with_small_unstretched_icon_preserves_authored_text_width() {
        let mut tree = Interface {
            pages: vec![Page::default()],
            assets: vec![kontra_ui_model::Asset {
                path: "Resources/pictures/dot_badge.png".into(),
                kind: AssetKind::Image(kontra_ui_model::ImageMeta {
                    size: Some(kontra_ui_model::Size {
                        width: 16.,
                        height: 16.,
                    }),
                    stretch: [false, false],
                    ..Default::default()
                }),
            }],
            ..Interface::default()
        };
        let mut titled = Widget::new("$title", PageRef(0), Rect::new(0, 0, 276, 21), Kind::Label);
        titled.text = "NOIRE PARTICLES".into();
        titled.auto_size = true;
        titled.default_axes = [true, true];
        titled.images.push(kontra_ui_model::ImageUse::new(
            kontra_ui_model::AssetRef(0),
            Role::Background,
        ));
        tree.widgets.push(titled);
        resolve(&mut tree, 0..1);
        assert_eq!(
            tree.widgets[0].rect,
            Rect::new(0, 0, 276, 21),
            "visible label text must keep its authored width rather than shrinking to a 16px icon"
        );
    }

    #[test]
    fn a_value_edit_keeps_its_scripted_width_over_a_narrower_picture() {
        use kontra_ui_model::{Asset, AssetRef, Display, ImageMeta, ImageUse, Range, Size};
        let resolved = |kind: Kind, width: u32, set: bool| {
            let mut w = Widget::new("$w", PageRef(0), Rect::new(5, 6, width, 18), kind);
            w.default_axes = [!set, false];
            w.auto_size = !set;
            w.images.push(ImageUse::new(AssetRef(0), Role::Background));
            let mut tree = Interface {
                widgets: vec![w],
                assets: vec![Asset {
                    path: "Resources/pictures/clear.png".into(),
                    kind: AssetKind::Image(ImageMeta {
                        size: Some(Size {
                            width: 24.,
                            height: 23.,
                        }),
                        ..Default::default()
                    }),
                }],
                ..Interface::default()
            };
            resolve(&mut tree, 0..1);
            let first = tree.widgets[0].rect;
            // A refresh can lay out an already resolved widget again.
            resolve(&mut tree, 0..1);
            assert_eq!(tree.widgets[0].rect, first);
            first
        };
        let (range, display) = (Range::default(), Display::default());
        let edit = || Kind::ValueEdit {
            range,
            display: display.clone(),
            arrows: false,
        };
        let pictured = Rect::new(5, 6, 24, 23);
        assert_eq!(resolved(edit(), 75, true), Rect::new(5, 6, 75, 23));
        // No wider than its picture, or never sized: the picture's own size.
        assert_eq!(resolved(edit(), 20, true), pictured);
        assert_eq!(resolved(edit(), 0, false), pictured);
        // Every other control still takes its picture's size.
        for kind in [
            Kind::Button { momentary: false },
            Kind::Switch,
            Kind::Menu { items: Vec::new() },
            Kind::Knob {
                range,
                display: display.clone(),
            },
            Kind::Slider {
                range,
                orientation: Orientation::Horizontal,
            },
        ] {
            assert_eq!(resolved(kind, 75, true), pictured);
        }
    }

    #[test]
    fn a_stock_sized_control_takes_its_resizable_pictures_frame() {
        let mut tree = Interface {
            pages: vec![Page::default()],
            assets: vec![kontra_ui_model::Asset {
                path: "Resources/pictures/dial.png".into(),
                kind: AssetKind::Image(kontra_ui_model::ImageMeta {
                    size: Some(kontra_ui_model::Size {
                        width: 50.,
                        height: 50.,
                    }),
                    stretch: [true, true],
                    ..Default::default()
                }),
            }],
            ..Interface::default()
        };
        let slider = |name: &str, rect: Rect, axes: [bool; 2]| {
            let mut w = Widget::new(
                name,
                PageRef(0),
                rect,
                Kind::Slider {
                    range: kontra_ui_model::Range::default(),
                    orientation: Orientation::Vertical,
                },
            );
            w.auto_size = axes != [false; 2];
            w.default_axes = axes;
            w.images.push(kontra_ui_model::ImageUse::new(
                kontra_ui_model::AssetRef(0),
                Role::Strip,
            ));
            w
        };
        // Never sized: the frame's size, not 85 by 18.
        let bare = slider("$dial", Rect::new(10, 20, 0, 0), [true, true]);
        // Sized by the script: the picture stretches over it.
        let sized = slider("$wide", Rect::new(0, 0, 120, 30), [false, false]);
        tree.widgets.extend([bare, sized]);
        resolve(&mut tree, 0..2);
        assert_eq!(tree.widgets[0].rect, Rect::new(10, 20, 50, 50));
        assert_eq!(tree.widgets[1].rect, Rect::new(0, 0, 120, 30));
    }

    #[test]
    fn kontakt_overlay_respects_scripted_tab_bounds_above_other_controls() {
        use kontra_ui_model::{Asset, AssetRef, ImageMeta, ImageUse, Size};
        let resolve_tab = |kind, frames, alpha, rect: Rect, axes| {
            let mut tab = Widget::new("$tab", PageRef(0), rect, kind);
            tab.default_axes = axes;
            tab.auto_size = axes != [false; 2];
            let mut strip = ImageUse::new(AssetRef(0), Role::Strip);
            strip.strip_mode = kontra_ui_model::StripMode::SixStateKontakt;
            strip.inset = [1., 1.];
            tab.images.push(strip);
            let mut tree = Interface {
                widgets: vec![tab],
                assets: vec![Asset {
                    path: "Resources/pictures/tab.png".into(),
                    kind: AssetKind::Image(ImageMeta {
                        size: Some(Size {
                            width: 89.,
                            height: 114.,
                        }),
                        frames,
                        alpha,
                        ..Default::default()
                    }),
                }],
                ..Interface::default()
            };
            resolve(&mut tree, 0..1);
            let first = tree.widgets[0].rect;
            // A refresh can lay out an already resolved widget again.
            resolve(&mut tree, 0..1);
            assert_eq!(tree.widgets[0].rect, first);
            first
        };
        let tab = Rect::new(12, 10, 92, 22);
        let art = Rect::new(12, 10, 90, 115);
        for kind in [Kind::Switch, Kind::Button { momentary: false }] {
            assert_eq!(resolve_tab(kind, 1, false, tab, [false; 2]), tab);
        }
        assert_eq!(resolve_tab(Kind::Switch, 6, false, tab, [false; 2]), art);
        assert_eq!(resolve_tab(Kind::Switch, 1, true, tab, [false; 2]), art);
        assert_eq!(
            resolve_tab(
                Kind::Switch,
                1,
                false,
                Rect::new(12, 10, 92, 0),
                [false, true]
            ),
            art
        );
        // A matching frame gains its normal one-pixel inset.
        assert_eq!(
            resolve_tab(
                Kind::Switch,
                1,
                false,
                Rect::new(12, 10, 89, 114),
                [false; 2]
            ),
            art
        );
        assert_eq!(
            resolve_tab(Kind::Switch, 1, false, Rect::new(12, 10, 0, 0), [true; 2]),
            art
        );
        assert_eq!(
            resolve_tab(
                Kind::Switch,
                1,
                false,
                Rect::new(12, 10, 0, 22),
                [true, false]
            ),
            Rect::new(12, 10, 90, 22)
        );
    }

    #[test]
    fn kontakt_button_and_switch_inset_adds_to_unstretched_picture_rect() {
        let mut tree = Interface {
            pages: vec![Page::default()],
            assets: vec![
                kontra_ui_model::Asset {
                    path: "Resources/pictures/neighbor_borrow_mode.png".into(),
                    kind: AssetKind::Image(kontra_ui_model::ImageMeta {
                        size: Some(kontra_ui_model::Size {
                            width: 26.,
                            height: 13.,
                        }),
                        frames: 6,
                        stretch: [false, false],
                        ..Default::default()
                    }),
                },
                kontra_ui_model::Asset {
                    path: "Resources/pictures/toggle_dot.png".into(),
                    kind: AssetKind::Image(kontra_ui_model::ImageMeta {
                        size: Some(kontra_ui_model::Size {
                            width: 11.,
                            height: 11.,
                        }),
                        frames: 6,
                        stretch: [false, false],
                        ..Default::default()
                    }),
                },
            ],
            ..Interface::default()
        };

        let mut sw = Widget::new(
            "$switch_neighbor_borrow_mode",
            PageRef(0),
            Rect::new(10, 20, 85, 18),
            Kind::Switch,
        );
        let mut sw_img =
            kontra_ui_model::ImageUse::new(kontra_ui_model::AssetRef(0), Role::Background);
        sw_img.inset = [1.0, 1.0];
        sw.images.push(sw_img);

        let mut toggle = Widget::new(
            "$switch_sordino",
            PageRef(0),
            Rect::new(50, 20, 85, 18),
            Kind::Switch,
        );
        let mut tg_img =
            kontra_ui_model::ImageUse::new(kontra_ui_model::AssetRef(1), Role::Background);
        tg_img.inset = [1.0, 1.0];
        toggle.images.push(tg_img);

        tree.widgets.extend([sw, toggle]);
        resolve(&mut tree, 0..2);

        assert_eq!(
            tree.widgets[0].rect,
            Rect::new(10, 20, 27, 14),
            "26x13 switch with [1, 1] inset must resolve to 27x14 so bottom/right border rows are never clipped"
        );
        assert_eq!(
            tree.widgets[1].rect,
            Rect::new(50, 20, 12, 12),
            "11x11 toggle with [1, 1] inset must resolve to 12x12 so bottom/right edges are never clipped"
        );
    }
}
